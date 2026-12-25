use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use lm_core::{BlindBoxRevealMode, LimesCore, PollMode, RaffleSubMode, SendMessageReport};
use lm_proto::CardActionKind;
use lm_storage::{
    ClipboardContentKind, ClipboardHistoryRecord, CustomStickerRecord, QuickPhraseRecord,
};
use tauri::{AppHandle, Emitter, State};
use tracing::debug;

use super::{err_str, files::read_avatar_by_hash, now_unix_ms, send_single_path_to_conv};
use crate::clipboard::{
    read_clipboard_file_paths as native_read_clipboard_file_paths,
    read_clipboard_image_png as native_read_clipboard_image_png,
    read_clipboard_plain_text as native_read_clipboard_plain_text,
    save_clipboard_image_bytes_to_dir, write_png_to_system_clipboard_with_seq,
    write_text_to_system_clipboard_with_seq,
};
use crate::dto::{ClipboardEntryDto, ClipboardMonitorStatusDto, CustomStickerDto, QuickPhraseDto};
use crate::events::{CORE_EVENT_CHANNEL, UiCoreEvent};
use crate::state::DesktopAppState;

// ---------------------------------------------------------------------------
// 6. Fix-4: Telegram-Style Reactions & Offline Custom Sticker Library
// ---------------------------------------------------------------------------

fn detect_sticker_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF8") {
        Some("image/gif")
    } else {
        None
    }
}

fn sticker_record_to_dto(rec: CustomStickerRecord) -> CustomStickerDto {
    CustomStickerDto {
        sticker_id: rec.sticker_id,
        cas_hash: rec.cas_hash,
        name: rec.name,
        mime_type: rec.mime_type,
        width: rec.width,
        height: rec.height,
        sort_order: rec.sort_order,
        created_at: rec.created_at,
    }
}

async fn store_sticker_bytes_inner(
    core: &LimesCore,
    mut raw_bytes: Vec<u8>,
    name: String,
) -> Result<CustomStickerDto, String> {
    if raw_bytes.is_empty() {
        return Err("表情图片内容为空".to_string());
    }
    let Some(mut mime) = detect_sticker_mime(&raw_bytes) else {
        return Err("仅支持 PNG、JPG、WebP 或 GIF 格式的图片".to_string());
    };

    // If a regular static image exceeds the 2 MiB sticker cap (e.g., saving a large chat photo
    // to the sticker library), automatically downscale it to <= 320px PNG.
    if raw_bytes.len() > lm_core::MAX_STICKER_BYTES {
        if mime == "image/gif" {
            return Err("动图表情体积不能超过 2 MB".to_string());
        }
        let converted = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
            let img =
                image::load_from_memory(&raw_bytes).map_err(|e| format!("解析图片失败: {e}"))?;
            let resized = img.resize(320, 320, image::imageops::FilterType::Triangle);
            let mut out = Vec::new();
            let encoder = image::codecs::png::PngEncoder::new(&mut out);
            let rgba = resized.to_rgba8();
            image::ImageEncoder::write_image(
                encoder,
                rgba.as_raw(),
                rgba.width(),
                rgba.height(),
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| format!("压缩表情失败: {e}"))?;
            Ok(out)
        })
        .await
        .map_err(err_str)??;
        raw_bytes = converted;
        mime = "image/png";
    }

    if raw_bytes.len() > lm_core::MAX_STICKER_BYTES {
        return Err("表情图片超过 2 MB 限制".to_string());
    }

    let bytes_for_dim = raw_bytes.clone();
    let (width, height) = tokio::task::spawn_blocking(move || {
        image::ImageReader::new(std::io::Cursor::new(&bytes_for_dim))
            .with_guessed_format()
            .ok()
            .and_then(|r| r.into_dimensions().ok())
            .unwrap_or((128, 128))
    })
    .await
    .unwrap_or((128, 128));

    let now_ms = now_unix_ms();
    let (cas_rec, _) = core
        .storage()
        .put_cas_object(raw_bytes, mime.to_string(), true, now_ms)
        .await
        .map_err(err_str)?;

    let clean_name: String = name.trim().chars().take(24).collect();
    let saved = core
        .storage()
        .upsert_custom_sticker(CustomStickerRecord {
            sticker_id: ulid::Ulid::new().to_string(),
            cas_hash: cas_rec.hash,
            name: clean_name,
            mime_type: mime.to_string(),
            width,
            height,
            sort_order: 0,
            created_at: now_ms,
        })
        .await
        .map_err(err_str)?;

    Ok(sticker_record_to_dto(saved))
}

#[tauri::command]
pub async fn list_custom_stickers(
    state: State<'_, DesktopAppState>,
) -> Result<Vec<CustomStickerDto>, String> {
    let rows = state
        .core
        .storage()
        .list_custom_stickers()
        .await
        .map_err(err_str)?;
    Ok(rows.into_iter().map(sticker_record_to_dto).collect())
}

#[tauri::command]
pub async fn upload_custom_sticker(
    state: State<'_, DesktopAppState>,
    path: Option<String>,
    bytes: Option<Vec<u8>>,
    name: Option<String>,
) -> Result<CustomStickerDto, String> {
    let (raw_bytes, inferred_name) = if let Some(b) = bytes {
        (b, name.unwrap_or_default())
    } else if let Some(p_str) = path {
        let p = PathBuf::from(&p_str);
        if !p.is_file() {
            return Err(format!("表情文件不存在: {p_str}"));
        }
        let stem = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        let data = tokio::fs::read(&p).await.map_err(err_str)?;
        (data, name.unwrap_or(stem))
    } else {
        return Err("请提供本地表情图片".to_string());
    };

    store_sticker_bytes_inner(&state.core, raw_bytes, inferred_name).await
}

#[tauri::command]
pub async fn save_message_image_as_sticker(
    state: State<'_, DesktopAppState>,
    cas_hash: Option<String>,
    local_path: Option<String>,
    name: Option<String>,
) -> Result<CustomStickerDto, String> {
    let core = &state.core;
    if let Some(hash) = cas_hash.filter(|h| !h.trim().is_empty()) {
        let trimmed = hash.trim().to_string();
        let found = core
            .storage()
            .get_cas_object(trimmed, now_unix_ms())
            .await
            .map_err(err_str)?;
        if let Some((_, bytes)) = found {
            return store_sticker_bytes_inner(core, bytes, name.unwrap_or_default()).await;
        }
    }

    if let Some(p_str) = local_path.filter(|p| !p.trim().is_empty()) {
        let p = PathBuf::from(&p_str);
        if !p.is_file() {
            return Err("原图片文件已不存在，无法保存到表情库".to_string());
        }
        let stem = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        let data = tokio::fs::read(&p).await.map_err(err_str)?;
        return store_sticker_bytes_inner(core, data, name.unwrap_or(stem)).await;
    }

    Err("未找到可保存的图片内容".to_string())
}

#[tauri::command]
pub async fn delete_custom_sticker(
    state: State<'_, DesktopAppState>,
    sticker_id: String,
) -> Result<bool, String> {
    state
        .core
        .storage()
        .delete_custom_sticker(sticker_id)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn reorder_custom_stickers(
    state: State<'_, DesktopAppState>,
    ordered_ids: Vec<String>,
) -> Result<(), String> {
    state
        .core
        .storage()
        .reorder_custom_stickers(ordered_ids)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn send_custom_sticker(
    state: State<'_, DesktopAppState>,
    conv_id: String,
    sticker_id: String,
    reply_to_id: Option<String>,
) -> Result<SendMessageReport, String> {
    let core = &state.core;
    let Some(sticker) = core
        .storage()
        .get_custom_sticker(sticker_id.clone())
        .await
        .map_err(err_str)?
    else {
        return Err("所选表情不存在或已被删除".to_string());
    };
    let report = core
        .send_sticker_message(
            conv_id,
            sticker.cas_hash,
            sticker.name,
            sticker.mime_type,
            sticker.width,
            sticker.height,
            reply_to_id,
        )
        .await
        .map_err(err_str)?;
    if let Err(err) = core.storage().delete_draft(report.conv_id.clone()).await {
        debug!(%err, "failed clearing draft after send_custom_sticker");
    }
    Ok(report)
}

#[tauri::command]
pub async fn read_cas_media_by_hash(
    state: State<'_, DesktopAppState>,
    hash: String,
) -> Result<Option<String>, String> {
    read_avatar_by_hash(state, hash).await
}

fn clip_record_to_dto(rec: ClipboardHistoryRecord) -> ClipboardEntryDto {
    ClipboardEntryDto {
        entry_id: rec.entry_id,
        content_kind: rec.content_kind.as_str().to_string(),
        text_content: rec.text_content,
        cas_hash: rec.cas_hash,
        byte_size: rec.byte_size,
        is_pinned: rec.is_pinned,
        created_at: rec.created_at,
        updated_at: rec.updated_at,
    }
}

fn phrase_record_to_dto(rec: QuickPhraseRecord) -> QuickPhraseDto {
    QuickPhraseDto {
        phrase_id: rec.phrase_id,
        category: rec.category,
        title: rec.title,
        content: rec.content,
        sort_order: rec.sort_order,
        use_count: rec.use_count,
        created_at: rec.created_at,
        updated_at: rec.updated_at,
    }
}

// ---------------------------------------------------------------------------
// 1. Local Clipboard History
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn get_clipboard_monitor_status(
    state: State<'_, DesktopAppState>,
) -> Result<ClipboardMonitorStatusDto, String> {
    let entries = state
        .core
        .storage()
        .list_clipboard_history(None, None, 200)
        .await
        .map_err(err_str)?;
    Ok(ClipboardMonitorStatusDto {
        paused: state.clipboard_paused.load(Ordering::Acquire),
        ignore_sensitive: state.clipboard_ignore_sensitive.load(Ordering::Acquire),
        total_count: entries.len(),
    })
}

#[tauri::command]
pub async fn set_clipboard_monitor_config(
    state: State<'_, DesktopAppState>,
    paused: Option<bool>,
    ignore_sensitive: Option<bool>,
) -> Result<ClipboardMonitorStatusDto, String> {
    if let Some(p) = paused {
        state.clipboard_paused.store(p, Ordering::Release);
    }
    if let Some(ig) = ignore_sensitive {
        state
            .clipboard_ignore_sensitive
            .store(ig, Ordering::Release);
    }
    get_clipboard_monitor_status(state).await
}

#[tauri::command]
pub async fn list_clipboard_history(
    state: State<'_, DesktopAppState>,
    query: Option<String>,
    kind: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<ClipboardEntryDto>, String> {
    let kind_filter = match kind.as_deref().map(str::trim) {
        Some("text") => Some(ClipboardContentKind::Text),
        Some("image") => Some(ClipboardContentKind::Image),
        _ => None,
    };
    let rows = state
        .core
        .storage()
        .list_clipboard_history(query, kind_filter, limit.unwrap_or(100).clamp(1, 200))
        .await
        .map_err(err_str)?;
    Ok(rows.into_iter().map(clip_record_to_dto).collect())
}

#[tauri::command]
pub async fn set_clipboard_entry_pinned(
    state: State<'_, DesktopAppState>,
    entry_id: String,
    pinned: bool,
) -> Result<bool, String> {
    let storage = state.core.storage();
    let entry = storage
        .get_clipboard_entry(entry_id.clone())
        .await
        .map_err(err_str)?;
    let updated = storage
        .set_clipboard_pinned(entry_id.clone(), pinned)
        .await
        .map_err(err_str)?;
    if updated
        && let Some(rec) = entry
        && let Some(hash) = rec.cas_hash.filter(|h| !h.trim().is_empty())
    {
        if pinned {
            let _ = storage.set_cas_pinned(hash, true).await.map_err(err_str)?;
        } else {
            let other_pinned_clip = storage
                .list_clipboard_history(None, Some(ClipboardContentKind::Image), 10_000)
                .await
                .map_err(err_str)?
                .into_iter()
                .any(|c| {
                    c.is_pinned && c.entry_id != entry_id && c.cas_hash.as_deref() == Some(&hash)
                });
            let used_by_sticker = if other_pinned_clip {
                false
            } else {
                storage
                    .list_custom_stickers()
                    .await
                    .map_err(err_str)?
                    .into_iter()
                    .any(|s| s.cas_hash == hash)
            };
            if !other_pinned_clip && !used_by_sticker {
                let _ = storage.set_cas_pinned(hash, false).await.map_err(err_str)?;
            }
        }
    }
    Ok(updated)
}

#[tauri::command]
pub async fn delete_clipboard_entry(
    state: State<'_, DesktopAppState>,
    entry_id: String,
) -> Result<bool, String> {
    state
        .core
        .storage()
        .delete_clipboard_entry(entry_id)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn clear_clipboard_history(
    app: AppHandle,
    state: State<'_, DesktopAppState>,
    keep_pinned: bool,
) -> Result<usize, String> {
    let removed = state
        .core
        .storage()
        .clear_clipboard_history(keep_pinned)
        .await
        .map_err(err_str)?;
    let _ = app.emit(CORE_EVENT_CHANNEL, UiCoreEvent::ClipboardHistoryUpdated);
    Ok(removed)
}

#[tauri::command]
pub async fn copy_clipboard_entry(
    state: State<'_, DesktopAppState>,
    entry_id: String,
) -> Result<(), String> {
    let Some(entry) = state
        .core
        .storage()
        .get_clipboard_entry(entry_id)
        .await
        .map_err(err_str)?
    else {
        return Err("剪贴板记录不存在".to_string());
    };

    match entry.content_kind {
        ClipboardContentKind::Text => {
            let text = entry.text_content;
            let self_seq = Arc::clone(&state.clipboard_self_seq);
            tokio::task::spawn_blocking(move || {
                write_text_to_system_clipboard_with_seq(&self_seq, &text)
            })
            .await
            .map_err(err_str)?
        }
        ClipboardContentKind::Image => {
            let Some(hash) = entry.cas_hash else {
                return Err("图片数据已失效".to_string());
            };
            let Some((_, bytes)) = state
                .core
                .storage()
                .get_cas_object(hash, now_unix_ms())
                .await
                .map_err(err_str)?
            else {
                return Err("图片缓存文件不存在".to_string());
            };
            let self_seq = Arc::clone(&state.clipboard_self_seq);
            tokio::task::spawn_blocking(move || {
                write_png_to_system_clipboard_with_seq(&self_seq, &bytes)
            })
            .await
            .map_err(err_str)?
        }
    }
}

#[tauri::command]
pub async fn copy_plain_text(
    state: State<'_, DesktopAppState>,
    text: String,
) -> Result<(), String> {
    let self_seq = Arc::clone(&state.clipboard_self_seq);
    tokio::task::spawn_blocking(move || write_text_to_system_clipboard_with_seq(&self_seq, &text))
        .await
        .map_err(err_str)?
}

#[tauri::command]
pub async fn read_clipboard_plain_text(
    state: State<'_, DesktopAppState>,
) -> Result<Option<String>, String> {
    if state.core.app_lock_status().locked {
        return Err("应用已锁定".to_string());
    }
    tokio::task::spawn_blocking(native_read_clipboard_plain_text)
        .await
        .map_err(err_str)?
}

#[tauri::command]
pub async fn read_clipboard_file_paths(
    state: State<'_, DesktopAppState>,
) -> Result<Vec<String>, String> {
    if state.core.app_lock_status().locked {
        return Err("应用已锁定".to_string());
    }
    tokio::task::spawn_blocking(native_read_clipboard_file_paths)
        .await
        .map_err(err_str)?
}

#[tauri::command]
pub async fn save_clipboard_image_temp(
    state: State<'_, DesktopAppState>,
    bytes: Option<Vec<u8>>,
    file_name: Option<String>,
) -> Result<String, String> {
    if state.core.app_lock_status().locked {
        return Err("应用已锁定".to_string());
    }
    let data_dir = state.data_dir.clone();
    let tz_offset_minutes = state.config_snapshot().general.tz_offset_minutes;
    let saved = tokio::task::spawn_blocking(move || -> Result<PathBuf, String> {
        let image_bytes = match bytes {
            Some(buf) if !buf.is_empty() => buf,
            _ => native_read_clipboard_image_png()?,
        };
        save_clipboard_image_bytes_to_dir(
            &data_dir,
            &image_bytes,
            file_name.as_deref(),
            std::time::SystemTime::now(),
            tz_offset_minutes,
        )
    })
    .await
    .map_err(err_str)??;
    Ok(saved.to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn send_clipboard_image_to_conversation(
    state: State<'_, DesktopAppState>,
    conv_id: String,
    entry_id: String,
) -> Result<(), String> {
    let Some(entry) = state
        .core
        .storage()
        .get_clipboard_entry(entry_id)
        .await
        .map_err(err_str)?
    else {
        return Err("剪贴板图片记录不存在".to_string());
    };
    let Some(hash) = entry.cas_hash else {
        return Err("该条目不是图片记录".to_string());
    };
    let Some((_, bytes)) = state
        .core
        .storage()
        .get_cas_object(hash, now_unix_ms())
        .await
        .map_err(err_str)?
    else {
        return Err("图片缓存已失效".to_string());
    };

    let staging_dir = state.data_dir.join("PastedMedia");
    tokio::fs::create_dir_all(&staging_dir)
        .await
        .map_err(err_str)?;
    let target = staging_dir.join(format!("{}_clipboard.png", ulid::Ulid::new()));
    tokio::fs::write(&target, &bytes).await.map_err(err_str)?;
    send_single_path_to_conv(&state.core, &conv_id, target).await
}

// ---------------------------------------------------------------------------
// 2. Quick Phrases Library
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn list_quick_phrases(
    state: State<'_, DesktopAppState>,
    category: Option<String>,
    query: Option<String>,
) -> Result<Vec<QuickPhraseDto>, String> {
    let rows = state
        .core
        .storage()
        .list_quick_phrases(category, query)
        .await
        .map_err(err_str)?;
    Ok(rows.into_iter().map(phrase_record_to_dto).collect())
}

#[tauri::command]
pub async fn list_quick_phrase_categories(
    state: State<'_, DesktopAppState>,
) -> Result<Vec<String>, String> {
    state
        .core
        .storage()
        .list_quick_phrase_categories()
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn upsert_quick_phrase(
    state: State<'_, DesktopAppState>,
    phrase_id: Option<String>,
    category: String,
    title: String,
    content: String,
) -> Result<QuickPhraseDto, String> {
    let clean_content = content.trim().to_string();
    if clean_content.is_empty() {
        return Err("短语内容不能为空".to_string());
    }
    let clean_cat = if category.trim().is_empty() {
        "常用".to_string()
    } else {
        category.trim().chars().take(24).collect()
    };
    let clean_title: String = title.trim().chars().take(48).collect();
    let now_ms = now_unix_ms();

    let (id, created_at, use_count, sort_order) = match phrase_id.filter(|s| !s.trim().is_empty()) {
        Some(existing_id) => {
            if let Ok(Some(prev)) = state
                .core
                .storage()
                .get_quick_phrase(existing_id.clone())
                .await
            {
                (
                    existing_id,
                    prev.created_at,
                    prev.use_count,
                    prev.sort_order,
                )
            } else {
                (existing_id, now_ms, 0, 0)
            }
        }
        None => (ulid::Ulid::new().to_string(), now_ms, 0, 0),
    };

    let saved = state
        .core
        .storage()
        .upsert_quick_phrase(QuickPhraseRecord {
            phrase_id: id,
            category: clean_cat,
            title: clean_title,
            content: clean_content,
            sort_order,
            use_count,
            created_at,
            updated_at: now_ms,
        })
        .await
        .map_err(err_str)?;
    Ok(phrase_record_to_dto(saved))
}

#[tauri::command]
pub async fn use_quick_phrase(
    state: State<'_, DesktopAppState>,
    phrase_id: String,
) -> Result<bool, String> {
    state
        .core
        .storage()
        .increment_quick_phrase_use(phrase_id, now_unix_ms())
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn delete_quick_phrase(
    state: State<'_, DesktopAppState>,
    phrase_id: String,
) -> Result<bool, String> {
    state
        .core
        .storage()
        .delete_quick_phrase(phrase_id)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn seed_default_quick_phrases(
    state: State<'_, DesktopAppState>,
) -> Result<Vec<QuickPhraseDto>, String> {
    let now_ms = now_unix_ms();
    let templates = [
        (
            "标准回复",
            "收到核对",
            "已收到，正在核对资料，确认后马上回复您。",
        ),
        (
            "标准回复",
            "会议中稍后回",
            "当前在开会中，稍后散会第一时间联系您。",
        ),
        (
            "标准回复",
            "文件已上传",
            "最新一版文件已整理完毕并发送，请查收核对。",
        ),
        (
            "工作路径",
            "共享归档目录",
            r"\\文件服务器\项目归档\2026\终版资料",
        ),
        (
            "常用信息",
            "会议室预约说明",
            "请参会同事提前 5 分钟到场，自带汇报材料。",
        ),
    ];
    for (idx, (cat, title, content)) in templates.iter().enumerate() {
        state
            .core
            .storage()
            .upsert_quick_phrase(QuickPhraseRecord {
                phrase_id: ulid::Ulid::new().to_string(),
                category: (*cat).to_string(),
                title: (*title).to_string(),
                content: (*content).to_string(),
                sort_order: idx as i64,
                use_count: 0,
                created_at: now_ms + idx as i64,
                updated_at: now_ms + idx as i64,
            })
            .await
            .map_err(err_str)?;
    }
    list_quick_phrases(state, None, None).await
}

// ---------------------------------------------------------------------------
// 3. Collaborative Cards: Strong-Ack Notice & Poll / Jielong
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn send_ack_notice(
    state: State<'_, DesktopAppState>,
    conv_id: String,
    title: String,
    body: String,
    reply_to_id: Option<String>,
) -> Result<SendMessageReport, String> {
    let report = state
        .core
        .send_ack_notice(conv_id, title, body, reply_to_id)
        .await
        .map_err(err_str)?;
    if let Err(err) = state
        .core
        .storage()
        .delete_draft(report.conv_id.clone())
        .await
    {
        debug!(%err, "failed clearing draft after sending ack notice");
    }
    Ok(report)
}

#[tauri::command]
pub async fn send_poll_card(
    state: State<'_, DesktopAppState>,
    conv_id: String,
    mode: String,
    title: String,
    description: String,
    options: Vec<String>,
    reply_to_id: Option<String>,
) -> Result<SendMessageReport, String> {
    let parsed_mode = match mode.trim() {
        "single" => PollMode::Single,
        "multi" => PollMode::Multi,
        "jielong" => PollMode::Jielong,
        other => return Err(format!("不支持的卡片模式: {other}")),
    };
    let report = state
        .core
        .send_poll_card(
            conv_id,
            parsed_mode,
            title,
            description,
            options,
            reply_to_id,
        )
        .await
        .map_err(err_str)?;
    if let Err(err) = state
        .core
        .storage()
        .delete_draft(report.conv_id.clone())
        .await
    {
        debug!(%err, "failed clearing draft after sending poll card");
    }
    Ok(report)
}

#[tauri::command]
pub async fn confirm_ack_notice(
    state: State<'_, DesktopAppState>,
    msg_id: String,
) -> Result<String, String> {
    state
        .core
        .submit_card_action(msg_id, CardActionKind::AckConfirm)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn vote_poll_card(
    state: State<'_, DesktopAppState>,
    msg_id: String,
    option_ids: Vec<String>,
) -> Result<String, String> {
    state
        .core
        .submit_card_action(msg_id, CardActionKind::PollVote { option_ids })
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn submit_jielong_entry(
    state: State<'_, DesktopAppState>,
    msg_id: String,
    text: String,
) -> Result<String, String> {
    state
        .core
        .submit_card_action(msg_id, CardActionKind::JielongSubmit { text })
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn close_poll_card(
    state: State<'_, DesktopAppState>,
    msg_id: String,
) -> Result<String, String> {
    state
        .core
        .submit_card_action(msg_id, CardActionKind::PollClose)
        .await
        .map_err(err_str)
}

// ---------------------------------------------------------------------------
// 4. Live Interactive Group Raffle Cards (Fix-5B)
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn send_signup_raffle_card(
    state: State<'_, DesktopAppState>,
    conv_id: String,
    title: String,
    description: String,
    sub_mode: String,
    draw_count: u16,
    group_count: u16,
    max_participants: Option<u16>,
    reply_to_id: Option<String>,
) -> Result<SendMessageReport, String> {
    let parsed_sub = match sub_mode.trim() {
        "draw" => RaffleSubMode::Draw,
        "order" => RaffleSubMode::Order,
        "group" => RaffleSubMode::Group,
        other => return Err(format!("不支持的抓阄子模式: {other}")),
    };
    let report = state
        .core
        .send_signup_raffle_card(
            conv_id,
            title,
            description,
            parsed_sub,
            draw_count,
            group_count,
            max_participants,
            reply_to_id,
        )
        .await
        .map_err(err_str)?;
    if let Err(err) = state
        .core
        .storage()
        .delete_draft(report.conv_id.clone())
        .await
    {
        debug!(%err, "failed clearing draft after sending signup raffle");
    }
    Ok(report)
}

#[tauri::command]
pub async fn send_blind_box_raffle_card(
    state: State<'_, DesktopAppState>,
    conv_id: String,
    title: String,
    description: String,
    pool: Vec<String>,
    reveal_mode: String,
    reply_to_id: Option<String>,
) -> Result<SendMessageReport, String> {
    let parsed_reveal = match reveal_mode.trim() {
        "immediate" => BlindBoxRevealMode::Immediate,
        "after_all_drawn" => BlindBoxRevealMode::AfterAllDrawn,
        other => return Err(format!("不支持的揭晓方式: {other}")),
    };
    let report = state
        .core
        .send_blind_box_raffle_card(
            conv_id,
            title,
            description,
            pool,
            parsed_reveal,
            reply_to_id,
        )
        .await
        .map_err(err_str)?;
    if let Err(err) = state
        .core
        .storage()
        .delete_draft(report.conv_id.clone())
        .await
    {
        debug!(%err, "failed clearing draft after sending blind-box raffle");
    }
    Ok(report)
}

#[tauri::command]
pub async fn join_signup_raffle(
    state: State<'_, DesktopAppState>,
    msg_id: String,
) -> Result<String, String> {
    state.core.join_signup_raffle(msg_id).await.map_err(err_str)
}

#[tauri::command]
pub async fn finalize_signup_raffle(
    state: State<'_, DesktopAppState>,
    msg_id: String,
) -> Result<String, String> {
    state
        .core
        .finalize_signup_raffle(msg_id)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn draw_blind_box_lot(
    state: State<'_, DesktopAppState>,
    msg_id: String,
) -> Result<String, String> {
    state.core.draw_blind_box_lot(msg_id).await.map_err(err_str)
}

#[tauri::command]
pub async fn reveal_blind_box_raffle(
    state: State<'_, DesktopAppState>,
    msg_id: String,
) -> Result<String, String> {
    state
        .core
        .reveal_blind_box_raffle(msg_id)
        .await
        .map_err(err_str)
}
