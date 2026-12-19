//! V1.1-B Thin Tauri IPC commands for LAN read-only Shared Cabinet (`临时共享柜`).
//!
//! Strictly follows Headless Core + Thin UI: all path sandboxing, passcode verification,
//! rate limiting, capability signaling, and Stream `0x02`/`0x03` transfers execute in `lm-core`.

use std::path::PathBuf;

use lm_core::{
    LocalShareCabinetSnapshot, PasscodeUpdate, RemoteShareCabinetInfo, ShareBatchPullItemResult,
    SharePullStartResult, UpsertShareCabinetInput, hex_to_id, humanize_share_error, id_to_hex,
};
use lm_net::Route;
use lm_proto::{ShareEntry, ShareErrorCode};
use lm_storage::ShareVisibility;
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::dto::UiConnectionKind;
use crate::state::DesktopAppState;

#[derive(Debug, Clone, Serialize)]
pub struct RemoteShareCabinetDto {
    pub peer_user_id: String,
    pub peer_device_id: String,
    pub peer_display_name: String,
    pub peer_device_name: String,
    pub connection_kind: UiConnectionKind,
    pub share_id: String,
    pub name: String,
    pub requires_passcode: bool,
    pub file_count: u64,
    pub total_bytes: u64,
    pub updated_at_ms: u64,
}

impl From<RemoteShareCabinetInfo> for RemoteShareCabinetDto {
    fn from(info: RemoteShareCabinetInfo) -> Self {
        let connection_kind = match info.route {
            Route::Direct(_) => UiConnectionKind::Direct,
            Route::Relayed { .. } => UiConnectionKind::Relayed,
        };
        Self {
            peer_user_id: id_to_hex(&info.peer_user_id),
            peer_device_id: id_to_hex(&info.peer_device_id),
            peer_display_name: info.peer_display_name,
            peer_device_name: info.peer_device_name,
            connection_kind,
            share_id: info.summary.share_id,
            name: info.summary.name,
            requires_passcode: info.summary.requires_passcode,
            file_count: info.summary.file_count,
            total_bytes: info.summary.total_bytes,
            updated_at_ms: info.summary.updated_at_ms,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ShareEntryDto {
    pub name: String,
    pub rel_path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_at_ms: u64,
}

impl From<ShareEntry> for ShareEntryDto {
    fn from(e: ShareEntry) -> Self {
        Self {
            name: e.name,
            rel_path: e.rel_path,
            is_dir: e.is_dir,
            size: e.size,
            modified_at_ms: e.modified_at_ms,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ShareListResponseDto {
    pub share_id: String,
    pub rel_path: String,
    pub entries: Vec<ShareEntryDto>,
    pub truncated: bool,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub retry_after_secs: Option<u16>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ShareSearchResponseDto {
    pub share_id: String,
    pub query: String,
    pub entries: Vec<ShareEntryDto>,
    pub truncated: bool,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub retry_after_secs: Option<u16>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpsertLocalShareCabinetPayload {
    pub share_id: Option<String>,
    pub name: String,
    pub root_path: String,
    pub enabled: bool,
    pub visibility: ShareVisibility,
    #[serde(default)]
    pub allowed_user_ids: Vec<String>,
    #[serde(default)]
    pub allowed_group_ids: Vec<String>,
    /// `"keep"` | `"clear"` | `"set"`
    pub passcode_mode: String,
    pub passcode_value: Option<String>,
}

fn map_error_code(code: ShareErrorCode) -> (String, String, Option<u16>) {
    let tag = match code {
        ShareErrorCode::NotFound => "not_found",
        ShareErrorCode::Paused => "paused",
        ShareErrorCode::AccessDenied => "access_denied",
        ShareErrorCode::AuthRequired => "auth_required",
        ShareErrorCode::InvalidPasscode => "invalid_passcode",
        ShareErrorCode::RateLimited { .. } => "rate_limited",
        ShareErrorCode::InvalidPath => "invalid_path",
        ShareErrorCode::NotAFile => "not_a_file",
        ShareErrorCode::NotADirectory => "not_a_directory",
        ShareErrorCode::InternalError => "internal_error",
    };
    let retry_after_secs = match code {
        ShareErrorCode::RateLimited { retry_after_secs } => Some(retry_after_secs),
        _ => None,
    };
    (
        tag.to_string(),
        humanize_share_error(code),
        retry_after_secs,
    )
}

fn sync_config_snapshot(state: &DesktopAppState) {
    match state.core.storage().load_config() {
        Ok(reloaded) => state.replace_config(reloaded),
        Err(err) => tracing::warn!(%err, "failed reloading limes.toml after share cabinet update"),
    }
}

fn err_str(err: impl std::fmt::Display) -> String {
    crate::errors::humanize_error_msg(err)
}

#[tauri::command]
pub fn list_local_share_cabinets(
    state: State<'_, DesktopAppState>,
) -> Vec<LocalShareCabinetSnapshot> {
    state.core.list_local_share_cabinets()
}

#[tauri::command]
pub async fn upsert_local_share_cabinet(
    state: State<'_, DesktopAppState>,
    payload: UpsertLocalShareCabinetPayload,
) -> Result<LocalShareCabinetSnapshot, String> {
    let passcode = match payload.passcode_mode.as_str() {
        "clear" => PasscodeUpdate::Clear,
        "set" => PasscodeUpdate::Set(payload.passcode_value.unwrap_or_default()),
        _ => PasscodeUpdate::Keep,
    };

    let input = UpsertShareCabinetInput {
        share_id: payload.share_id,
        name: payload.name,
        root_path: PathBuf::from(payload.root_path.trim()),
        enabled: payload.enabled,
        visibility: payload.visibility,
        allowed_user_ids: payload.allowed_user_ids,
        allowed_group_ids: payload.allowed_group_ids,
        passcode,
    };

    let snap = state
        .core
        .upsert_local_share_cabinet(input)
        .await
        .map_err(err_str)?;
    sync_config_snapshot(&state);
    Ok(snap)
}

#[tauri::command]
pub async fn set_local_share_cabinet_enabled(
    state: State<'_, DesktopAppState>,
    share_id: String,
    enabled: bool,
) -> Result<LocalShareCabinetSnapshot, String> {
    let snap = state
        .core
        .set_local_share_cabinet_enabled(&share_id, enabled)
        .await
        .map_err(err_str)?;
    sync_config_snapshot(&state);
    Ok(snap)
}

#[tauri::command]
pub async fn remove_local_share_cabinet(
    state: State<'_, DesktopAppState>,
    share_id: String,
) -> Result<bool, String> {
    let removed = state
        .core
        .remove_local_share_cabinet(&share_id)
        .await
        .map_err(err_str)?;
    sync_config_snapshot(&state);
    Ok(removed)
}

#[tauri::command]
pub async fn refresh_local_share_cabinet_stats(
    state: State<'_, DesktopAppState>,
    share_id: String,
) -> Result<LocalShareCabinetSnapshot, String> {
    state
        .core
        .refresh_local_share_cabinet_stats(&share_id)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn list_remote_share_cabinets(
    state: State<'_, DesktopAppState>,
) -> Result<Vec<RemoteShareCabinetDto>, String> {
    let items = state.core.list_remote_share_cabinets();
    Ok(enrich_remote_peer_names(&state, items).await)
}

#[tauri::command]
pub async fn discover_remote_share_cabinets(
    state: State<'_, DesktopAppState>,
) -> Result<Vec<RemoteShareCabinetDto>, String> {
    let items = state
        .core
        .discover_remote_share_cabinets()
        .await
        .map_err(err_str)?;
    Ok(enrich_remote_peer_names(&state, items).await)
}

async fn enrich_remote_peer_names(
    state: &DesktopAppState,
    items: Vec<RemoteShareCabinetInfo>,
) -> Vec<RemoteShareCabinetDto> {
    let mut remark_map = std::collections::HashMap::new();
    if let Ok(peers) = state.core.storage().list_peers(true).await {
        for p in peers {
            let best = if !p.remark.trim().is_empty() {
                p.remark
            } else if !p.display_name.trim().is_empty() {
                p.display_name
            } else {
                continue;
            };
            remark_map.insert(p.user_id, best);
        }
    }

    items
        .into_iter()
        .map(|info| {
            let mut dto = RemoteShareCabinetDto::from(info);
            if let Some(name) = remark_map.get(&dto.peer_user_id) {
                dto.peer_display_name = name.clone();
            }
            dto
        })
        .collect()
}

#[tauri::command]
pub async fn browse_remote_share_dir(
    state: State<'_, DesktopAppState>,
    peer_device_id: String,
    share_id: String,
    rel_path: String,
    passcode: Option<String>,
) -> Result<ShareListResponseDto, String> {
    let did = hex_to_id(&peer_device_id).map_err(|_| "无效的设备标识".to_string())?;
    let resp = state
        .core
        .browse_remote_share_dir(did, share_id, rel_path, passcode)
        .await
        .map_err(err_str)?;

    let (error_code, error_message, retry_after_secs) = match resp.error {
        Some(code) => {
            let (tag, msg, retry) = map_error_code(code);
            (Some(tag), Some(msg), retry)
        }
        None => (None, None, None),
    };

    Ok(ShareListResponseDto {
        share_id: resp.share_id,
        rel_path: resp.rel_path,
        entries: resp.entries.into_iter().map(ShareEntryDto::from).collect(),
        truncated: resp.truncated,
        error_code,
        error_message,
        retry_after_secs,
    })
}

#[tauri::command]
pub async fn search_remote_share_files(
    state: State<'_, DesktopAppState>,
    peer_device_id: String,
    share_id: String,
    query: String,
    base_rel_path: String,
    passcode: Option<String>,
    limit: Option<u32>,
) -> Result<ShareSearchResponseDto, String> {
    let did = hex_to_id(&peer_device_id).map_err(|_| "无效的设备标识".to_string())?;
    let resp = state
        .core
        .search_remote_share_files(
            did,
            share_id,
            query,
            base_rel_path,
            passcode,
            limit.unwrap_or(100),
        )
        .await
        .map_err(err_str)?;

    let (error_code, error_message, retry_after_secs) = match resp.error {
        Some(code) => {
            let (tag, msg, retry) = map_error_code(code);
            (Some(tag), Some(msg), retry)
        }
        None => (None, None, None),
    };

    Ok(ShareSearchResponseDto {
        share_id: resp.share_id,
        query: resp.query,
        entries: resp.entries.into_iter().map(ShareEntryDto::from).collect(),
        truncated: resp.truncated,
        error_code,
        error_message,
        retry_after_secs,
    })
}

#[tauri::command]
pub async fn pull_remote_share_file(
    state: State<'_, DesktopAppState>,
    peer_device_id: String,
    share_id: String,
    rel_path: String,
    passcode: Option<String>,
) -> Result<SharePullStartResult, String> {
    let did = hex_to_id(&peer_device_id).map_err(|_| "无效的设备标识".to_string())?;
    state
        .core
        .pull_remote_share_file(did, share_id, rel_path, passcode)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn pull_remote_share_files_batch(
    state: State<'_, DesktopAppState>,
    peer_device_id: String,
    share_id: String,
    rel_paths: Vec<String>,
    passcode: Option<String>,
) -> Result<Vec<ShareBatchPullItemResult>, String> {
    let did = hex_to_id(&peer_device_id).map_err(|_| "无效的设备标识".to_string())?;
    state
        .core
        .pull_remote_share_files_batch(did, share_id, rel_paths, passcode)
        .await
        .map_err(err_str)
}
