//! Runtime configuration structures for [`crate::LimesCore`].

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

use lm_net::{
    DEFAULT_BEACON_INTERVAL, DEFAULT_BURST_DELAYS, DEFAULT_GOSSIP_INTERVAL,
    DEFAULT_GOSSIP_PEER_TIMEOUT, DEFAULT_PEER_OFFLINE_TIMEOUT, NicFilterConfig, RawIpv4Interface,
    RelayConfig, SimulatedSubnet,
};
use lm_proto::{
    AUTO_REPLY_COOLDOWN_SECS, DEFAULT_CHUNK_SIZE, DEFAULT_DISCOVERY_PORT, DEFAULT_QUIC_PORT,
    DeviceType, NUDGE_COOLDOWN_SECS, PAIRING_TTL_SECS, PresenceStatus, PublicKeyBytes,
};
use lm_storage::{
    DEFAULT_ANDROID_AUTO_ACCEPT_MAX_MB, DEFAULT_DESKTOP_AUTO_ACCEPT_MAX_MB,
    DEFAULT_DISK_FREE_RESERVE_MB,
};
use serde::{Deserialize, Serialize};

/// Configuration for away/busy automatic replies (`docs/02-protocol-and-relay-spec.md`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoReplyConfig {
    pub enabled: bool,
    pub message: String,
    /// Presence states that activate auto-reply (default: `Away`, `Busy`, `DoNotDisturb`).
    pub trigger_presences: Vec<PresenceStatus>,
    /// Per-colleague cooldown window preventing auto-reply floods (default: 600s).
    pub cooldown_secs: u64,
}

impl Default for AutoReplyConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            message: String::new(),
            trigger_presences: vec![
                PresenceStatus::Away,
                PresenceStatus::Busy,
                PresenceStatus::DoNotDisturb,
            ],
            cooldown_secs: AUTO_REPLY_COOLDOWN_SECS,
        }
    }
}

/// Receive-side disk space guard & desktop/Android large-file confirmation threshold policy.
#[derive(Debug, Clone)]
pub struct FileTransferPolicyConfig {
    /// Minimum free space that must remain on the target volume after receiving a file (default 512 MiB).
    pub disk_free_reserve_mb: u64,
    /// Desktop auto-accept threshold in MiB (default 200 MiB). Files above this require manual confirmation.
    pub desktop_auto_accept_max_mb: u64,
    /// When `true` on Desktop, bypasses `desktop_auto_accept_max_mb` and auto-accepts all files
    /// (still strictly enforcing the 512 MiB disk-space safety guard!).
    pub desktop_auto_accept_all: bool,
    /// Android auto-accept threshold in MiB (default 20 MiB). Larger files stay `pending_manual`.
    pub android_auto_accept_max_mb: u64,
    /// Optional exact byte-level threshold override (primarily for tests verifying threshold flows
    /// without allocating 200+ MiB files). `None` in production.
    pub auto_accept_max_bytes_override: Option<u64>,
    /// How long the receiver holds an open Stream `0x02` waiting for desktop user confirmation
    /// (`accept_pending_transfer` / `reject_pending_transfer`). Set `Duration::ZERO` on Android to
    /// immediately record `pending_manual` and return `TooLargeForAutoAccept`.
    pub manual_confirm_wait_timeout: Duration,
    /// Default outbound file transfer chunk size (default 1 MiB).
    pub chunk_size: u32,
    /// Optional synthetic available disk bytes override (tests ONLY, for deterministic `DiskFull`).
    pub override_available_disk_bytes: Option<u64>,
}

impl Default for FileTransferPolicyConfig {
    fn default() -> Self {
        Self {
            disk_free_reserve_mb: DEFAULT_DISK_FREE_RESERVE_MB,
            desktop_auto_accept_max_mb: DEFAULT_DESKTOP_AUTO_ACCEPT_MAX_MB,
            desktop_auto_accept_all: false,
            android_auto_accept_max_mb: DEFAULT_ANDROID_AUTO_ACCEPT_MAX_MB,
            auto_accept_max_bytes_override: None,
            manual_confirm_wait_timeout: Duration::from_secs(120),
            chunk_size: DEFAULT_CHUNK_SIZE,
            override_available_disk_bytes: None,
        }
    }
}

/// Complete startup configuration for [`crate::LimesCore`].
#[derive(Debug, Clone)]
pub struct CoreConfig {
    pub data_dir: PathBuf,
    pub display_name: String,
    pub department: String,
    pub device_name: String,
    pub device_type: DeviceType,
    /// Team isolation passphrase (`""` = zero-config open LAN; any non-empty string isolates both
    /// UDP discovery and QUIC Stream `0x01` handshakes via `BLAKE3("limes-net:" || network_id)`).
    pub network_id: String,
    pub bind_ip: Ipv4Addr,
    pub quic_port: u16,
    pub quic_auto_increment: bool,
    pub discovery_port: u16,
    pub nic_filter: NicFilterConfig,
    /// Optional fallback interfaces injected by Android when `getifaddrs()` returns empty/fails.
    pub fallback_nics: Vec<RawIpv4Interface>,
    pub simulated_subnets: Vec<SimulatedSubnet>,
    pub simulated_bind_ip: Option<Ipv4Addr>,
    pub extra_beacon_targets: Vec<SocketAddr>,
    pub static_peers: Vec<SocketAddr>,
    pub beacon_interval: Duration,
    pub gossip_interval: Duration,
    pub burst_delays: Vec<Duration>,
    pub peer_offline_timeout: Duration,
    pub gossip_peer_timeout: Duration,
    pub relay: RelayConfig,
    /// Whether this node accepts incoming office Nudges (default `true`).
    pub allow_nudge: bool,
    /// Whether read receipts are broadcast to peers when marking conversations read (default `true`).
    pub send_read_receipts: bool,
    /// Whether App Lock starts locked immediately on process startup when configured (default `true`).
    pub lock_on_startup: bool,
    /// Cooldown window enforced on BOTH sender and receiver for Nudges (default 15s).
    pub nudge_cooldown_secs: u64,
    pub auto_reply: AutoReplyConfig,
    pub file_policy: FileTransferPolicyConfig,
    pub outbox_sweep_interval: Duration,
    /// Validity window for generated one-time QR pairing codes (default 120s).
    pub pairing_ttl_secs: u64,
    /// Local timezone offset in minutes for `<YYYY-MM>` receive folder organization.
    pub tz_offset_minutes: i32,
    /// Running client SemVer string (defaults to `CARGO_PKG_VERSION`; overridable in tests).
    pub app_version: String,
    /// Optional trusted Ed25519 release publisher public keys overriding the built-in official key.
    pub trusted_release_pks: Vec<PublicKeyBytes>,
    /// Optional target platform override for tests (`None` = `current_target_platform()`).
    pub update_target_platform: Option<String>,
}

impl CoreConfig {
    /// Creates a production-ready Desktop configuration rooted at `data_dir`.
    pub fn desktop(
        data_dir: impl Into<PathBuf>,
        display_name: impl Into<String>,
        device_name: impl Into<String>,
    ) -> Self {
        Self {
            data_dir: data_dir.into(),
            display_name: display_name.into(),
            department: String::new(),
            device_name: device_name.into(),
            device_type: DeviceType::Desktop,
            network_id: String::new(),
            bind_ip: Ipv4Addr::UNSPECIFIED,
            quic_port: DEFAULT_QUIC_PORT,
            quic_auto_increment: true,
            discovery_port: DEFAULT_DISCOVERY_PORT,
            nic_filter: NicFilterConfig::default(),
            fallback_nics: Vec::new(),
            simulated_subnets: Vec::new(),
            simulated_bind_ip: None,
            extra_beacon_targets: Vec::new(),
            static_peers: Vec::new(),
            beacon_interval: DEFAULT_BEACON_INTERVAL,
            gossip_interval: DEFAULT_GOSSIP_INTERVAL,
            burst_delays: DEFAULT_BURST_DELAYS.to_vec(),
            peer_offline_timeout: DEFAULT_PEER_OFFLINE_TIMEOUT,
            gossip_peer_timeout: DEFAULT_GOSSIP_PEER_TIMEOUT,
            relay: RelayConfig::default(),
            allow_nudge: true,
            send_read_receipts: true,
            lock_on_startup: true,
            nudge_cooldown_secs: NUDGE_COOLDOWN_SECS,
            auto_reply: AutoReplyConfig::default(),
            file_policy: FileTransferPolicyConfig::default(),
            outbox_sweep_interval: Duration::from_secs(2),
            pairing_ttl_secs: PAIRING_TTL_SECS,
            tz_offset_minutes: 0,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            trusted_release_pks: Vec::new(),
            update_target_platform: None,
        }
    }

    /// Creates a mobile Android configuration (disables relay by default, 20 MiB auto-accept cap,
    /// immediate `pending_manual` metadata card mode for oversized files).
    pub fn android(
        data_dir: impl Into<PathBuf>,
        display_name: impl Into<String>,
        device_name: impl Into<String>,
    ) -> Self {
        let mut cfg = Self::desktop(data_dir, display_name, device_name);
        cfg.device_type = DeviceType::Android;
        cfg.relay.enabled = false;
        cfg.file_policy.manual_confirm_wait_timeout = Duration::ZERO;
        cfg
    }
}
