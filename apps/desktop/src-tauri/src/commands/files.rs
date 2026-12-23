use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use base64::Engine as _;
use lm_core::{LimesCore, SELF_CONV_ID, TransferCleanupScope, id_to_hex};
use lm_storage::{MessageRecord, MessageStatus, MessageType, sanitize_file_name};
use tauri::State;
use tracing::warn;

use super::{
    MAX_IMAGE_PREVIEW_BYTES, MAX_INSPECT_FILES, ensure_self_conversation_exists, err_str,
    list_all_transfers_inner, now_unix_ms, parse_user_id,
};
use crate::dto::{
    DroppedItemInfoDto, RevealFileResultDto, TransferDto, is_image_file_name, mime_for_image_name,
};
use crate::state::DesktopAppState;

// ---------------------------------------------------------------------------
// 4. Files, Folders, Images & OS Shell Helpers
// ---------------------------------------------------------------------------

fn inspect_path_blocking(path: &Path) -> Result<DroppedItemInfoDto, String> {
    let meta =
        std::fs::metadata(path).map_err(|e| format!("无法读取路径 {}: {e}", path.display()))?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("未命名")
        .to_string();

    if meta.is_file() {
        return Ok(DroppedItemInfoDto {
            path: path.to_string_lossy().into_owned(),
            is_image: is_image_file_name(&name),
            name,
            is_dir: false,
            file_count: 1,
            total_bytes: meta.len(),
        });
    }

    if meta.is_dir() {
        let mut stack = vec![path.to_path_buf()];
        let mut file_count = 0usize;
        let mut total_bytes = 0u64;
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                if ft.is_symlink() {
                    continue;
                }
                if ft.is_dir() {
                    stack.push(entry.path());
                } else if ft.is_file() {
                    file_count += 1;
                    if let Ok(m) = entry.metadata() {
                        total_bytes = total_bytes.saturating_add(m.len());
                    }
                    if file_count >= MAX_INSPECT_FILES {
                        break;
                    }
                }
            }
            if file_count >= MAX_INSPECT_FILES {
                break;
            }
        }
        return Ok(DroppedItemInfoDto {
            path: path.to_string_lossy().into_owned(),
            name,
            is_dir: true,
            file_count,
            total_bytes,
            is_image: false,
        });
    }

    Err(format!("不支持的文件系统类型: {}", path.display()))
}

#[tauri::command]
pub async fn inspect_dropped_paths(paths: Vec<String>) -> Result<Vec<DroppedItemInfoDto>, String> {
    tokio::task::spawn_blocking(move || {
        let mut items = Vec::with_capacity(paths.len());
        for raw in paths {
            let p = PathBuf::from(&raw);
            if p.exists() {
                items.push(inspect_path_blocking(&p)?);
            }
        }
        Ok(items)
    })
    .await
    .map_err(err_str)?
}

async fn record_local_self_file(core: &LimesCore, path: &Path) -> Result<(), String> {
    let meta = tokio::fs::metadata(path).await.map_err(err_str)?;
    if meta.is_file() {
        return core
            .enqueue_local_only_self_file(path.to_path_buf())
            .await
            .map(|_| ())
            .map_err(err_str);
    }
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file")
        .to_string();
    let now_ms = now_unix_ms();
    let msg_id = ulid::Ulid::new().to_string();
    let self_uid = id_to_hex(&core.user_id());
    let self_did = id_to_hex(&core.device_id());
    let msg_type = MessageType::Folder;

    let dir_path = path.to_path_buf();
    let inspected = tokio::task::spawn_blocking(move || inspect_path_blocking(&dir_path))
        .await
        .map_err(err_str)??;
    let content = serde_json::json!({
        "folder_name": inspected.name,
        "total_files": inspected.file_count,
        "total_bytes": inspected.total_bytes,
        "local_path": inspected.path,
    })
    .to_string();

    ensure_self_conversation_exists(core).await?;
    core.storage()
        .insert_message_monotonic(
            MessageRecord {
                msg_id,
                conv_id: SELF_CONV_ID.to_string(),
                sender_uid: self_uid,
                sender_did: self_did,
                msg_type,
                content,
                reply_to_id: None,
                status: MessageStatus::Delivered,
                created_at: now_ms,
                sort_ts: now_ms,
                extra_json: None,
            },
            Some(name),
        )
        .await
        .map_err(err_str)?;
    Ok(())
}

pub(crate) async fn send_single_path_to_conv(
    core: &LimesCore,
    conv_id: &str,
    path: PathBuf,
) -> Result<(), String> {
    let meta = tokio::fs::metadata(&path).await.map_err(err_str)?;
    let is_dir = meta.is_dir();

    if conv_id == SELF_CONV_ID {
        let own_uid = core.user_id();
        let res = if is_dir {
            core.enqueue_folder_send(own_uid, path.clone())
                .await
                .map(|_| ())
        } else {
            core.enqueue_file_send(own_uid, path.clone())
                .await
                .map(|_| ())
        };
        return match res {
            Ok(()) => Ok(()),
            Err(lm_core::CoreError::PeerOffline) => record_local_self_file(core, &path).await,
            Err(err) => Err(err_str(err)),
        };
    }

    if let Some(uid_hex) = conv_id.strip_prefix("dm:") {
        let uid = parse_user_id(uid_hex)?;
        if is_dir {
            core.enqueue_folder_send(uid, path).await.map_err(err_str)?;
        } else {
            core.enqueue_file_send(uid, path).await.map_err(err_str)?;
        }
        return Ok(());
    }

    if let Some(gid) = conv_id.strip_prefix("grp:") {
        if is_dir {
            core.enqueue_group_folder_send(gid.to_string(), path)
                .await
                .map(|_| ())
                .map_err(err_str)?;
        } else {
            core.enqueue_group_file_send(gid.to_string(), path)
                .await
                .map(|_| ())
                .map_err(err_str)?;
        }
        return Ok(());
    }

    Err(format!("未知会话标识: {conv_id}"))
}

#[tauri::command]
pub async fn send_files_to_conversation(
    state: State<'_, DesktopAppState>,
    conv_id: String,
    paths: Vec<String>,
) -> Result<usize, String> {
    let mut count = 0usize;
    for raw in paths {
        send_single_path_to_conv(&state.core, &conv_id, PathBuf::from(raw)).await?;
        count += 1;
    }
    Ok(count)
}

#[tauri::command]
pub async fn send_pasted_image(
    state: State<'_, DesktopAppState>,
    conv_id: String,
    file_name: String,
    bytes: Vec<u8>,
) -> Result<String, String> {
    if bytes.is_empty() {
        return Err("粘贴的图片内容为空".to_string());
    }
    if bytes.len() as u64 > MAX_IMAGE_PREVIEW_BYTES {
        return Err("粘贴图片超过 20 MB 限制，请改用文件发送".to_string());
    }

    let safe_name = sanitize_file_name(&file_name).unwrap_or_else(|_| "clipboard.png".to_string());
    let staging_dir = state.data_dir.join("PastedMedia");
    tokio::fs::create_dir_all(&staging_dir)
        .await
        .map_err(err_str)?;
    let target = staging_dir.join(format!("{}_{}", ulid::Ulid::new(), safe_name));
    tokio::fs::write(&target, &bytes).await.map_err(err_str)?;

    send_single_path_to_conv(&state.core, &conv_id, target.clone()).await?;
    Ok(target.to_string_lossy().into_owned())
}

pub(crate) async fn accept_pending_transfer_inner(
    core: &LimesCore,
    transfer_id: String,
    custom_save_path: Option<String>,
) -> Result<(), String> {
    let custom = custom_save_path
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    core.accept_or_pull_incoming_file(transfer_id, custom)
        .await
        .map_err(err_str)
}

pub(crate) async fn reject_pending_transfer_inner(
    core: &LimesCore,
    transfer_id: String,
) -> Result<(), String> {
    match core.reject_pending_transfer(transfer_id.clone()).await {
        Ok(()) => Ok(()),
        Err(lm_core::CoreError::TransferNotFound(_)) => {
            if let Some(rec) = core
                .storage()
                .get_file_transfer(transfer_id.clone())
                .await
                .map_err(err_str)?
                && !rec.state.is_ended()
            {
                let _ = core.cancel_transfer(transfer_id).await.map_err(err_str)?;
            }
            Ok(())
        }
        Err(err) => Err(err_str(err)),
    }
}

#[tauri::command]
pub async fn accept_pending_transfer(
    state: State<'_, DesktopAppState>,
    transfer_id: String,
    custom_save_path: Option<String>,
) -> Result<(), String> {
    accept_pending_transfer_inner(&state.core, transfer_id, custom_save_path).await
}

#[tauri::command]
pub async fn reject_pending_transfer(
    state: State<'_, DesktopAppState>,
    transfer_id: String,
) -> Result<(), String> {
    reject_pending_transfer_inner(&state.core, transfer_id).await
}

#[tauri::command]
pub async fn cancel_transfer(
    state: State<'_, DesktopAppState>,
    transfer_id: String,
) -> Result<bool, String> {
    state
        .core
        .cancel_transfer(transfer_id)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn list_all_transfers(
    state: State<'_, DesktopAppState>,
) -> Result<Vec<TransferDto>, String> {
    list_all_transfers_inner(&state.core).await
}

#[tauri::command]
pub async fn delete_transfer_record(
    state: State<'_, DesktopAppState>,
    transfer_id: String,
) -> Result<bool, String> {
    state
        .core
        .delete_transfer_record(transfer_id)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn clear_transfer_records(
    state: State<'_, DesktopAppState>,
    scope: TransferCleanupScope,
) -> Result<usize, String> {
    state
        .core
        .clear_transfer_records(scope)
        .await
        .map_err(err_str)
}

pub(crate) fn normalize_windows_shell_path_str(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"');
    let without_prefix = if let Some(unc) = trimmed.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(stripped) = trimmed.strip_prefix(r"\\?\") {
        stripped.to_string()
    } else {
        trimmed.to_string()
    };

    let mut normalized = without_prefix.replace('/', r"\");
    // Collapse redundant inner backslashes while preserving leading UNC `\\`.
    if let Some(rest) = normalized.strip_prefix(r"\\") {
        let mut collapsed = String::from(r"\\");
        let mut prev_slash = false;
        for ch in rest.chars() {
            if ch == '\\' {
                if !prev_slash {
                    collapsed.push(ch);
                }
                prev_slash = true;
            } else {
                collapsed.push(ch);
                prev_slash = false;
            }
        }
        normalized = collapsed;
    } else {
        let mut collapsed = String::with_capacity(normalized.len());
        let mut prev_slash = false;
        for ch in normalized.chars() {
            if ch == '\\' {
                if !prev_slash {
                    collapsed.push(ch);
                }
                prev_slash = true;
            } else {
                collapsed.push(ch);
                prev_slash = false;
            }
        }
        normalized = collapsed;
    }

    // Preserve drive root `D:\`, strip trailing `\` elsewhere.
    while normalized.ends_with('\\') {
        let bytes = normalized.as_bytes();
        if bytes.len() == 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            break;
        }
        normalized.pop();
    }
    normalized
}

pub(crate) fn is_windows_drive_root(path_str: &str) -> bool {
    let bytes = path_str.as_bytes();
    bytes.len() == 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\'
}

fn to_extended_long_path_candidate(normalized: &str) -> Option<String> {
    if normalized.starts_with(r"\\?\") || normalized.encode_utf16().count() < 248 {
        return None;
    }
    if let Some(unc_rest) = normalized.strip_prefix(r"\\") {
        Some(format!(r"\\?\UNC\{unc_rest}"))
    } else if normalized.len() >= 3
        && normalized.as_bytes()[0].is_ascii_alphabetic()
        && normalized.as_bytes()[1] == b':'
    {
        Some(format!(r"\\?\{normalized}"))
    } else {
        None
    }
}

fn resolve_input_path(raw: &str) -> PathBuf {
    let cleaned = normalize_windows_shell_path_str(raw);
    let base = PathBuf::from(&cleaned);
    if base.exists() {
        return base;
    }
    if let Some(extended) = to_extended_long_path_candidate(&cleaned) {
        let ext_path = PathBuf::from(extended);
        if ext_path.exists() {
            return ext_path;
        }
    }
    base
}

fn normalize_existing_path(path: &Path) -> String {
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    normalize_windows_shell_path_str(&resolved.to_string_lossy())
}

fn find_existing_parent_dir(path: &Path) -> Option<PathBuf> {
    let mut cur = path.parent();
    while let Some(dir) = cur {
        if !dir.as_os_str().is_empty() && dir.is_dir() {
            return Some(dir.to_path_buf());
        }
        cur = dir.parent();
    }
    None
}

#[cfg(target_os = "windows")]
fn reveal_path_windows_blocking(display_path: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;

    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize,
    };
    use windows_sys::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};

    // Drive roots (e.g. `D:\`) have no parent folder to select inside; open directly instead.
    if is_windows_drive_root(display_path) {
        return open_path_windows_blocking(display_path);
    }

    let wide: Vec<u16> = display_path
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    // Primary: Win32 native `SHOpenFolderAndSelectItems` (exact selection regardless of spaces,
    // CJK characters, commas, or parentheses, and reuses existing Explorer windows cleanly).
    let (native_ok, fail_reason) = unsafe {
        let hr_init = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let need_uninit = hr_init == 0 || hr_init == 1;
        let pidl = ILCreateFromPathW(wide.as_ptr());
        let outcome = if !pidl.is_null() {
            let hr = SHOpenFolderAndSelectItems(pidl, 0, std::ptr::null(), 0);
            ILFree(pidl);
            if hr >= 0 {
                (true, None)
            } else {
                (
                    false,
                    Some(format!("SHOpenFolderAndSelectItems hr=0x{:08X}", hr as u32)),
                )
            }
        } else {
            (
                false,
                Some(format!(
                    "ILCreateFromPathW returned null (coinit=0x{:08X})",
                    hr_init as u32
                )),
            )
        };
        if need_uninit {
            CoUninitialize();
        }
        outcome
    };

    if native_ok {
        return Ok(());
    }

    if let Some(reason) = fail_reason {
        warn!(
            path_utf16_len = wide.len().saturating_sub(1),
            %reason,
            "native shell reveal failed; falling back to explorer.exe /select"
        );
    }

    // Fallback: `explorer.exe /select,"<path>"` passed with `raw_arg` so `/select,` is never
    // wrapped inside quotes by Rust's default Windows argument quoting.
    let safe_path = display_path.replace('"', "");
    std::process::Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{safe_path}\""))
        .spawn()
        .map_err(|err| {
            warn!(%err, "explorer.exe /select fallback failed");
            "无法启动资源管理器定位文件，请稍后重试".to_string()
        })?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn open_path_windows_blocking(display_path: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let verb: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    let target: Vec<u16> = display_path
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    // SAFETY: Null-terminated UTF-16 strings passed to Win32 `ShellExecuteW`.
    let ret = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (ret as isize) > 32 {
        return Ok(());
    }

    warn!(
        code = ret as isize,
        "ShellExecuteW failed; falling back to explorer.exe"
    );
    std::process::Command::new("explorer.exe")
        .arg(display_path)
        .spawn()
        .map_err(|err| {
            warn!(%err, "explorer.exe open fallback failed");
            "无法打开目标文件或目录，请检查系统默认打开方式".to_string()
        })?;
    Ok(())
}

#[tauri::command]
pub async fn reveal_in_explorer(
    path: String,
    open_parent_if_missing: Option<bool>,
) -> Result<RevealFileResultDto, String> {
    let trimmed = path.trim().to_string();
    if trimmed.is_empty() {
        return Err("文件路径为空".to_string());
    }
    let open_parent = open_parent_if_missing.unwrap_or(false);

    tokio::task::spawn_blocking(move || -> Result<RevealFileResultDto, String> {
        let target = resolve_input_path(&trimmed);
        let file_label = target
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&trimmed)
            .to_string();

        if target.exists() {
            let display_path = normalize_existing_path(&target);
            #[cfg(target_os = "windows")]
            {
                reveal_path_windows_blocking(&display_path)?;
                return Ok(RevealFileResultDto {
                    status: "revealed".to_string(),
                    message: None,
                    parent_path: None,
                });
            }
            #[cfg(not(target_os = "windows"))]
            {
                let _ = display_path;
                return Err("当前系统暂不支持在文件夹中定位文件".to_string());
            }
        }

        if let Some(parent_dir) = find_existing_parent_dir(&target) {
            let parent_display = normalize_existing_path(&parent_dir);
            if open_parent {
                #[cfg(target_os = "windows")]
                {
                    open_path_windows_blocking(&parent_display)?;
                    return Ok(RevealFileResultDto {
                        status: "parent_opened".to_string(),
                        message: Some(format!(
                            "原文件「{file_label}」已被移动或删除，已打开所在目录"
                        )),
                        parent_path: Some(parent_display),
                    });
                }
                #[cfg(not(target_os = "windows"))]
                {
                    return Err("当前系统暂不支持打开所在目录".to_string());
                }
            }
            return Ok(RevealFileResultDto {
                status: "missing_with_parent".to_string(),
                message: Some(format!("原文件「{file_label}」已被移动或删除")),
                parent_path: Some(parent_display),
            });
        }

        Ok(RevealFileResultDto {
            status: "not_found".to_string(),
            message: Some(format!("原文件「{file_label}」及所在目录均已不存在")),
            parent_path: None,
        })
    })
    .await
    .map_err(err_str)?
}

#[tauri::command]
pub async fn open_local_file(path: String) -> Result<(), String> {
    let trimmed = path.trim().to_string();
    if trimmed.is_empty() {
        return Err("文件路径为空".to_string());
    }

    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let target = resolve_input_path(&trimmed);
        if !target.exists() {
            let label = target
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(&trimmed);
            return Err(format!("文件「{label}」不存在，可能已被移动或删除"));
        }
        let display_path = normalize_existing_path(&target);

        #[cfg(target_os = "windows")]
        {
            open_path_windows_blocking(&display_path)
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _ = display_path;
            Err("当前系统暂不支持打开本地文件".to_string())
        }
    })
    .await
    .map_err(err_str)?
}

fn lexical_normalize_path(path: &Path) -> PathBuf {
    let cleaned = normalize_windows_shell_path_str(&path.to_string_lossy());
    let mut out = PathBuf::new();
    for comp in Path::new(&cleaned).components() {
        match comp {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn canonicalize_or_normalize(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return lexical_normalize_path(&canon);
    }
    let lex = lexical_normalize_path(path);
    let mut tail = Vec::new();
    let mut cur = Some(lex.as_path());
    while let Some(c) = cur {
        if let Ok(canon) = std::fs::canonicalize(c) {
            let mut resolved = lexical_normalize_path(&canon);
            for seg in tail.into_iter().rev() {
                resolved.push(seg);
            }
            return resolved;
        }
        if let Some(name) = c.file_name() {
            tail.push(name.to_os_string());
            cur = c.parent();
        } else {
            break;
        }
    }
    lex
}

/// Rejects any path that resolves inside `<data_dir>/burn_media` (including case variants on
/// Windows, extended `\\?\` prefixes, `..` traversal, and symlinks/junctions pointing inside).
pub(crate) fn reject_if_in_burn_media_dir(data_dir: &Path, path: &Path) -> Result<(), String> {
    let burn_root = canonicalize_or_normalize(&data_dir.join("burn_media"));
    let candidate = canonicalize_or_normalize(path);

    #[cfg(target_os = "windows")]
    let is_inside = {
        let root_comps: Vec<String> = burn_root
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
            .collect();
        let cand_comps: Vec<String> = candidate
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
            .collect();
        !root_comps.is_empty()
            && cand_comps.len() >= root_comps.len()
            && cand_comps[..root_comps.len()] == root_comps[..]
    };
    #[cfg(not(target_os = "windows"))]
    let is_inside = candidate.starts_with(&burn_root);

    if is_inside {
        return Err("阅后即焚受保护媒体不支持此操作".to_string());
    }
    Ok(())
}

#[tauri::command]
pub async fn read_image_preview(
    state: State<'_, DesktopAppState>,
    path: String,
) -> Result<String, String> {
    let data_dir = state.data_dir.clone();
    tokio::task::spawn_blocking(move || {
        let p = PathBuf::from(&path);
        reject_if_in_burn_media_dir(&data_dir, &p)?;
        if !p.is_file() {
            return Err(format!("图片文件不存在: {path}"));
        }
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or_default();
        if !is_image_file_name(name) {
            return Err("仅支持常见图片格式预览".to_string());
        }
        let meta = std::fs::metadata(&p).map_err(err_str)?;
        if meta.len() > MAX_IMAGE_PREVIEW_BYTES {
            return Err("图片体积超过 20 MB，请使用系统图片查看器打开".to_string());
        }
        let bytes = std::fs::read(&p).map_err(err_str)?;
        let mime = mime_for_image_name(name);
        let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
        Ok(format!("data:{mime};base64,{encoded}"))
    })
    .await
    .map_err(err_str)?
}

pub(crate) async fn load_image_thumbnail_data_url(
    state: &DesktopAppState,
    p: PathBuf,
    max_dim: u32,
) -> Result<String, String> {
    // Defense-in-depth: never generate or persist disk/RAM thumbnails for burn-after-reading media.
    reject_if_in_burn_media_dir(&state.data_dir, &p)?;
    let dim = max_dim.clamp(64, 1024);
    let path_display = p.to_string_lossy().into_owned();
    let meta = tokio::fs::metadata(&p)
        .await
        .map_err(|_| format!("图片文件不存在: {path_display}"))?;
    if !meta.is_file() {
        return Err(format!("图片文件不存在: {path_display}"));
    }
    let name = p
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_string();
    if !is_image_file_name(&name) {
        return Err("仅支持常见图片格式预览".to_string());
    }
    if meta.len() > MAX_IMAGE_PREVIEW_BYTES {
        return Err("图片体积超过 20 MB".to_string());
    }

    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let key_material = format!("{path_display}|{mtime_ms}|{}|{dim}", meta.len());
    let key_hash = blake3::hash(key_material.as_bytes()).to_hex().to_string();

    if let Some(cached) = state.get_cached_thumbnail(&key_hash) {
        return Ok(cached);
    }

    let thumb_dir = state.data_dir.join("thumbnails");
    let key_for_worker = key_hash.clone();
    let data_url = tokio::task::spawn_blocking(move || -> Result<String, String> {
        let jpg_cache = thumb_dir.join(format!("{key_for_worker}.jpg"));
        if jpg_cache.is_file()
            && let Ok(bytes) = std::fs::read(&jpg_cache)
        {
            let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
            return Ok(format!("data:image/jpeg;base64,{encoded}"));
        }
        let png_cache = thumb_dir.join(format!("{key_for_worker}.png"));
        if png_cache.is_file()
            && let Ok(bytes) = std::fs::read(&png_cache)
        {
            let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
            return Ok(format!("data:image/png;base64,{encoded}"));
        }

        let decoded = image::ImageReader::open(&p)
            .map_err(err_str)?
            .with_guessed_format()
            .map_err(err_str)?
            .decode();

        let img = match decoded {
            Ok(img) => img,
            Err(err) => {
                if meta.len() <= 1024 * 1024
                    && let Ok(raw) = std::fs::read(&p)
                {
                    let mime = mime_for_image_name(&name);
                    let encoded = base64::engine::general_purpose::STANDARD.encode(raw);
                    return Ok(format!("data:{mime};base64,{encoded}"));
                }
                return Err(format!("解析图片缩略图失败: {err}"));
            }
        };

        let resized = if img.width() > dim || img.height() > dim {
            img.resize(dim, dim, image::imageops::FilterType::Triangle)
        } else {
            img
        };

        let (buf, mime, cache_path) = if resized.color().has_alpha() {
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
            .map_err(err_str)?;
            (out, "image/png", png_cache)
        } else {
            let mut out = Vec::new();
            let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82);
            let rgb = resized.to_rgb8();
            encoder
                .encode(
                    rgb.as_raw(),
                    rgb.width(),
                    rgb.height(),
                    image::ExtendedColorType::Rgb8,
                )
                .map_err(err_str)?;
            (out, "image/jpeg", jpg_cache)
        };

        if std::fs::create_dir_all(&thumb_dir).is_ok() {
            let tmp =
                cache_path.with_file_name(format!("{key_for_worker}.{}.tmp", ulid::Ulid::new()));
            if std::fs::write(&tmp, &buf).is_ok() && std::fs::rename(&tmp, &cache_path).is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
        }

        let encoded = base64::engine::general_purpose::STANDARD.encode(buf);
        Ok(format!("data:{mime};base64,{encoded}"))
    })
    .await
    .map_err(err_str)??;

    state.put_cached_thumbnail(key_hash, data_url.clone());
    Ok(data_url)
}

#[tauri::command]
pub async fn read_image_thumbnail(
    state: State<'_, DesktopAppState>,
    path: String,
    max_dim: Option<u32>,
) -> Result<String, String> {
    load_image_thumbnail_data_url(&state, PathBuf::from(&path), max_dim.unwrap_or(360)).await
}

#[tauri::command]
pub async fn read_avatar_by_hash(
    state: State<'_, DesktopAppState>,
    hash: String,
) -> Result<Option<String>, String> {
    let trimmed = hash.trim().to_string();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if lm_storage::validate_blake3_hex(&trimmed).is_err() {
        return Ok(None);
    }

    let found = state
        .core
        .storage()
        .get_cas_object(trimmed.clone(), now_unix_ms())
        .await
        .map_err(err_str)?;
    let Some((_, bytes)) = found else {
        return Ok(None);
    };
    if bytes.is_empty() {
        return Ok(None);
    }

    let mime = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF8") {
        "image/gif"
    } else {
        "image/png"
    };

    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    Ok(Some(format!("data:{mime};base64,{encoded}")))
}

#[tauri::command]
pub async fn save_image_copy(
    state: State<'_, DesktopAppState>,
    source_path: String,
    dest_path: String,
) -> Result<(), String> {
    let dest_trimmed = dest_path.trim().to_string();
    if dest_trimmed.is_empty() {
        return Err("请选择保存位置".to_string());
    }
    let src = resolve_input_path(&source_path);
    reject_if_in_burn_media_dir(&state.data_dir, &src)?;
    if !src.is_file() {
        return Err("原图片文件不存在，可能已被移动或删除".to_string());
    }
    let dest = PathBuf::from(&dest_trimmed);
    reject_if_in_burn_media_dir(&state.data_dir, &dest)?;
    if let Some(parent) = dest.parent()
        && !parent.as_os_str().is_empty()
    {
        tokio::fs::create_dir_all(parent).await.map_err(err_str)?;
    }
    tokio::fs::copy(&src, &dest)
        .await
        .map(|_| ())
        .map_err(err_str)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::format_reply_summary;
    use lm_storage::{
        ConversationRecord, ConversationType, FileTransferRecord, TransferDirection, TransferState,
    };

    fn sample_msg(msg_type: MessageType, content: &str, status: MessageStatus) -> MessageRecord {
        MessageRecord {
            msg_id: "m1".to_string(),
            conv_id: "self".to_string(),
            sender_uid: "u1".to_string(),
            sender_did: "d1".to_string(),
            msg_type,
            content: content.to_string(),
            reply_to_id: None,
            status,
            created_at: 1000,
            sort_ts: 1000,
            extra_json: None,
        }
    }

    #[test]
    fn reply_summary_formats_folder_json_cleanly() {
        let msg = sample_msg(
            MessageType::Folder,
            r#"{"folder_name":"结构终版图纸","total_files":14,"total_bytes":42000}"#,
            MessageStatus::Delivered,
        );
        let (summary, file_name) = format_reply_summary(&msg);
        assert_eq!(summary, "[文件夹] 结构终版图纸 (14 项)");
        assert_eq!(file_name.as_deref(), Some("结构终版图纸"));
    }

    #[test]
    fn reply_summary_handles_recalled_and_image_files() {
        let recalled = sample_msg(MessageType::Text, "秘密文本", MessageStatus::Recalled);
        assert_eq!(format_reply_summary(&recalled).0, "原消息已撤回");

        let img_file = sample_msg(MessageType::File, "screenshot_01.png", MessageStatus::Sent);
        assert_eq!(
            format_reply_summary(&img_file).0,
            "[图片] screenshot_01.png"
        );

        let pdf_file = sample_msg(MessageType::File, "会审纪要.pdf", MessageStatus::Sent);
        assert_eq!(format_reply_summary(&pdf_file).0, "[文件] 会审纪要.pdf");
    }

    #[test]
    fn windows_shell_path_normalization_handles_spaces_cjk_unc_and_drive_roots() {
        assert_eq!(
            normalize_windows_shell_path_str(r"\\?\D:\Limes Data\2026-12\图纸 终版.pdf"),
            r"D:\Limes Data\2026-12\图纸 终版.pdf"
        );
        assert_eq!(
            normalize_windows_shell_path_str(r"\\?\UNC\fileserver\share\设计 图纸\a.dwg"),
            r"\\fileserver\share\设计 图纸\a.dwg"
        );
        assert_eq!(
            normalize_windows_shell_path_str("D:/RecvFiles//2026-12/报告.docx/"),
            r"D:\RecvFiles\2026-12\报告.docx"
        );
        assert_eq!(normalize_windows_shell_path_str(r"\\?\D:\"), r"D:\");
        assert!(is_windows_drive_root(r"D:\"));
        assert!(!is_windows_drive_root(r"D:\RecvFiles"));
    }

    #[test]
    fn extended_long_path_candidate_adds_prefix_for_long_paths_only() {
        assert!(to_extended_long_path_candidate(r"D:\short\a.pdf").is_none());
        let long_local = format!(r"D:\{}", "中文目录\\".repeat(60));
        assert!(
            to_extended_long_path_candidate(&long_local)
                .as_deref()
                .is_some_and(|p| p.starts_with(r"\\?\D:\"))
        );
        let long_unc = format!(r"\\server\share\{}", "dir\\".repeat(70));
        assert!(
            to_extended_long_path_candidate(&long_unc)
                .as_deref()
                .is_some_and(|p| p.starts_with(r"\\?\UNC\server\share\"))
        );
    }

    #[test]
    fn burn_media_path_guard_blocks_traversal_case_and_prefix_variants() {
        let base = if Path::new("D:\\").exists() {
            PathBuf::from("D:\\Cache\\limes\\test-tmp")
        } else {
            std::env::temp_dir().join("limes-test-tmp")
        };
        let data_dir = base.join(format!("burn-guard-{}", ulid::Ulid::new()));
        let burn_dir = data_dir.join("burn_media");
        let sibling_dir = data_dir.join("burn_media_other");
        let safe_dir = data_dir.join("PastedMedia");
        std::fs::create_dir_all(burn_dir.join("sub")).expect("create burn_media");
        std::fs::create_dir_all(&sibling_dir).expect("create sibling");
        std::fs::create_dir_all(&safe_dir).expect("create safe");

        let direct = burn_dir.join("secret.png");
        std::fs::write(&direct, b"x").expect("write secret");
        assert!(reject_if_in_burn_media_dir(&data_dir, &direct).is_err());
        assert!(reject_if_in_burn_media_dir(&data_dir, &burn_dir).is_err());
        assert!(reject_if_in_burn_media_dir(&data_dir, &burn_dir.join("missing.png")).is_err());
        assert!(
            reject_if_in_burn_media_dir(&data_dir, &burn_dir.join("sub").join("a.png")).is_err()
        );
        assert!(
            reject_if_in_burn_media_dir(
                &data_dir,
                &safe_dir.join("..").join("burn_media").join("secret.png")
            )
            .is_err()
        );

        #[cfg(target_os = "windows")]
        {
            let upper = format!(r"{}\BURN_MEDIA\SECRET.PNG", data_dir.display());
            assert!(reject_if_in_burn_media_dir(&data_dir, Path::new(&upper)).is_err());
            let ext = format!(r"\\?\{}", direct.display());
            assert!(reject_if_in_burn_media_dir(&data_dir, Path::new(&ext)).is_err());
        }

        // Sibling directory with shared prefix and regular media dirs must stay allowed.
        assert!(reject_if_in_burn_media_dir(&data_dir, &sibling_dir.join("ok.png")).is_ok());
        assert!(reject_if_in_burn_media_dir(&data_dir, &safe_dir.join("ok.png")).is_ok());
        assert!(
            reject_if_in_burn_media_dir(
                &data_dir,
                &burn_dir.join("..").join("PastedMedia").join("ok.png")
            )
            .is_ok()
        );

        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[tokio::test]
    async fn pending_transfer_commands_handle_db_only_synced_cards_without_not_found() {
        let base = if Path::new("D:\\").exists() {
            PathBuf::from("D:\\Cache\\limes\\test-tmp")
        } else {
            std::env::temp_dir().join("limes-test-tmp")
        };
        let test_dir = base.join(format!("desktop-pending-cmd-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&test_dir).expect("create test dir");

        let mut cfg = lm_core::CoreConfig::desktop(&test_dir, "Alice", "Alice-PC");
        cfg.bind_ip = std::net::Ipv4Addr::LOCALHOST;
        cfg.quic_port = 0;
        cfg.discovery_port = 0;
        let core = LimesCore::start(cfg).await.expect("start desktop core");

        core.storage()
            .upsert_conversation(ConversationRecord {
                conv_id: SELF_CONV_ID.to_string(),
                conv_type: ConversationType::SelfChat,
                title: "我的设备（文件传输助手）".to_string(),
                is_pinned: true,
                is_muted: false,
                unread_count: 0,
                last_msg_id: None,
                last_msg_at: 1000,
                is_hidden: false,
            })
            .await
            .expect("upsert self conv");
        core.storage()
            .insert_message(
                MessageRecord {
                    msg_id: "msg_sync_cmd".to_string(),
                    conv_id: SELF_CONV_ID.to_string(),
                    sender_uid: id_to_hex(&core.user_id()),
                    sender_did: "aa".repeat(32),
                    msg_type: MessageType::File,
                    content: "spec.pdf".to_string(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: 1000,
                    sort_ts: 1000,
                    extra_json: None,
                },
                Some("spec.pdf".to_string()),
            )
            .await
            .expect("insert msg");
        core.storage()
            .upsert_file_transfer(FileTransferRecord {
                transfer_id: "tf_sync_cmd".to_string(),
                msg_id: "msg_sync_cmd".to_string(),
                direction: TransferDirection::Recv,
                peer_did: "aa".repeat(32),
                file_name: "spec.pdf".to_string(),
                rel_path: String::new(),
                total_size: 4096,
                chunk_size: 65536,
                blake3_hash: Some("bb".repeat(32)),
                local_path: String::new(),
                chunk_bitmap: Vec::new(),
                transferred: 0,
                state: TransferState::PendingManual,
                updated_at: 1000,
                has_remote_copy: false,
            })
            .await
            .expect("upsert synced card");

        // Accepting a DB-only synced card with Save-As path must route to pull logic rather than
        // failing with TransferNotFound when no in-memory stream is parked.
        let accept_err = accept_pending_transfer_inner(
            &core,
            "tf_sync_cmd".to_string(),
            Some(
                test_dir
                    .join("custom_spec.pdf")
                    .to_string_lossy()
                    .into_owned(),
            ),
        )
        .await
        .expect_err("offline source should fail with source-offline message");
        assert!(
            !accept_err.contains("不存在"),
            "unexpected TransferNotFound error: {accept_err}"
        );
        assert!(
            accept_err.contains("不在线"),
            "expected offline source error, got: {accept_err}"
        );

        // Declining a DB-only synced card must cancel the DB row cleanly with no TransferNotFound.
        reject_pending_transfer_inner(&core, "tf_sync_cmd".to_string())
            .await
            .expect("reject DB-only synced card");
        let after = core
            .storage()
            .get_file_transfer("tf_sync_cmd".to_string())
            .await
            .expect("get ft")
            .expect("ft present");
        assert_eq!(after.state, TransferState::Canceled);

        // Repeating reject on already-canceled or missing IDs stays idempotent.
        reject_pending_transfer_inner(&core, "tf_sync_cmd".to_string())
            .await
            .expect("re-reject canceled card");
        reject_pending_transfer_inner(&core, "tf_missing".to_string())
            .await
            .expect("reject missing card");

        core.shutdown().await;
        let _ = std::fs::remove_dir_all(&test_dir);
    }
}
