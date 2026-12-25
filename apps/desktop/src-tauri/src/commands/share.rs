use std::path::PathBuf;

use lm_core::web_share::{
    DEFAULT_WEB_SHARE_MAX_UPLOAD_BYTES, DEFAULT_WEB_SHARE_TTL_SECS, ReceivedWebFile,
    SharedDownloadFile, SharedWebText, WebShareLanIp, WebShareStartConfig, WebShareStatus,
    lan_ips_from_nics,
};
use lm_core::{
    LocalShareCabinetSnapshot, PasscodeUpdate, RemoteShareCabinetInfo, ShareBatchPullItemResult,
    SharePullStartResult, UpsertShareCabinetInput, hex_to_id, humanize_share_error, id_to_hex,
};
use lm_net::Route;
use lm_proto::{ShareEntry, ShareErrorCode};
use lm_storage::ShareVisibility;
use serde::{Deserialize, Serialize};
use tauri::State;
use tracing::info;

use crate::dto::UiConnectionKind;
use crate::qr::encode_qr_svg;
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

// ---------------------------------------------------------------------------
// 2. On-Demand LAN Temporary Web File Share Commands
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct WebShareStatusDto {
    pub active: bool,
    pub url: Option<String>,
    pub qr_svg: Option<String>,
    pub selected_ip: Option<String>,
    pub available_ips: Vec<WebShareLanIp>,
    pub port: Option<u16>,
    pub expires_at_ms: Option<i64>,
    pub remaining_secs: u64,
    pub ttl_secs: u64,
    pub max_upload_bytes: u64,
    pub recv_dir: String,
    pub shared_files: Vec<SharedDownloadFile>,
    pub received_files: Vec<ReceivedWebFile>,
    pub shared_texts: Vec<SharedWebText>,
}

fn enrich_web_share_status(
    status: WebShareStatus,
    fallback_ips: Vec<WebShareLanIp>,
    recv_dir: String,
) -> WebShareStatusDto {
    let qr_svg = status.url.as_deref().and_then(|u| encode_qr_svg(u).ok());
    let available_ips = if status.available_ips.is_empty() {
        fallback_ips
    } else {
        status.available_ips
    };
    WebShareStatusDto {
        active: status.active,
        url: status.url,
        qr_svg,
        selected_ip: status.selected_ip,
        available_ips,
        port: status.port,
        expires_at_ms: status.expires_at_ms,
        remaining_secs: status.remaining_secs,
        ttl_secs: status.ttl_secs,
        max_upload_bytes: status.max_upload_bytes,
        recv_dir,
        shared_files: status.shared_files,
        received_files: status.received_files,
        shared_texts: status.shared_texts,
    }
}

fn resolve_effective_recv_dir(state: &DesktopAppState) -> PathBuf {
    let cfg = state.config_snapshot();
    state
        .core
        .storage()
        .layout()
        .recv_files_dir(cfg.storage.recv_dir.as_deref())
}

#[tauri::command]
pub async fn get_web_share_status(
    state: State<'_, DesktopAppState>,
) -> Result<WebShareStatusDto, String> {
    let nic_snap = state.core.nic_snapshot();
    let fallback_ips = lan_ips_from_nics(&nic_snap.nics);
    let recv_dir = resolve_effective_recv_dir(&state)
        .to_string_lossy()
        .into_owned();
    Ok(enrich_web_share_status(
        state.web_share.status(),
        fallback_ips,
        recv_dir,
    ))
}

#[tauri::command]
pub async fn start_web_share(
    state: State<'_, DesktopAppState>,
    ttl_minutes: Option<u64>,
    max_upload_mb: Option<u64>,
    preferred_ip: Option<String>,
) -> Result<WebShareStatusDto, String> {
    let nic_snap = state.core.nic_snapshot();
    let available_ips = lan_ips_from_nics(&nic_snap.nics);
    if available_ips.is_empty() {
        return Err("未检测到可用的局域网物理网卡，请检查有线或无线网络连接后重试".to_string());
    }

    let cfg_snap = state.config_snapshot();
    let recv_dir = resolve_effective_recv_dir(&state);
    let host_name = state.core.device_name().to_string();

    let mut start_cfg =
        WebShareStartConfig::new(host_name, recv_dir.clone(), available_ips.clone());
    start_cfg.preferred_ip = preferred_ip;
    start_cfg.ttl_secs = ttl_minutes
        .map(|m| m.clamp(1, 120).saturating_mul(60))
        .unwrap_or(DEFAULT_WEB_SHARE_TTL_SECS);
    start_cfg.max_upload_bytes = max_upload_mb
        .map(|mb| mb.clamp(10, 4096).saturating_mul(1024 * 1024))
        .unwrap_or(DEFAULT_WEB_SHARE_MAX_UPLOAD_BYTES);
    start_cfg.disk_free_reserve_mb = cfg_snap.storage.disk_free_reserve_mb;
    start_cfg.tz_offset_minutes = cfg_snap.general.tz_offset_minutes;

    let status = state
        .web_share
        .start(start_cfg)
        .await
        .map_err(|e| format!("启动扫码互传失败：{e}"))?;

    info!(
        port = ?status.port,
        selected_ip = ?status.selected_ip,
        ttl_secs = status.ttl_secs,
        "Desktop started temporary LAN web share"
    );

    Ok(enrich_web_share_status(
        status,
        available_ips,
        recv_dir.to_string_lossy().into_owned(),
    ))
}

#[tauri::command]
pub async fn stop_web_share(
    state: State<'_, DesktopAppState>,
) -> Result<WebShareStatusDto, String> {
    let _ = state.web_share.stop();
    get_web_share_status(state).await
}

#[tauri::command]
pub async fn web_share_select_ip(
    state: State<'_, DesktopAppState>,
    ip: String,
) -> Result<WebShareStatusDto, String> {
    let status = state
        .web_share
        .select_ip(&ip)
        .map_err(|e| format!("切换局域网地址失败：{e}"))?;
    let nic_snap = state.core.nic_snapshot();
    let recv_dir = resolve_effective_recv_dir(&state)
        .to_string_lossy()
        .into_owned();
    Ok(enrich_web_share_status(
        status,
        lan_ips_from_nics(&nic_snap.nics),
        recv_dir,
    ))
}

#[tauri::command]
pub async fn web_share_add_files(
    state: State<'_, DesktopAppState>,
    paths: Vec<String>,
) -> Result<WebShareStatusDto, String> {
    let file_paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    let status = state
        .web_share
        .add_shared_files(file_paths)
        .map_err(|e| format!("添加分享文件失败：{e}"))?;
    let nic_snap = state.core.nic_snapshot();
    let recv_dir = resolve_effective_recv_dir(&state)
        .to_string_lossy()
        .into_owned();
    Ok(enrich_web_share_status(
        status,
        lan_ips_from_nics(&nic_snap.nics),
        recv_dir,
    ))
}

#[tauri::command]
pub async fn web_share_remove_file(
    state: State<'_, DesktopAppState>,
    file_id: String,
) -> Result<WebShareStatusDto, String> {
    let status = state
        .web_share
        .remove_shared_file(&file_id)
        .map_err(|e| format!("移除分享文件失败：{e}"))?;
    let nic_snap = state.core.nic_snapshot();
    let recv_dir = resolve_effective_recv_dir(&state)
        .to_string_lossy()
        .into_owned();
    Ok(enrich_web_share_status(
        status,
        lan_ips_from_nics(&nic_snap.nics),
        recv_dir,
    ))
}

#[tauri::command]
pub async fn web_share_add_text(
    state: State<'_, DesktopAppState>,
    content: String,
) -> Result<WebShareStatusDto, String> {
    let status = state
        .web_share
        .add_shared_text(content)
        .map_err(|e| format!("发送文字失败：{e}"))?;
    let nic_snap = state.core.nic_snapshot();
    let recv_dir = resolve_effective_recv_dir(&state)
        .to_string_lossy()
        .into_owned();
    Ok(enrich_web_share_status(
        status,
        lan_ips_from_nics(&nic_snap.nics),
        recv_dir,
    ))
}

#[tauri::command]
pub async fn web_share_remove_text(
    state: State<'_, DesktopAppState>,
    text_id: String,
) -> Result<WebShareStatusDto, String> {
    let status = state
        .web_share
        .remove_shared_text(&text_id)
        .map_err(|e| format!("删除文字失败：{e}"))?;
    let nic_snap = state.core.nic_snapshot();
    let recv_dir = resolve_effective_recv_dir(&state)
        .to_string_lossy()
        .into_owned();
    Ok(enrich_web_share_status(
        status,
        lan_ips_from_nics(&nic_snap.nics),
        recv_dir,
    ))
}
