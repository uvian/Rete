//! Data directory layout, `bootstrap.toml`, `limes.toml`, and Argon2id App Lock persistence.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

use lm_crypto::{
    generate_recovery_code, hash_recovery_code, hash_secret_argon2id, verify_recovery_code,
    verify_secret_argon2id,
};
pub use lm_proto::MultiDeviceFileMode;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::StorageError;
use crate::disk::DEFAULT_DISK_FREE_RESERVE_MB;
use crate::migrations::now_unix_ms;

/// Default CAS media cache size limit (2 GiB).
pub const DEFAULT_CAS_MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Default CAS media retention period (90 days).
pub const DEFAULT_CAS_RETENTION_DAYS: u32 = 90;
/// Default desktop auto-accept file threshold (200 MiB).
pub const DEFAULT_DESKTOP_AUTO_ACCEPT_MAX_MB: u64 = 200;
/// Default Android auto-accept file threshold (20 MiB).
pub const DEFAULT_ANDROID_AUTO_ACCEPT_MAX_MB: u64 = 20;

/// Canonical directory layout under `<DataDir>` (`docs/03-storage-and-schema.md` Section 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDirLayout {
    root: PathBuf,
}

impl DataDirLayout {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn config_path(&self) -> PathBuf {
        self.root.join("limes.toml")
    }

    pub fn db_path(&self) -> PathBuf {
        self.root.join("limes.db")
    }

    pub fn identity_key_path(&self) -> PathBuf {
        self.root.join("identity.key")
    }

    pub fn app_lock_path(&self) -> PathBuf {
        self.root.join("app_lock.toml")
    }

    pub fn cas_dir(&self) -> PathBuf {
        self.root.join("cas")
    }

    pub fn default_recv_files_dir(&self) -> PathBuf {
        self.root.join("RecvFiles")
    }

    pub fn recv_files_dir(&self, custom_recv_dir: Option<&Path>) -> PathBuf {
        match custom_recv_dir {
            Some(dir) => dir.to_path_buf(),
            None => self.default_recv_files_dir(),
        }
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }

    pub fn wallpapers_dir(&self) -> PathBuf {
        self.root.join("wallpapers")
    }

    pub fn updates_dir(&self) -> PathBuf {
        self.root.join("updates")
    }

    pub fn burn_media_dir(&self) -> PathBuf {
        self.root.join("burn_media")
    }

    /// Creates `<DataDir>` and all standard subdirectories (`cas/`, `RecvFiles/`, `logs/`, `wallpapers/`, `updates/`, `burn_media/`).
    pub fn ensure_dirs(&self) -> Result<(), StorageError> {
        std::fs::create_dir_all(&self.root)?;
        std::fs::create_dir_all(self.cas_dir())?;
        std::fs::create_dir_all(self.default_recv_files_dir())?;
        std::fs::create_dir_all(self.logs_dir())?;
        std::fs::create_dir_all(self.wallpapers_dir())?;
        std::fs::create_dir_all(self.updates_dir())?;
        std::fs::create_dir_all(self.burn_media_dir())?;
        Ok(())
    }
}

/// Atomically writes `bytes` to `path` using a sibling temporary file + `sync_all` + `rename`.
pub(crate) fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<(), StorageError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }

    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let tmp_path = path.with_file_name(format!("{file_name}.{}.tmp", ulid::Ulid::new()));

    {
        let mut f = File::create(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if path.file_name().and_then(|s| s.to_str()) == Some("app_lock.toml")
            || path.file_name().and_then(|s| s.to_str()) == Some("identity.key")
        {
            let _ = std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o600));
        }
    }

    // On Windows, `std::fs::rename` fails if destination exists on older filesystems/scenarios,
    // whereas Rust std uses `MoveFileExW(MOVEFILE_REPLACE_EXISTING)` which replaces atomically.
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(StorageError::Io(err));
    }
    Ok(())
}

/// Pointer file saved at `%APPDATA%\Limes\bootstrap.toml` enabling one-click `<DataDir>` migration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootstrapConfig {
    pub data_dir: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_cleanup_dir: Option<PathBuf>,
}

impl BootstrapConfig {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            pending_cleanup_dir: None,
        }
    }

    pub fn load(path: &Path) -> Result<Option<Self>, StorageError> {
        if !path.is_file() {
            return Ok(None);
        }
        let raw = std::fs::read_to_string(path)?;
        let cfg: Self = toml::from_str(&raw)?;
        Ok(Some(cfg))
    }

    pub fn save_atomic(&self, path: &Path) -> Result<(), StorageError> {
        let content = toml::to_string_pretty(self)?;
        atomic_write_bytes(path, content.as_bytes())
    }
}

/// `[storage]` section persisted in `<DataDir>/limes.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StorageConfig {
    pub recv_dir: Option<PathBuf>,
    pub cas_max_bytes: u64,
    pub cas_retention_days: u32,
    pub disk_free_reserve_mb: u64,
    pub desktop_auto_accept_max_mb: u64,
    pub desktop_auto_accept_all: bool,
    pub android_auto_accept_max_mb: u64,
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            recv_dir: None,
            cas_max_bytes: DEFAULT_CAS_MAX_BYTES,
            cas_retention_days: DEFAULT_CAS_RETENTION_DAYS,
            disk_free_reserve_mb: DEFAULT_DISK_FREE_RESERVE_MB,
            desktop_auto_accept_max_mb: DEFAULT_DESKTOP_AUTO_ACCEPT_MAX_MB,
            desktop_auto_accept_all: false,
            android_auto_accept_max_mb: DEFAULT_ANDROID_AUTO_ACCEPT_MAX_MB,
        }
    }
}

/// `[general]` section persisted in `<DataDir>/limes.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralConfig {
    pub theme_mode: String,
    pub send_mode: String,
    pub auto_start: bool,
    pub silent_start_to_tray: bool,
    pub auto_away_minutes: u32,
    pub tz_offset_minutes: i32,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            theme_mode: "light".to_string(),
            send_mode: "enter".to_string(),
            auto_start: false,
            silent_start_to_tray: true,
            auto_away_minutes: 10,
            tz_offset_minutes: 480,
        }
    }
}

/// `[notifications]` section persisted in `<DataDir>/limes.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationsConfig {
    pub desktop_notify: bool,
    pub notify_style: String,
    pub notify_sound: bool,
    pub hide_preview: bool,
    pub allow_nudge: bool,
    pub nudge_sound: bool,
    pub nudge_shake: bool,
    pub nudge_silence_when_busy: bool,
}

impl Default for NotificationsConfig {
    fn default() -> Self {
        Self {
            desktop_notify: true,
            notify_style: "popup".to_string(),
            notify_sound: true,
            hide_preview: false,
            allow_nudge: true,
            nudge_sound: true,
            nudge_shake: true,
            nudge_silence_when_busy: true,
        }
    }
}

/// `[auto_reply]` section persisted in `<DataDir>/limes.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoReplySettings {
    pub enabled: bool,
    pub message: String,
    pub trigger_away: bool,
    pub trigger_busy: bool,
    pub trigger_dnd: bool,
    pub cooldown_secs: u64,
}

impl Default for AutoReplySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            message: String::new(),
            trigger_away: true,
            trigger_busy: true,
            trigger_dnd: true,
            cooldown_secs: 600,
        }
    }
}

/// `[privacy]` section persisted in `<DataDir>/limes.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrivacyConfig {
    pub auto_lock_minutes: u32,
    pub lock_on_startup: bool,
    pub send_read_receipts: bool,
}

impl Default for PrivacyConfig {
    fn default() -> Self {
        Self {
            auto_lock_minutes: 15,
            lock_on_startup: true,
            send_read_receipts: true,
        }
    }
}

/// `[network]` section persisted in `<DataDir>/limes.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkSettingsConfig {
    pub network_id: String,
    pub relay_enabled: bool,
}

impl Default for NetworkSettingsConfig {
    fn default() -> Self {
        Self {
            network_id: String::new(),
            relay_enabled: true,
        }
    }
}

/// `[shortcuts]` section persisted in `<DataDir>/limes.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShortcutsConfig {
    pub quick_lock: String,
    pub show_main_window: String,
    pub screenshot: String,
    pub hide_screenshot: String,
}

impl Default for ShortcutsConfig {
    fn default() -> Self {
        Self {
            quick_lock: "Ctrl+Alt+Shift+L".to_string(),
            show_main_window: "Ctrl+Alt+W".to_string(),
            screenshot: "Ctrl+Alt+A".to_string(),
            hide_screenshot: "Ctrl+Alt+Shift+A".to_string(),
        }
    }
}

/// `[appearance]` section persisted in `<DataDir>/limes.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppearanceConfig {
    pub accent_color: String,
    pub font_family: String,
    pub font_size: String,
    pub chat_wallpaper: String,
    pub conv_wallpapers: BTreeMap<String, String>,
    pub wallpaper_opacity: u8,
    pub wallpaper_blur: u8,
    pub wallpaper_dark_dim: bool,
    pub empty_state_quote: String,
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            accent_color: "#d94826".to_string(),
            font_family: "system".to_string(),
            font_size: "standard".to_string(),
            chat_wallpaper: "none".to_string(),
            conv_wallpapers: BTreeMap::new(),
            wallpaper_opacity: 40,
            wallpaper_blur: 0,
            wallpaper_dark_dim: true,
            empty_state_quote: String::new(),
        }
    }
}

/// `[ocr]` section persisted in `<DataDir>/limes.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OcrSettingsConfig {
    pub enabled: bool,
    pub model_dir: String,
    pub det_model: String,
    pub cls_model: String,
    pub rec_model: String,
    pub dict_file: String,
    pub max_threads: usize,
    pub idle_unload_secs: u64,
}

impl Default for OcrSettingsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            model_dir: "assets/models/ocr".to_string(),
            det_model: "ch_PP-OCRv4_det_infer.onnx".to_string(),
            cls_model: "ch_ppocr_mobile_v2.0_cls_infer.onnx".to_string(),
            rec_model: "ch_PP-OCRv4_rec_infer.onnx".to_string(),
            dict_file: "ppocr_keys_v1.txt".to_string(),
            max_threads: 0,
            idle_unload_secs: 600,
        }
    }
}

/// `[profile]` section persisted in `<DataDir>/limes.toml` (synchronized across own devices).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileConfig {
    pub display_name: String,
    pub department: String,
    pub avatar_hash: Option<String>,
    pub status_text: String,
    pub offline_notice: String,
    pub profile_version: u64,
    pub updated_at_ms: u64,
}

/// `[update]` section persisted in `<DataDir>/limes.toml` (V1.1-A LAN P2P signed auto-update).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateSettingsConfig {
    /// Optional hex-encoded Ed25519 publisher public keys overriding the built-in trusted key
    /// (for intranet self-hosted release signing or development testing).
    pub trusted_publisher_pks: Vec<String>,
}

/// Access visibility scope for a local read-only Shared Cabinet (V1.1-B).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareVisibility {
    /// Visible to all non-blocked colleagues on the LAN.
    #[default]
    AllPeers,
    /// Visible only to explicitly selected colleagues and/or members of selected groups.
    SelectedTargets,
}

/// Single persisted read-only Shared Cabinet definition stored under `[share]` in `limes.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShareCabinetConfig {
    pub share_id: String,
    pub name: String,
    pub root_path: PathBuf,
    pub enabled: bool,
    pub visibility: ShareVisibility,
    pub allowed_user_ids: Vec<String>,
    pub allowed_group_ids: Vec<String>,
    /// Salted verification hash (`v1:<salt_hex>:<blake3_hex>`); plaintext passcode is NEVER stored.
    pub passcode_hash: Option<String>,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

/// `[share]` section persisted in `<DataDir>/limes.toml` (V1.1-B LAN read-only Shared Cabinet).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShareSettingsConfig {
    pub cabinets: Vec<ShareCabinetConfig>,
}

/// `[multi_device_file]` section persisted in `<DataDir>/limes.toml` (same-account multi-device
/// incoming file routing policy, converged via LWW `updated_at_ms`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MultiDeviceFileSettingsConfig {
    pub mode: MultiDeviceFileMode,
    /// Optional 32-byte hex-encoded `DeviceId`; `None` auto-elects the earliest desktop device.
    pub primary_device_id: Option<String>,
    /// Explicit per-device auto-receive overrides keyed by `device_id_hex`.
    pub per_device_auto_receive: BTreeMap<String, bool>,
    pub updated_at_ms: u64,
}

/// Root configuration stored in `<DataDir>/limes.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LimesConfig {
    pub profile: ProfileConfig,
    pub storage: StorageConfig,
    pub general: GeneralConfig,
    pub appearance: AppearanceConfig,
    pub notifications: NotificationsConfig,
    pub auto_reply: AutoReplySettings,
    pub privacy: PrivacyConfig,
    pub network: NetworkSettingsConfig,
    pub shortcuts: ShortcutsConfig,
    pub ocr: OcrSettingsConfig,
    pub update: UpdateSettingsConfig,
    pub share: ShareSettingsConfig,
    #[serde(default)]
    pub multi_device_file: MultiDeviceFileSettingsConfig,
}

impl LimesConfig {
    pub fn load_or_default(path: &Path) -> Result<Self, StorageError> {
        if !path.is_file() {
            return Ok(Self::default());
        }
        let raw = std::fs::read_to_string(path)?;
        let cfg: Self = toml::from_str(&raw)?;
        Ok(cfg)
    }

    pub fn save_atomic(&self, path: &Path) -> Result<(), StorageError> {
        let content = toml::to_string_pretty(self)?;
        atomic_write_bytes(path, content.as_bytes())
    }
}

/// Offline App Lock secret store (`<DataDir>/app_lock.toml`).
///
/// Stores ONLY Argon2id PHC verification hashes (never plaintext password/PIN or recovery code).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppLockRecord {
    pub password_hash: String,
    pub recovery_code_hash: String,
    pub updated_at: i64,
}

/// Configures a new App Lock password/PIN, returning the one-time 24-character recovery code
/// that the user must record offline.
pub fn setup_app_lock(path: &Path, password: &str) -> Result<Zeroizing<String>, StorageError> {
    if password.is_empty() {
        return Err(StorageError::InvalidArgument(
            "app lock password must not be empty",
        ));
    }
    let password_hash = hash_secret_argon2id(password)?;
    let recovery_code = generate_recovery_code();
    let recovery_code_hash = hash_recovery_code(&recovery_code)?;

    let record = AppLockRecord {
        password_hash,
        recovery_code_hash,
        updated_at: now_unix_ms(),
    };
    let toml_str = toml::to_string_pretty(&record)?;
    atomic_write_bytes(path, toml_str.as_bytes())?;
    Ok(recovery_code)
}

/// Returns `true` if App Lock is currently configured at `path`.
pub fn is_app_lock_enabled(path: &Path) -> bool {
    path.is_file()
}

fn load_app_lock(path: &Path) -> Result<AppLockRecord, StorageError> {
    if !path.is_file() {
        return Err(StorageError::AppLockNotConfigured);
    }
    let raw = std::fs::read_to_string(path)?;
    Ok(toml::from_str(&raw)?)
}

/// Verifies a plaintext password/PIN against the stored Argon2id PHC hash.
pub fn verify_app_lock_password(path: &Path, password: &str) -> Result<bool, StorageError> {
    let record = load_app_lock(path)?;
    Ok(verify_secret_argon2id(password, &record.password_hash)?)
}

/// Disables App Lock after verifying the current password.
pub fn disable_app_lock(path: &Path, current_password: &str) -> Result<bool, StorageError> {
    if !verify_app_lock_password(path, current_password)? {
        return Ok(false);
    }
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(err) => Err(StorageError::Io(err)),
    }
}

/// Resets App Lock using the one-time 24-character recovery code without touching chat history.
///
/// - Returns `Ok(None)` if the recovery code is invalid.
/// - If valid and `new_password` is `None`: removes App Lock and returns `Ok(Some(None))`.
/// - If valid and `new_password` is `Some(pw)`: sets the new password and rotates to a fresh
///   one-time recovery code, returning `Ok(Some(Some(new_recovery_code)))`.
pub fn reset_app_lock_with_recovery_code(
    path: &Path,
    recovery_code_input: &str,
    new_password: Option<&str>,
) -> Result<Option<Option<Zeroizing<String>>>, StorageError> {
    let record = load_app_lock(path)?;
    if !verify_recovery_code(recovery_code_input, &record.recovery_code_hash)? {
        return Ok(None);
    }

    match new_password {
        None => {
            match std::fs::remove_file(path) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(StorageError::Io(err)),
            }
            Ok(Some(None))
        }
        Some(pw) => {
            let new_code = setup_app_lock(path, pw)?;
            Ok(Some(Some(new_code)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_limes_toml_without_appearance_loads_defaults() {
        let legacy_toml = r#"
[general]
theme_mode = "dark"
send_mode = "ctrl_enter"

[network]
relay_enabled = false
"#;
        let parsed: LimesConfig = toml::from_str(legacy_toml).expect("parse legacy toml");
        assert_eq!(parsed.general.theme_mode, "dark");
        assert_eq!(parsed.general.send_mode, "ctrl_enter");
        assert!(!parsed.network.relay_enabled);
        assert_eq!(parsed.appearance, AppearanceConfig::default());
        assert_eq!(parsed.notifications.notify_style, "popup");
        assert_eq!(parsed.ocr, OcrSettingsConfig::default());
    }

    #[test]
    fn legacy_notifications_without_notify_style_defaults_to_popup() {
        let legacy_toml = r#"
[notifications]
desktop_notify = true
notify_sound = false
hide_preview = true
"#;
        let parsed: LimesConfig = toml::from_str(legacy_toml).expect("parse legacy notifications");
        assert!(parsed.notifications.desktop_notify);
        assert_eq!(parsed.notifications.notify_style, "popup");
        assert!(!parsed.notifications.notify_sound);
        assert!(parsed.notifications.hide_preview);
    }

    #[test]
    fn appearance_config_round_trips_with_conv_wallpapers() {
        let dir = std::env::temp_dir().join(format!("limes-cfg-test-{}", ulid::Ulid::new()));
        let layout = DataDirLayout::new(&dir);
        layout.ensure_dirs().expect("ensure dirs");
        assert!(layout.wallpapers_dir().is_dir());

        let mut cfg = LimesConfig::default();
        cfg.appearance.accent_color = "#0e9f6e".to_string();
        cfg.appearance.font_family = "yahei".to_string();
        cfg.appearance.font_size = "comfortable".to_string();
        cfg.appearance.chat_wallpaper = "preset:grid".to_string();
        cfg.appearance
            .conv_wallpapers
            .insert("dm:0001".to_string(), "image:abc.png".to_string());
        cfg.appearance.wallpaper_opacity = 55;
        cfg.appearance.wallpaper_blur = 6;
        cfg.appearance.wallpaper_dark_dim = false;
        cfg.appearance.empty_state_quote = "Stay calm and keep building.".to_string();

        cfg.save_atomic(&layout.config_path()).expect("save config");
        let reloaded = LimesConfig::load_or_default(&layout.config_path()).expect("reload config");
        assert_eq!(reloaded.appearance, cfg.appearance);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn profile_and_update_config_roundtrip_and_legacy_defaults() {
        let legacy_toml = "[general]\ntheme_mode = \"light\"\n";
        let legacy: LimesConfig = toml::from_str(legacy_toml).expect("parse legacy");
        assert_eq!(legacy.profile, ProfileConfig::default());
        assert_eq!(legacy.update, UpdateSettingsConfig::default());

        let base = if Path::new("D:\\").exists() {
            PathBuf::from("D:\\Cache\\limes\\test-tmp")
        } else {
            std::env::temp_dir()
        };
        let dir = base.join(format!("limes-cfg-prof-upd-{}", ulid::Ulid::new()));
        let layout = DataDirLayout::new(&dir);
        layout.ensure_dirs().expect("ensure dirs");
        assert!(layout.updates_dir().is_dir());

        let cfg = LimesConfig {
            profile: ProfileConfig {
                display_name: "林工".to_string(),
                department: "总图规划室".to_string(),
                avatar_hash: Some("a".repeat(64)),
                status_text: "评审中".to_string(),
                offline_notice: "外出踏勘".to_string(),
                profile_version: 5,
                updated_at_ms: 1_766_000_001_000,
            },
            update: UpdateSettingsConfig {
                trusted_publisher_pks: vec!["b".repeat(64)],
            },
            ..Default::default()
        };

        cfg.save_atomic(&layout.config_path()).expect("save config");
        let reloaded = LimesConfig::load_or_default(&layout.config_path()).expect("reload config");
        assert_eq!(reloaded.profile, cfg.profile);
        assert_eq!(reloaded.update, cfg.update);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn share_settings_roundtrip_and_legacy_defaults() {
        let legacy_toml = "[general]\ntheme_mode = \"light\"\n";
        let legacy: LimesConfig = toml::from_str(legacy_toml).expect("parse legacy");
        assert!(legacy.share.cabinets.is_empty());

        let base = if Path::new("D:\\").exists() {
            PathBuf::from("D:\\Cache\\limes\\test-tmp")
        } else {
            std::env::temp_dir()
        };
        let dir = base.join(format!("limes-cfg-share-{}", ulid::Ulid::new()));
        let layout = DataDirLayout::new(&dir);
        layout.ensure_dirs().expect("ensure dirs");

        let cfg = LimesConfig {
            share: ShareSettingsConfig {
                cabinets: vec![ShareCabinetConfig {
                    share_id: "01JSHARE000000000000000001".to_string(),
                    name: "项目图纸".to_string(),
                    root_path: dir.clone(),
                    enabled: true,
                    visibility: ShareVisibility::SelectedTargets,
                    allowed_user_ids: vec!["a".repeat(64)],
                    allowed_group_ids: vec!["grp-01".to_string()],
                    passcode_hash: Some(format!("v1:{}:{}", "1".repeat(32), "2".repeat(64))),
                    created_at_ms: 1_766_000_000_000,
                    updated_at_ms: 1_766_000_000_500,
                }],
            },
            ..Default::default()
        };

        cfg.save_atomic(&layout.config_path()).expect("save config");
        let reloaded = LimesConfig::load_or_default(&layout.config_path()).expect("reload config");
        assert_eq!(reloaded.share, cfg.share);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn multi_device_file_settings_roundtrip_and_legacy_toml_and_json_compat() {
        // Legacy TOML without `[multi_device_file]` loads defaults.
        let legacy_toml = "[general]\ntheme_mode = \"light\"\n";
        let from_toml: LimesConfig = toml::from_str(legacy_toml).expect("parse legacy toml");
        assert_eq!(
            from_toml.multi_device_file.mode,
            MultiDeviceFileMode::PrimaryDevice
        );
        assert!(from_toml.multi_device_file.primary_device_id.is_none());
        assert!(
            from_toml
                .multi_device_file
                .per_device_auto_receive
                .is_empty()
        );
        assert_eq!(from_toml.multi_device_file.updated_at_ms, 0);

        // Legacy JSON without `multi_device_file` loads defaults.
        let legacy_json = r#"{"general":{"theme_mode":"dark"},"network":{"relay_enabled":false}}"#;
        let from_json: LimesConfig = serde_json::from_str(legacy_json).expect("parse legacy json");
        assert_eq!(from_json.general.theme_mode, "dark");
        assert!(!from_json.network.relay_enabled);
        assert_eq!(
            from_json.multi_device_file,
            MultiDeviceFileSettingsConfig::default()
        );

        // Partial JSON with only `mode` defaults remaining fields.
        let partial_json = r#"{"multi_device_file":{"mode":"ask_all"}}"#;
        let partial: LimesConfig = serde_json::from_str(partial_json).expect("parse partial json");
        assert_eq!(partial.multi_device_file.mode, MultiDeviceFileMode::AskAll);
        assert!(partial.multi_device_file.primary_device_id.is_none());
        assert!(partial.multi_device_file.per_device_auto_receive.is_empty());
        assert_eq!(partial.multi_device_file.updated_at_ms, 0);

        // Round-trip via TOML file and JSON.
        let base = if Path::new("D:\\").exists() {
            PathBuf::from("D:\\Cache\\limes\\test-tmp")
        } else {
            std::env::temp_dir()
        };
        let dir = base.join(format!("limes-cfg-mdfile-{}", ulid::Ulid::new()));
        let layout = DataDirLayout::new(&dir);
        layout.ensure_dirs().expect("ensure dirs");

        let mut per_device = BTreeMap::new();
        per_device.insert("aa".repeat(32), true);
        per_device.insert("bb".repeat(32), false);

        let cfg = LimesConfig {
            multi_device_file: MultiDeviceFileSettingsConfig {
                mode: MultiDeviceFileMode::AskAll,
                primary_device_id: Some("cc".repeat(32)),
                per_device_auto_receive: per_device,
                updated_at_ms: 1_766_123_456_789,
            },
            ..Default::default()
        };

        cfg.save_atomic(&layout.config_path()).expect("save config");
        let reloaded = LimesConfig::load_or_default(&layout.config_path()).expect("reload config");
        assert_eq!(reloaded.multi_device_file, cfg.multi_device_file);

        let json_str = serde_json::to_string(&cfg).expect("serialize json");
        let from_roundtrip_json: LimesConfig =
            serde_json::from_str(&json_str).expect("deserialize json");
        assert_eq!(from_roundtrip_json.multi_device_file, cfg.multi_device_file);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
