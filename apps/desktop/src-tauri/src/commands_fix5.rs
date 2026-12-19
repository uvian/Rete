//! Fix-5 Tauri IPC commands:
//! - Local Clipboard History (FTS5 search, pin, delete, clear, OS clipboard write-back, monitor toggle)
//! - Quick Phrases Library (CRUD, categories, usage counter, starter templates)
//! - Collaborative Micro-App Cards (Strong-Ack Notice, Poll, Jielong)

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use lm_core::{BlindBoxRevealMode, PollMode, RaffleSubMode, SendMessageReport};
use lm_proto::CardActionKind;
use lm_storage::{ClipboardContentKind, ClipboardHistoryRecord, QuickPhraseRecord};
use tauri::{AppHandle, Emitter, State};
use tracing::debug;

use crate::clipboard::{
    write_png_to_system_clipboard_with_seq, write_text_to_system_clipboard_with_seq,
};
use crate::commands::send_single_path_to_conv;
use crate::dto::{ClipboardEntryDto, ClipboardMonitorStatusDto, QuickPhraseDto};
use crate::events::{CORE_EVENT_CHANNEL, UiCoreEvent};
use crate::state::DesktopAppState;

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn err_str(err: impl std::fmt::Display) -> String {
    crate::errors::humanize_error_msg(err)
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
    state
        .core
        .storage()
        .set_clipboard_pinned(entry_id, pinned)
        .await
        .map_err(err_str)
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
