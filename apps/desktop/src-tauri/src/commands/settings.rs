use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use base64::Engine as _;
use lm_core::{
    AutoReplyConfig, ClockConsensusReport, LimesCore, LocalClockAuthority, PeerClockMeasurement,
    hex_to_id, id_to_hex,
};
use lm_net::Route;
use lm_proto::{PROTO_VERSION, PairingQrPayload, PresenceStatus};
use lm_storage::{
    BackupExportOptions, BootstrapConfig, DataDirLayout, DataDirMigrationOptions, DeviceKind,
    LimesConfig, MigrationProgress, ReadableExportFormat, RecvDirMigrationOptions, TransferState,
    available_disk_bytes, migrate_data_dir_with_options, normalize_migration_path,
    preflight_data_dir_migration, restore_backup_full_sync, verify_app_lock_password,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tracing::{info, warn};

use super::err_str;
use crate::diag_zip::SimpleZipWriter;
use crate::dto::{
    AppLockResetDto, AppLockStatusDto, AppSettingsDto, BackupExportDto, BackupMergeDto,
    CleanupResultDto, DataDirMigrationDto, DiagnosticExportDto, MultiDeviceFilePolicyDto,
    MyDeviceDto, PairingJoinResultDto, PairingPayloadPreviewDto, PairingQrDto, RecvDirMigrationDto,
    STORAGE_MIGRATION_PROGRESS_EVENT, StorageMigrationProgressDto, StorageStatsDto,
    UiConnectionKind, UiDeviceType, UpdateMultiDeviceFilePolicyRequest, is_image_file_name,
    mime_for_image_name,
};
use crate::events::{CORE_EVENT_CHANNEL, UiCoreEvent};
use crate::notify::{SETTINGS_UPDATED_EVENT, dismiss_notify_popup_inner, normalize_notify_style};
use crate::nudge::dismiss_nudge_popup_inner;
use crate::qr::encode_qr_svg;
use crate::state::DesktopAppState;
use crate::system_win::{
    ElevatedActionResultDto, NetworkDiagnosticReportDto, ShortcutStatusDto, WindowsClockStatusDto,
    apply_windows_clock_offset, configure_windows_firewall, diagnose_windows_network,
    inspect_windows_clock_status, is_windows_autostart_enabled, set_windows_autostart,
    set_windows_network_profile_category,
};

pub(crate) fn bootstrap_toml_path() -> Result<PathBuf, String> {
    if let Ok(appdata) = std::env::var("APPDATA")
        && !appdata.trim().is_empty()
    {
        return Ok(PathBuf::from(appdata).join("Limes").join("bootstrap.toml"));
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return Ok(PathBuf::from(home)
            .join(".config")
            .join("Limes")
            .join("bootstrap.toml"));
    }
    Err("无法定位 %APPDATA% 目录以更新 bootstrap.toml".to_string())
}

pub(crate) fn build_auto_reply_config(cfg: &LimesConfig) -> AutoReplyConfig {
    let mut trigger_presences = Vec::new();
    if cfg.auto_reply.trigger_away {
        trigger_presences.push(PresenceStatus::Away);
    }
    if cfg.auto_reply.trigger_busy {
        trigger_presences.push(PresenceStatus::Busy);
    }
    if cfg.auto_reply.trigger_dnd {
        trigger_presences.push(PresenceStatus::DoNotDisturb);
    }
    AutoReplyConfig {
        enabled: cfg.auto_reply.enabled,
        message: cfg.auto_reply.message.clone(),
        trigger_presences,
        cooldown_secs: cfg.auto_reply.cooldown_secs,
    }
}

pub(crate) fn settings_dto_from_config(
    data_dir: &Path,
    cfg: &LimesConfig,
    core: &LimesCore,
) -> AppSettingsDto {
    let effective_recv_dir = core
        .storage()
        .layout()
        .recv_files_dir(cfg.storage.recv_dir.as_deref());

    AppSettingsDto {
        data_dir: data_dir.to_string_lossy().into_owned(),
        effective_recv_dir: effective_recv_dir.to_string_lossy().into_owned(),
        custom_recv_dir: cfg
            .storage
            .recv_dir
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
        desktop_auto_accept_max_mb: cfg.storage.desktop_auto_accept_max_mb,
        desktop_auto_accept_all: cfg.storage.desktop_auto_accept_all,
        disk_free_reserve_mb: cfg.storage.disk_free_reserve_mb,
        theme_mode: cfg.general.theme_mode.clone(),
        send_mode: cfg.general.send_mode.clone(),
        auto_start: cfg.general.auto_start || is_windows_autostart_enabled(),
        silent_start_to_tray: cfg.general.silent_start_to_tray,
        auto_away_minutes: cfg.general.auto_away_minutes,
        tz_offset_minutes: cfg.general.tz_offset_minutes,
        desktop_notify: cfg.notifications.desktop_notify,
        notify_style: normalize_notify_style(&cfg.notifications.notify_style).to_string(),
        notify_sound: cfg.notifications.notify_sound,
        hide_preview: cfg.notifications.hide_preview,
        allow_nudge: cfg.notifications.allow_nudge,
        nudge_sound: cfg.notifications.nudge_sound,
        nudge_shake: cfg.notifications.nudge_shake,
        nudge_silence_when_busy: cfg.notifications.nudge_silence_when_busy,
        auto_reply_enabled: cfg.auto_reply.enabled,
        auto_reply_message: cfg.auto_reply.message.clone(),
        auto_reply_trigger_away: cfg.auto_reply.trigger_away,
        auto_reply_trigger_busy: cfg.auto_reply.trigger_busy,
        auto_reply_trigger_dnd: cfg.auto_reply.trigger_dnd,
        auto_reply_cooldown_secs: cfg.auto_reply.cooldown_secs,
        auto_lock_minutes: cfg.privacy.auto_lock_minutes,
        lock_on_startup: cfg.privacy.lock_on_startup,
        send_read_receipts: cfg.privacy.send_read_receipts,
        network_id: cfg.network.network_id.clone(),
        relay_enabled: core.is_relay_enabled(),
        shortcut_quick_lock: cfg.shortcuts.quick_lock.clone(),
        shortcut_show_main: cfg.shortcuts.show_main_window.clone(),
        shortcut_screenshot: cfg.shortcuts.screenshot.clone(),
        shortcut_hide_screenshot: cfg.shortcuts.hide_screenshot.clone(),
        accent_color: cfg.appearance.accent_color.clone(),
        font_family: cfg.appearance.font_family.clone(),
        font_size: cfg.appearance.font_size.clone(),
        chat_wallpaper: cfg.appearance.chat_wallpaper.clone(),
        conv_wallpapers: cfg.appearance.conv_wallpapers.clone(),
        wallpaper_opacity: cfg.appearance.wallpaper_opacity,
        wallpaper_blur: cfg.appearance.wallpaper_blur,
        wallpaper_dark_dim: cfg.appearance.wallpaper_dark_dim,
        empty_state_quote: cfg.appearance.empty_state_quote.clone(),
    }
}

// ---------------------------------------------------------------------------
// 3. App Lock & 24-Char One-Time Recovery Code
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn get_app_lock_status(state: State<'_, DesktopAppState>) -> AppLockStatusDto {
    let s = state.core.app_lock_status();
    AppLockStatusDto {
        enabled: s.enabled,
        locked: s.locked,
    }
}

#[tauri::command]
pub async fn setup_app_lock(
    state: State<'_, DesktopAppState>,
    password: String,
) -> Result<String, String> {
    if password.trim().len() < 4 {
        return Err("访问密码至少需要 4 位字符".to_string());
    }
    let code = state.core.setup_app_lock(password).await.map_err(err_str)?;
    Ok((*code).clone())
}

#[tauri::command]
pub async fn change_app_lock_password(
    state: State<'_, DesktopAppState>,
    current_password: String,
    new_password: String,
) -> Result<String, String> {
    if new_password.trim().len() < 4 {
        return Err("新密码至少需要 4 位字符".to_string());
    }
    let lock_path = state.core.storage().layout().app_lock_path();
    let valid = tokio::task::spawn_blocking(move || {
        verify_app_lock_password(&lock_path, &current_password)
    })
    .await
    .map_err(err_str)?
    .map_err(err_str)?;

    if !valid {
        return Err("当前密码不正确".to_string());
    }

    let code = state
        .core
        .setup_app_lock(new_password)
        .await
        .map_err(err_str)?;
    Ok((*code).clone())
}

#[tauri::command]
pub async fn disable_app_lock(
    state: State<'_, DesktopAppState>,
    current_password: String,
) -> Result<bool, String> {
    state
        .core
        .disable_app_lock(current_password)
        .await
        .map_err(err_str)
}

#[tauri::command]
pub fn lock_app(state: State<'_, DesktopAppState>) -> Result<(), String> {
    state.core.lock_app().map_err(err_str)
}

#[tauri::command]
pub async fn unlock_app(
    state: State<'_, DesktopAppState>,
    password: String,
) -> Result<bool, String> {
    state.core.unlock_app(password).await.map_err(err_str)
}

#[tauri::command]
pub async fn reset_app_lock_with_recovery_code(
    state: State<'_, DesktopAppState>,
    recovery_code: String,
    new_password: Option<String>,
) -> Result<AppLockResetDto, String> {
    let clean_pw = new_password
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(ref pw) = clean_pw
        && pw.len() < 4
    {
        return Err("新密码至少需要 4 位字符".to_string());
    }
    let res = state
        .core
        .reset_app_lock_with_recovery_code(recovery_code, clean_pw)
        .await
        .map_err(err_str)?;
    Ok(AppLockResetDto {
        valid: res.valid,
        new_recovery_code: res.new_recovery_code.map(|z| (*z).clone()),
    })
}

// ---------------------------------------------------------------------------
// 4. One-Time QR Pairing & My Device Management
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct PairingQrCompactPayload {
    v: u16,
    u: String,
    d: String,
    pk: String,
    s: String,
    exp: u64,
    #[serde(default)]
    dir: Vec<String>,
    #[serde(default)]
    br: Vec<String>,
}

fn decode_pairing_compact_payload(raw: &str) -> Result<PairingQrPayload, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("配对码内容为空，请粘贴主电脑生成的配对码".to_string());
    }
    let compact: PairingQrCompactPayload = serde_json::from_str(trimmed)
        .map_err(|_| "配对码格式无效，请完整复制主电脑生成的配对码 JSON".to_string())?;
    if compact.v != PROTO_VERSION {
        return Err(format!(
            "配对码协议版本不兼容（当前支持 v{PROTO_VERSION}，收到 v{}）",
            compact.v
        ));
    }
    let user_id = hex_to_id(compact.u.trim()).map_err(|_| "配对码中的账号标识无效".to_string())?;
    let device_id =
        hex_to_id(compact.d.trim()).map_err(|_| "配对码中的设备标识无效".to_string())?;
    let dev_pk = hex_to_id(compact.pk.trim()).map_err(|_| "配对码中的设备公钥无效".to_string())?;
    let pairing_secret =
        hex_to_id(compact.s.trim()).map_err(|_| "配对码中的一次性密钥无效".to_string())?;

    let direct_addrs: Vec<String> = compact
        .dir
        .into_iter()
        .filter_map(|s| s.trim().parse::<SocketAddr>().ok().map(|a| a.to_string()))
        .collect();
    let bridge_addrs: Vec<String> = compact
        .br
        .into_iter()
        .filter_map(|s| s.trim().parse::<SocketAddr>().ok().map(|a| a.to_string()))
        .collect();
    if direct_addrs.is_empty() && bridge_addrs.is_empty() {
        return Err("配对码缺少有效的连接地址".to_string());
    }

    Ok(PairingQrPayload {
        proto_version: compact.v,
        user_id,
        device_id,
        dev_pk,
        direct_addrs,
        bridge_addrs,
        pairing_secret,
        expires_at_ms: compact.exp,
    })
}

async fn has_other_active_bound_devices(core: &LimesCore) -> Result<bool, String> {
    if !core.has_master_user_key() {
        return Ok(false);
    }
    let self_uid_hex = id_to_hex(&core.user_id());
    let self_did_hex = id_to_hex(&core.device_id());
    let devices = core
        .storage()
        .list_devices_for_user(self_uid_hex)
        .await
        .map_err(err_str)?;
    Ok(devices
        .iter()
        .any(|d| d.device_id != self_did_hex && !d.is_revoked))
}

#[tauri::command]
pub async fn parse_pairing_payload(
    state: State<'_, DesktopAppState>,
    payload: String,
) -> Result<PairingPayloadPreviewDto, String> {
    let qr = decode_pairing_compact_payload(&payload)?;
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let self_uid = state.core.user_id();
    let self_did = state.core.device_id();
    let has_other_bound_devices = has_other_active_bound_devices(&state.core).await?;

    Ok(PairingPayloadPreviewDto {
        proto_version: qr.proto_version,
        user_id: id_to_hex(&qr.user_id),
        device_id: id_to_hex(&qr.device_id),
        direct_addrs: qr.direct_addrs,
        bridge_addrs: qr.bridge_addrs,
        expires_at_ms: qr.expires_at_ms,
        is_expired: now_ms > qr.expires_at_ms,
        is_self_device: qr.device_id == self_did,
        is_same_account: qr.user_id == self_uid,
        has_other_bound_devices,
    })
}

#[tauri::command]
pub async fn pair_with_payload(
    state: State<'_, DesktopAppState>,
    payload: String,
) -> Result<PairingJoinResultDto, String> {
    let qr = decode_pairing_compact_payload(&payload)?;
    let resp = tokio::time::timeout(Duration::from_secs(10), state.core.pair_with_qr(&qr))
        .await
        .map_err(|_| {
            "连接主设备超时（10 秒），请确认两台电脑在同一局域网且主电脑已放行防火墙并保持配对码有效"
                .to_string()
        })?
        .map_err(|err| crate::errors::humanize_core_error(&err))?;

    Ok(PairingJoinResultDto {
        user_id: id_to_hex(&qr.user_id),
        display_name: resp.display_name,
        department: resp.department,
        device_name: resp.device_cert.device_name,
    })
}

#[tauri::command]
pub async fn create_pairing_qr(state: State<'_, DesktopAppState>) -> Result<PairingQrDto, String> {
    let qr = state.core.create_pairing_qr().await.map_err(err_str)?;
    let compact = PairingQrCompactPayload {
        v: qr.proto_version,
        u: id_to_hex(&qr.user_id),
        d: id_to_hex(&qr.device_id),
        pk: id_to_hex(&qr.dev_pk),
        s: id_to_hex(&qr.pairing_secret),
        exp: qr.expires_at_ms,
        dir: qr.direct_addrs.clone(),
        br: qr.bridge_addrs.clone(),
    };
    let payload_json = serde_json::to_string(&compact).map_err(err_str)?;
    let qr_svg = encode_qr_svg(&payload_json)?;

    Ok(PairingQrDto {
        payload_json,
        qr_svg,
        expires_at_ms: qr.expires_at_ms,
        ttl_secs: lm_proto::PAIRING_TTL_SECS,
        direct_addrs: qr.direct_addrs,
        bridge_addrs: qr.bridge_addrs,
    })
}

#[tauri::command]
pub fn cancel_pairing_qr(state: State<'_, DesktopAppState>) -> Result<(), String> {
    state.core.cancel_pairing_qr();
    Ok(())
}

#[tauri::command]
pub async fn list_my_devices(
    state: State<'_, DesktopAppState>,
) -> Result<Vec<MyDeviceDto>, String> {
    let core = &state.core;
    let self_uid_hex = id_to_hex(&core.user_id());
    let self_did_hex = id_to_hex(&core.device_id());
    let devices = core
        .storage()
        .list_devices_for_user(self_uid_hex)
        .await
        .map_err(err_str)?;

    let routes = core.routes();
    let mut route_by_did: HashMap<String, (UiConnectionKind, String)> = HashMap::new();
    for r in routes {
        let did_hex = id_to_hex(&r.device_id);
        let pair = match r.route {
            Route::Direct(addr) => (UiConnectionKind::Direct, addr.to_string()),
            Route::Relayed { bridge_addr, .. } => {
                (UiConnectionKind::Relayed, bridge_addr.to_string())
            }
        };
        route_by_did.insert(did_hex, pair);
    }

    let mut out = Vec::with_capacity(devices.len());
    for dev in devices {
        let is_current = dev.device_id == self_did_hex;
        let route = route_by_did.get(&dev.device_id);
        let is_online = is_current || (route.is_some() && !dev.is_revoked);
        let (connection_kind, address) = if is_current {
            (UiConnectionKind::Direct, Some(core.quic_addr().to_string()))
        } else if let Some((k, a)) = route {
            (k.clone(), Some(a.clone()))
        } else {
            (UiConnectionKind::Offline, None)
        };
        out.push(MyDeviceDto {
            device_id: dev.device_id,
            device_name: dev.device_name,
            device_type: match dev.device_type {
                DeviceKind::Desktop => UiDeviceType::Desktop,
                DeviceKind::Android => UiDeviceType::Android,
            },
            is_current,
            is_online,
            is_revoked: dev.is_revoked,
            connection_kind,
            address,
            issued_at: dev.issued_at,
            last_seen_at: dev.last_seen_at,
        });
    }

    out.sort_by(|a, b| {
        b.is_current
            .cmp(&a.is_current)
            .then_with(|| a.is_revoked.cmp(&b.is_revoked))
            .then_with(|| b.is_online.cmp(&a.is_online))
            .then_with(|| b.last_seen_at.cmp(&a.last_seen_at))
    });
    Ok(out)
}

#[tauri::command]
pub async fn revoke_device(
    state: State<'_, DesktopAppState>,
    device_id: String,
) -> Result<(), String> {
    let did = hex_to_id(&device_id).map_err(|_| "无效的设备标识".to_string())?;
    if did == state.core.device_id() {
        return Err("不能吊销当前正在使用的本机设备".to_string());
    }
    state.core.revoke_device(did).await.map_err(err_str)?;
    Ok(())
}

#[tauri::command]
pub async fn get_multi_device_file_policy(
    state: State<'_, DesktopAppState>,
) -> Result<MultiDeviceFilePolicyDto, String> {
    let policy = state.core.get_multi_device_file_policy();
    let effective_primary = state.core.effective_primary_device_id().await;
    Ok(MultiDeviceFilePolicyDto {
        mode: policy.mode,
        primary_device_id: policy.primary_device_id,
        effective_primary_device_id: effective_primary.map(|d| id_to_hex(&d)),
        per_device_auto_receive: policy.per_device_auto_receive,
        updated_at_ms: policy.updated_at_ms,
    })
}

#[tauri::command]
pub async fn update_multi_device_file_policy(
    state: State<'_, DesktopAppState>,
    request: UpdateMultiDeviceFilePolicyRequest,
) -> Result<MultiDeviceFilePolicyDto, String> {
    let primary_did = match request.primary_device_id {
        Some(ref raw) if !raw.trim().is_empty() => {
            Some(hex_to_id(raw.trim()).map_err(|_| "无效的主设备标识".to_string())?)
        }
        _ => None,
    };
    let mut overrides = BTreeMap::new();
    for (raw_did, enabled) in request.per_device_auto_receive {
        let did = hex_to_id(raw_did.trim()).map_err(|_| format!("无效的设备标识：{raw_did}"))?;
        overrides.insert(did, enabled);
    }
    let updated = state
        .core
        .update_multi_device_file_policy(request.mode, primary_did, overrides)
        .await
        .map_err(err_str)?;
    let mut next_cfg = state.config_snapshot();
    next_cfg.multi_device_file = updated.clone();
    state.replace_config(next_cfg);
    let effective_primary = state.core.effective_primary_device_id().await;
    Ok(MultiDeviceFilePolicyDto {
        mode: updated.mode,
        primary_device_id: updated.primary_device_id,
        effective_primary_device_id: effective_primary.map(|d| id_to_hex(&d)),
        per_device_auto_receive: updated.per_device_auto_receive,
        updated_at_ms: updated.updated_at_ms,
    })
}

// ---------------------------------------------------------------------------
// 5. Real Backend Settings Persistence (`limes.toml` + Live Core Sync)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
pub struct UpdateAppSettingsPatch {
    pub desktop_auto_accept_max_mb: Option<u64>,
    pub desktop_auto_accept_all: Option<bool>,
    pub theme_mode: Option<String>,
    pub send_mode: Option<String>,
    pub auto_start: Option<bool>,
    pub silent_start_to_tray: Option<bool>,
    pub auto_away_minutes: Option<u32>,
    pub tz_offset_minutes: Option<i32>,
    pub desktop_notify: Option<bool>,
    pub notify_style: Option<String>,
    pub notify_sound: Option<bool>,
    pub hide_preview: Option<bool>,
    pub allow_nudge: Option<bool>,
    pub nudge_sound: Option<bool>,
    pub nudge_shake: Option<bool>,
    pub nudge_silence_when_busy: Option<bool>,
    pub auto_reply_enabled: Option<bool>,
    pub auto_reply_message: Option<String>,
    pub auto_reply_trigger_away: Option<bool>,
    pub auto_reply_trigger_busy: Option<bool>,
    pub auto_reply_trigger_dnd: Option<bool>,
    pub auto_reply_cooldown_secs: Option<u64>,
    pub auto_lock_minutes: Option<u32>,
    pub lock_on_startup: Option<bool>,
    pub send_read_receipts: Option<bool>,
    pub network_id: Option<String>,
    pub relay_enabled: Option<bool>,
    pub shortcut_quick_lock: Option<String>,
    pub shortcut_show_main: Option<String>,
    pub shortcut_screenshot: Option<String>,
    pub shortcut_hide_screenshot: Option<String>,
    pub accent_color: Option<String>,
    pub font_family: Option<String>,
    pub font_size: Option<String>,
    pub chat_wallpaper: Option<String>,
    pub conv_wallpapers: Option<BTreeMap<String, String>>,
    pub wallpaper_opacity: Option<u8>,
    pub wallpaper_blur: Option<u8>,
    pub wallpaper_dark_dim: Option<bool>,
    pub empty_state_quote: Option<String>,
}

const MAX_WALLPAPER_BYTES: u64 = 20 * 1024 * 1024;

pub(crate) fn is_valid_hex_color(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn validate_wallpaper_filename(name: &str) -> Result<&str, String> {
    if name.is_empty()
        || name.len() > 128
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
        || name.contains('\0')
        || !is_image_file_name(name)
    {
        return Err("无效的壁纸文件名".to_string());
    }
    Ok(name)
}

fn sanitize_wallpaper_ref(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed == "none" {
        return Some("none".to_string());
    }
    if let Some(preset) = trimmed.strip_prefix("preset:") {
        if !preset.is_empty()
            && preset.len() <= 32
            && preset
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Some(format!("preset:{preset}"));
        }
        return None;
    }
    if let Some(fname) = trimmed.strip_prefix("image:")
        && validate_wallpaper_filename(fname).is_ok()
    {
        return Some(format!("image:{fname}"));
    }
    None
}

#[tauri::command]
pub fn get_app_settings(state: State<'_, DesktopAppState>) -> Result<AppSettingsDto, String> {
    let cfg = state.config_snapshot();
    Ok(settings_dto_from_config(&state.data_dir, &cfg, &state.core))
}

#[tauri::command]
pub async fn update_app_settings(
    app: AppHandle,
    state: State<'_, DesktopAppState>,
    patch: UpdateAppSettingsPatch,
) -> Result<AppSettingsDto, String> {
    let _settings_guard = state.settings_write_lock.lock().await;
    let mut cfg = state.config_snapshot();
    let mut theme_changed = false;
    let mut appearance_changed = false;
    let mut autostart_changed = false;
    let mut shortcuts_changed = false;
    let mut file_policy_changed = false;
    let mut auto_reply_changed = false;
    let mut network_id_changed = false;
    let mut relay_changed = false;
    let mut notify_policy_changed = false;

    if let Some(mb) = patch.desktop_auto_accept_max_mb {
        cfg.storage.desktop_auto_accept_max_mb = mb.clamp(1, 10_240);
        file_policy_changed = true;
    }
    if let Some(all) = patch.desktop_auto_accept_all {
        cfg.storage.desktop_auto_accept_all = all;
        file_policy_changed = true;
    }
    if let Some(theme) = patch.theme_mode
        && matches!(theme.as_str(), "light" | "dark" | "system")
    {
        cfg.general.theme_mode = theme;
        theme_changed = true;
    }
    if let Some(mode) = patch.send_mode
        && matches!(mode.as_str(), "enter" | "ctrl_enter")
    {
        cfg.general.send_mode = mode;
    }
    if let Some(auto_start) = patch.auto_start {
        cfg.general.auto_start = auto_start;
        autostart_changed = true;
    }
    if let Some(silent) = patch.silent_start_to_tray {
        cfg.general.silent_start_to_tray = silent;
        autostart_changed = true;
    }
    if let Some(mins) = patch.auto_away_minutes {
        cfg.general.auto_away_minutes = mins.min(240);
    }
    if let Some(tz) = patch.tz_offset_minutes {
        cfg.general.tz_offset_minutes = tz.clamp(-720, 840);
    }
    if let Some(v) = patch.desktop_notify {
        cfg.notifications.desktop_notify = v;
        notify_policy_changed = true;
    }
    if let Some(style) = patch.notify_style
        && matches!(
            style.as_str(),
            "popup" | "taskbar_only" | "tray_only" | "silent"
        )
    {
        cfg.notifications.notify_style = style.clone();
        if patch.desktop_notify.is_none() {
            cfg.notifications.desktop_notify = style != "silent";
        }
        notify_policy_changed = true;
    }
    if let Some(v) = patch.notify_sound {
        cfg.notifications.notify_sound = v;
    }
    if let Some(v) = patch.hide_preview {
        cfg.notifications.hide_preview = v;
    }
    if let Some(v) = patch.allow_nudge {
        cfg.notifications.allow_nudge = v;
        state.core.set_allow_nudge(v);
    }
    if let Some(v) = patch.nudge_sound {
        cfg.notifications.nudge_sound = v;
    }
    if let Some(v) = patch.nudge_shake {
        cfg.notifications.nudge_shake = v;
    }
    if let Some(v) = patch.nudge_silence_when_busy {
        cfg.notifications.nudge_silence_when_busy = v;
    }
    if let Some(v) = patch.auto_reply_enabled {
        cfg.auto_reply.enabled = v;
        auto_reply_changed = true;
    }
    if let Some(msg) = patch.auto_reply_message {
        cfg.auto_reply.message = msg.chars().take(200).collect();
        auto_reply_changed = true;
    }
    if let Some(v) = patch.auto_reply_trigger_away {
        cfg.auto_reply.trigger_away = v;
        auto_reply_changed = true;
    }
    if let Some(v) = patch.auto_reply_trigger_busy {
        cfg.auto_reply.trigger_busy = v;
        auto_reply_changed = true;
    }
    if let Some(v) = patch.auto_reply_trigger_dnd {
        cfg.auto_reply.trigger_dnd = v;
        auto_reply_changed = true;
    }
    if let Some(secs) = patch.auto_reply_cooldown_secs {
        cfg.auto_reply.cooldown_secs = secs.clamp(30, 86_400);
        auto_reply_changed = true;
    }
    if let Some(mins) = patch.auto_lock_minutes {
        cfg.privacy.auto_lock_minutes = mins.min(240);
    }
    if let Some(v) = patch.lock_on_startup {
        cfg.privacy.lock_on_startup = v;
    }
    if let Some(v) = patch.send_read_receipts {
        cfg.privacy.send_read_receipts = v;
        state.core.set_send_read_receipts(v);
    }
    if let Some(nid) = patch.network_id {
        let trimmed = nid.trim().to_string();
        if cfg.network.network_id != trimmed {
            cfg.network.network_id = trimmed;
            network_id_changed = true;
        }
    }
    if let Some(rel) = patch.relay_enabled {
        cfg.network.relay_enabled = rel;
        relay_changed = true;
    }
    if let Some(s) = patch.shortcut_quick_lock {
        cfg.shortcuts.quick_lock = s.trim().to_string();
        shortcuts_changed = true;
    }
    if let Some(s) = patch.shortcut_show_main {
        cfg.shortcuts.show_main_window = s.trim().to_string();
        shortcuts_changed = true;
    }
    if let Some(s) = patch.shortcut_screenshot {
        cfg.shortcuts.screenshot = s.trim().to_string();
        shortcuts_changed = true;
    }
    if let Some(s) = patch.shortcut_hide_screenshot {
        cfg.shortcuts.hide_screenshot = s.trim().to_string();
        shortcuts_changed = true;
    }
    if let Some(color) = patch.accent_color {
        let trimmed = color.trim();
        if is_valid_hex_color(trimmed) {
            cfg.appearance.accent_color = trimmed.to_ascii_lowercase();
            appearance_changed = true;
        }
    }
    if let Some(font) = patch.font_family {
        let cleaned: String = font.trim().chars().take(80).collect();
        if !cleaned.is_empty() {
            cfg.appearance.font_family = cleaned;
            appearance_changed = true;
        }
    }
    if let Some(size) = patch.font_size
        && matches!(
            size.as_str(),
            "compact" | "standard" | "comfortable" | "large"
        )
    {
        cfg.appearance.font_size = size;
        appearance_changed = true;
    }
    if let Some(wp) = patch.chat_wallpaper
        && let Some(valid) = sanitize_wallpaper_ref(&wp)
    {
        cfg.appearance.chat_wallpaper = valid;
    }
    if let Some(map) = patch.conv_wallpapers {
        let mut next_map = BTreeMap::new();
        for (conv_id, wp) in map {
            let cid = conv_id.trim();
            if cid.is_empty() || cid.len() > 128 {
                continue;
            }
            if let Some(valid) = sanitize_wallpaper_ref(&wp) {
                next_map.insert(cid.to_string(), valid);
            }
        }
        cfg.appearance.conv_wallpapers = next_map;
    }
    if let Some(opacity) = patch.wallpaper_opacity {
        cfg.appearance.wallpaper_opacity = opacity.min(100);
    }
    if let Some(blur) = patch.wallpaper_blur {
        cfg.appearance.wallpaper_blur = blur.min(24);
    }
    if let Some(dim) = patch.wallpaper_dark_dim {
        cfg.appearance.wallpaper_dark_dim = dim;
    }
    if let Some(quote) = patch.empty_state_quote {
        let trimmed: String = quote.trim().chars().take(160).collect();
        cfg.appearance.empty_state_quote = trimmed;
    }

    let prev_cfg = state.config_snapshot();
    let prev_auto_start = prev_cfg.general.auto_start;
    let prev_silent = prev_cfg.general.silent_start_to_tray;
    let hide_preview_enabled_now =
        patch.hide_preview == Some(true) && !prev_cfg.notifications.hide_preview;

    // Preserve latest synced multi-device file policy so saving unrelated settings never clobbers it.
    cfg.multi_device_file = state.core.get_multi_device_file_policy();

    // Offload HKCU autostart registry mutations and atomic `limes.toml` persistence to blocking pool.
    let storage = state.core.storage().clone();
    let cfg_to_save = cfg.clone();
    let next_auto_start = cfg.general.auto_start;
    let next_silent = cfg.general.silent_start_to_tray;
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        // Apply HKCU autostart BEFORE persisting `limes.toml` so a policy/registry denial never
        // leaves app config out of sync with actual OS startup state.
        if autostart_changed {
            set_windows_autostart(next_auto_start, next_silent)?;
        }

        // Persist atomically to `<DataDir>/limes.toml`
        if let Err(err) = storage.save_config(&cfg_to_save) {
            if autostart_changed
                && let Err(rb_err) = set_windows_autostart(prev_auto_start, prev_silent)
            {
                warn!(%rb_err, "failed rolling back autostart registry after config save error");
            }
            return Err(err_str(err));
        }
        Ok(())
    })
    .await
    .map_err(err_str)??;
    state.replace_config(cfg.clone());

    if hide_preview_enabled_now {
        if state.get_active_notification().is_some_and(|n| !n.masked) {
            dismiss_notify_popup_inner(&app);
        }
        if state.get_active_nudge().is_some_and(|n| !n.masked) {
            dismiss_nudge_popup_inner(&app);
        }
    }
    if notify_policy_changed {
        crate::tray::spawn_sync_tray_unread_state(&app);
    }

    if theme_changed {
        crate::tray::sync_all_windows_theme(&app, &cfg.general.theme_mode);
    }
    if theme_changed || appearance_changed {
        let dto = settings_dto_from_config(&state.data_dir, &cfg, &state.core);
        if let Err(err) = app.emit(SETTINGS_UPDATED_EVENT, dto) {
            warn!(%err, "failed emitting settings-updated event");
        }
    }

    // Live sync into `LimesCore` & OS services
    if file_policy_changed {
        state.core.set_desktop_file_policy(
            cfg.storage.desktop_auto_accept_max_mb,
            cfg.storage.desktop_auto_accept_all,
        );
    }
    if auto_reply_changed {
        state.core.set_auto_reply(build_auto_reply_config(&cfg));
    }
    if network_id_changed {
        state.core.set_network_id(cfg.network.network_id.clone());
        state.core.trigger_discovery_burst();
    }
    if relay_changed {
        state.core.set_relay_enabled(cfg.network.relay_enabled);
        state.sync_relay_menu_label();
        if let Err(err) = app.emit(
            CORE_EVENT_CHANNEL,
            UiCoreEvent::RelayToggled {
                enabled: cfg.network.relay_enabled,
            },
        ) {
            warn!(%err, "failed emitting RelayToggled event");
        }
    }
    if shortcuts_changed {
        state.sync_shortcut_menu_labels();
        let app_for_hotkeys = app.clone();
        let next_shortcuts = cfg.shortcuts.clone();
        if let Err(err) = tokio::task::spawn_blocking(move || {
            let st = app_for_hotkeys.state::<DesktopAppState>();
            if let Ok(guard) = st.hotkeys.lock()
                && let Some(mgr) = guard.as_ref()
            {
                mgr.update(next_shortcuts);
            }
        })
        .await
        {
            warn!(%err, "failed updating global hotkeys in blocking worker");
        }
    }

    Ok(settings_dto_from_config(&state.data_dir, &cfg, &state.core))
}

#[tauri::command]
pub async fn import_chat_wallpaper(
    state: State<'_, DesktopAppState>,
    source_path: String,
) -> Result<String, String> {
    let src = PathBuf::from(source_path.trim());
    if !src.is_file() {
        return Err("所选背景图片不存在".to_string());
    }
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .filter(|e| matches!(e.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"))
        .ok_or_else(|| "仅支持 PNG、JPG、WebP、GIF 或 BMP 格式的图片".to_string())?;

    let meta = std::fs::metadata(&src).map_err(err_str)?;
    if meta.len() == 0 || meta.len() > MAX_WALLPAPER_BYTES {
        return Err("背景图片大小需在 20 MB 以内".to_string());
    }

    let wallpapers_dir = state.core.storage().layout().wallpapers_dir();
    let file_name = format!("wp-{}.{ext}", ulid::Ulid::new());
    let dest = wallpapers_dir.join(&file_name);

    tokio::task::spawn_blocking(move || -> Result<(), String> {
        std::fs::create_dir_all(&wallpapers_dir).map_err(err_str)?;
        std::fs::copy(&src, &dest).map_err(err_str)?;
        Ok(())
    })
    .await
    .map_err(err_str)??;

    Ok(format!("image:{file_name}"))
}

#[tauri::command]
pub async fn read_chat_wallpaper(
    state: State<'_, DesktopAppState>,
    wallpaper_ref: String,
) -> Result<String, String> {
    let fname = wallpaper_ref
        .trim()
        .strip_prefix("image:")
        .ok_or_else(|| "无效的图片背景标识".to_string())?;
    let valid_name = validate_wallpaper_filename(fname)?.to_string();
    let path = state
        .core
        .storage()
        .layout()
        .wallpapers_dir()
        .join(&valid_name);

    tokio::task::spawn_blocking(move || -> Result<String, String> {
        let meta = std::fs::metadata(&path).map_err(|_| "背景图片文件不存在".to_string())?;
        if meta.len() > MAX_WALLPAPER_BYTES {
            return Err("背景图片文件过大".to_string());
        }
        let bytes = std::fs::read(&path).map_err(err_str)?;
        let mime = mime_for_image_name(&valid_name);
        let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
        Ok(format!("data:{mime};base64,{b64}"))
    })
    .await
    .map_err(err_str)?
}

#[tauri::command]
pub fn get_shortcut_status(state: State<'_, DesktopAppState>) -> Vec<ShortcutStatusDto> {
    state
        .hotkeys
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|m| m.statuses()))
        .unwrap_or_default()
}

#[tauri::command]
pub fn set_hotkeys_suspended(state: State<'_, DesktopAppState>, suspended: bool) {
    state.set_hotkeys_suspended(suspended);
}

// ---------------------------------------------------------------------------
// 6. Storage Stats, Cleanup, Migration, Backup/Restore & Readable Export
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn get_storage_stats(
    state: State<'_, DesktopAppState>,
) -> Result<StorageStatsDto, String> {
    let cfg = state.config_snapshot();
    let custom_recv = cfg.storage.recv_dir.clone();
    let stats = state
        .core
        .storage()
        .compute_storage_stats(custom_recv.clone())
        .await
        .map_err(err_str)?;

    let data_dir = state.data_dir.clone();
    let recv_dir = state
        .core
        .storage()
        .layout()
        .recv_files_dir(custom_recv.as_deref());

    let (data_free, recv_free) = tokio::task::spawn_blocking({
        let d = data_dir.clone();
        let r = recv_dir.clone();
        move || {
            let df = available_disk_bytes(&d).unwrap_or(0);
            let rf = available_disk_bytes(&r).unwrap_or(df);
            (df, rf)
        }
    })
    .await
    .map_err(err_str)?;

    Ok(StorageStatsDto {
        data_dir: data_dir.to_string_lossy().into_owned(),
        recv_dir: recv_dir.to_string_lossy().into_owned(),
        db_bytes: stats.db_bytes,
        cas_bytes: stats.cas_bytes,
        cas_pinned_bytes: stats.cas_pinned_bytes,
        cas_unpinned_bytes: stats.cas_unpinned_bytes,
        logs_bytes: stats.logs_bytes,
        recv_files_bytes: stats.recv_files_bytes,
        total_bytes: stats.total_bytes,
        data_disk_free_bytes: data_free,
        recv_disk_free_bytes: recv_free,
    })
}

#[tauri::command]
pub async fn cleanup_storage(
    state: State<'_, DesktopAppState>,
    clear_cas: bool,
    clear_logs: bool,
    vacuum_db: bool,
) -> Result<CleanupResultDto, String> {
    let mut cas_removed_objects = 0usize;
    let mut cas_freed_bytes = 0u64;
    let mut logs_removed_files = 0usize;
    let mut logs_freed_bytes = 0u64;

    if clear_cas {
        let rep = state
            .core
            .storage()
            .clear_unpinned_cas()
            .await
            .map_err(err_str)?;
        cas_removed_objects = rep.removed_count;
        cas_freed_bytes = rep.freed_bytes;
    }

    if clear_logs {
        let rep = state
            .core
            .storage()
            .cleanup_old_logs(1)
            .await
            .map_err(err_str)?;
        logs_removed_files = rep.removed_files;
        logs_freed_bytes = rep.freed_bytes;
    }

    if vacuum_db {
        state.core.storage().vacuum().await.map_err(err_str)?;
    }

    Ok(CleanupResultDto {
        cas_removed_objects,
        cas_freed_bytes,
        logs_removed_files,
        logs_freed_bytes,
        vacuumed: vacuum_db,
    })
}

fn emit_storage_migration_progress(
    app: &AppHandle,
    kind: &str,
    stage: &str,
    files_copied: usize,
    total_files: usize,
    bytes_copied: u64,
    total_bytes: u64,
) {
    let payload = StorageMigrationProgressDto {
        kind: kind.to_string(),
        stage: stage.to_string(),
        files_copied,
        total_files,
        bytes_copied,
        total_bytes,
    };
    if let Err(err) = app.emit(STORAGE_MIGRATION_PROGRESS_EVENT, payload) {
        warn!(%err, kind, stage, "failed emitting storage migration progress event");
    }
}

fn make_throttled_progress_emitter(
    app: AppHandle,
    kind: &'static str,
) -> impl FnMut(MigrationProgress) {
    let mut last_emit: Option<std::time::Instant> = None;
    let mut last_files_copied = usize::MAX;
    let mut verifying_emitted = false;
    move |p: MigrationProgress| {
        let now = std::time::Instant::now();
        let file_changed = p.files_copied != last_files_copied;
        let finished_copy = p.total_files > 0 && p.files_copied >= p.total_files;
        let due =
            last_emit.is_none_or(|prev| now.duration_since(prev) >= Duration::from_millis(80));
        if !(file_changed || finished_copy || due) {
            return;
        }
        let stage = if finished_copy {
            if verifying_emitted {
                return;
            }
            verifying_emitted = true;
            "verifying"
        } else {
            "copying"
        };
        last_emit = Some(now);
        last_files_copied = p.files_copied;
        emit_storage_migration_progress(
            &app,
            kind,
            stage,
            p.files_copied,
            p.total_files,
            p.bytes_copied,
            p.total_bytes,
        );
    }
}

#[tauri::command]
pub async fn change_recv_dir(
    app: AppHandle,
    state: State<'_, DesktopAppState>,
    new_recv_dir: String,
    move_existing_files: bool,
    delete_source_files: Option<bool>,
) -> Result<RecvDirMigrationDto, String> {
    let trimmed = new_recv_dir.trim();
    if trimmed.is_empty() {
        return Err("请选择有效的文件接收目录".to_string());
    }
    let _settings_guard = state.settings_write_lock.lock().await;
    let new_path = PathBuf::from(trimmed);
    let reserve_mb = state.config_snapshot().storage.disk_free_reserve_mb;
    let storage = state.core.storage().clone();
    let options = RecvDirMigrationOptions {
        move_existing_files,
        delete_source_files: move_existing_files && delete_source_files.unwrap_or(false),
    };

    emit_storage_migration_progress(&app, "recv_dir", "preparing", 0, 0, 0, 0);
    let progress_cb = make_throttled_progress_emitter(app.clone(), "recv_dir");
    let report = tokio::task::spawn_blocking(move || {
        storage.migrate_recv_dir_with_options(&new_path, options, reserve_mb, progress_cb)
    })
    .await
    .map_err(err_str)?
    .map_err(err_str)?;

    emit_storage_migration_progress(
        &app,
        "recv_dir",
        "done",
        report.files_migrated,
        report.files_migrated,
        report.bytes_migrated,
        report.bytes_migrated,
    );

    // Reload config from disk (updated by `migrate_recv_dir_with_options`) and sync live `recv_root`.
    match state.core.storage().load_config() {
        Ok(reloaded) => state.replace_config(reloaded),
        Err(err) => warn!(%err, "failed reloading limes.toml after change_recv_dir"),
    }
    state.core.set_recv_root(report.new_recv_dir.clone());

    info!(
        new_recv_dir = %report.new_recv_dir.display(),
        files_migrated = report.files_migrated,
        source_files_deleted = report.source_files_deleted,
        source_delete_failed = report.source_delete_failed,
        "Updated recv_dir and live file receive root"
    );

    Ok(RecvDirMigrationDto {
        new_recv_dir: report.new_recv_dir.to_string_lossy().into_owned(),
        files_migrated: report.files_migrated,
        bytes_migrated: report.bytes_migrated,
        db_rows_updated: report.db_rows_updated,
        source_files_deleted: report.source_files_deleted,
        source_delete_failed: report.source_delete_failed,
    })
}

#[tauri::command]
pub async fn migrate_data_dir(
    app: AppHandle,
    state: State<'_, DesktopAppState>,
    target_dir: String,
    delete_source_after_restart: Option<bool>,
) -> Result<DataDirMigrationDto, String> {
    let trimmed = target_dir.trim();
    if trimmed.is_empty() {
        return Err("请选择目标数据目录".to_string());
    }
    let _settings_guard = state.settings_write_lock.lock().await;

    // 1. Pre-flight checks while keeping network online.
    let active_transfers = state
        .core
        .storage()
        .list_file_transfers_by_state(vec![TransferState::Transferring])
        .await
        .map_err(err_str)?;
    if !active_transfers.is_empty() {
        return Err("当前有正在进行的文件传输，请等待完成或暂停后再执行数据搬家".to_string());
    }

    let source = state.data_dir.clone();
    let target = PathBuf::from(trimmed);
    let boot_path = bootstrap_toml_path()?;
    let reserve_mb = state.config_snapshot().storage.disk_free_reserve_mb;

    let (total_files, total_bytes) = tokio::task::spawn_blocking({
        let src = source.clone();
        let tgt = target.clone();
        move || preflight_data_dir_migration(&src, &tgt, reserve_mb)
    })
    .await
    .map_err(err_str)?
    .map_err(err_str)?;

    // 2. Freeze network I/O and flush SQLite WAL so no writes race or get dropped during copy.
    emit_storage_migration_progress(
        &app,
        "data_dir",
        "preparing",
        0,
        total_files,
        0,
        total_bytes,
    );
    if let Err(err) = state.core.prepare_for_exit().await {
        warn!(%err, "failed freezing core before data dir migration");
        return Err(
            "无法安全暂停后台收发与刷新本地数据库（原目录完好无损，请重启应用以恢复连接）"
                .to_string(),
        );
    }

    let options = DataDirMigrationOptions {
        delete_source_after_restart: delete_source_after_restart.unwrap_or(false),
    };
    let boot_clone = boot_path.clone();
    let progress_cb = make_throttled_progress_emitter(app.clone(), "data_dir");
    let report = tokio::task::spawn_blocking(move || {
        migrate_data_dir_with_options(
            &source,
            &target,
            &boot_clone,
            reserve_mb,
            options,
            progress_cb,
        )
    })
    .await
    .map_err(|err| {
        format!(
            "数据目录迁移未完成（原目录完好无损，请重启应用以恢复连接）：{}",
            err_str(err)
        )
    })?
    .map_err(|err| {
        format!(
            "数据目录迁移未完成（原目录完好无损，请重启应用以恢复连接）：{}",
            err_str(err)
        )
    })?;

    emit_storage_migration_progress(
        &app,
        "data_dir",
        "done",
        report.files_copied,
        report.files_copied,
        report.bytes_copied,
        report.bytes_copied,
    );

    info!(
        from = %report.source_dir.display(),
        to = %report.target_dir.display(),
        files = report.files_copied,
        db_rows_updated = report.db_rows_updated,
        cleanup_scheduled = report.cleanup_scheduled,
        "Completed <DataDir> migration and atomic bootstrap.toml update"
    );

    Ok(DataDirMigrationDto {
        source_dir: report.source_dir.to_string_lossy().into_owned(),
        target_dir: report.target_dir.to_string_lossy().into_owned(),
        files_copied: report.files_copied,
        bytes_copied: report.bytes_copied,
        verified_schema_version: report.verified_schema_version,
        bootstrap_path: boot_path.to_string_lossy().into_owned(),
        requires_restart: true,
        db_rows_updated: report.db_rows_updated,
        cleanup_scheduled: report.cleanup_scheduled,
    })
}

#[tauri::command]
pub async fn export_encrypted_backup(
    state: State<'_, DesktopAppState>,
    output_path: String,
    include_identity_key: bool,
    passphrase: Option<String>,
) -> Result<BackupExportDto, String> {
    let clean_pass = passphrase
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if include_identity_key && clean_pass.is_none() {
        return Err("包含主身份密钥时必须设置加密口令".to_string());
    }
    let report = state
        .core
        .storage()
        .export_backup(
            PathBuf::from(output_path),
            BackupExportOptions {
                include_identity_key,
                passphrase: clean_pass,
            },
        )
        .await
        .map_err(err_str)?;

    Ok(BackupExportDto {
        output_path: report.output_path.to_string_lossy().into_owned(),
        db_bytes: report.db_bytes,
        cas_file_count: report.cas_file_count,
        included_identity_key: report.included_identity_key,
        encrypted: report.encrypted,
        total_backup_bytes: report.total_backup_bytes,
    })
}

#[tauri::command]
pub async fn import_backup_merge(
    state: State<'_, DesktopAppState>,
    backup_path: String,
    passphrase: Option<String>,
) -> Result<BackupMergeDto, String> {
    let clean_pass = passphrase
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let report = state
        .core
        .storage()
        .merge_backup(PathBuf::from(backup_path), clean_pass)
        .await
        .map_err(err_str)?;

    // Rescan merged burn-after-reading messages so expired entries destroy immediately and active
    // countdowns resume in the background reaper.
    state.core.rescan_pending_burns().await;

    Ok(BackupMergeDto {
        merged_peers: report.merged_peers,
        merged_devices: report.merged_devices,
        merged_conversations: report.merged_conversations,
        merged_groups: report.merged_groups,
        merged_messages: report.merged_messages,
        merged_file_transfers: report.merged_file_transfers,
        merged_cas_objects: report.merged_cas_objects,
        merged_read_receipts: report.merged_read_receipts,
        rebuilt_fts_entries: report.rebuilt_fts_entries,
        restored_identity_key: report.restored_identity_key,
    })
}

#[tauri::command]
pub async fn restore_backup_full(
    state: State<'_, DesktopAppState>,
    backup_path: String,
    target_dir: String,
    passphrase: Option<String>,
) -> Result<DataDirMigrationDto, String> {
    let trimmed = target_dir.trim();
    if trimmed.is_empty() {
        return Err("请选择完整恢复的目标数据目录".to_string());
    }
    let clean_pass = passphrase
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let target = PathBuf::from(trimmed);
    let boot_path = bootstrap_toml_path()?;
    let backup = PathBuf::from(backup_path);
    let source_dir = state.data_dir.clone();

    let (report, canon_target) = tokio::task::spawn_blocking({
        let boot = boot_path.clone();
        move || -> Result<(lm_storage::BackupMergeReport, PathBuf), String> {
            let layout = DataDirLayout::new(&target);
            let rep = restore_backup_full_sync(&layout, &backup, clean_pass.as_deref())
                .map_err(err_str)?;
            let canon = normalize_migration_path(&std::fs::canonicalize(&target).unwrap_or(target));
            BootstrapConfig::new(canon.clone())
                .save_atomic(&boot)
                .map_err(err_str)?;
            Ok((rep, canon))
        }
    })
    .await
    .map_err(err_str)??;

    Ok(DataDirMigrationDto {
        source_dir: source_dir.to_string_lossy().into_owned(),
        target_dir: canon_target.to_string_lossy().into_owned(),
        files_copied: report.merged_cas_objects + 1,
        bytes_copied: 0,
        verified_schema_version: lm_storage::LATEST_SCHEMA_VERSION,
        bootstrap_path: boot_path.to_string_lossy().into_owned(),
        requires_restart: true,
        db_rows_updated: 0,
        cleanup_scheduled: false,
    })
}

#[tauri::command]
pub async fn export_conversation_readable(
    state: State<'_, DesktopAppState>,
    conv_id: String,
    format: String,
    start_ms: Option<i64>,
    end_ms: Option<i64>,
    output_path: String,
) -> Result<usize, String> {
    let fmt = match format.to_ascii_lowercase().as_str() {
        "md" | "markdown" => ReadableExportFormat::Markdown,
        "txt" | "text" | "plain" => ReadableExportFormat::PlainText,
        other => return Err(format!("不支持的导出格式：{other}")),
    };
    let tz = state.config_snapshot().general.tz_offset_minutes;
    let start = start_ms.unwrap_or(0);
    let end = end_ms.unwrap_or(i64::MAX);

    state
        .core
        .storage()
        .export_conversation_readable(conv_id, start, end, tz, fmt, PathBuf::from(output_path))
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn restart_app(app: AppHandle, state: State<'_, DesktopAppState>) -> Result<(), String> {
    if state
        .exiting
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Ok(());
    }
    info!("Restart requested by user (flushing WAL and releasing sockets before relaunch)");
    state.shutdown_host_resources();
    match tokio::time::timeout(
        std::time::Duration::from_secs(3),
        state.core.prepare_for_exit(),
    )
    .await
    {
        Ok(Ok(())) => info!("SQLite WAL checkpoint completed before restart"),
        Ok(Err(err)) => warn!(%err, "failed checkpointing database before restart"),
        Err(_) => warn!("timed out waiting for prepare_for_exit before restart"),
    }
    state.allow_exit.store(true, Ordering::Release);
    app.restart();
}

// ---------------------------------------------------------------------------
// 7. Windows Network Diagnostics & Sanitized Diagnostic Log Bundle
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn diagnose_windows_network_cmd(
    state: State<'_, DesktopAppState>,
) -> Result<NetworkDiagnosticReportDto, String> {
    let nics = state.core.nic_snapshot();
    let quic_port = state.core.quic_addr().port();
    let discovery_port = state.core.discovery_addr().port();

    tokio::task::spawn_blocking(move || diagnose_windows_network(&nics, quic_port, discovery_port))
        .await
        .map_err(err_str)
}

#[tauri::command]
pub async fn configure_windows_firewall_cmd(
    state: State<'_, DesktopAppState>,
    include_public: bool,
) -> Result<ElevatedActionResultDto, String> {
    let quic_port = state.core.quic_addr().port();
    let discovery_port = state.core.discovery_addr().port();

    tokio::task::spawn_blocking(move || {
        configure_windows_firewall(discovery_port, quic_port, include_public)
    })
    .await
    .map_err(err_str)?
}

#[tauri::command]
pub async fn set_windows_network_profile_category_cmd(
    interface_index: u32,
    category: String,
) -> Result<ElevatedActionResultDto, String> {
    tokio::task::spawn_blocking(move || {
        set_windows_network_profile_category(interface_index, &category)
    })
    .await
    .map_err(err_str)?
}

// ---------------------------------------------------------------------------
// 8. LAN Clock Monitoring & Controlled OS Time Calibration
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClockProbeResponseDto {
    pub checked_at_ms: u64,
    pub local_authority: LocalClockAuthority,
    pub consensus: ClockConsensusReport,
    pub peers: Vec<PeerClockMeasurement>,
    pub os_status: WindowsClockStatusDto,
}

#[tauri::command]
pub async fn probe_lan_clocks_cmd(
    state: State<'_, DesktopAppState>,
    trusted_device_ids: Vec<String>,
) -> Result<ClockProbeResponseDto, String> {
    let os_status = tokio::task::spawn_blocking(inspect_windows_clock_status)
        .await
        .map_err(err_str)?;
    state.core.set_local_clock_authority(
        os_status.os_source_kind,
        os_status.is_domain_joined,
        None,
    );

    let trusted_ids = trusted_device_ids
        .into_iter()
        .filter_map(|hex| hex_to_id(&hex).ok())
        .collect();
    let report = state
        .core
        .probe_lan_clocks(trusted_ids)
        .await
        .map_err(err_str)?;

    Ok(ClockProbeResponseDto {
        checked_at_ms: report.checked_at_ms,
        local_authority: report.local_authority,
        consensus: report.consensus,
        peers: report.peers,
        os_status,
    })
}

#[tauri::command]
pub async fn set_clock_manual_reference_cmd(
    state: State<'_, DesktopAppState>,
    enabled: bool,
) -> Result<LocalClockAuthority, String> {
    let os_status = tokio::task::spawn_blocking(inspect_windows_clock_status)
        .await
        .map_err(err_str)?;
    Ok(state.core.set_local_clock_authority(
        os_status.os_source_kind,
        os_status.is_domain_joined,
        Some(enabled),
    ))
}

#[tauri::command]
pub async fn apply_windows_clock_offset_cmd(
    state: State<'_, DesktopAppState>,
    offset_ms: i64,
) -> Result<ElevatedActionResultDto, String> {
    let result = tokio::task::spawn_blocking(move || apply_windows_clock_offset(offset_ms))
        .await
        .map_err(err_str)??;

    if result.ok {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
            .unwrap_or(0);
        state.core.mark_clock_calibrated(now_ms);
    }

    Ok(result)
}

pub(crate) fn redact_sensitive_text(raw: &str, network_id: &str) -> String {
    let mut out = raw.to_string();
    if !network_id.trim().is_empty() {
        out = out.replace(network_id, "<REDACTED_NETWORK_ID>");
    }
    out
}

#[tauri::command]
pub async fn export_diagnostic_logs(
    state: State<'_, DesktopAppState>,
    output_path: String,
) -> Result<DiagnosticExportDto, String> {
    let cfg = state.config_snapshot();
    let mut sanitized_cfg = cfg.clone();
    if !sanitized_cfg.network.network_id.is_empty() {
        sanitized_cfg.network.network_id = "<REDACTED>".to_string();
    }
    if !sanitized_cfg.auto_reply.message.is_empty() {
        sanitized_cfg.auto_reply.message = "<REDACTED_CUSTOM_TEXT>".to_string();
    }

    let nics = state.core.nic_snapshot();
    let quic_addr = state.core.quic_addr();
    let disc_addr = state.core.discovery_addr();
    let relay_stats = state.core.relay_stats().ok();
    let lock = state.core.app_lock_status();
    let routes_count = state.core.routes().len();
    let storage_stats = state
        .core
        .storage()
        .compute_storage_stats(cfg.storage.recv_dir.clone())
        .await
        .ok();
    let logs_dir = state.core.storage().layout().logs_dir();
    let network_id_secret = cfg.network.network_id.clone();
    let shortcut_statuses = get_shortcut_status(state.clone());

    let out_path = PathBuf::from(&output_path);
    let summary_json = serde_json::json!({
        "app": "Limes Desktop",
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "device_name": state.core.device_name(),
        "quic_addr": quic_addr.to_string(),
        "discovery_addr": disc_addr.to_string(),
        "is_bridge": nics.is_bridge,
        "nic_count": nics.nics.len(),
        "online_route_count": routes_count,
        "relay_enabled": state.core.is_relay_enabled(),
        "relay_active_streams": relay_stats.as_ref().map(|r| r.active_streams).unwrap_or(0),
        "relay_total_bytes": relay_stats.as_ref().map(|r| r.total_bytes_relayed).unwrap_or(0),
        "app_lock_enabled": lock.enabled,
        "shortcuts": shortcut_statuses,
        "note": "本诊断包已自动脱敏：不包含任何聊天内容、私密口令、identity.key、app_lock.toml 或团队暗号明文。"
    });

    let (files_included, total_bytes) =
        tokio::task::spawn_blocking(move || -> Result<(usize, u64), String> {
            let diag = diagnose_windows_network(&nics, quic_addr.port(), disc_addr.port());
            if let Some(parent) = out_path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent).map_err(err_str)?;
            }

            let file = File::create(&out_path).map_err(err_str)?;
            let mut zip = SimpleZipWriter::new(file);
            let mut count = 0usize;

            let summary_bytes = serde_json::to_vec_pretty(&summary_json).map_err(err_str)?;
            zip.add_file("summary.json", &summary_bytes)
                .map_err(err_str)?;
            count += 1;

            let cfg_toml = serde_json::to_string_pretty(&sanitized_cfg).unwrap_or_default();
            zip.add_file("sanitized_config.json", cfg_toml.as_bytes())
                .map_err(err_str)?;
            count += 1;

            let diag_bytes = serde_json::to_vec_pretty(&diag).map_err(err_str)?;
            zip.add_file("network_diagnostics.json", &diag_bytes)
                .map_err(err_str)?;
            count += 1;

            if let Some(st) = storage_stats {
                let st_bytes = serde_json::to_vec_pretty(&st).map_err(err_str)?;
                zip.add_file("storage_stats.json", &st_bytes)
                    .map_err(err_str)?;
                count += 1;
            }

            if logs_dir.is_dir() {
                let mut log_files = Vec::new();
                if let Ok(entries) = std::fs::read_dir(&logs_dir) {
                    for entry in entries.flatten() {
                        if let Ok(ft) = entry.file_type()
                            && ft.is_file()
                        {
                            let modified = entry.metadata().ok().and_then(|m| m.modified().ok());
                            log_files.push((entry.path(), modified));
                        }
                    }
                }
                log_files.sort_by_key(|a| std::cmp::Reverse(a.1));
                for (path, _) in log_files.into_iter().take(7) {
                    let name = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("limes.log");
                    if let Ok(raw) = std::fs::read_to_string(&path) {
                        let redacted = redact_sensitive_text(&raw, &network_id_secret);
                        let max_bytes = 2 * 1024 * 1024;
                        let bytes = redacted.as_bytes();
                        let slice = if bytes.len() > max_bytes {
                            &bytes[bytes.len() - max_bytes..]
                        } else {
                            bytes
                        };
                        if zip.add_file(&format!("logs/{name}"), slice).is_ok() {
                            count += 1;
                        }
                    }
                }
            }

            zip.finish().map_err(err_str)?;
            let len = std::fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
            Ok((count, len))
        })
        .await
        .map_err(err_str)??;

    warn_if_zero_logs(files_included);
    Ok(DiagnosticExportDto {
        output_path,
        files_included,
        total_bytes,
    })
}

fn warn_if_zero_logs(files_included: usize) {
    if files_included == 0 {
        warn!("diagnostic bundle exported with 0 entries");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_network_id_from_diagnostic_logs() {
        let raw = "connecting with network_id=SecretTeam#2026 on 192.168.1.5";
        let redacted = redact_sensitive_text(raw, "SecretTeam#2026");
        assert!(!redacted.contains("SecretTeam#2026"));
        assert!(redacted.contains("<REDACTED_NETWORK_ID>"));
    }

    #[test]
    fn validates_hex_color_and_wallpaper_refs() {
        assert!(is_valid_hex_color("#3370ff"));
        assert!(is_valid_hex_color("#0E9F6E"));
        assert!(!is_valid_hex_color("#337"));
        assert!(!is_valid_hex_color("3370ff"));
        assert!(!is_valid_hex_color("#gggggg"));

        assert_eq!(sanitize_wallpaper_ref("none").as_deref(), Some("none"));
        assert_eq!(
            sanitize_wallpaper_ref("preset:grid").as_deref(),
            Some("preset:grid")
        );
        assert_eq!(
            sanitize_wallpaper_ref("image:wp-01.png").as_deref(),
            Some("image:wp-01.png")
        );
        assert!(sanitize_wallpaper_ref("image:../secret.png").is_none());
        assert!(sanitize_wallpaper_ref("image:sub/a.png").is_none());
        assert!(sanitize_wallpaper_ref("image:readme.txt").is_none());
    }

    #[test]
    fn decodes_and_validates_pairing_compact_payload() {
        let u = "11".repeat(32);
        let d = "22".repeat(32);
        let pk = "33".repeat(32);
        let s = "44".repeat(32);
        let raw = serde_json::json!({
            "v": PROTO_VERSION,
            "u": u,
            "d": d,
            "pk": pk,
            "s": s,
            "exp": 1_800_000_000_000u64,
            "dir": ["192.168.1.10:47682", "not-an-addr"],
            "br": ["10.0.0.1:47682"]
        })
        .to_string();

        let parsed = decode_pairing_compact_payload(&format!("  {raw}\n")).expect("valid payload");
        assert_eq!(parsed.proto_version, PROTO_VERSION);
        assert_eq!(parsed.user_id, [0x11; 32]);
        assert_eq!(parsed.device_id, [0x22; 32]);
        assert_eq!(parsed.dev_pk, [0x33; 32]);
        assert_eq!(parsed.pairing_secret, [0x44; 32]);
        assert_eq!(parsed.direct_addrs, vec!["192.168.1.10:47682"]);
        assert_eq!(parsed.bridge_addrs, vec!["10.0.0.1:47682"]);
        assert_eq!(parsed.expires_at_ms, 1_800_000_000_000u64);

        // Bridge-only payload should also pass.
        let bridge_only = serde_json::json!({
            "v": PROTO_VERSION,
            "u": u,
            "d": d,
            "pk": pk,
            "s": s,
            "exp": 1_800_000_000_000u64,
            "dir": [],
            "br": ["10.0.0.2:47682"]
        })
        .to_string();
        assert!(decode_pairing_compact_payload(&bridge_only).is_ok());

        // Reject empty, invalid JSON, wrong version, bad hex, and missing valid addresses.
        assert!(decode_pairing_compact_payload("   ").is_err());
        assert!(decode_pairing_compact_payload("{bad json").is_err());

        let wrong_ver = serde_json::json!({
            "v": PROTO_VERSION + 1,
            "u": u, "d": d, "pk": pk, "s": s,
            "exp": 1000u64, "dir": ["127.0.0.1:47682"], "br": []
        })
        .to_string();
        assert!(decode_pairing_compact_payload(&wrong_ver).is_err());

        let bad_hex = serde_json::json!({
            "v": PROTO_VERSION,
            "u": "abcd", "d": d, "pk": pk, "s": s,
            "exp": 1000u64, "dir": ["127.0.0.1:47682"], "br": []
        })
        .to_string();
        assert!(decode_pairing_compact_payload(&bad_hex).is_err());

        let no_addr = serde_json::json!({
            "v": PROTO_VERSION,
            "u": u, "d": d, "pk": pk, "s": s,
            "exp": 1000u64, "dir": ["invalid"], "br": []
        })
        .to_string();
        assert!(decode_pairing_compact_payload(&no_addr).is_err());
    }
}
