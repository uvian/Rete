//! [`LimesCore`]: Headless application engine orchestrating `lm-crypto`, `lm-storage`, and `lm-net`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use lm_crypto::{
    derive_network_hash, generate_pairing_secret, verify_device_cert, verify_release_package_file,
};
use lm_net::{
    DirectNetNode, DiscoveryConfig, DiscoveryEvent, FileOfferDecision, FileReceiveConfig,
    FileSendResult, LocalControlProfile, NetError, NetEvent, NetNodeConfig, NicSnapshot, PeerRoute,
    RawIpv4Interface, RelayStats, Route, RouteEvent, SendFileRequest,
};
use lm_proto::{
    CAP_ALLOW_RELAY, CAP_COLLAB_CARDS, CAP_DEFAULT_ANDROID, CAP_DEFAULT_DESKTOP,
    CAP_INTERACTIVE_RAFFLE, CAP_NUDGE, CAP_ON_DEMAND_FILE_PULL, CAP_PRIMARY_DEVICE, CAP_REACTIONS,
    CAP_SHARE_ACTIVE, CAP_SHARE_CABINET, CAP_SIGNED_UPDATE, CAP_UPDATE_SEEDER, CardAction,
    CardActionKind, ChatMessage, ClipboardPayload, ClipboardSync, ClockSourceKind, ControlFrame,
    DEFAULT_CHUNK_SIZE, DeliveryAck, DeviceCert, DeviceId, DeviceRevocation, DeviceType,
    EphemeralFrame, FilePullRequest, FilePullResponse, FileRejectReason, FileTransferClaimSync,
    FileTransferMetaItem, GroupAnnouncement, GroupMetaSync, MAX_MULTI_DEVICE_POLICY_ENTRIES,
    MAX_NUDGE_MESSAGE_CHARS, MAX_POLL_OPTIONS, MAX_RAFFLE_PARTICIPANTS, MAX_REACTION_EMOJI_BYTES,
    MAX_SHARE_CABINETS_PER_NODE, MessageKind, MessageReaction, MessageRecall, MultiDeviceFileMode,
    NudgeAck, NudgeFrame, PROTO_VERSION, PairingQrPayload, PairingRequest, PairingResponse,
    PresenceStatus, ProfileRequest, ProfileSync, PublicKeyBytes, RaffleAction, RaffleActionKind,
    ReadReceipt, ReleaseManifest, SYNC_OVERLAP_WINDOW_MS, ShareListRequest, ShareListResponse,
    ShareMetaRequest, ShareMetaResponse, SharePullRequest, ShareSearchRequest, ShareSearchResponse,
    SyncRequest, SyncScope, TypingIndicator, UpdateAnnounce, UpdatePackageRequest, UpdateQuery,
    UserId, has_capability,
};
use lm_storage::{
    ConversationRecord, ConversationType, DeliveryOutboxRecord, DeviceRecord, FileTransferRecord,
    GroupMemberRecord, GroupReadStatus, GroupRecord, GroupRole, MessageReactionRecord,
    MessageRecord, MessageStatus, MessageType, MultiDeviceFileSettingsConfig, PeerRecord,
    ReadReceiptRecord, SHARE_CABINET_CONV_ID, ShareCabinetConfig, Storage, StorageError,
    TransferDirection, TransferState, disable_app_lock as storage_disable_app_lock,
    is_app_lock_enabled as storage_is_app_lock_enabled,
    reset_app_lock_with_recovery_code as storage_reset_app_lock,
    setup_app_lock as storage_setup_app_lock, verify_app_lock_password as storage_verify_app_lock,
};
use tokio::sync::{broadcast, mpsc, watch};
use tracing::{debug, info, warn};
use zeroize::Zeroizing;

use crate::clock::{
    CLOCK_PROBE_SAMPLES, CLOCK_PROBE_TIMEOUT_MS, ClockPeerInput, ClockProbeReport, ClockSample,
    LocalClockAuthority, MAX_ACCEPTABLE_RTT_MS, PeerClockMeasurement, aggregate_peer_samples,
    compute_ntp_sample, evaluate_clock_consensus,
};
use crate::config::{AutoReplyConfig, CoreConfig};
use crate::error::CoreError;
use crate::events::{
    AppLockResetResult, AppLockStatus, BroadcastRecipientOutcome, BroadcastReport, BroadcastStatus,
    CoreEvent, FolderSendReport, QueuedTransferInfo, SendMessageReport, SyncReport,
};
use crate::handlers::{
    CoreControlHandler, CoreEphemeralHandler, CoreFileOfferPolicy, CoreHandshakePolicy,
    CorePairingHandler, is_peer_allowed_for_cabinet,
};
use crate::identity::{
    CoreIdentity, SELF_CONV_ID, dm_conv_id, group_conv_id, hex_to_id, id_to_hex, now_unix_ms,
};
use crate::raffle::{
    BlindBoxRevealMode, RaffleCardExtra, RaffleCardMode, RaffleSubMode, compute_blind_box_commit,
    compute_blind_box_deck, merge_raffle_action_into_extra, next_unclaimed_blind_box_slot,
    sanitize_blind_box_pool, select_canonical_signup_participants,
};
use crate::share::{
    LocalShareCabinetRuntime, LocalShareCabinetSnapshot, PasscodeUpdate, RemoteShareCabinetInfo,
    ShareBatchPullItemResult, ShareManagerState, SharePullStartResult, UpsertShareCabinetInput,
    hash_share_passcode, humanize_share_error, sanitize_share_rel_path, scan_cabinet_stats_sync,
    validate_cabinet_input,
};
use crate::state::{
    AckNoticeExtra, ActivePairingSession, CardWireEnvelope, LocalProfileState, MAX_STICKER_BYTES,
    PollCardExtra, PollMode, PollOptionItem, QueuedSendJob, SharedCoreState, StickerExtra,
    StickerWireEnvelope, build_file_transfer_meta_item, detect_avatar_mime, device_type_to_kind,
    encode_base64, is_device_auto_receive_enabled, is_system_transfer_msg_id,
    merge_card_action_into_extra, normalize_multi_device_policy,
    push_file_transfer_claim_to_own_devices, push_file_transfer_meta_to_own_devices,
    push_file_transfer_meta_to_own_devices_except, push_multi_device_file_policy_to_device,
    push_multi_device_file_policy_to_own_devices,
};
use crate::update::{
    ActiveUpdateDownload, UpdateDownloadPhase, UpdateManagerState, UpdateStatusSnapshot,
    VerifiedLocalRelease, download_paths_for_manifest, load_persisted_verified_releases_sync,
    stage_verified_release_sync, write_verified_manifest_alongside,
};

const OUTBOX_MAX_BACKOFF_MS: i64 = 30_000;
const SYNC_PAGE_LIMIT: u32 = 200;
const MAX_AVATAR_BYTES: usize = 512 * 1024;
/// Tolerate modest clock skew between offline devices during the client-side pre-check; the
/// desktop host's `CorePairingHandler` enforces the strict 120s authoritative expiry.
const PAIRING_CLIENT_CLOCK_SKEW_MS: u64 = 10 * 60 * 1000;

/// Unified headless core engine for Desktop, Android FFI, and `cli-node`.
pub struct LimesCore {
    state: Arc<SharedCoreState>,
    shutdown_tx: watch::Sender<bool>,
    net_event_task: Option<tokio::task::JoinHandle<()>>,
    outbox_task: Option<tokio::task::JoinHandle<()>>,
    send_queue_task: Option<tokio::task::JoinHandle<()>>,
}

/// Scope for bulk-clearing ended file transfer history records.
///
/// Only terminal records are ever deleted; in-progress tasks are always preserved and local
/// files on disk are never touched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferCleanupScope {
    Done,
    FailedAndCanceled,
    AllEnded,
}

impl TransferCleanupScope {
    pub fn target_states(self) -> Vec<TransferState> {
        match self {
            Self::Done => vec![TransferState::Done],
            Self::FailedAndCanceled => vec![TransferState::Failed, TransferState::Canceled],
            Self::AllEnded => vec![
                TransferState::Done,
                TransferState::Failed,
                TransferState::Canceled,
            ],
        }
    }
}

impl LimesCore {
    /// Initializes storage, loads/creates dual-tier identity, starts `lm-net` (`DirectNetNode`),
    /// and launches background event, outbox, and streaming folder-send queue workers.
    pub async fn start(config: CoreConfig) -> Result<Self, CoreError> {
        let storage = Storage::open(&config.data_dir)?;
        let identity = CoreIdentity::load_or_create(
            &storage.layout().identity_key_path(),
            &config.display_name,
            &config.department,
            &config.device_name,
            config.device_type,
        )?;

        let now_ms = now_unix_ms() as i64;
        let local_uid = identity.user_id();
        let local_did = identity.device_id();
        let local_uid_hex = id_to_hex(&local_uid);
        let local_did_hex = id_to_hex(&local_did);

        // Load existing self profile from SQLite (preserving previous status_text / offline_notice / profile_version).
        let existing_self = storage.get_peer(local_uid_hex.clone()).await?;
        let profile_state = match existing_self {
            Some(p) => LocalProfileState {
                display_name: if p.display_name.is_empty() {
                    identity.display_name().to_string()
                } else {
                    p.display_name
                },
                department: if p.department.is_empty() {
                    identity.department().to_string()
                } else {
                    p.department
                },
                avatar_hash: p.avatar_hash.as_deref().and_then(|h| hex_to_id(h).ok()),
                presence: PresenceStatus::Online,
                status_text: p.status_text,
                offline_notice: p.offline_notice,
                profile_version: p.profile_version.max(1) as u64,
                updated_at_ms: p.updated_at.max(1) as u64,
            },
            None => {
                let initial = LocalProfileState {
                    display_name: identity.display_name().to_string(),
                    department: identity.department().to_string(),
                    avatar_hash: None,
                    presence: PresenceStatus::Online,
                    status_text: String::new(),
                    offline_notice: String::new(),
                    profile_version: 1,
                    updated_at_ms: now_ms.max(1) as u64,
                };
                storage
                    .upsert_peer(PeerRecord {
                        user_id: local_uid_hex.clone(),
                        display_name: initial.display_name.clone(),
                        department: initial.department.clone(),
                        avatar_hash: None,
                        remark: String::new(),
                        status_text: String::new(),
                        offline_notice: String::new(),
                        profile_version: 1,
                        is_blocked: false,
                        is_self: true,
                        updated_at: now_ms,
                    })
                    .await?;
                initial
            }
        };

        // Ensure own device record is present in `devices`.
        let cert = identity.device_cert();
        storage
            .upsert_device(DeviceRecord {
                device_id: local_did_hex,
                user_id: local_uid_hex,
                device_name: identity.device_name().to_string(),
                device_type: device_type_to_kind(identity.device_type()),
                pub_key: cert.dev_pk.to_vec(),
                dh_pub_key: cert.dev_dh_pk.to_vec(),
                cert_sig: cert.signature.to_vec(),
                issued_at: cert.issued_at as i64,
                is_revoked: false,
                last_seen_at: now_ms,
            })
            .await?;

        // Warm in-memory blocklist & device revocation caches from SQLite.
        let mut blocked_set = HashSet::new();
        for uid_hex in storage.list_blocked_peer_ids().await? {
            if let Ok(uid) = hex_to_id(&uid_hex) {
                blocked_set.insert(uid);
            }
        }
        let mut revoked_set = HashSet::new();
        for did_hex in storage.list_revoked_device_ids().await? {
            if let Ok(did) = hex_to_id(&did_hex) {
                revoked_set.insert(did);
            }
        }

        let network_hash = derive_network_hash(&config.network_id);
        let app_lock_enabled = storage_is_app_lock_enabled(&storage.layout().app_lock_path());

        let (events_tx, _) = broadcast::channel(512);
        let (outbox_wake_tx, outbox_wake_rx) = mpsc::channel::<Option<UserId>>(64);
        let (send_queue_tx, send_queue_rx) = mpsc::channel::<QueuedSendJob>(256);

        let dev_kp = identity.device_keypair();
        let initial_device_type = identity.device_type();
        let initial_device_name = identity.device_name().to_string();

        let mut update_mgr = UpdateManagerState::new(
            config.app_version.clone(),
            config.update_target_platform.clone(),
            &config.trusted_release_pks,
        );
        let updates_dir = storage.layout().updates_dir();
        let cur_ver_for_scan = update_mgr.current_version.clone();
        let plat_for_scan = update_mgr.target_platform.clone();
        let pks_for_scan = update_mgr.trusted_publisher_pks.clone();
        if let Ok((persisted_shared, persisted_ready)) = tokio::task::spawn_blocking(move || {
            load_persisted_verified_releases_sync(
                &updates_dir,
                &cur_ver_for_scan,
                &plat_for_scan,
                &pks_for_scan,
            )
        })
        .await
        {
            update_mgr.shared_release = persisted_shared;
            if let Some(ready) = persisted_ready {
                update_mgr.available_update = Some(ready.manifest.clone());
                update_mgr.ready_to_install = Some(ready);
                update_mgr.download_phase = UpdateDownloadPhase::ReadyToInstall;
            }
        }
        let has_initial_shared_release = update_mgr.shared_release.is_some();

        let limes_cfg = storage.load_config()?;
        let initial_multi_device_policy =
            normalize_multi_device_policy(&limes_cfg.multi_device_file, &local_uid, |_, did| {
                revoked_set.contains(did)
            });
        let share_mgr = ShareManagerState::from_configs(limes_cfg.share.cabinets.clone());
        let has_initial_active_share = share_mgr.has_any_active_cabinet();

        let state = Arc::new(SharedCoreState {
            auto_reply_cfg: RwLock::new(config.auto_reply.clone()),
            file_policy: RwLock::new(config.file_policy.clone()),
            multi_device_file_policy: RwLock::new(initial_multi_device_policy),
            effective_primary_device: RwLock::new(None),
            claimed_transfers: Mutex::new(HashMap::new()),
            max_sort_ts_by_conv: Mutex::new(HashMap::new()),
            allow_nudge: AtomicBool::new(config.allow_nudge),
            send_read_receipts: AtomicBool::new(config.send_read_receipts),
            network_id: RwLock::new(config.network_id.clone()),
            network_hash: RwLock::new(network_hash),
            config: config.clone(),
            storage: storage.clone(),
            identity: RwLock::new(identity),
            profile: RwLock::new(profile_state.clone()),
            blocked_users: RwLock::new(blocked_set),
            revoked_devices: RwLock::new(revoked_set),
            pending_revocations: RwLock::new(HashSet::new()),
            device_to_user: RwLock::new(HashMap::new()),
            verified_device_to_user: RwLock::new(HashMap::new()),
            peer_user_pks: RwLock::new(HashMap::new()),
            group_meta_cache: RwLock::new(HashMap::new()),
            active_pairing: Mutex::new(None),
            nudge_sent_cooldown: Mutex::new(HashMap::new()),
            nudge_recv_cooldown: Mutex::new(HashMap::new()),
            auto_reply_cooldown: Mutex::new(HashMap::new()),
            pending_transfers: Mutex::new(HashMap::new()),
            authorized_pulls: Mutex::new(HashMap::new()),
            active_transfer_stops: Mutex::new(HashMap::new()),
            canceled_transfers: Mutex::new(HashSet::new()),
            raffle_lock: tokio::sync::Mutex::new(()),
            update_manager: Mutex::new(update_mgr),
            share_manager: Mutex::new(share_mgr),
            clock_authority: RwLock::new(LocalClockAuthority::new_for_device(initial_device_type)),
            app_locked: AtomicBool::new(app_lock_enabled && config.lock_on_startup),
            events_tx,
            outbox_wake_tx,
            send_queue_tx,
            net: RwLock::new(None),
        });
        state.register_verified_device_user(local_did, local_uid);
        let initial_effective_primary = state.resolve_effective_primary_device().await;
        if let Ok(mut guard) = state.effective_primary_device.write() {
            *guard = initial_effective_primary;
        }
        let is_initial_primary = initial_effective_primary == Some(local_did);

        // Compute capability flags.
        let mut capability_flags = match initial_device_type {
            DeviceType::Desktop => CAP_DEFAULT_DESKTOP,
            DeviceType::Android => CAP_DEFAULT_ANDROID,
        };
        if !config.relay.enabled {
            capability_flags &= !CAP_ALLOW_RELAY;
        }
        if !config.allow_nudge {
            capability_flags &= !CAP_NUDGE;
        }
        if has_initial_shared_release {
            capability_flags |= CAP_UPDATE_SEEDER;
        }
        if has_initial_active_share {
            capability_flags |= CAP_SHARE_ACTIVE;
        }
        if is_initial_primary {
            capability_flags |= CAP_PRIMARY_DEVICE;
        }

        // Build `lm-net` configuration wired to `lm-core` handlers & policies.
        let mut discovery_cfg = DiscoveryConfig::new(
            local_uid,
            profile_state.display_name.clone(),
            initial_device_name,
            config.quic_port,
            network_hash,
        );
        discovery_cfg.app_version = config.app_version.clone();
        discovery_cfg.department = profile_state.department.clone();
        discovery_cfg.device_type = initial_device_type;
        discovery_cfg.presence = profile_state.presence;
        discovery_cfg.status_text = profile_state.status_text.clone();
        discovery_cfg.profile_version = profile_state.profile_version;
        discovery_cfg.discovery_port = config.discovery_port;
        discovery_cfg.capability_flags = capability_flags;
        discovery_cfg.nic_filter = config.nic_filter.clone();
        discovery_cfg.fallback_nics = config.fallback_nics.clone();
        discovery_cfg.simulated_subnets = config.simulated_subnets.clone();
        discovery_cfg.simulated_bind_ip = config.simulated_bind_ip;
        discovery_cfg.extra_beacon_targets = config.extra_beacon_targets.clone();
        discovery_cfg.static_peers = config.static_peers.clone();
        discovery_cfg.beacon_interval = config.beacon_interval;
        discovery_cfg.gossip_interval = config.gossip_interval;
        discovery_cfg.burst_delays = config.burst_delays.clone();
        discovery_cfg.peer_offline_timeout = config.peer_offline_timeout;
        discovery_cfg.gossip_peer_timeout = config.gossip_peer_timeout;

        let local_control_profile = LocalControlProfile {
            app_version: config.app_version.clone(),
            network_hash,
            device_cert: cert,
            capability_flags,
            presence: profile_state.presence,
            profile_version: profile_state.profile_version,
        };

        let recv_root = storage
            .layout()
            .recv_files_dir(limes_cfg.storage.recv_dir.as_deref());
        let mut file_receive_cfg = FileReceiveConfig::new(recv_root)
            .with_storage(storage)
            .with_offer_policy(Arc::new(CoreFileOfferPolicy::new(Arc::clone(&state))));
        file_receive_cfg.disk_free_reserve_mb = config.file_policy.disk_free_reserve_mb;
        file_receive_cfg.tz_offset_minutes = config.tz_offset_minutes;
        file_receive_cfg.override_available_disk_bytes =
            config.file_policy.override_available_disk_bytes;

        let mut net_cfg =
            NetNodeConfig::new(discovery_cfg, local_control_profile, file_receive_cfg);
        net_cfg.bind_ip = config.bind_ip;
        net_cfg.quic_port = config.quic_port;
        net_cfg.quic_auto_increment = config.quic_auto_increment;
        net_cfg.relay = config.relay.clone();
        net_cfg.handshake_policy = Arc::new(CoreHandshakePolicy::new(Arc::clone(&state)));
        net_cfg.control_handler = Some(Arc::new(CoreControlHandler::new(Arc::clone(&state))));
        net_cfg.ephemeral_handler = Some(Arc::new(CoreEphemeralHandler::new(Arc::clone(&state))));
        net_cfg.pairing_handler = Some(Arc::new(CorePairingHandler::new(Arc::clone(&state))));

        let net_node = Arc::new(DirectNetNode::start(dev_kp, net_cfg).await?);
        if let Ok(mut guard) = state.net.write() {
            *guard = Some(Arc::clone(&net_node));
        }
        let _ = state.refresh_primary_device_flag().await;

        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let net_event_task = spawn_net_event_bridge(
            Arc::clone(&state),
            Arc::clone(&net_node),
            shutdown_rx.clone(),
        );
        let outbox_task = spawn_outbox_worker(
            Arc::clone(&state),
            outbox_wake_rx,
            config.outbox_sweep_interval,
            shutdown_rx.clone(),
        );
        let send_queue_task =
            spawn_send_queue_worker(Arc::clone(&state), send_queue_rx, shutdown_rx);

        // Warm cached file counts/sizes for persisted Shared Cabinets off the async runtime.
        if !limes_cfg.share.cabinets.is_empty() {
            let st_stats = Arc::clone(&state);
            tokio::spawn(async move {
                refresh_all_local_share_stats(&st_stats).await;
            });
        }

        info!(
            quic = %net_node.quic_addr(),
            discovery = %net_node.discovery_addr(),
            app_lock_enabled,
            "LimesCore started"
        );

        Ok(Self {
            state,
            shutdown_tx,
            net_event_task: Some(net_event_task),
            outbox_task: Some(outbox_task),
            send_queue_task: Some(send_queue_task),
        })
    }

    // -----------------------------------------------------------------------
    // Accessors & Runtime Status
    // -----------------------------------------------------------------------

    pub fn subscribe(&self) -> broadcast::Receiver<CoreEvent> {
        self.state.events_tx.subscribe()
    }

    pub fn storage(&self) -> &Storage {
        &self.state.storage
    }

    pub fn net(&self) -> Result<Arc<DirectNetNode>, CoreError> {
        self.state.net()
    }

    pub fn user_id(&self) -> UserId {
        self.state.local_user_id()
    }

    pub fn user_pk(&self) -> PublicKeyBytes {
        self.state
            .identity
            .read()
            .map(|id| id.user_pk())
            .unwrap_or([0u8; 32])
    }

    pub fn device_id(&self) -> DeviceId {
        self.state.local_device_id()
    }

    pub fn device_cert(&self) -> DeviceCert {
        self.state.local_device_cert()
    }

    pub fn has_master_user_key(&self) -> bool {
        self.state
            .identity
            .read()
            .map(|id| id.has_master_user_key())
            .unwrap_or(false)
    }

    pub fn quic_addr(&self) -> SocketAddr {
        self.state
            .net()
            .map(|n| n.quic_addr())
            .unwrap_or_else(|_| SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0))
    }

    pub fn discovery_addr(&self) -> SocketAddr {
        self.state
            .net()
            .map(|n| n.discovery_addr())
            .unwrap_or_else(|_| SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0))
    }

    pub fn simulated_subnet_addrs(&self) -> Vec<(String, (Ipv4Addr, Ipv4Addr), SocketAddr)> {
        self.state
            .net()
            .map(|n| n.simulated_subnet_addrs().to_vec())
            .unwrap_or_default()
    }

    pub fn nic_snapshot(&self) -> NicSnapshot {
        self.state
            .net()
            .map(|n| n.nic_snapshot())
            .unwrap_or(NicSnapshot {
                nics: Vec::new(),
                is_bridge: false,
            })
    }

    pub fn relay_stats(&self) -> Result<RelayStats, CoreError> {
        Ok(self.state.net()?.relay_stats())
    }

    pub fn is_relay_enabled(&self) -> bool {
        self.state
            .net()
            .map(|n| n.is_relay_enabled())
            .unwrap_or(false)
    }

    pub fn set_relay_enabled(&self, enabled: bool) {
        if let Ok(net) = self.state.net() {
            net.set_relay_enabled(enabled);
        }
    }

    pub fn relay_bytes_per_sec(&self) -> u64 {
        self.state
            .net()
            .map(|n| n.relay_bytes_per_sec())
            .unwrap_or(0)
    }

    pub fn local_profile(&self) -> (String, String, String, String, PresenceStatus) {
        let p = self.state.local_profile_snapshot();
        (
            p.display_name,
            p.department,
            p.status_text,
            p.offline_notice,
            p.presence,
        )
    }

    pub fn local_avatar_hash(&self) -> Option<String> {
        self.state
            .local_profile_snapshot()
            .avatar_hash
            .map(|h| id_to_hex(&h))
    }

    pub fn device_name(&self) -> String {
        self.state
            .identity
            .read()
            .map(|id| id.device_name().to_string())
            .unwrap_or_default()
    }

    pub fn routes(&self) -> Vec<PeerRoute> {
        self.state.net().map(|n| n.routes()).unwrap_or_default()
    }

    pub fn online_devices_for_user(&self, user_id: UserId) -> Vec<DeviceId> {
        self.state.online_devices_for_user(&user_id)
    }

    pub fn trigger_discovery_burst(&self) {
        if let Ok(net) = self.state.net() {
            net.trigger_discovery_burst();
        }
    }

    pub fn trigger_gossip(&self) {
        if let Ok(net) = self.state.net() {
            net.trigger_gossip();
        }
    }

    pub fn notify_network_change(&self) {
        if let Ok(net) = self.state.net() {
            net.notify_network_change();
        }
    }

    /// Injects fallback active LAN IPv4 interfaces (e.g., from Android `ConnectivityManager`)
    /// used only when OS `getifaddrs()` returns empty or is blocked, then triggers network heal.
    pub fn set_fallback_nics(&self, nics: Vec<RawIpv4Interface>) {
        if let Ok(net) = self.state.net() {
            net.set_fallback_nics(nics);
        }
    }

    /// Connects to a colleague directly by `ip:port` over QUIC mTLS + Stream `0x01`, verifies their
    /// `DeviceCert`, registers a `Direct(addr)` route, persists peer/device records, and pulls profile.
    pub async fn add_manual_peer(&self, addr: SocketAddr) -> Result<PeerRoute, CoreError> {
        let net = self.state.net()?;
        let info = net.probe_and_register_peer(addr).await?;
        if self.state.is_user_blocked(&info.peer_user_id)
            || self
                .state
                .is_device_revoked_for_user(&info.peer_user_id, &info.peer_device_id)
        {
            net.evict_peer(&info.peer_device_id).await;
            return Err(CoreError::PeerBlocked);
        }
        let now_ms = now_unix_ms() as i64;
        self.state
            .record_verified_peer_cert(&info.peer_cert, None, now_ms)
            .await?;
        let _ = pull_peer_profile_inner(&self.state, info.peer_device_id, true).await;
        if let Some(route) = net.resolve_route(&info.peer_device_id) {
            return Ok(route);
        }
        Ok(PeerRoute {
            user_id: info.peer_user_id,
            device_id: info.peer_device_id,
            dev_pk: info.peer_cert.dev_pk,
            display_name: info.peer_cert.device_name.clone(),
            device_name: info.peer_cert.device_name,
            device_type: info.peer_cert.device_type,
            presence: info.presence,
            route: Route::Direct(addr),
            backup_bridges: Vec::new(),
        })
    }

    pub fn notify_system_wake(&self) {
        if let Ok(net) = self.state.net() {
            net.notify_system_wake();
        }
    }

    // -----------------------------------------------------------------------
    // 1. One-Time QR Pairing (Stream 0x05, DeviceCert-only) & Device Revocation
    // -----------------------------------------------------------------------

    /// Generates a short-lived one-time `PairingQrPayload` (120s TTL) on the primary desktop device.
    ///
    /// Pairing issues ONLY a signed `DeviceCert` and basic profile metadata—never `user_sk`.
    pub async fn create_pairing_qr(&self) -> Result<PairingQrPayload, CoreError> {
        if !self.has_master_user_key() {
            return Err(CoreError::NotPrimaryDevice);
        }

        let net = self.state.net()?;
        let quic_addr = net.quic_addr();
        let port = quic_addr.port();

        let mut direct_addrs = Vec::new();
        for nic in net.nic_snapshot().nics {
            let addr = SocketAddr::new(IpAddr::V4(nic.ip), port).to_string();
            if !direct_addrs.contains(&addr) {
                direct_addrs.push(addr);
            }
        }
        if direct_addrs.is_empty() {
            let fallback_ip = match quic_addr.ip() {
                IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
                other => other,
            };
            direct_addrs.push(SocketAddr::new(fallback_ip, port).to_string());
        }

        // Attach currently known online dual-homed bridges so cross-subnet Android devices can
        // immediately reach Stream 0x05 via Stream 0x03 E2EE relay even before gossip converges.
        let mut bridge_addrs = Vec::new();
        for peer in net.peers() {
            if peer.is_bridge {
                let s = peer.quic_addr.to_string();
                if !bridge_addrs.contains(&s) {
                    bridge_addrs.push(s);
                }
            }
        }

        let pairing_secret = generate_pairing_secret();
        let expires_at_ms =
            now_unix_ms().saturating_add(self.state.config.pairing_ttl_secs.saturating_mul(1000));

        {
            let mut guard = match self.state.active_pairing.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            *guard = Some(ActivePairingSession {
                pairing_secret: pairing_secret.clone(),
                expires_at_ms,
            });
        }

        let (user_id, device_id, dev_pk) = {
            let id = self
                .state
                .identity
                .read()
                .map_err(|_| CoreError::ShuttingDown)?;
            (id.user_id(), id.device_id(), id.device_cert().dev_pk)
        };

        Ok(PairingQrPayload {
            proto_version: PROTO_VERSION,
            user_id,
            device_id,
            dev_pk,
            direct_addrs,
            bridge_addrs,
            pairing_secret: *pairing_secret,
            expires_at_ms,
        })
    }

    /// Cancels and zeroizes any active unconsumed pairing QR secret.
    pub fn cancel_pairing_qr(&self) {
        if let Ok(mut guard) = self.state.active_pairing.lock() {
            *guard = None;
        }
    }

    /// Scans and executes Stream `0x05` one-time QR pairing from a joining device (Android/Secondary),
    /// adopting ONLY the issued `DeviceCert` + `user_pk` (never holding `user_sk`), updating local
    /// persistence and live network identity, and triggering an immediate same-account history sync.
    pub async fn pair_with_qr(&self, qr: &PairingQrPayload) -> Result<PairingResponse, CoreError> {
        let old_uid = self.user_id();
        let local_did = self.device_id();
        if qr.device_id == local_did {
            return Err(CoreError::PairingRejected(
                "不能绑定本机生成的配对码".to_string(),
            ));
        }
        if qr.user_id == old_uid {
            return Err(CoreError::PairingRejected(
                "本机已属于该账号，无需重复绑定".to_string(),
            ));
        }
        if self.has_master_user_key() {
            let local_did_hex = id_to_hex(&local_did);
            let devices = self
                .state
                .storage
                .list_devices_for_user(id_to_hex(&old_uid))
                .await?;
            if devices
                .iter()
                .any(|d| d.device_id != local_did_hex && !d.is_revoked)
            {
                return Err(CoreError::PairingRejected(
                    "当前主设备名下已绑定其他设备，请先移除下属设备后再加入其他账号".to_string(),
                ));
            }
        }

        if now_unix_ms()
            > qr.expires_at_ms
                .saturating_add(PAIRING_CLIENT_CLOCK_SKEW_MS)
        {
            return Err(CoreError::PairingExpired);
        }

        let request = {
            let id = self
                .state
                .identity
                .read()
                .map_err(|_| CoreError::ShuttingDown)?;
            PairingRequest {
                dev_pk: id.device_keypair().public_key(),
                dev_dh_pk: id.device_keypair().dh_public_key(),
                device_name: id.device_name().to_string(),
                device_type: id.device_type(),
            }
        };

        let direct_addrs: Vec<SocketAddr> = qr
            .direct_addrs
            .iter()
            .filter_map(|s| s.parse().ok())
            .collect();
        let bridge_addrs: Vec<SocketAddr> = qr
            .bridge_addrs
            .iter()
            .filter_map(|s| s.parse().ok())
            .collect();

        let net = self.state.net()?;
        let response = net
            .run_pairing_to_peer(
                qr.device_id,
                qr.dev_pk,
                &direct_addrs,
                &bridge_addrs,
                qr.pairing_secret,
                request,
            )
            .await
            .map_err(|err| match err {
                NetError::PairingRejected(reason) => CoreError::PairingRejected(reason),
                other => CoreError::Net(other),
            })?;

        // Verify cryptographically that the desktop signed a DeviceCert belonging to `qr.user_id`.
        let (cert_uid, _) = verify_device_cert(&response.device_cert)?;
        if cert_uid != qr.user_id {
            return Err(CoreError::PairingRejected(
                "issued DeviceCert user_id did not match QR payload".to_string(),
            ));
        }

        // Adopt paired identity (drops local user_sk -> least-privilege device!).
        let identity_path = self.state.storage.layout().identity_key_path();
        {
            let mut id = self
                .state
                .identity
                .write()
                .map_err(|_| CoreError::ShuttingDown)?;
            id.adopt_paired_cert(
                response.user_pk,
                response.device_cert.clone(),
                response.display_name.clone(),
                response.department.clone(),
                &identity_path,
            )?;
        }

        let new_uid = qr.user_id;
        self.state.register_verified_device_user(local_did, new_uid);
        self.state
            .register_verified_device_user(qr.device_id, new_uid);
        self.state.register_user_pk(new_uid, response.user_pk);

        if let Ok(mut prof) = self.state.profile.write() {
            prof.display_name = response.display_name.clone();
            prof.department = response.department.clone();
            prof.avatar_hash = response.avatar_hash;
            prof.profile_version = 0;
            prof.updated_at_ms = 0;
        }

        let now_ms = now_unix_ms() as i64;
        let uid_hex = id_to_hex(&new_uid);
        let did_hex = id_to_hex(&local_did);
        self.state
            .storage
            .upsert_peer(PeerRecord {
                user_id: uid_hex.clone(),
                display_name: response.display_name.clone(),
                department: response.department.clone(),
                avatar_hash: response.avatar_hash.map(|h| id_to_hex(&h)),
                remark: String::new(),
                status_text: String::new(),
                offline_notice: String::new(),
                profile_version: 0,
                is_blocked: false,
                is_self: true,
                updated_at: 0,
            })
            .await?;

        self.state
            .storage
            .upsert_device(DeviceRecord {
                device_id: did_hex,
                user_id: uid_hex,
                device_name: response.device_cert.device_name.clone(),
                device_type: device_type_to_kind(response.device_cert.device_type),
                pub_key: response.device_cert.dev_pk.to_vec(),
                dh_pub_key: response.device_cert.dev_dh_pk.to_vec(),
                cert_sig: response.device_cert.signature.to_vec(),
                issued_at: response.device_cert.issued_at as i64,
                is_revoked: false,
                last_seen_at: now_ms,
            })
            .await?;

        if old_uid != new_uid {
            let old_uid_hex = id_to_hex(&old_uid);
            if let Some(mut old_peer) = self.state.storage.get_peer(old_uid_hex.clone()).await?
                && old_peer.is_self
            {
                old_peer.is_self = false;
                self.state.storage.upsert_peer(old_peer).await?;
                if let Err(err) = self.state.storage.remove_contact(old_uid_hex, false).await {
                    warn!(%err, "failed removing stale old self contact after pairing");
                }
            }
        }

        // Update live UDP beacons and Stream 0x01 control profile immediately.
        net.adopt_paired_identity(
            new_uid,
            response.device_cert.clone(),
            response.display_name.clone(),
            response.department.clone(),
        );
        let _ = self.state.refresh_primary_device_flag().await;

        self.state.emit(CoreEvent::DevicePaired {
            user_id: new_uid,
            device_id: local_did,
            device_name: response.device_cert.device_name.clone(),
            device_type: response.device_cert.device_type,
        });

        // Catch up history & full profile asynchronously so pairing returns immediately once
        // the paired identity and DeviceCert are persisted.
        let bg_state = Arc::clone(&self.state);
        let peer_device_id = qr.device_id;
        let peer_dev_pk = qr.dev_pk;
        tokio::spawn(async move {
            if let Err(err) = sync_with_own_device_inner(&bg_state, peer_device_id).await {
                debug!(%err, "route-based post-pairing sync unavailable yet; trying direct QR addr");
                for addr in &direct_addrs {
                    if sync_with_own_device_at_inner(
                        &bg_state,
                        *addr,
                        Some(peer_dev_pk),
                        peer_device_id,
                    )
                    .await
                    .is_ok()
                    {
                        break;
                    }
                }
            }
            let _ = pull_peer_profile_inner(&bg_state, peer_device_id, true).await;
            push_multi_device_file_policy_to_device(Arc::clone(&bg_state), peer_device_id).await;
            push_multi_device_file_policy_to_own_devices(bg_state).await;
        });

        Ok(response)
    }

    /// Signs and broadcasts a `DeviceRevocation` notice invalidating a lost/compromised device.
    pub async fn revoke_device(
        &self,
        revoked_device_id: DeviceId,
    ) -> Result<DeviceRevocation, CoreError> {
        let now_ms = now_unix_ms();
        let rev = {
            let id = self
                .state
                .identity
                .read()
                .map_err(|_| CoreError::ShuttingDown)?;
            let user_kp = id.user_keypair()?;
            user_kp.sign_device_revocation(revoked_device_id, now_ms)?
        };

        if let Ok(mut set) = self.state.revoked_devices.write() {
            set.insert(revoked_device_id);
        }
        let _ = self
            .state
            .storage
            .revoke_device(id_to_hex(&revoked_device_id))
            .await?;
        let _ = self.state.refresh_primary_device_flag().await;

        let local_uid = self.user_id();
        self.state.emit(CoreEvent::DeviceRevoked {
            user_id: local_uid,
            device_id: revoked_device_id,
        });

        // Broadcast revocation to all currently reachable peers so they immediately refuse that device.
        if let Ok(net) = self.state.net() {
            for route in net.routes() {
                if route.device_id != revoked_device_id {
                    let _ = net
                        .send_control_frame_to_peer(
                            route.device_id,
                            ControlFrame::DeviceRevocation(rev.clone()),
                            false,
                        )
                        .await;
                }
            }
        }

        Ok(rev)
    }

    // -----------------------------------------------------------------------
    // 2. Same-Account Incremental Sync & Stream 0x04 Ephemeral Clipboard/Typing
    // -----------------------------------------------------------------------

    /// Pulls incremental history (`SyncScope::SelfAccount` with 10-minute clock-skew overlap)
    /// from another verified own device reachable via `RouteTable`.
    pub async fn sync_with_own_device(
        &self,
        peer_device_id: DeviceId,
    ) -> Result<SyncReport, CoreError> {
        sync_with_own_device_inner(&self.state, peer_device_id).await
    }

    /// Pulls incremental same-account history from a specific socket address (direct fallback).
    pub async fn sync_with_own_device_at(
        &self,
        addr: SocketAddr,
        expected_dev_pk: Option<PublicKeyBytes>,
        peer_device_id: DeviceId,
    ) -> Result<SyncReport, CoreError> {
        sync_with_own_device_at_inner(&self.state, addr, expected_dev_pk, peer_device_id).await
    }

    /// Pulls incremental history from all currently online own devices.
    pub async fn sync_same_account(&self) -> Result<SyncReport, CoreError> {
        let mut total = SyncReport {
            messages_inserted: 0,
            receipts_recorded: 0,
            recalls_applied: 0,
            batches: 0,
        };
        for did in self.state.own_other_online_devices() {
            if let Ok(rep) = sync_with_own_device_inner(&self.state, did).await {
                total.messages_inserted += rep.messages_inserted;
                total.receipts_recorded += rep.receipts_recorded;
                total.recalls_applied += rep.recalls_applied;
                total.batches += rep.batches;
            }
        }
        Ok(total)
    }

    /// Saves a note/message in the `'self'` conversation ("文件传输助手") and pushes it to all
    /// currently online own devices.
    pub async fn send_self_note(
        &self,
        text: String,
        reply_to_id: Option<String>,
    ) -> Result<SendMessageReport, CoreError> {
        let now_ms = now_unix_ms();
        let local_uid = self.user_id();
        let local_did = self.device_id();
        let conv_id = self.state.ensure_self_conversation(now_ms as i64).await?;
        let sort_ts = self.state.next_sort_ts(&conv_id, now_ms as i64).await;
        let msg_id = ulid::Ulid::new().to_string();

        let rec = MessageRecord {
            msg_id: msg_id.clone(),
            conv_id: conv_id.clone(),
            sender_uid: id_to_hex(&local_uid),
            sender_did: id_to_hex(&local_did),
            msg_type: MessageType::Text,
            content: text.clone(),
            reply_to_id: reply_to_id.clone(),
            status: MessageStatus::Sent,
            created_at: now_ms as i64,
            sort_ts,
            extra_json: None,
        };
        self.state.storage.insert_message(rec, None).await?;

        let wire = ChatMessage {
            msg_id: msg_id.clone(),
            conv_id: conv_id.clone(),
            group_id: None,
            sender_uid: local_uid,
            sender_did: local_did,
            msg_type: MessageKind::Text,
            content: text,
            reply_to_id,
            mentions: Vec::new(),
            mention_all: false,
            is_auto_reply: false,
            created_at_ms: now_ms,
        };

        let mut delivered = 0usize;
        if let Ok(net) = self.state.net() {
            for own_did in self.state.own_other_online_devices() {
                if net.send_chat_to_peer(own_did, wire.clone()).await.is_ok() {
                    delivered += 1;
                }
            }
        }
        if delivered > 0 {
            let _ = self
                .state
                .storage
                .update_message_status(msg_id.clone(), MessageStatus::Delivered)
                .await;
        }

        Ok(SendMessageReport {
            msg_id,
            conv_id,
            delivered_devices: delivered,
            queued_offline: false,
            offline_notice: None,
        })
    }

    /// Pushes a Stream `0x04` `ClipboardSync` frame ONLY to verified online devices of our own account.
    pub async fn sync_clipboard(&self, payload: ClipboardPayload) -> Result<usize, CoreError> {
        let net = self.state.net()?;
        let frame = EphemeralFrame::ClipboardSync(ClipboardSync {
            sender_uid: self.user_id(),
            sender_did: self.device_id(),
            payload,
            sent_at_ms: now_unix_ms(),
        });
        let mut sent = 0usize;
        for own_did in self.state.own_other_online_devices() {
            if net
                .send_ephemeral_to_peer(own_did, frame.clone(), false)
                .await
                .is_ok()
            {
                sent += 1;
            }
        }
        Ok(sent)
    }

    /// Sends a non-persisted Stream `0x04` typing indicator to `target_user_id`'s online devices.
    pub async fn send_typing(
        &self,
        conv_id: String,
        target_user_id: UserId,
        is_typing: bool,
    ) -> Result<(), CoreError> {
        if self.state.is_user_blocked(&target_user_id) {
            return Ok(());
        }
        let net = self.state.net()?;
        let frame = EphemeralFrame::Typing(TypingIndicator {
            conv_id,
            sender_uid: self.user_id(),
            is_typing,
        });
        for did in self.state.online_devices_for_user(&target_user_id) {
            let _ = net.send_ephemeral_to_peer(did, frame.clone(), false).await;
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // 3. Direct Messaging, Offline Outbox Auto-Retry, Recall & Broadcast
    // -----------------------------------------------------------------------

    /// Sends a DM to `target_user_id`, persisting locally, delivering to all online devices,
    /// mirroring to own online devices, and queueing into `delivery_outbox` + surfacing any
    /// pre-synced `offline_notice` when the colleague is completely offline.
    pub async fn send_direct_message(
        &self,
        target_user_id: UserId,
        text: String,
        reply_to_id: Option<String>,
    ) -> Result<SendMessageReport, CoreError> {
        if self.state.is_user_blocked(&target_user_id) {
            return Err(CoreError::PeerBlocked);
        }

        let now_ms = now_unix_ms();
        let local_uid = self.user_id();
        let local_did = self.device_id();
        let conv_id = if target_user_id == local_uid {
            self.state.ensure_self_conversation(now_ms as i64).await?
        } else {
            self.state
                .ensure_dm_conversation(&target_user_id, None, now_ms as i64)
                .await?
        };

        let sort_ts = self.state.next_sort_ts(&conv_id, now_ms as i64).await;
        let msg_id = ulid::Ulid::new().to_string();
        let rec = MessageRecord {
            msg_id: msg_id.clone(),
            conv_id: conv_id.clone(),
            sender_uid: id_to_hex(&local_uid),
            sender_did: id_to_hex(&local_did),
            msg_type: MessageType::Text,
            content: text.clone(),
            reply_to_id: reply_to_id.clone(),
            status: MessageStatus::Sending,
            created_at: now_ms as i64,
            sort_ts,
            extra_json: None,
        };
        self.state.storage.insert_message(rec, None).await?;

        let wire = ChatMessage {
            msg_id: msg_id.clone(),
            conv_id: conv_id.clone(),
            group_id: None,
            sender_uid: local_uid,
            sender_did: local_did,
            msg_type: MessageKind::Text,
            content: text,
            reply_to_id,
            mentions: Vec::new(),
            mention_all: false,
            is_auto_reply: false,
            created_at_ms: now_ms,
        };

        let net = self.state.net()?;
        let target_devices = self.state.online_devices_for_user(&target_user_id);
        let mut delivered_devices = 0usize;

        for did in &target_devices {
            match net.send_chat_to_peer(*did, wire.clone()).await {
                Ok(_) => {
                    delivered_devices += 1;
                }
                Err(err) => {
                    debug!(%err, "DM send to online device failed");
                }
            }
        }

        // Mirror to our own other online devices so multi-device history stays real-time.
        if target_user_id != local_uid {
            for own_did in self.state.own_other_online_devices() {
                let _ = net.send_chat_to_peer(own_did, wire.clone()).await;
            }
        }

        let mut queued_offline = false;
        let mut offline_notice = None;

        if delivered_devices > 0 {
            let _ = self
                .state
                .storage
                .update_message_status(msg_id.clone(), MessageStatus::Delivered)
                .await;
            self.state.emit(CoreEvent::MessageStatusUpdated {
                msg_id: msg_id.clone(),
                conv_id: conv_id.clone(),
                status: MessageStatus::Delivered,
            });
        } else if target_user_id != local_uid {
            queued_offline = true;
            let _ = self
                .state
                .storage
                .update_message_status(msg_id.clone(), MessageStatus::Sent)
                .await;
            self.state
                .storage
                .enqueue_outbox(DeliveryOutboxRecord {
                    msg_id: msg_id.clone(),
                    target_user_id: id_to_hex(&target_user_id),
                    attempts: 0,
                    next_retry_at: now_ms as i64,
                    created_at: now_ms as i64,
                })
                .await?;

            // Surface pre-synced `offline_notice` banner immediately when peer is offline.
            if let Ok(Some(peer_rec)) = self
                .state
                .storage
                .get_peer(id_to_hex(&target_user_id))
                .await
                && !peer_rec.offline_notice.trim().is_empty()
            {
                let notice = peer_rec.offline_notice;
                self.state.emit(CoreEvent::OfflineNoticeShown {
                    user_id: target_user_id,
                    notice: notice.clone(),
                });
                offline_notice = Some(notice);
            }
        }

        Ok(SendMessageReport {
            msg_id,
            conv_id,
            delivered_devices,
            queued_offline,
            offline_notice,
        })
    }

    /// Manual-IP direct chat fallback (for L3 VLANs without broadcast or `cli-node --msg`).
    pub async fn send_direct_message_to_addr(
        &self,
        addr: SocketAddr,
        text: String,
    ) -> Result<DeliveryAck, CoreError> {
        let net = self.state.net()?;
        let now_ms = now_unix_ms();
        let msg = ChatMessage {
            msg_id: ulid::Ulid::new().to_string(),
            conv_id: format!("dm:{addr}"),
            group_id: None,
            sender_uid: self.user_id(),
            sender_did: self.device_id(),
            msg_type: MessageKind::Text,
            content: text,
            reply_to_id: None,
            mentions: Vec::new(),
            mention_all: false,
            is_auto_reply: false,
            created_at_ms: now_ms,
        };
        Ok(net.send_chat_message(addr, None, msg).await?)
    }

    /// Immediately flushes due `delivery_outbox` entries (optionally filtered to `target_user_id`).
    pub async fn flush_outbox_for_user(
        &self,
        target_user_id: Option<UserId>,
    ) -> Result<usize, CoreError> {
        drain_outbox_once(&self.state, target_user_id).await
    }

    /// Recalls a message previously sent by our account and notifies relevant online peers.
    pub async fn recall_message(&self, msg_id: String) -> Result<bool, CoreError> {
        let Some(msg) = self.state.storage.get_message(msg_id.clone()).await? else {
            return Ok(false);
        };
        let local_uid = self.user_id();
        if msg.sender_uid != id_to_hex(&local_uid) {
            return Err(CoreError::InvalidArgument(
                "cannot recall a message sent by another user".into(),
            ));
        }
        let changed = self.state.storage.recall_message(msg_id.clone()).await?;
        if !changed {
            return Ok(false);
        }

        let recall = MessageRecall {
            msg_id: msg_id.clone(),
            conv_id: msg.conv_id.clone(),
            sender_uid: local_uid,
            recalled_at_ms: now_unix_ms(),
        };
        self.state.emit(CoreEvent::MessageRecalled {
            msg_id,
            conv_id: msg.conv_id.clone(),
            sender_uid: local_uid,
        });

        let mut target_users = Vec::new();
        if let Some(uid_hex) = msg.conv_id.strip_prefix("dm:") {
            if let Ok(uid) = hex_to_id(uid_hex) {
                target_users.push(uid);
            }
        } else if let Some(gid) = msg.conv_id.strip_prefix("grp:") {
            for m in self
                .state
                .storage
                .list_group_members(gid.to_string())
                .await?
            {
                if let Ok(uid) = hex_to_id(&m.user_id)
                    && uid != local_uid
                {
                    target_users.push(uid);
                }
            }
        }

        if let Ok(net) = self.state.net() {
            for uid in target_users {
                for did in self.state.online_devices_for_user(&uid) {
                    let _ = net
                        .send_control_frame_to_peer(
                            did,
                            ControlFrame::MessageRecall(recall.clone()),
                            false,
                        )
                        .await;
                }
            }
            for own_did in self.state.own_other_online_devices() {
                let _ = net
                    .send_control_frame_to_peer(
                        own_did,
                        ControlFrame::MessageRecall(recall.clone()),
                        false,
                    )
                    .await;
            }
        }

        Ok(true)
    }

    /// Group-less batch broadcast of a text message: sends an independent DM to each recipient
    /// WITHOUT creating any group conversation (preserving offline Outbox & notice semantics).
    pub async fn broadcast_text_message(
        &self,
        target_user_ids: Vec<UserId>,
        text: String,
    ) -> Result<BroadcastReport, CoreError> {
        let mut seen = HashSet::new();
        let mut outcomes = Vec::new();

        for uid in target_user_ids {
            if !seen.insert(uid) {
                continue;
            }
            match self.send_direct_message(uid, text.clone(), None).await {
                Ok(rep) => {
                    let status = if rep.queued_offline {
                        BroadcastStatus::QueuedOffline {
                            offline_notice: rep.offline_notice,
                        }
                    } else {
                        BroadcastStatus::Delivered {
                            delivered_devices: rep.delivered_devices,
                        }
                    };
                    outcomes.push(BroadcastRecipientOutcome {
                        user_id: uid,
                        msg_id: Some(rep.msg_id),
                        status,
                    });
                }
                Err(err) => {
                    outcomes.push(BroadcastRecipientOutcome {
                        user_id: uid,
                        msg_id: None,
                        status: BroadcastStatus::Failed(err.to_string()),
                    });
                }
            }
        }

        Ok(BroadcastReport { outcomes })
    }

    /// Group-less batch broadcast of a file: enqueues an independent DM file transfer to each
    /// recipient WITHOUT creating any group conversation.
    pub async fn broadcast_file(
        &self,
        target_user_ids: Vec<UserId>,
        file_path: PathBuf,
    ) -> Result<BroadcastReport, CoreError> {
        let mut seen = HashSet::new();
        let mut outcomes = Vec::new();

        for uid in target_user_ids {
            if !seen.insert(uid) {
                continue;
            }
            match self.enqueue_file_send(uid, file_path.clone()).await {
                Ok(info) => {
                    outcomes.push(BroadcastRecipientOutcome {
                        user_id: uid,
                        msg_id: Some(info.msg_id),
                        status: BroadcastStatus::QueuedTransfer {
                            transfer_id: info.transfer_id,
                        },
                    });
                }
                Err(err) => {
                    outcomes.push(BroadcastRecipientOutcome {
                        user_id: uid,
                        msg_id: None,
                        status: BroadcastStatus::Failed(err.to_string()),
                    });
                }
            }
        }

        Ok(BroadcastReport { outcomes })
    }

    // -----------------------------------------------------------------------
    // 4. Decentralized Group Chat, Offline Catch-Up & Pinned Announcements
    // -----------------------------------------------------------------------

    /// Creates a new decentralized group (`group_id = ULID`), signs `GroupMetaSync` with `user_sk`,
    /// persists metadata & members, and broadcasts `GroupMetaSync` to online members.
    pub async fn create_group(
        &self,
        name: String,
        mut member_user_ids: Vec<UserId>,
    ) -> Result<GroupRecord, CoreError> {
        if name.trim().is_empty() {
            return Err(CoreError::InvalidArgument(
                "group name must not be empty".into(),
            ));
        }
        let owner_uid = self.user_id();
        if !member_user_ids.contains(&owner_uid) {
            member_user_ids.push(owner_uid);
        }
        let mut dedup = Vec::new();
        let mut seen = HashSet::new();
        for uid in member_user_ids {
            if seen.insert(uid) {
                dedup.push(uid);
            }
        }

        let group_id = ulid::Ulid::new().to_string();
        let conv_id = group_conv_id(&group_id);
        let now_ms = now_unix_ms();

        let mut meta = GroupMetaSync {
            group_id: group_id.clone(),
            group_name: name.clone(),
            owner_uid,
            member_version: 1,
            members: dedup.clone(),
            announcement: String::new(),
            announcement_at_ms: 0,
            updated_at_ms: now_ms,
            owner_signature: [0u8; 64],
        };
        {
            let id = self
                .state
                .identity
                .read()
                .map_err(|_| CoreError::ShuttingDown)?;
            id.user_keypair()?.sign_group_meta(&mut meta)?;
        }

        self.state
            .storage
            .upsert_conversation(ConversationRecord {
                conv_id: conv_id.clone(),
                conv_type: ConversationType::Group,
                title: name,
                is_pinned: false,
                is_muted: false,
                unread_count: 0,
                last_msg_id: None,
                last_msg_at: now_ms as i64,
            })
            .await?;

        let owner_hex = id_to_hex(&owner_uid);
        let group_rec = GroupRecord {
            group_id: group_id.clone(),
            conv_id,
            owner_uid: owner_hex.clone(),
            member_version: 1,
            announcement: String::new(),
            announcement_at: 0,
            updated_at: now_ms as i64,
        };
        let member_records: Vec<GroupMemberRecord> = dedup
            .iter()
            .map(|uid| {
                let uid_hex = id_to_hex(uid);
                GroupMemberRecord {
                    group_id: group_id.clone(),
                    role: if uid_hex == owner_hex {
                        GroupRole::Owner
                    } else {
                        GroupRole::Member
                    },
                    user_id: uid_hex,
                    joined_at: now_ms as i64,
                }
            })
            .collect();

        self.state
            .storage
            .upsert_group_with_members(group_rec.clone(), member_records)
            .await?;

        if let Ok(mut cache) = self.state.group_meta_cache.write() {
            cache.insert(group_id.clone(), meta.clone());
        }

        self.state.emit(CoreEvent::GroupUpdated {
            group: group_rec.clone(),
            members: dedup.clone(),
        });

        broadcast_group_meta(&self.state, &meta, &dedup).await;
        Ok(group_rec)
    }

    /// Updates group membership (owner-only), increments `member_version`, re-signs `GroupMetaSync`,
    /// and broadcasts the new snapshot to members.
    pub async fn update_group_members(
        &self,
        group_id: String,
        mut new_member_uids: Vec<UserId>,
    ) -> Result<GroupRecord, CoreError> {
        let Some(existing) = self.state.storage.get_group(group_id.clone()).await? else {
            return Err(CoreError::GroupNotFound(group_id));
        };
        let local_uid = self.user_id();
        if existing.owner_uid != id_to_hex(&local_uid) {
            return Err(CoreError::NotGroupOwner);
        }

        if !new_member_uids.contains(&local_uid) {
            new_member_uids.push(local_uid);
        }
        let mut dedup = Vec::new();
        let mut seen = HashSet::new();
        for uid in new_member_uids {
            if seen.insert(uid) {
                dedup.push(uid);
            }
        }

        let conv = self
            .state
            .storage
            .get_conversation(existing.conv_id.clone())
            .await?;
        let group_name = conv.map(|c| c.title).unwrap_or_else(|| {
            let short_gid: String = group_id.chars().take(8).collect();
            format!("Group {short_gid}")
        });
        let now_ms = now_unix_ms();
        let next_ver = (existing.member_version + 1).max(1) as u64;

        let mut meta = GroupMetaSync {
            group_id: group_id.clone(),
            group_name,
            owner_uid: local_uid,
            member_version: next_ver,
            members: dedup.clone(),
            announcement: existing.announcement.clone(),
            announcement_at_ms: existing.announcement_at.max(0) as u64,
            updated_at_ms: now_ms,
            owner_signature: [0u8; 64],
        };
        {
            let id = self
                .state
                .identity
                .read()
                .map_err(|_| CoreError::ShuttingDown)?;
            id.user_keypair()?.sign_group_meta(&mut meta)?;
        }

        let owner_hex = id_to_hex(&local_uid);
        let updated_group = GroupRecord {
            group_id: group_id.clone(),
            conv_id: existing.conv_id,
            owner_uid: owner_hex.clone(),
            member_version: next_ver as i64,
            announcement: existing.announcement,
            announcement_at: existing.announcement_at,
            updated_at: now_ms as i64,
        };
        let member_records: Vec<GroupMemberRecord> = dedup
            .iter()
            .map(|uid| {
                let uid_hex = id_to_hex(uid);
                GroupMemberRecord {
                    group_id: group_id.clone(),
                    role: if uid_hex == owner_hex {
                        GroupRole::Owner
                    } else {
                        GroupRole::Member
                    },
                    user_id: uid_hex,
                    joined_at: now_ms as i64,
                }
            })
            .collect();

        self.state
            .storage
            .upsert_group_with_members(updated_group.clone(), member_records)
            .await?;
        if let Ok(mut cache) = self.state.group_meta_cache.write() {
            cache.insert(group_id, meta.clone());
        }
        self.state.emit(CoreEvent::GroupUpdated {
            group: updated_group.clone(),
            members: dedup.clone(),
        });

        broadcast_group_meta(&self.state, &meta, &dedup).await;
        Ok(updated_group)
    }

    /// Sends a message to a decentralized group, persisting locally and fanning out to all
    /// currently online members' devices (offline members catch up via `SyncScope::Group`).
    pub async fn send_group_message(
        &self,
        group_id: String,
        text: String,
        reply_to_id: Option<String>,
        mentions: Vec<UserId>,
        mention_all: bool,
    ) -> Result<SendMessageReport, CoreError> {
        let Some(group) = self.state.storage.get_group(group_id.clone()).await? else {
            return Err(CoreError::GroupNotFound(group_id));
        };
        let members = self
            .state
            .storage
            .list_group_members(group_id.clone())
            .await?;

        let now_ms = now_unix_ms();
        let local_uid = self.user_id();
        let local_did = self.device_id();
        let sort_ts = self.state.next_sort_ts(&group.conv_id, now_ms as i64).await;
        let msg_id = ulid::Ulid::new().to_string();

        let rec = MessageRecord {
            msg_id: msg_id.clone(),
            conv_id: group.conv_id.clone(),
            sender_uid: id_to_hex(&local_uid),
            sender_did: id_to_hex(&local_did),
            msg_type: MessageType::Text,
            content: text.clone(),
            reply_to_id: reply_to_id.clone(),
            status: MessageStatus::Sent,
            created_at: now_ms as i64,
            sort_ts,
            extra_json: None,
        };
        self.state.storage.insert_message(rec, None).await?;

        let wire = ChatMessage {
            msg_id: msg_id.clone(),
            conv_id: group.conv_id.clone(),
            group_id: Some(group_id),
            sender_uid: local_uid,
            sender_did: local_did,
            msg_type: MessageKind::Text,
            content: text,
            reply_to_id,
            mentions,
            mention_all,
            is_auto_reply: false,
            created_at_ms: now_ms,
        };

        let net = self.state.net()?;
        let mut delivered_devices = 0usize;
        for m in members {
            let Ok(member_uid) = hex_to_id(&m.user_id) else {
                continue;
            };
            if member_uid == local_uid || self.state.is_user_blocked(&member_uid) {
                continue;
            }
            for did in self.state.online_devices_for_user(&member_uid) {
                if net.send_chat_to_peer(did, wire.clone()).await.is_ok() {
                    delivered_devices += 1;
                }
            }
        }
        // Mirror to own other devices.
        for own_did in self.state.own_other_online_devices() {
            let _ = net.send_chat_to_peer(own_did, wire.clone()).await;
        }

        if delivered_devices > 0 {
            let _ = self
                .state
                .storage
                .update_message_status(msg_id.clone(), MessageStatus::Delivered)
                .await;
        }

        Ok(SendMessageReport {
            msg_id,
            conv_id: group.conv_id,
            delivered_devices,
            queued_offline: false,
            offline_notice: None,
        })
    }

    /// Publishes a pinned group announcement linked with a new `msg_id` so member read receipts
    /// can track exactly who read the announcement.
    pub async fn publish_group_announcement(
        &self,
        group_id: String,
        announcement: String,
    ) -> Result<GroupAnnouncement, CoreError> {
        let Some(group) = self.state.storage.get_group(group_id.clone()).await? else {
            return Err(CoreError::GroupNotFound(group_id));
        };
        let now_ms = now_unix_ms();
        let msg_id = ulid::Ulid::new().to_string();
        let local_uid = self.user_id();
        let local_did = self.device_id();

        let ann = GroupAnnouncement {
            group_id: group_id.clone(),
            msg_id: msg_id.clone(),
            publisher_uid: local_uid,
            announcement: announcement.clone(),
            announcement_at_ms: now_ms,
        };
        ann.validate()?;

        self.state
            .storage
            .update_group_announcement(
                group_id.clone(),
                announcement.clone(),
                now_ms as i64,
                now_ms as i64,
            )
            .await?;

        // Insert linked announcement message locally so `get_group_message_read_status(group_id, msg_id)` works!
        let sort_ts = self.state.next_sort_ts(&group.conv_id, now_ms as i64).await;
        self.state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: msg_id.clone(),
                    conv_id: group.conv_id.clone(),
                    sender_uid: id_to_hex(&local_uid),
                    sender_did: id_to_hex(&local_did),
                    msg_type: MessageType::System,
                    content: format!("[群公告] {announcement}"),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: now_ms as i64,
                    sort_ts,
                    extra_json: None,
                },
                None,
            )
            .await?;

        // Update cached signed GroupMetaSync if we are the group owner so offline rejoining
        // members receive the latest pinned announcement automatically.
        if group.owner_uid == id_to_hex(&local_uid)
            && let Ok(mut cache) = self.state.group_meta_cache.write()
            && let Some(meta) = cache.get_mut(&group_id)
        {
            let next_updated_ms = now_ms.max(meta.updated_at_ms.saturating_add(1));
            meta.announcement = announcement.clone();
            meta.announcement_at_ms = now_ms;
            meta.updated_at_ms = next_updated_ms;
            if let Ok(id) = self.state.identity.read()
                && let Ok(ukp) = id.user_keypair()
            {
                let _ = ukp.sign_group_meta(meta);
            }
        }

        self.state.emit(CoreEvent::GroupAnnouncementUpdated {
            group_id: group_id.clone(),
            msg_id,
            publisher_uid: local_uid,
            announcement,
            announcement_at_ms: now_ms as i64,
        });

        let members = self.state.storage.list_group_members(group_id).await?;
        let net = self.state.net()?;
        for m in members {
            let Ok(uid) = hex_to_id(&m.user_id) else {
                continue;
            };
            if uid == local_uid || self.state.is_user_blocked(&uid) {
                continue;
            }
            for did in self.state.online_devices_for_user(&uid) {
                let _ = net
                    .send_control_frame_to_peer(
                        did,
                        ControlFrame::GroupAnnouncement(ann.clone()),
                        false,
                    )
                    .await;
            }
        }
        for own_did in self.state.own_other_online_devices() {
            let _ = net
                .send_control_frame_to_peer(
                    own_did,
                    ControlFrame::GroupAnnouncement(ann.clone()),
                    false,
                )
                .await;
        }

        Ok(ann)
    }

    /// Catches up missed messages, recalls, and read receipts for `group_id` from any online member
    /// using the clock-skew-tolerant 10-minute overlap window (`SYNC_OVERLAP_WINDOW_MS`).
    pub async fn sync_group(&self, group_id: String) -> Result<SyncReport, CoreError> {
        let members = self
            .state
            .storage
            .list_group_members(group_id.clone())
            .await?;
        let local_uid = self.user_id();
        for m in members {
            let Ok(uid) = hex_to_id(&m.user_id) else {
                continue;
            };
            if uid == local_uid || self.state.is_user_blocked(&uid) {
                continue;
            }
            for did in self.state.online_devices_for_user(&uid) {
                if let Ok(rep) = sync_group_from_device_inner(&self.state, &group_id, did).await {
                    return Ok(rep);
                }
            }
        }
        Ok(SyncReport {
            messages_inserted: 0,
            receipts_recorded: 0,
            recalls_applied: 0,
            batches: 0,
        })
    }

    /// Runs decentralized catch-up sync across all local groups.
    pub async fn sync_all_groups(&self) -> Result<SyncReport, CoreError> {
        let mut total = SyncReport {
            messages_inserted: 0,
            receipts_recorded: 0,
            recalls_applied: 0,
            batches: 0,
        };
        for group in self.state.storage.list_groups().await? {
            if let Ok(rep) = self.sync_group(group.group_id).await {
                total.messages_inserted += rep.messages_inserted;
                total.receipts_recorded += rep.receipts_recorded;
                total.recalls_applied += rep.recalls_applied;
                total.batches += rep.batches;
            }
        }
        Ok(total)
    }

    // -----------------------------------------------------------------------
    // 5. File & Folder Streaming Send Queue + Threshold Manual Confirmation
    // -----------------------------------------------------------------------

    /// Enqueues a single file transfer to `target_user_id`'s highest-priority reachable device,
    /// applying same-account multi-device routing policy when `target_user_id == self.user_id()`
    /// and the account has `>= 3` non-revoked devices.
    pub async fn enqueue_file_send(
        &self,
        target_user_id: UserId,
        file_path: PathBuf,
    ) -> Result<QueuedTransferInfo, CoreError> {
        if self.state.is_user_blocked(&target_user_id) {
            return Err(CoreError::PeerBlocked);
        }
        let local_uid = self.user_id();
        if target_user_id == local_uid {
            let local_did = self.device_id();
            let device_count = self.state.own_non_revoked_device_count().await;
            if device_count >= 3 {
                let policy = self.state.get_multi_device_file_policy();
                match policy.mode {
                    MultiDeviceFileMode::PrimaryDevice => {
                        let effective_primary = self.state.refresh_primary_device_flag().await;
                        let online_own = self.state.own_other_online_devices();
                        if let Some(primary_did) = effective_primary
                            && primary_did != local_did
                            && online_own.contains(&primary_did)
                            && is_device_auto_receive_enabled(&policy, &primary_did, true)
                        {
                            return self
                                .enqueue_file_send_to_device_inner(
                                    primary_did,
                                    file_path,
                                    Some(SELF_CONV_ID.to_string()),
                                    true,
                                )
                                .await;
                        }
                        return self.enqueue_local_only_self_file(file_path).await;
                    }
                    MultiDeviceFileMode::AskAll => {
                        return self.enqueue_local_only_self_file(file_path).await;
                    }
                }
            }
            let devices = self.state.online_devices_for_user(&target_user_id);
            let target_did = devices.first().copied().ok_or(CoreError::PeerOffline)?;
            return self
                .enqueue_file_send_to_device_inner(
                    target_did,
                    file_path,
                    Some(SELF_CONV_ID.to_string()),
                    true,
                )
                .await;
        }
        let devices = self.state.online_devices_for_user(&target_user_id);
        let target_did = devices.first().copied().ok_or(CoreError::PeerOffline)?;
        self.enqueue_file_send_to_device_inner(
            target_did,
            file_path,
            Some(dm_conv_id(&target_user_id)),
            true,
        )
        .await
    }

    async fn enqueue_local_only_self_file(
        &self,
        file_path: PathBuf,
    ) -> Result<QueuedTransferInfo, CoreError> {
        let meta = tokio::fs::metadata(&file_path).await?;
        if !meta.is_file() {
            return Err(CoreError::InvalidArgument(format!(
                "path is not a regular file: {}",
                file_path.display()
            )));
        }
        let file_name = file_path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| CoreError::InvalidArgument("invalid UTF-8 file name".into()))?
            .to_string();

        let now_ms = now_unix_ms() as i64;
        let conv_id = SELF_CONV_ID.to_string();
        self.state
            .ensure_conversation_for_id(&conv_id, now_ms)
            .await?;

        let msg_id = ulid::Ulid::new().to_string();
        let transfer_id = ulid::Ulid::new().to_string();
        let local_uid = self.user_id();
        let local_did = self.device_id();
        let local_did_hex = id_to_hex(&local_did);
        let chunk_size = self.state.config.file_policy.chunk_size;
        let clamped_chunk_size = chunk_size.clamp(1, lm_proto::MAX_CHUNK_SIZE);
        let total_size = meta.len();

        let sort_ts = self.state.next_sort_ts(&conv_id, now_ms).await;
        self.state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: msg_id.clone(),
                    conv_id: conv_id.clone(),
                    sender_uid: id_to_hex(&local_uid),
                    sender_did: local_did_hex.clone(),
                    msg_type: MessageType::File,
                    content: file_name.clone(),
                    reply_to_id: None,
                    status: MessageStatus::Sent,
                    created_at: now_ms,
                    sort_ts,
                    extra_json: None,
                },
                Some(file_name.clone()),
            )
            .await?;

        let ft_record = FileTransferRecord {
            transfer_id: transfer_id.clone(),
            msg_id: msg_id.clone(),
            direction: TransferDirection::Send,
            peer_did: local_did_hex,
            file_name: file_name.clone(),
            rel_path: String::new(),
            total_size,
            chunk_size,
            blake3_hash: None,
            local_path: file_path.to_string_lossy().into_owned(),
            chunk_bitmap: Vec::new(),
            transferred: total_size,
            state: TransferState::Queued,
            updated_at: now_ms,
            has_remote_copy: false,
        };
        self.state
            .storage
            .upsert_file_transfer(ft_record.clone())
            .await?;

        let st_bg = Arc::clone(&self.state);
        let bg_path = file_path.clone();
        let bg_tid = transfer_id.clone();
        let bg_msg_id = msg_id.clone();
        let bg_conv_id = conv_id;
        let bg_file_name = file_name.clone();
        tokio::spawn(async move {
            let hash_res =
                tokio::task::spawn_blocking(move || hash_file_blake3_sync(&bg_path)).await;
            let (hashed_size, blake3_bytes) = match hash_res {
                Ok(Ok(pair)) => pair,
                Ok(Err(err)) => {
                    warn!(%err, transfer_id = %bg_tid, "failed hashing local self-transfer file");
                    let is_canceled_mem = st_bg
                        .canceled_transfers
                        .lock()
                        .map(|mut set| set.remove(&bg_tid))
                        .unwrap_or(false);
                    let current_state = st_bg
                        .storage
                        .get_file_transfer(bg_tid.clone())
                        .await
                        .ok()
                        .flatten()
                        .map(|r| r.state);
                    if !is_canceled_mem && current_state != Some(TransferState::Canceled) {
                        let _ = st_bg
                            .storage
                            .update_transfer_state(
                                bg_tid,
                                TransferState::Failed,
                                None,
                                now_unix_ms() as i64,
                            )
                            .await;
                    }
                    return;
                }
                Err(err) => {
                    warn!(%err, transfer_id = %bg_tid, "hash task join error for local self-transfer");
                    return;
                }
            };
            let Some(updated) = finalize_local_only_self_transfer(
                &st_bg,
                ft_record,
                hashed_size,
                blake3_bytes,
                now_unix_ms() as i64,
            )
            .await
            else {
                return;
            };
            let _ = updated;
            st_bg.emit(CoreEvent::FileTransferCompleted {
                transfer_id: bg_tid.clone(),
                direction: TransferDirection::Send,
                file_name: bg_file_name.clone(),
                rel_path: String::new(),
                total_size: hashed_size,
                local_path: file_path,
                instant_matched: false,
            });
            let item = FileTransferMetaItem {
                transfer_id: bg_tid,
                msg_id: bg_msg_id,
                conv_id: bg_conv_id,
                sender_uid: local_uid,
                sender_did: local_did,
                origin_peer_did: local_did,
                file_name: bg_file_name,
                rel_path: String::new(),
                total_size: hashed_size,
                chunk_size: clamped_chunk_size,
                blake3_hash: Some(blake3_bytes),
                created_at_ms: now_ms.max(0) as u64,
            };
            if item.validate().is_ok() {
                push_file_transfer_meta_to_own_devices(st_bg, vec![item]).await;
            }
        });

        Ok(QueuedTransferInfo {
            transfer_id,
            msg_id,
            file_name,
            rel_path: String::new(),
            total_size,
        })
    }

    /// Enqueues a single file transfer to a specific `target_device_id` on the streaming send queue.
    pub async fn enqueue_file_send_to_device(
        &self,
        target_device_id: DeviceId,
        file_path: PathBuf,
        conv_id: Option<String>,
    ) -> Result<QueuedTransferInfo, CoreError> {
        self.enqueue_file_send_to_device_inner(target_device_id, file_path, conv_id, false)
            .await
    }

    async fn enqueue_file_send_to_device_inner(
        &self,
        target_device_id: DeviceId,
        file_path: PathBuf,
        conv_id: Option<String>,
        exclude_target_from_meta: bool,
    ) -> Result<QueuedTransferInfo, CoreError> {
        let meta = tokio::fs::metadata(&file_path).await?;
        if !meta.is_file() {
            return Err(CoreError::InvalidArgument(format!(
                "path is not a regular file: {}",
                file_path.display()
            )));
        }
        let file_name = file_path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| CoreError::InvalidArgument("invalid UTF-8 file name".into()))?
            .to_string();

        let now_ms = now_unix_ms() as i64;
        let conv_id = conv_id.unwrap_or_else(|| {
            self.state
                .user_for_device(&target_device_id)
                .map(|u| dm_conv_id(&u))
                .unwrap_or_else(|| format!("dm:{}", id_to_hex(&target_device_id)))
        });
        self.state
            .ensure_conversation_for_id(&conv_id, now_ms)
            .await?;

        let msg_id = ulid::Ulid::new().to_string();
        let transfer_id = ulid::Ulid::new().to_string();
        let local_uid = self.user_id();
        let local_did = self.device_id();

        let sort_ts = self.state.next_sort_ts(&conv_id, now_ms).await;
        let chunk_size = self.state.config.file_policy.chunk_size;
        self.state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: msg_id.clone(),
                    conv_id: conv_id.clone(),
                    sender_uid: id_to_hex(&local_uid),
                    sender_did: id_to_hex(&local_did),
                    msg_type: MessageType::File,
                    content: file_name.clone(),
                    reply_to_id: None,
                    status: MessageStatus::Sending,
                    created_at: now_ms,
                    sort_ts,
                    extra_json: None,
                },
                Some(file_name.clone()),
            )
            .await?;

        self.state
            .storage
            .upsert_file_transfer(FileTransferRecord {
                transfer_id: transfer_id.clone(),
                msg_id: msg_id.clone(),
                direction: TransferDirection::Send,
                peer_did: id_to_hex(&target_device_id),
                file_name: file_name.clone(),
                rel_path: String::new(),
                total_size: meta.len(),
                chunk_size,
                blake3_hash: None,
                local_path: file_path.to_string_lossy().into_owned(),
                chunk_bitmap: Vec::new(),
                transferred: 0,
                state: TransferState::Queued,
                updated_at: now_ms,
                has_remote_copy: false,
            })
            .await?;

        let job = QueuedSendJob {
            transfer_id: transfer_id.clone(),
            msg_id: msg_id.clone(),
            target_device_id,
            source_path: file_path,
            file_name: file_name.clone(),
            rel_path: String::new(),
            total_size: meta.len(),
            chunk_size,
            mime_type: "application/octet-stream".to_string(),
            is_cas_media: false,
        };
        self.state
            .send_queue_tx
            .send(job)
            .await
            .map_err(|_| CoreError::ShuttingDown)?;

        if !is_system_transfer_msg_id(&msg_id) {
            let item = FileTransferMetaItem {
                transfer_id: transfer_id.clone(),
                msg_id: msg_id.clone(),
                conv_id,
                sender_uid: local_uid,
                sender_did: local_did,
                origin_peer_did: local_did,
                file_name: file_name.clone(),
                rel_path: String::new(),
                total_size: meta.len(),
                chunk_size: chunk_size.clamp(1, lm_proto::MAX_CHUNK_SIZE),
                blake3_hash: None,
                created_at_ms: now_ms.max(0) as u64,
            };
            if item.validate().is_ok() {
                let st_meta = Arc::clone(&self.state);
                let exclude = exclude_target_from_meta.then_some(target_device_id);
                tokio::spawn(async move {
                    push_file_transfer_meta_to_own_devices_except(st_meta, vec![item], exclude)
                        .await;
                });
            }
        }

        Ok(QueuedTransferInfo {
            transfer_id,
            msg_id,
            file_name,
            rel_path: String::new(),
            total_size: meta.len(),
        })
    }

    /// Recursively walks `folder_path` off the async executor and enqueues every regular file with
    /// its preserved relative path (`<FolderName>/sub/file`) onto the streaming send queue under
    /// one shared `folder` message `msg_id`.
    pub async fn enqueue_folder_send(
        &self,
        target_user_id: UserId,
        folder_path: PathBuf,
    ) -> Result<FolderSendReport, CoreError> {
        if self.state.is_user_blocked(&target_user_id) {
            return Err(CoreError::PeerBlocked);
        }
        let local_uid = self.user_id();
        if target_user_id == local_uid {
            let local_did = self.device_id();
            let device_count = self.state.own_non_revoked_device_count().await;
            if device_count >= 3 {
                let policy = self.state.get_multi_device_file_policy();
                match policy.mode {
                    MultiDeviceFileMode::PrimaryDevice => {
                        let effective_primary = self.state.refresh_primary_device_flag().await;
                        let online_own = self.state.own_other_online_devices();
                        if let Some(primary_did) = effective_primary
                            && primary_did != local_did
                            && online_own.contains(&primary_did)
                            && is_device_auto_receive_enabled(&policy, &primary_did, true)
                        {
                            return self
                                .enqueue_folder_send_to_device_inner(
                                    primary_did,
                                    folder_path,
                                    Some(SELF_CONV_ID.to_string()),
                                    true,
                                )
                                .await;
                        }
                        return self.enqueue_local_only_self_folder(folder_path).await;
                    }
                    MultiDeviceFileMode::AskAll => {
                        return self.enqueue_local_only_self_folder(folder_path).await;
                    }
                }
            }
            let devices = self.state.online_devices_for_user(&target_user_id);
            let target_did = devices.first().copied().ok_or(CoreError::PeerOffline)?;
            return self
                .enqueue_folder_send_to_device_inner(
                    target_did,
                    folder_path,
                    Some(SELF_CONV_ID.to_string()),
                    true,
                )
                .await;
        }
        let devices = self.state.online_devices_for_user(&target_user_id);
        let target_did = devices.first().copied().ok_or(CoreError::PeerOffline)?;
        self.enqueue_folder_send_to_device_inner(
            target_did,
            folder_path,
            Some(dm_conv_id(&target_user_id)),
            true,
        )
        .await
    }

    async fn enqueue_local_only_self_folder(
        &self,
        folder_path: PathBuf,
    ) -> Result<FolderSendReport, CoreError> {
        let folder_path_bg = folder_path.clone();
        let (folder_name, entries) =
            tokio::task::spawn_blocking(move || collect_folder_entries(&folder_path_bg))
                .await
                .map_err(|e| CoreError::TaskJoin(e.to_string()))??;
        if entries.is_empty() {
            return Err(CoreError::InvalidArgument(format!(
                "folder contains no regular files: {}",
                folder_path.display()
            )));
        }

        let now_ms = now_unix_ms() as i64;
        let conv_id = SELF_CONV_ID.to_string();
        self.state
            .ensure_conversation_for_id(&conv_id, now_ms)
            .await?;

        let msg_id = ulid::Ulid::new().to_string();
        let local_uid = self.user_id();
        let local_did = self.device_id();
        let local_did_hex = id_to_hex(&local_did);
        let total_bytes: u64 = entries.iter().map(|e| e.size).sum();

        let summary_json = serde_json::json!({
            "folder_name": folder_name,
            "total_files": entries.len(),
            "total_bytes": total_bytes,
        })
        .to_string();

        let sort_ts = self.state.next_sort_ts(&conv_id, now_ms).await;
        self.state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: msg_id.clone(),
                    conv_id: conv_id.clone(),
                    sender_uid: id_to_hex(&local_uid),
                    sender_did: local_did_hex.clone(),
                    msg_type: MessageType::Folder,
                    content: summary_json,
                    reply_to_id: None,
                    status: MessageStatus::Sent,
                    created_at: now_ms,
                    sort_ts,
                    extra_json: None,
                },
                Some(folder_name.clone()),
            )
            .await?;

        let chunk_size = self.state.config.file_policy.chunk_size;
        let clamped_chunk_size = chunk_size.clamp(1, lm_proto::MAX_CHUNK_SIZE);
        let mut transfers = Vec::with_capacity(entries.len());
        let mut work_items = Vec::with_capacity(entries.len());

        for entry in entries {
            let transfer_id = ulid::Ulid::new().to_string();
            let ft_record = FileTransferRecord {
                transfer_id: transfer_id.clone(),
                msg_id: msg_id.clone(),
                direction: TransferDirection::Send,
                peer_did: local_did_hex.clone(),
                file_name: entry.file_name.clone(),
                rel_path: entry.rel_path.clone(),
                total_size: entry.size,
                chunk_size,
                blake3_hash: None,
                local_path: entry.abs_path.to_string_lossy().into_owned(),
                chunk_bitmap: Vec::new(),
                transferred: entry.size,
                state: TransferState::Queued,
                updated_at: now_ms,
                has_remote_copy: false,
            };
            self.state
                .storage
                .upsert_file_transfer(ft_record.clone())
                .await?;
            transfers.push(QueuedTransferInfo {
                transfer_id: transfer_id.clone(),
                msg_id: msg_id.clone(),
                file_name: entry.file_name.clone(),
                rel_path: entry.rel_path.clone(),
                total_size: entry.size,
            });
            work_items.push((ft_record, entry));
        }

        let st_bg = Arc::clone(&self.state);
        let bg_msg_id = msg_id.clone();
        let bg_conv_id = conv_id.clone();
        tokio::spawn(async move {
            let mut meta_items = Vec::with_capacity(work_items.len());
            for (ft_record, entry) in work_items {
                let path_for_hash = entry.abs_path.clone();
                let hash_res =
                    tokio::task::spawn_blocking(move || hash_file_blake3_sync(&path_for_hash))
                        .await;
                let (hashed_size, blake3_bytes) = match hash_res {
                    Ok(Ok(pair)) => pair,
                    Ok(Err(err)) => {
                        warn!(%err, transfer_id = %ft_record.transfer_id, "failed hashing local folder entry");
                        let is_canceled_mem = st_bg
                            .canceled_transfers
                            .lock()
                            .map(|mut set| set.remove(&ft_record.transfer_id))
                            .unwrap_or(false);
                        let current_state = st_bg
                            .storage
                            .get_file_transfer(ft_record.transfer_id.clone())
                            .await
                            .ok()
                            .flatten()
                            .map(|r| r.state);
                        if !is_canceled_mem && current_state != Some(TransferState::Canceled) {
                            let _ = st_bg
                                .storage
                                .update_transfer_state(
                                    ft_record.transfer_id,
                                    TransferState::Failed,
                                    None,
                                    now_unix_ms() as i64,
                                )
                                .await;
                        }
                        continue;
                    }
                    Err(err) => {
                        warn!(%err, transfer_id = %ft_record.transfer_id, "hash task join error for folder entry");
                        continue;
                    }
                };
                let Some(updated) = finalize_local_only_self_transfer(
                    &st_bg,
                    ft_record,
                    hashed_size,
                    blake3_bytes,
                    now_unix_ms() as i64,
                )
                .await
                else {
                    continue;
                };
                st_bg.emit(CoreEvent::FileTransferCompleted {
                    transfer_id: updated.transfer_id.clone(),
                    direction: TransferDirection::Send,
                    file_name: entry.file_name.clone(),
                    rel_path: entry.rel_path.clone(),
                    total_size: hashed_size,
                    local_path: entry.abs_path,
                    instant_matched: false,
                });
                let item = FileTransferMetaItem {
                    transfer_id: updated.transfer_id,
                    msg_id: bg_msg_id.clone(),
                    conv_id: bg_conv_id.clone(),
                    sender_uid: local_uid,
                    sender_did: local_did,
                    origin_peer_did: local_did,
                    file_name: entry.file_name,
                    rel_path: entry.rel_path,
                    total_size: hashed_size,
                    chunk_size: clamped_chunk_size,
                    blake3_hash: Some(blake3_bytes),
                    created_at_ms: now_ms.max(0) as u64,
                };
                if item.validate().is_ok() {
                    meta_items.push(item);
                }
            }
            if !meta_items.is_empty() {
                push_file_transfer_meta_to_own_devices(st_bg, meta_items).await;
            }
        });

        Ok(FolderSendReport {
            msg_id,
            conv_id,
            folder_name,
            total_files: transfers.len(),
            total_bytes,
            transfers,
        })
    }

    /// Enqueues a recursive folder streaming send targeting a specific `target_device_id`.
    pub async fn enqueue_folder_send_to_device(
        &self,
        target_device_id: DeviceId,
        folder_path: PathBuf,
        conv_id: Option<String>,
    ) -> Result<FolderSendReport, CoreError> {
        self.enqueue_folder_send_to_device_inner(target_device_id, folder_path, conv_id, false)
            .await
    }

    async fn enqueue_folder_send_to_device_inner(
        &self,
        target_device_id: DeviceId,
        folder_path: PathBuf,
        conv_id: Option<String>,
        exclude_target_from_meta: bool,
    ) -> Result<FolderSendReport, CoreError> {
        let folder_path_bg = folder_path.clone();
        let (folder_name, entries) =
            tokio::task::spawn_blocking(move || collect_folder_entries(&folder_path_bg))
                .await
                .map_err(|e| CoreError::TaskJoin(e.to_string()))??;

        if entries.is_empty() {
            return Err(CoreError::InvalidArgument(format!(
                "folder contains no regular files: {}",
                folder_path.display()
            )));
        }

        let now_ms = now_unix_ms() as i64;
        let conv_id = conv_id.unwrap_or_else(|| {
            self.state
                .user_for_device(&target_device_id)
                .map(|u| dm_conv_id(&u))
                .unwrap_or_else(|| format!("dm:{}", id_to_hex(&target_device_id)))
        });
        self.state
            .ensure_conversation_for_id(&conv_id, now_ms)
            .await?;

        let msg_id = ulid::Ulid::new().to_string();
        let local_uid = self.user_id();
        let local_did = self.device_id();
        let total_bytes: u64 = entries.iter().map(|e| e.size).sum();

        let summary_json = serde_json::json!({
            "folder_name": folder_name,
            "total_files": entries.len(),
            "total_bytes": total_bytes,
        })
        .to_string();

        let sort_ts = self.state.next_sort_ts(&conv_id, now_ms).await;
        self.state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: msg_id.clone(),
                    conv_id: conv_id.clone(),
                    sender_uid: id_to_hex(&local_uid),
                    sender_did: id_to_hex(&local_did),
                    msg_type: MessageType::Folder,
                    content: summary_json,
                    reply_to_id: None,
                    status: MessageStatus::Sending,
                    created_at: now_ms,
                    sort_ts,
                    extra_json: None,
                },
                Some(folder_name.clone()),
            )
            .await?;

        let mut transfers = Vec::with_capacity(entries.len());
        let mut meta_items = Vec::with_capacity(entries.len());
        let peer_did_hex = id_to_hex(&target_device_id);
        let chunk_size = self.state.config.file_policy.chunk_size;
        let clamped_chunk_size = chunk_size.clamp(1, lm_proto::MAX_CHUNK_SIZE);

        for entry in entries {
            let transfer_id = ulid::Ulid::new().to_string();
            self.state
                .storage
                .upsert_file_transfer(FileTransferRecord {
                    transfer_id: transfer_id.clone(),
                    msg_id: msg_id.clone(),
                    direction: TransferDirection::Send,
                    peer_did: peer_did_hex.clone(),
                    file_name: entry.file_name.clone(),
                    rel_path: entry.rel_path.clone(),
                    total_size: entry.size,
                    chunk_size,
                    blake3_hash: None,
                    local_path: entry.abs_path.to_string_lossy().into_owned(),
                    chunk_bitmap: Vec::new(),
                    transferred: 0,
                    state: TransferState::Queued,
                    updated_at: now_ms,
                    has_remote_copy: false,
                })
                .await?;

            self.state
                .send_queue_tx
                .send(QueuedSendJob {
                    transfer_id: transfer_id.clone(),
                    msg_id: msg_id.clone(),
                    target_device_id,
                    source_path: entry.abs_path,
                    file_name: entry.file_name.clone(),
                    rel_path: entry.rel_path.clone(),
                    total_size: entry.size,
                    chunk_size,
                    mime_type: "application/octet-stream".to_string(),
                    is_cas_media: false,
                })
                .await
                .map_err(|_| CoreError::ShuttingDown)?;

            if !is_system_transfer_msg_id(&msg_id) {
                let item = FileTransferMetaItem {
                    transfer_id: transfer_id.clone(),
                    msg_id: msg_id.clone(),
                    conv_id: conv_id.clone(),
                    sender_uid: local_uid,
                    sender_did: local_did,
                    origin_peer_did: local_did,
                    file_name: entry.file_name.clone(),
                    rel_path: entry.rel_path.clone(),
                    total_size: entry.size,
                    chunk_size: clamped_chunk_size,
                    blake3_hash: None,
                    created_at_ms: now_ms.max(0) as u64,
                };
                if item.validate().is_ok() {
                    meta_items.push(item);
                }
            }

            transfers.push(QueuedTransferInfo {
                transfer_id,
                msg_id: msg_id.clone(),
                file_name: entry.file_name,
                rel_path: entry.rel_path,
                total_size: entry.size,
            });
        }

        if !meta_items.is_empty() {
            let st_meta = Arc::clone(&self.state);
            let exclude = exclude_target_from_meta.then_some(target_device_id);
            tokio::spawn(async move {
                push_file_transfer_meta_to_own_devices_except(st_meta, meta_items, exclude).await;
            });
        }

        Ok(FolderSendReport {
            msg_id,
            conv_id,
            folder_name,
            total_files: transfers.len(),
            total_bytes,
            transfers,
        })
    }

    /// Direct synchronous-await file send to a peer device (useful for CLI oneshot & deterministic tests).
    pub async fn send_file_now_to_device(
        &self,
        target_device_id: DeviceId,
        file_path: PathBuf,
    ) -> Result<FileSendResult, CoreError> {
        let net = self.state.net()?;
        let mut req = SendFileRequest::from_path(file_path)?;
        req.chunk_size = self.state.config.file_policy.chunk_size;
        let state = Arc::clone(&self.state);
        let res = net
            .send_file_to_peer(target_device_id, req, move |prog| {
                state.emit(CoreEvent::FileTransferProgress(prog));
            })
            .await?;
        Ok(res)
    }

    /// Direct synchronous-await file send to an explicit `SocketAddr` (manual IP / CLI oneshot).
    pub async fn send_file_now_to_addr(
        &self,
        addr: SocketAddr,
        file_path: PathBuf,
    ) -> Result<FileSendResult, CoreError> {
        let net = self.state.net()?;
        let mut req = SendFileRequest::from_path(file_path)?;
        req.chunk_size = self.state.config.file_policy.chunk_size;
        let state = Arc::clone(&self.state);
        let res = net
            .send_file(addr, None, req, move |prog| {
                state.emit(CoreEvent::FileTransferProgress(prog));
            })
            .await?;
        Ok(res)
    }

    /// Pauses an active or queued transfer using a cooperative stop token, preserving any
    /// already-verified `.part` chunks and `chunk_bitmap` in SQLite for lossless resume.
    pub async fn pause_transfer(&self, transfer_id: String) -> Result<bool, CoreError> {
        let Some(rec) = self
            .state
            .storage
            .get_file_transfer(transfer_id.clone())
            .await?
        else {
            return Ok(false);
        };
        if rec.state.is_ended() || rec.state == TransferState::PendingManual {
            return Ok(false);
        }
        self.state.remove_authorized_pull(&transfer_id);
        let signaled = self.state.request_transfer_pause(&transfer_id);
        let updated = self
            .state
            .storage
            .update_transfer_state(
                transfer_id,
                TransferState::Paused,
                None,
                now_unix_ms() as i64,
            )
            .await?;
        Ok(updated || signaled)
    }

    /// Resumes a paused/failed transfer (or triggers on-demand pull for a `pending_manual` card).
    /// - For outbound (`Send`) records: re-enqueues onto the streaming send worker reusing the
    ///   original `transfer_id` and `msg_id` (receiver resumes from `.part` + `chunk_bitmap`).
    /// - For inbound (`Recv`) records: authorizes the receive path locally and sends
    ///   `ControlFrame::FilePullRequest` to the sender to re-stream from the breakpoint.
    pub async fn resume_transfer(&self, transfer_id: String) -> Result<bool, CoreError> {
        let Some(rec) = self
            .state
            .storage
            .get_file_transfer(transfer_id.clone())
            .await?
        else {
            return Ok(false);
        };
        match rec.state {
            TransferState::Paused | TransferState::Failed | TransferState::PendingManual => {}
            _ => return Ok(false),
        }

        match rec.direction {
            TransferDirection::Send => {
                let source_path = PathBuf::from(&rec.local_path);
                let file_len = match tokio::fs::metadata(&source_path).await {
                    Ok(meta) if meta.is_file() => meta.len(),
                    _ => {
                        return Err(CoreError::InvalidArgument(
                            "原文件已移动或删除，无法继续发送".to_string(),
                        ));
                    }
                };
                let target_did = hex_to_id(&rec.peer_did)
                    .map_err(|_| CoreError::InvalidArgument("无效的接收端设备标识".to_string()))?;
                if let Ok(mut set) = self.state.canceled_transfers.lock() {
                    set.remove(&transfer_id);
                }
                self.state
                    .storage
                    .update_transfer_state(
                        transfer_id.clone(),
                        TransferState::Queued,
                        None,
                        now_unix_ms() as i64,
                    )
                    .await?;
                let job = QueuedSendJob {
                    transfer_id: rec.transfer_id,
                    msg_id: rec.msg_id,
                    target_device_id: target_did,
                    source_path,
                    file_name: rec.file_name,
                    rel_path: rec.rel_path,
                    total_size: file_len,
                    chunk_size: rec.chunk_size.clamp(1, lm_proto::MAX_CHUNK_SIZE),
                    mime_type: "application/octet-stream".to_string(),
                    is_cas_media: false,
                };
                self.state
                    .send_queue_tx
                    .send(job)
                    .await
                    .map_err(|_| CoreError::ShuttingDown)?;
                Ok(true)
            }
            TransferDirection::Recv => {
                self.request_incoming_file(transfer_id, None).await?;
                Ok(true)
            }
        }
    }

    /// Cancels a queued or active transfer (signaling any active stop token to delete `.part`).
    pub async fn cancel_transfer(&self, transfer_id: String) -> Result<bool, CoreError> {
        self.state.remove_authorized_pull(&transfer_id);
        let signaled = self.state.request_transfer_cancel(&transfer_id);
        let rec_opt = self
            .state
            .storage
            .get_file_transfer(transfer_id.clone())
            .await?;
        if rec_opt
            .as_ref()
            .is_some_and(|r| r.direction == TransferDirection::Send && !r.state.is_ended())
        {
            let mut set = match self.state.canceled_transfers.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            set.insert(transfer_id.clone());
        }
        let updated = self
            .state
            .storage
            .update_transfer_state(
                transfer_id,
                TransferState::Canceled,
                None,
                now_unix_ms() as i64,
            )
            .await?;
        Ok(updated || signaled)
    }

    /// Deletes a single ended (`done`, `failed`, or `canceled`) transfer history record.
    ///
    /// Rejects active transfers and never deletes real files on disk.
    pub async fn delete_transfer_record(&self, transfer_id: String) -> Result<bool, CoreError> {
        let Some(rec) = self
            .state
            .storage
            .get_file_transfer(transfer_id.clone())
            .await?
        else {
            return Ok(false);
        };
        if !rec.state.is_ended() {
            return Err(CoreError::InvalidArgument(
                "进行中的传输任务不可删除，请先取消或等待完成".to_string(),
            ));
        }
        Ok(self
            .state
            .storage
            .delete_ended_file_transfer(transfer_id)
            .await?)
    }

    /// Bulk-clears ended transfer history records according to `scope`.
    ///
    /// Always skips in-progress transfers and never deletes real files on disk.
    pub async fn clear_transfer_records(
        &self,
        scope: TransferCleanupScope,
    ) -> Result<usize, CoreError> {
        Ok(self
            .state
            .storage
            .clear_ended_file_transfers(scope.target_states())
            .await?)
    }

    /// Approves an incoming large file (`pending_manual`, e.g., Android `>20MB` card).
    ///
    /// - If the initial Stream `0x02` is still waiting in `pending_transfers`, accepts it inline.
    /// - Otherwise (initial stream already closed, or resuming a `Paused`/`Failed` receive),
    ///   authorizes the destination path locally and sends `ControlFrame::FilePullRequest` to the
    ///   original sender to re-stream reusing `transfer_id` (supporting `.part` chunk resume).
    pub async fn request_incoming_file(
        &self,
        transfer_id: String,
        custom_save_dir: Option<PathBuf>,
    ) -> Result<(), CoreError> {
        let target = match custom_save_dir {
            Some(dir) => IncomingSaveTarget::Dir(dir),
            None => IncomingSaveTarget::Default,
        };
        self.request_incoming_file_inner(transfer_id, target).await
    }

    /// Approves an incoming large file (`pending_manual`), accepting an in-memory pending stream
    /// inline when available or falling back to multi-source `ControlFrame::FilePullRequest` with
    /// an exact destination file path (e.g., Desktop "Save As...").
    pub async fn accept_or_pull_incoming_file(
        &self,
        transfer_id: String,
        custom_save_path: Option<PathBuf>,
    ) -> Result<(), CoreError> {
        let target = match custom_save_path {
            Some(path) => IncomingSaveTarget::FilePath(path),
            None => IncomingSaveTarget::Default,
        };
        self.request_incoming_file_inner(transfer_id, target).await
    }

    async fn request_incoming_file_inner(
        &self,
        transfer_id: String,
        custom_save_target: IncomingSaveTarget,
    ) -> Result<(), CoreError> {
        request_incoming_file_with_state(&self.state, transfer_id, custom_save_target).await
    }

    /// Approves an incoming large file waiting in `pending_manual` (desktop `[Accept]` or `[Save As...]`).
    pub async fn accept_pending_transfer(
        &self,
        transfer_id: String,
        custom_save_path: Option<PathBuf>,
    ) -> Result<(), CoreError> {
        let entry = {
            let mut guard = match self.state.pending_transfers.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.remove(&transfer_id)
        };
        let Some(entry) = entry else {
            return Err(CoreError::TransferNotFound(transfer_id));
        };
        let _ = entry.decision_tx.send(FileOfferDecision::Accept {
            custom_final_path: custom_save_path,
        });
        if !is_system_transfer_msg_id(&entry.msg_id) {
            let now_ms = now_unix_ms();
            let local_did = self.state.local_device_id();
            self.state
                .record_transfer_claimed(&entry.transfer_id, local_did, false, now_ms);
            let st_claim = Arc::clone(&self.state);
            let claim = FileTransferClaimSync {
                transfer_id: entry.transfer_id,
                claimed_by_device_id: local_did,
                completed: false,
                blake3_hash: None,
                updated_at_ms: now_ms,
            };
            tokio::spawn(async move {
                push_file_transfer_claim_to_own_devices(st_claim, claim).await;
            });
        }
        Ok(())
    }

    /// Declines an incoming large file waiting in `pending_manual` (desktop `[Decline]`).
    pub async fn reject_pending_transfer(&self, transfer_id: String) -> Result<(), CoreError> {
        let entry = {
            let mut guard = match self.state.pending_transfers.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.remove(&transfer_id)
        };
        let Some(entry) = entry else {
            return Err(CoreError::TransferNotFound(transfer_id));
        };
        let _ = self
            .state
            .storage
            .update_transfer_state(
                transfer_id,
                TransferState::Canceled,
                None,
                now_unix_ms() as i64,
            )
            .await;
        let _ = entry.decision_tx.send(FileOfferDecision::Reject {
            reason: FileRejectReason::UserDeclined,
            detail: "declined by user".to_string(),
        });
        Ok(())
    }

    // -----------------------------------------------------------------------
    // 6. Single-Chat & Group-Chat Read Receipts
    // -----------------------------------------------------------------------

    /// Marks `msg_ids` in `conv_id` as read locally, clears conversation unread count, and pushes
    /// `ControlFrame::ReadReceipt` to the sender(s) / group members and own devices.
    pub async fn mark_messages_read(
        &self,
        conv_id: String,
        msg_ids: Vec<String>,
    ) -> Result<usize, CoreError> {
        let _ = self.state.storage.clear_unread(conv_id.clone()).await?;
        if msg_ids.is_empty() {
            return Ok(0);
        }

        let now_ms = now_unix_ms();
        let local_uid = self.user_id();
        let recorded = self
            .state
            .storage
            .record_read_receipts(msg_ids.clone(), id_to_hex(&local_uid), now_ms as i64)
            .await?;

        let receipt = ReadReceipt {
            conv_id: conv_id.clone(),
            msg_ids,
            reader_uid: local_uid,
            read_at_ms: now_ms,
        };

        let mut target_users = Vec::new();
        if let Some(uid_hex) = conv_id.strip_prefix("dm:") {
            if let Ok(uid) = hex_to_id(uid_hex)
                && uid != local_uid
            {
                target_users.push(uid);
            }
        } else if let Some(gid) = conv_id.strip_prefix("grp:") {
            for m in self
                .state
                .storage
                .list_group_members(gid.to_string())
                .await?
            {
                if let Ok(uid) = hex_to_id(&m.user_id)
                    && uid != local_uid
                {
                    target_users.push(uid);
                }
            }
        }

        if let Ok(net) = self.state.net() {
            if self.state.send_read_receipts.load(Ordering::Acquire) {
                for uid in target_users {
                    if self.state.is_user_blocked(&uid) {
                        continue;
                    }
                    for did in self.state.online_devices_for_user(&uid) {
                        let _ = net
                            .send_control_frame_to_peer(
                                did,
                                ControlFrame::ReadReceipt(receipt.clone()),
                                false,
                            )
                            .await;
                    }
                }
            }
            for own_did in self.state.own_other_online_devices() {
                let _ = net
                    .send_control_frame_to_peer(
                        own_did,
                        ControlFrame::ReadReceipt(receipt.clone()),
                        false,
                    )
                    .await;
            }
        }

        Ok(recorded)
    }

    pub async fn get_message_read_receipts(
        &self,
        msg_id: String,
    ) -> Result<Vec<ReadReceiptRecord>, CoreError> {
        Ok(self.state.storage.list_read_receipts(msg_id).await?)
    }

    pub async fn get_group_message_read_status(
        &self,
        group_id: String,
        msg_id: String,
    ) -> Result<GroupReadStatus, CoreError> {
        Ok(self
            .state
            .storage
            .get_group_message_read_status(group_id, msg_id, None)
            .await?)
    }

    // -----------------------------------------------------------------------
    // 6B. Telegram-Style Message Reactions & Custom CAS Stickers (Fix-4)
    // -----------------------------------------------------------------------

    /// Toggles an emoji reaction by the local user on `msg_id`, persisting the state (with
    /// tombstone on cancel), emitting `CoreEvent::MessageReactionUpdated`, and broadcasting
    /// `ControlFrame::MessageReaction` ONLY to peers advertising `CAP_REACTIONS`.
    pub async fn toggle_message_reaction(
        &self,
        msg_id: String,
        emoji: String,
    ) -> Result<MessageReactionRecord, CoreError> {
        let trimmed = emoji.trim().to_string();
        if trimmed.is_empty() || trimmed.len() > MAX_REACTION_EMOJI_BYTES {
            return Err(CoreError::InvalidArgument(
                "reaction emoji must be 1..=32 UTF-8 bytes".to_string(),
            ));
        }

        let Some(msg) = self.state.storage.get_message(msg_id.clone()).await? else {
            return Err(CoreError::InvalidArgument(format!(
                "message not found: {msg_id}"
            )));
        };

        let local_uid = self.user_id();
        let local_uid_hex = id_to_hex(&local_uid);
        let currently_active = self
            .state
            .storage
            .has_active_reaction(msg_id.clone(), local_uid_hex.clone(), trimmed.clone())
            .await?;
        let removed = currently_active;
        let now_ms = now_unix_ms();

        let rec = MessageReactionRecord {
            msg_id: msg_id.clone(),
            user_id: local_uid_hex,
            emoji: trimmed.clone(),
            removed,
            updated_at: now_ms as i64,
        };
        self.state
            .storage
            .upsert_message_reaction(rec.clone())
            .await?;

        self.state.emit(CoreEvent::MessageReactionUpdated {
            msg_id: msg_id.clone(),
            conv_id: msg.conv_id.clone(),
            user_id: local_uid,
            emoji: trimmed.clone(),
            removed,
            updated_at_ms: now_ms as i64,
        });

        let wire = MessageReaction {
            msg_id,
            conv_id: msg.conv_id.clone(),
            user_id: local_uid,
            emoji: trimmed,
            removed,
            updated_at_ms: now_ms,
        };

        let mut target_users = Vec::new();
        if let Some(uid_hex) = msg.conv_id.strip_prefix("dm:") {
            if let Ok(uid) = hex_to_id(uid_hex)
                && uid != local_uid
            {
                target_users.push(uid);
            }
        } else if let Some(gid) = msg.conv_id.strip_prefix("grp:") {
            for m in self
                .state
                .storage
                .list_group_members(gid.to_string())
                .await?
            {
                if let Ok(uid) = hex_to_id(&m.user_id)
                    && uid != local_uid
                {
                    target_users.push(uid);
                }
            }
        }

        if let Ok(net) = self.state.net() {
            for uid in target_users {
                if self.state.is_user_blocked(&uid) {
                    continue;
                }
                for did in self.state.online_devices_for_user(&uid) {
                    let _ = net
                        .send_control_frame_to_peer_if_capable(
                            did,
                            CAP_REACTIONS,
                            ControlFrame::MessageReaction(wire.clone()),
                            false,
                        )
                        .await;
                }
            }
            for own_did in self.state.own_other_online_devices() {
                let _ = net
                    .send_control_frame_to_peer_if_capable(
                        own_did,
                        CAP_REACTIONS,
                        ControlFrame::MessageReaction(wire.clone()),
                        false,
                    )
                    .await;
            }
        }

        Ok(rec)
    }

    /// Sends a custom sticker (backed by pinned CAS `cas_hash`) into `conv_id` (`self`, `dm:*`,
    /// or `grp:*`), persisting compact `extra_json` locally and delivering an E2EE wire envelope
    /// over Stream `0x01` (with offline outbox support for DMs).
    #[allow(clippy::too_many_arguments)]
    pub async fn send_sticker_message(
        &self,
        conv_id: String,
        cas_hash: String,
        name: String,
        mime_type: String,
        width: u32,
        height: u32,
        reply_to_id: Option<String>,
    ) -> Result<SendMessageReport, CoreError> {
        let now_ms = now_unix_ms();
        let Some((_, bytes)) = self
            .state
            .storage
            .get_cas_object(cas_hash.clone(), now_ms as i64)
            .await?
        else {
            return Err(CoreError::InvalidArgument(format!(
                "sticker CAS object not found: {cas_hash}"
            )));
        };
        if bytes.is_empty() || bytes.len() > MAX_STICKER_BYTES {
            return Err(CoreError::InvalidArgument(
                "sticker payload exceeds 2 MiB limit".to_string(),
            ));
        }

        let local_uid = self.user_id();
        let local_did = self.device_id();
        let clean_name = name.trim().to_string();
        let display_content = if clean_name.is_empty() {
            "自定义表情".to_string()
        } else {
            clean_name.clone()
        };
        let extra = StickerExtra {
            kind: "sticker".to_string(),
            cas_hash: cas_hash.clone(),
            mime_type: mime_type.clone(),
            width,
            height,
            name: clean_name.clone(),
        };
        let extra_json =
            serde_json::to_string(&extra).map_err(|e| CoreError::InvalidArgument(e.to_string()))?;

        let wire_content = serde_json::to_string(&StickerWireEnvelope {
            limes_kind: "sticker".to_string(),
            cas_hash,
            mime_type,
            width,
            height,
            name: clean_name,
            data_b64: encode_base64(&bytes),
        })
        .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;

        let msg_id = ulid::Ulid::new().to_string();

        if conv_id == SELF_CONV_ID {
            let cid = self.state.ensure_self_conversation(now_ms as i64).await?;
            let sort_ts = self.state.next_sort_ts(&cid, now_ms as i64).await;
            let rec = MessageRecord {
                msg_id: msg_id.clone(),
                conv_id: cid.clone(),
                sender_uid: id_to_hex(&local_uid),
                sender_did: id_to_hex(&local_did),
                msg_type: MessageType::Image,
                content: display_content,
                reply_to_id: reply_to_id.clone(),
                status: MessageStatus::Delivered,
                created_at: now_ms as i64,
                sort_ts,
                extra_json: Some(extra_json),
            };
            self.state.storage.insert_message(rec, None).await?;

            let wire = ChatMessage {
                msg_id: msg_id.clone(),
                conv_id: cid.clone(),
                group_id: None,
                sender_uid: local_uid,
                sender_did: local_did,
                msg_type: MessageKind::Image,
                content: wire_content,
                reply_to_id,
                mentions: Vec::new(),
                mention_all: false,
                is_auto_reply: false,
                created_at_ms: now_ms,
            };
            let mut delivered = 0usize;
            if let Ok(net) = self.state.net() {
                for own_did in self.state.own_other_online_devices() {
                    if net.send_chat_to_peer(own_did, wire.clone()).await.is_ok() {
                        delivered += 1;
                    }
                }
            }
            return Ok(SendMessageReport {
                msg_id,
                conv_id: cid,
                delivered_devices: delivered,
                queued_offline: false,
                offline_notice: None,
            });
        }

        if let Some(uid_hex) = conv_id.strip_prefix("dm:") {
            let target_uid = hex_to_id(uid_hex)?;
            if self.state.is_user_blocked(&target_uid) {
                return Err(CoreError::PeerBlocked);
            }
            let cid = self
                .state
                .ensure_dm_conversation(&target_uid, None, now_ms as i64)
                .await?;
            let sort_ts = self.state.next_sort_ts(&cid, now_ms as i64).await;
            let rec = MessageRecord {
                msg_id: msg_id.clone(),
                conv_id: cid.clone(),
                sender_uid: id_to_hex(&local_uid),
                sender_did: id_to_hex(&local_did),
                msg_type: MessageType::Image,
                content: display_content,
                reply_to_id: reply_to_id.clone(),
                status: MessageStatus::Sending,
                created_at: now_ms as i64,
                sort_ts,
                extra_json: Some(extra_json),
            };
            self.state.storage.insert_message(rec, None).await?;

            let wire = ChatMessage {
                msg_id: msg_id.clone(),
                conv_id: cid.clone(),
                group_id: None,
                sender_uid: local_uid,
                sender_did: local_did,
                msg_type: MessageKind::Image,
                content: wire_content,
                reply_to_id,
                mentions: Vec::new(),
                mention_all: false,
                is_auto_reply: false,
                created_at_ms: now_ms,
            };

            let net = self.state.net()?;
            let target_devices = self.state.online_devices_for_user(&target_uid);
            let mut delivered_devices = 0usize;
            for did in &target_devices {
                if net.send_chat_to_peer(*did, wire.clone()).await.is_ok() {
                    delivered_devices += 1;
                }
            }
            for own_did in self.state.own_other_online_devices() {
                let _ = net.send_chat_to_peer(own_did, wire.clone()).await;
            }

            let mut queued_offline = false;
            let mut offline_notice = None;
            if delivered_devices > 0 {
                let _ = self
                    .state
                    .storage
                    .update_message_status(msg_id.clone(), MessageStatus::Delivered)
                    .await;
                self.state.emit(CoreEvent::MessageStatusUpdated {
                    msg_id: msg_id.clone(),
                    conv_id: cid.clone(),
                    status: MessageStatus::Delivered,
                });
            } else {
                queued_offline = true;
                let _ = self
                    .state
                    .storage
                    .update_message_status(msg_id.clone(), MessageStatus::Sent)
                    .await;
                self.state
                    .storage
                    .enqueue_outbox(DeliveryOutboxRecord {
                        msg_id: msg_id.clone(),
                        target_user_id: id_to_hex(&target_uid),
                        attempts: 0,
                        next_retry_at: now_ms as i64,
                        created_at: now_ms as i64,
                    })
                    .await?;
                if let Ok(Some(peer_rec)) =
                    self.state.storage.get_peer(id_to_hex(&target_uid)).await
                    && !peer_rec.offline_notice.trim().is_empty()
                {
                    let notice = peer_rec.offline_notice;
                    self.state.emit(CoreEvent::OfflineNoticeShown {
                        user_id: target_uid,
                        notice: notice.clone(),
                    });
                    offline_notice = Some(notice);
                }
            }

            return Ok(SendMessageReport {
                msg_id,
                conv_id: cid,
                delivered_devices,
                queued_offline,
                offline_notice,
            });
        }

        if let Some(gid) = conv_id.strip_prefix("grp:") {
            let group_id = gid.to_string();
            let Some(group) = self.state.storage.get_group(group_id.clone()).await? else {
                return Err(CoreError::GroupNotFound(group_id));
            };
            let members = self
                .state
                .storage
                .list_group_members(group_id.clone())
                .await?;
            let sort_ts = self.state.next_sort_ts(&group.conv_id, now_ms as i64).await;
            let rec = MessageRecord {
                msg_id: msg_id.clone(),
                conv_id: group.conv_id.clone(),
                sender_uid: id_to_hex(&local_uid),
                sender_did: id_to_hex(&local_did),
                msg_type: MessageType::Image,
                content: display_content,
                reply_to_id: reply_to_id.clone(),
                status: MessageStatus::Sent,
                created_at: now_ms as i64,
                sort_ts,
                extra_json: Some(extra_json),
            };
            self.state.storage.insert_message(rec, None).await?;

            let wire = ChatMessage {
                msg_id: msg_id.clone(),
                conv_id: group.conv_id.clone(),
                group_id: Some(group_id),
                sender_uid: local_uid,
                sender_did: local_did,
                msg_type: MessageKind::Image,
                content: wire_content,
                reply_to_id,
                mentions: Vec::new(),
                mention_all: false,
                is_auto_reply: false,
                created_at_ms: now_ms,
            };

            let net = self.state.net()?;
            let mut delivered_devices = 0usize;
            for m in members {
                let Ok(member_uid) = hex_to_id(&m.user_id) else {
                    continue;
                };
                if member_uid == local_uid || self.state.is_user_blocked(&member_uid) {
                    continue;
                }
                for did in self.state.online_devices_for_user(&member_uid) {
                    if net.send_chat_to_peer(did, wire.clone()).await.is_ok() {
                        delivered_devices += 1;
                    }
                }
            }
            for own_did in self.state.own_other_online_devices() {
                let _ = net.send_chat_to_peer(own_did, wire.clone()).await;
            }
            if delivered_devices > 0 {
                let _ = self
                    .state
                    .storage
                    .update_message_status(msg_id.clone(), MessageStatus::Delivered)
                    .await;
            }
            return Ok(SendMessageReport {
                msg_id,
                conv_id: group.conv_id,
                delivered_devices,
                queued_offline: false,
                offline_notice: None,
            });
        }

        Err(CoreError::InvalidArgument(format!(
            "unknown conversation id: {conv_id}"
        )))
    }

    // -----------------------------------------------------------------------
    // 6C. Collaborative Office Micro-App Cards (Fix-5: Strong-Ack & Poll/Jielong)
    // -----------------------------------------------------------------------

    /// Shared helper delivering a structured collaborative card (`MessageType::Text` + `extra_json`
    /// + wire JSON envelope) to `self`, `dm:*`, or `grp:*` with full outbox & multi-device mirror.
    async fn send_collab_card_inner(
        &self,
        conv_id: String,
        display_content: String,
        extra_json: String,
        wire_content: String,
        reply_to_id: Option<String>,
    ) -> Result<SendMessageReport, CoreError> {
        let now_ms = now_unix_ms();
        let local_uid = self.user_id();
        let local_did = self.device_id();
        let msg_id = ulid::Ulid::new().to_string();

        if conv_id == SELF_CONV_ID {
            let cid = self.state.ensure_self_conversation(now_ms as i64).await?;
            let sort_ts = self.state.next_sort_ts(&cid, now_ms as i64).await;
            let rec = MessageRecord {
                msg_id: msg_id.clone(),
                conv_id: cid.clone(),
                sender_uid: id_to_hex(&local_uid),
                sender_did: id_to_hex(&local_did),
                msg_type: MessageType::Text,
                content: display_content,
                reply_to_id: reply_to_id.clone(),
                status: MessageStatus::Delivered,
                created_at: now_ms as i64,
                sort_ts,
                extra_json: Some(extra_json),
            };
            self.state.storage.insert_message(rec, None).await?;

            let wire = ChatMessage {
                msg_id: msg_id.clone(),
                conv_id: cid.clone(),
                group_id: None,
                sender_uid: local_uid,
                sender_did: local_did,
                msg_type: MessageKind::Text,
                content: wire_content,
                reply_to_id,
                mentions: Vec::new(),
                mention_all: false,
                is_auto_reply: false,
                created_at_ms: now_ms,
            };
            let mut delivered = 0usize;
            if let Ok(net) = self.state.net() {
                for own_did in self.state.own_other_online_devices() {
                    if net.send_chat_to_peer(own_did, wire.clone()).await.is_ok() {
                        delivered += 1;
                    }
                }
            }
            return Ok(SendMessageReport {
                msg_id,
                conv_id: cid,
                delivered_devices: delivered,
                queued_offline: false,
                offline_notice: None,
            });
        }

        if let Some(uid_hex) = conv_id.strip_prefix("dm:") {
            let target_uid = hex_to_id(uid_hex)?;
            if self.state.is_user_blocked(&target_uid) {
                return Err(CoreError::PeerBlocked);
            }
            let cid = self
                .state
                .ensure_dm_conversation(&target_uid, None, now_ms as i64)
                .await?;
            let sort_ts = self.state.next_sort_ts(&cid, now_ms as i64).await;
            let rec = MessageRecord {
                msg_id: msg_id.clone(),
                conv_id: cid.clone(),
                sender_uid: id_to_hex(&local_uid),
                sender_did: id_to_hex(&local_did),
                msg_type: MessageType::Text,
                content: display_content,
                reply_to_id: reply_to_id.clone(),
                status: MessageStatus::Sending,
                created_at: now_ms as i64,
                sort_ts,
                extra_json: Some(extra_json),
            };
            self.state.storage.insert_message(rec, None).await?;

            let wire = ChatMessage {
                msg_id: msg_id.clone(),
                conv_id: cid.clone(),
                group_id: None,
                sender_uid: local_uid,
                sender_did: local_did,
                msg_type: MessageKind::Text,
                content: wire_content,
                reply_to_id,
                mentions: Vec::new(),
                mention_all: false,
                is_auto_reply: false,
                created_at_ms: now_ms,
            };

            let net = self.state.net()?;
            let target_devices = self.state.online_devices_for_user(&target_uid);
            let mut delivered_devices = 0usize;
            for did in &target_devices {
                if net.send_chat_to_peer(*did, wire.clone()).await.is_ok() {
                    delivered_devices += 1;
                }
            }
            for own_did in self.state.own_other_online_devices() {
                let _ = net.send_chat_to_peer(own_did, wire.clone()).await;
            }

            let mut queued_offline = false;
            let mut offline_notice = None;
            if delivered_devices > 0 {
                let _ = self
                    .state
                    .storage
                    .update_message_status(msg_id.clone(), MessageStatus::Delivered)
                    .await;
                self.state.emit(CoreEvent::MessageStatusUpdated {
                    msg_id: msg_id.clone(),
                    conv_id: cid.clone(),
                    status: MessageStatus::Delivered,
                });
            } else {
                queued_offline = true;
                let _ = self
                    .state
                    .storage
                    .update_message_status(msg_id.clone(), MessageStatus::Sent)
                    .await;
                self.state
                    .storage
                    .enqueue_outbox(DeliveryOutboxRecord {
                        msg_id: msg_id.clone(),
                        target_user_id: id_to_hex(&target_uid),
                        attempts: 0,
                        next_retry_at: now_ms as i64,
                        created_at: now_ms as i64,
                    })
                    .await?;
                if let Ok(Some(peer_rec)) =
                    self.state.storage.get_peer(id_to_hex(&target_uid)).await
                    && !peer_rec.offline_notice.trim().is_empty()
                {
                    let notice = peer_rec.offline_notice;
                    self.state.emit(CoreEvent::OfflineNoticeShown {
                        user_id: target_uid,
                        notice: notice.clone(),
                    });
                    offline_notice = Some(notice);
                }
            }

            return Ok(SendMessageReport {
                msg_id,
                conv_id: cid,
                delivered_devices,
                queued_offline,
                offline_notice,
            });
        }

        if let Some(gid) = conv_id.strip_prefix("grp:") {
            let group_id = gid.to_string();
            let Some(group) = self.state.storage.get_group(group_id.clone()).await? else {
                return Err(CoreError::GroupNotFound(group_id));
            };
            let members = self
                .state
                .storage
                .list_group_members(group_id.clone())
                .await?;
            let sort_ts = self.state.next_sort_ts(&group.conv_id, now_ms as i64).await;
            let rec = MessageRecord {
                msg_id: msg_id.clone(),
                conv_id: group.conv_id.clone(),
                sender_uid: id_to_hex(&local_uid),
                sender_did: id_to_hex(&local_did),
                msg_type: MessageType::Text,
                content: display_content,
                reply_to_id: reply_to_id.clone(),
                status: MessageStatus::Sent,
                created_at: now_ms as i64,
                sort_ts,
                extra_json: Some(extra_json),
            };
            self.state.storage.insert_message(rec, None).await?;

            let wire = ChatMessage {
                msg_id: msg_id.clone(),
                conv_id: group.conv_id.clone(),
                group_id: Some(group_id),
                sender_uid: local_uid,
                sender_did: local_did,
                msg_type: MessageKind::Text,
                content: wire_content,
                reply_to_id,
                mentions: Vec::new(),
                mention_all: false,
                is_auto_reply: false,
                created_at_ms: now_ms,
            };

            let net = self.state.net()?;
            let mut delivered_devices = 0usize;
            for m in members {
                let Ok(member_uid) = hex_to_id(&m.user_id) else {
                    continue;
                };
                if member_uid == local_uid || self.state.is_user_blocked(&member_uid) {
                    continue;
                }
                for did in self.state.online_devices_for_user(&member_uid) {
                    if net.send_chat_to_peer(did, wire.clone()).await.is_ok() {
                        delivered_devices += 1;
                    }
                }
            }
            for own_did in self.state.own_other_online_devices() {
                let _ = net.send_chat_to_peer(own_did, wire.clone()).await;
            }
            if delivered_devices > 0 {
                let _ = self
                    .state
                    .storage
                    .update_message_status(msg_id.clone(), MessageStatus::Delivered)
                    .await;
            }
            return Ok(SendMessageReport {
                msg_id,
                conv_id: group.conv_id,
                delivered_devices,
                queued_offline: false,
                offline_notice: None,
            });
        }

        Err(CoreError::InvalidArgument(format!(
            "unknown conversation id: {conv_id}"
        )))
    }

    /// Sends a strong-ack notification card ("需要确认") into `conv_id`. Recipients click "已收到"
    /// to send back an authenticated `CardActionKind::AckConfirm` frame.
    pub async fn send_ack_notice(
        &self,
        conv_id: String,
        title: String,
        body: String,
        reply_to_id: Option<String>,
    ) -> Result<SendMessageReport, CoreError> {
        let clean_body = body.trim().to_string();
        if clean_body.is_empty() {
            return Err(CoreError::InvalidArgument("通知正文不能为空".to_string()));
        }
        let clean_title: String = title.trim().chars().take(80).collect();
        let extra = AckNoticeExtra {
            kind: "ack_notice".to_string(),
            title: clean_title.clone(),
            require_ack: true,
            acks: BTreeMap::new(),
        };
        let extra_json =
            serde_json::to_string(&extra).map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
        let wire_content = serde_json::to_string(&CardWireEnvelope::AckNotice {
            title: clean_title,
            body: clean_body.clone(),
            acks: BTreeMap::new(),
        })
        .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;

        self.send_collab_card_inner(conv_id, clean_body, extra_json, wire_content, reply_to_id)
            .await
    }

    /// Sends a lightweight Poll (`Single` / `Multi`) or Jielong (`Jielong`) card into `conv_id`.
    #[allow(clippy::too_many_arguments)]
    pub async fn send_poll_card(
        &self,
        conv_id: String,
        mode: PollMode,
        title: String,
        description: String,
        options: Vec<String>,
        reply_to_id: Option<String>,
    ) -> Result<SendMessageReport, CoreError> {
        let clean_title: String = title.trim().chars().take(120).collect();
        if clean_title.is_empty() {
            return Err(CoreError::InvalidArgument("标题不能为空".to_string()));
        }
        let clean_desc: String = description.trim().chars().take(300).collect();
        let option_items: Vec<PollOptionItem> = if mode == PollMode::Jielong {
            Vec::new()
        } else {
            let cleaned: Vec<PollOptionItem> = options
                .into_iter()
                .map(|s| s.trim().chars().take(80).collect::<String>())
                .filter(|s| !s.is_empty())
                .take(MAX_POLL_OPTIONS)
                .enumerate()
                .map(|(idx, label)| PollOptionItem {
                    id: format!("opt_{}", idx + 1),
                    label,
                })
                .collect();
            if cleaned.len() < 2 {
                return Err(CoreError::InvalidArgument(
                    "投票至少需要 2 个有效选项".to_string(),
                ));
            }
            cleaned
        };

        let display_content = if clean_desc.is_empty() {
            clean_title.clone()
        } else {
            format!("{clean_title}\n{clean_desc}")
        };
        let extra = PollCardExtra {
            kind: "poll".to_string(),
            mode,
            title: clean_title.clone(),
            description: clean_desc.clone(),
            options: option_items.clone(),
            closed: false,
            closed_at: 0,
            votes: BTreeMap::new(),
            entries: BTreeMap::new(),
        };
        let extra_json =
            serde_json::to_string(&extra).map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
        let wire_content = serde_json::to_string(&CardWireEnvelope::Poll {
            mode,
            title: clean_title,
            description: clean_desc,
            options: option_items,
            closed: false,
            closed_at: 0,
            votes: BTreeMap::new(),
            entries: BTreeMap::new(),
        })
        .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;

        self.send_collab_card_inner(
            conv_id,
            display_content,
            extra_json,
            wire_content,
            reply_to_id,
        )
        .await
    }

    /// Applies an interactive card action (`AckConfirm`, `PollVote`, `JielongSubmit`, or
    /// `PollClose`) locally with LWW semantics, emits `CoreEvent::CardUpdated`, and broadcasts
    /// `ControlFrame::CardAction` to all capable (`CAP_COLLAB_CARDS`) peers in the conversation.
    pub async fn submit_card_action(
        &self,
        msg_id: String,
        action: CardActionKind,
    ) -> Result<String, CoreError> {
        let Some(msg) = self.state.storage.get_message(msg_id.clone()).await? else {
            return Err(CoreError::InvalidArgument(format!(
                "message not found: {msg_id}"
            )));
        };
        let Some(local_extra) = msg.extra_json.as_deref() else {
            return Err(CoreError::InvalidArgument(
                "target message is not an interactive card".to_string(),
            ));
        };

        let local_uid = self.user_id();
        let local_uid_hex = id_to_hex(&local_uid);
        let now_ms = now_unix_ms();

        let wire = CardAction {
            msg_id: msg_id.clone(),
            conv_id: msg.conv_id.clone(),
            user_id: local_uid,
            action: action.clone(),
            updated_at_ms: now_ms,
        };
        wire.validate()
            .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;

        let updated_json = match merge_card_action_into_extra(
            local_extra,
            &msg.sender_uid,
            &local_uid_hex,
            &action,
            now_ms as i64,
        )? {
            Some(merged) => {
                self.state
                    .storage
                    .update_message_extra_json(msg_id.clone(), Some(merged.clone()))
                    .await?;
                self.state.emit(CoreEvent::CardUpdated {
                    msg_id: msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    extra_json: merged.clone(),
                });
                merged
            }
            None => local_extra.to_string(),
        };

        let mut target_users = Vec::new();
        if let Some(uid_hex) = msg.conv_id.strip_prefix("dm:") {
            if let Ok(uid) = hex_to_id(uid_hex)
                && uid != local_uid
            {
                target_users.push(uid);
            }
        } else if let Some(gid) = msg.conv_id.strip_prefix("grp:") {
            for m in self
                .state
                .storage
                .list_group_members(gid.to_string())
                .await?
            {
                if let Ok(uid) = hex_to_id(&m.user_id)
                    && uid != local_uid
                {
                    target_users.push(uid);
                }
            }
        }

        if let Ok(net) = self.state.net() {
            for uid in target_users {
                if self.state.is_user_blocked(&uid) {
                    continue;
                }
                for did in self.state.online_devices_for_user(&uid) {
                    let _ = net
                        .send_control_frame_to_peer_if_capable(
                            did,
                            CAP_COLLAB_CARDS,
                            ControlFrame::CardAction(wire.clone()),
                            false,
                        )
                        .await;
                }
            }
            for own_did in self.state.own_other_online_devices() {
                let _ = net
                    .send_control_frame_to_peer_if_capable(
                        own_did,
                        CAP_COLLAB_CARDS,
                        ControlFrame::CardAction(wire.clone()),
                        false,
                    )
                    .await;
            }
        }

        Ok(updated_json)
    }

    // -----------------------------------------------------------------------
    // 6D. Live Interactive Group Raffle / Draw Cards (Fix-5B)
    // -----------------------------------------------------------------------

    async fn broadcast_raffle_action(
        &self,
        conv_id: &str,
        wire: RaffleAction,
    ) -> Result<(), CoreError> {
        let local_uid = self.user_id();
        let mut target_users = Vec::new();
        if let Some(uid_hex) = conv_id.strip_prefix("dm:") {
            if let Ok(uid) = hex_to_id(uid_hex)
                && uid != local_uid
            {
                target_users.push(uid);
            }
        } else if let Some(gid) = conv_id.strip_prefix("grp:") {
            for m in self
                .state
                .storage
                .list_group_members(gid.to_string())
                .await?
            {
                if let Ok(uid) = hex_to_id(&m.user_id)
                    && uid != local_uid
                {
                    target_users.push(uid);
                }
            }
        }

        if let Ok(net) = self.state.net() {
            for uid in target_users {
                if self.state.is_user_blocked(&uid) {
                    continue;
                }
                for did in self.state.online_devices_for_user(&uid) {
                    let _ = net
                        .send_control_frame_to_peer_if_capable(
                            did,
                            CAP_INTERACTIVE_RAFFLE,
                            ControlFrame::RaffleAction(wire.clone()),
                            false,
                        )
                        .await;
                }
            }
            for own_did in self.state.own_other_online_devices() {
                let _ = net
                    .send_control_frame_to_peer_if_capable(
                        own_did,
                        CAP_INTERACTIVE_RAFFLE,
                        ControlFrame::RaffleAction(wire.clone()),
                        false,
                    )
                    .await;
            }
        }
        Ok(())
    }

    /// Sends a Mode-1 Live Signup Joint Draw card into `conv_id`.
    /// Members click "参与抽签" to contribute 32B random nonces; when full or triggered by the host,
    /// every node deterministically shuffles via `BLAKE3(msg_id || sorted(user_id || nonce))`.
    #[allow(clippy::too_many_arguments)]
    pub async fn send_signup_raffle_card(
        &self,
        conv_id: String,
        title: String,
        description: String,
        sub_mode: RaffleSubMode,
        draw_count: u16,
        group_count: u16,
        max_participants: Option<u16>,
        reply_to_id: Option<String>,
    ) -> Result<SendMessageReport, CoreError> {
        let clean_title: String = title.trim().chars().take(120).collect();
        if clean_title.is_empty() {
            return Err(CoreError::InvalidArgument("抓阄主题不能为空".to_string()));
        }
        let clean_desc: String = description.trim().chars().take(300).collect();

        let safe_draw = draw_count.clamp(1, 64);
        let safe_group = group_count.clamp(2, 32);
        let safe_max = match max_participants {
            Some(m) => {
                if m < 2 || usize::from(m) > MAX_RAFFLE_PARTICIPANTS {
                    return Err(CoreError::InvalidArgument(format!(
                        "人数上限需在 2 到 {MAX_RAFFLE_PARTICIPANTS} 之间"
                    )));
                }
                if sub_mode == RaffleSubMode::Draw && safe_draw > m {
                    return Err(CoreError::InvalidArgument(
                        "抽取人数不能超过报名人数上限".to_string(),
                    ));
                }
                if sub_mode == RaffleSubMode::Group && safe_group > m {
                    return Err(CoreError::InvalidArgument(
                        "分组数量不能超过报名人数上限".to_string(),
                    ));
                }
                Some(m)
            }
            None => None,
        };

        let display_content = if clean_desc.is_empty() {
            clean_title.clone()
        } else {
            format!("{clean_title}\n{clean_desc}")
        };
        let extra = RaffleCardExtra {
            kind: "raffle".to_string(),
            mode: RaffleCardMode::Signup,
            title: clean_title,
            description: clean_desc,
            sub_mode: Some(sub_mode),
            draw_count: if sub_mode == RaffleSubMode::Draw {
                safe_draw
            } else {
                0
            },
            group_count: if sub_mode == RaffleSubMode::Group {
                safe_group
            } else {
                0
            },
            max_participants: safe_max,
            participants: BTreeMap::new(),
            finalized_participants: Vec::new(),
            reveal_mode: None,
            pool: Vec::new(),
            seed_commit: String::new(),
            host_seed_local: None,
            revealed_seed: None,
            draws: BTreeMap::new(),
            finalized: false,
            finalized_at: 0,
        };
        let extra_json =
            serde_json::to_string(&extra).map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
        let wire_content = serde_json::to_string(&CardWireEnvelope::Raffle(Box::new(
            extra.sanitized_for_wire(),
        )))
        .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;

        self.send_collab_card_inner(
            conv_id,
            display_content,
            extra_json,
            wire_content,
            reply_to_id,
        )
        .await
    }

    /// Sends a Mode-2 Blind Box Lot Cylinder card into `conv_id`.
    /// Publishes `seed_commit = BLAKE3(host_seed)` while keeping `host_seed` strictly local until reveal.
    #[allow(clippy::too_many_arguments)]
    pub async fn send_blind_box_raffle_card(
        &self,
        conv_id: String,
        title: String,
        description: String,
        pool: Vec<String>,
        reveal_mode: BlindBoxRevealMode,
        reply_to_id: Option<String>,
    ) -> Result<SendMessageReport, CoreError> {
        let clean_title: String = title.trim().chars().take(120).collect();
        if clean_title.is_empty() {
            return Err(CoreError::InvalidArgument("盲盒主题不能为空".to_string()));
        }
        let clean_desc: String = description.trim().chars().take(300).collect();
        let clean_pool = sanitize_blind_box_pool(pool)?;

        let host_seed = *generate_pairing_secret();
        let seed_commit = compute_blind_box_commit(&host_seed);
        let host_seed_hex = id_to_hex(&host_seed);

        let display_content = if clean_desc.is_empty() {
            clean_title.clone()
        } else {
            format!("{clean_title}\n{clean_desc}")
        };
        let extra = RaffleCardExtra {
            kind: "raffle".to_string(),
            mode: RaffleCardMode::BlindBox,
            title: clean_title,
            description: clean_desc,
            sub_mode: None,
            draw_count: 0,
            group_count: 0,
            max_participants: None,
            participants: BTreeMap::new(),
            finalized_participants: Vec::new(),
            reveal_mode: Some(reveal_mode),
            pool: clean_pool,
            seed_commit,
            host_seed_local: Some(host_seed_hex),
            revealed_seed: None,
            draws: BTreeMap::new(),
            finalized: false,
            finalized_at: 0,
        };
        let extra_json =
            serde_json::to_string(&extra).map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
        let wire_content = serde_json::to_string(&CardWireEnvelope::Raffle(Box::new(
            extra.sanitized_for_wire(),
        )))
        .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;

        self.send_collab_card_inner(
            conv_id,
            display_content,
            extra_json,
            wire_content,
            reply_to_id,
        )
        .await
    }

    /// Joins a Mode-1 Signup Joint Draw card, contributing a fresh 32-byte random nonce.
    pub async fn join_signup_raffle(&self, msg_id: String) -> Result<String, CoreError> {
        let _guard = self.state.raffle_lock.lock().await;
        let Some(msg) = self.state.storage.get_message(msg_id.clone()).await? else {
            return Err(CoreError::InvalidArgument(format!(
                "message not found: {msg_id}"
            )));
        };
        let Some(local_extra) = msg.extra_json.as_deref() else {
            return Err(CoreError::InvalidArgument(
                "目标消息不是互动抓阄卡片".to_string(),
            ));
        };
        let Some(before) = RaffleCardExtra::parse(local_extra) else {
            return Err(CoreError::InvalidArgument(
                "目标消息不是互动抓阄卡片".to_string(),
            ));
        };
        if before.mode != RaffleCardMode::Signup {
            return Err(CoreError::InvalidArgument(
                "当前卡片不是报名联合开奖模式".to_string(),
            ));
        }

        let local_uid = self.user_id();
        let local_uid_hex = id_to_hex(&local_uid);
        if before.participants.contains_key(&local_uid_hex) {
            return Ok(local_extra.to_string());
        }

        let nonce = *generate_pairing_secret();
        let now_ms = now_unix_ms();
        let join_action = RaffleActionKind::SignupJoin { nonce };
        let wire = RaffleAction {
            msg_id: msg_id.clone(),
            conv_id: msg.conv_id.clone(),
            user_id: local_uid,
            action: join_action.clone(),
            updated_at_ms: now_ms,
        };
        wire.validate()
            .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;

        let updated_json = match merge_raffle_action_into_extra(
            &msg_id,
            local_extra,
            &msg.sender_uid,
            &local_uid_hex,
            &join_action,
            now_ms as i64,
        )? {
            Some(merged) => {
                self.state
                    .storage
                    .update_message_extra_json(msg_id.clone(), Some(merged.clone()))
                    .await?;
                self.state.emit(CoreEvent::CardUpdated {
                    msg_id: msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    extra_json: merged.clone(),
                });
                merged
            }
            None => local_extra.to_string(),
        };

        let mut extra_finalize_wire: Option<RaffleAction> = None;
        if !before.finalized
            && msg.sender_uid == local_uid_hex
            && let Some(after) = RaffleCardExtra::parse(&updated_json)
            && after.finalized
        {
            let mut pairs = Vec::new();
            for uid_hex in &after.finalized_participants {
                if let Some(p) = after.participants.get(uid_hex)
                    && let (Ok(uid), Ok(n)) = (hex_to_id(uid_hex), hex_to_id(&p.nonce_hex))
                {
                    pairs.push((uid, n));
                }
            }
            if !pairs.is_empty() {
                extra_finalize_wire = Some(RaffleAction {
                    msg_id: msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    user_id: local_uid,
                    action: RaffleActionKind::SignupFinalize {
                        participants: pairs,
                    },
                    updated_at_ms: now_unix_ms(),
                });
            }
        }
        drop(_guard);

        self.broadcast_raffle_action(&msg.conv_id, wire).await?;
        if let Some(fin) = extra_finalize_wire {
            self.broadcast_raffle_action(&msg.conv_id, fin).await?;
        }
        Ok(updated_json)
    }

    /// Manually finalizes a Mode-1 Signup Joint Draw card (host only).
    pub async fn finalize_signup_raffle(&self, msg_id: String) -> Result<String, CoreError> {
        let _guard = self.state.raffle_lock.lock().await;
        let Some(msg) = self.state.storage.get_message(msg_id.clone()).await? else {
            return Err(CoreError::InvalidArgument(format!(
                "message not found: {msg_id}"
            )));
        };
        let Some(local_extra) = msg.extra_json.as_deref() else {
            return Err(CoreError::InvalidArgument(
                "目标消息不是互动抓阄卡片".to_string(),
            ));
        };
        let Some(raffle) = RaffleCardExtra::parse(local_extra) else {
            return Err(CoreError::InvalidArgument(
                "目标消息不是互动抓阄卡片".to_string(),
            ));
        };
        if raffle.mode != RaffleCardMode::Signup {
            return Err(CoreError::InvalidArgument(
                "当前卡片不是报名联合开奖模式".to_string(),
            ));
        }
        let local_uid = self.user_id();
        let local_uid_hex = id_to_hex(&local_uid);
        if msg.sender_uid != local_uid_hex {
            return Err(CoreError::InvalidArgument(
                "仅发起人可点击立即开奖".to_string(),
            ));
        }
        if raffle.participants.is_empty() {
            return Err(CoreError::InvalidArgument(
                "尚无成员参与抽签，无法开奖".to_string(),
            ));
        }
        if raffle.sub_mode == Some(RaffleSubMode::Group) && raffle.participants.len() < 2 {
            return Err(CoreError::InvalidArgument(
                "平均分组至少需要 2 人参与".to_string(),
            ));
        }

        let selected =
            select_canonical_signup_participants(&raffle, raffle.max_participants.map(usize::from));
        let mut pairs = Vec::with_capacity(selected.len());
        for (uid_hex, nonce_hex) in selected {
            let uid = hex_to_id(&uid_hex)?;
            let nonce = hex_to_id(&nonce_hex)?;
            pairs.push((uid, nonce));
        }

        let now_ms = now_unix_ms();
        let fin_kind = RaffleActionKind::SignupFinalize {
            participants: pairs,
        };
        let wire = RaffleAction {
            msg_id: msg_id.clone(),
            conv_id: msg.conv_id.clone(),
            user_id: local_uid,
            action: fin_kind.clone(),
            updated_at_ms: now_ms,
        };
        wire.validate()
            .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;

        let updated_json = match merge_raffle_action_into_extra(
            &msg_id,
            local_extra,
            &msg.sender_uid,
            &local_uid_hex,
            &fin_kind,
            now_ms as i64,
        )? {
            Some(merged) => {
                self.state
                    .storage
                    .update_message_extra_json(msg_id.clone(), Some(merged.clone()))
                    .await?;
                self.state.emit(CoreEvent::CardUpdated {
                    msg_id: msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    extra_json: merged.clone(),
                });
                merged
            }
            None => local_extra.to_string(),
        };
        drop(_guard);

        self.broadcast_raffle_action(&msg.conv_id, wire).await?;
        Ok(updated_json)
    }

    /// Draws one unique lot (without replacement) from a Mode-2 Blind Box card.
    /// When called on the host, assigns locally and broadcasts; when called on a member,
    /// requests assignment from the host over Stream `0x01` in 1 RTT.
    pub async fn draw_blind_box_lot(&self, msg_id: String) -> Result<String, CoreError> {
        let local_uid = self.user_id();
        let local_uid_hex = id_to_hex(&local_uid);

        // First inspect state under lock; if host, assign directly.
        let (conv_id, host_uid_hex, is_host) = {
            let _guard = self.state.raffle_lock.lock().await;
            let Some(msg) = self.state.storage.get_message(msg_id.clone()).await? else {
                return Err(CoreError::InvalidArgument(format!(
                    "message not found: {msg_id}"
                )));
            };
            let Some(local_extra) = msg.extra_json.as_deref() else {
                return Err(CoreError::InvalidArgument(
                    "目标消息不是互动抓阄卡片".to_string(),
                ));
            };
            let Some(raffle) = RaffleCardExtra::parse(local_extra) else {
                return Err(CoreError::InvalidArgument(
                    "目标消息不是互动抓阄卡片".to_string(),
                ));
            };
            if raffle.mode != RaffleCardMode::BlindBox {
                return Err(CoreError::InvalidArgument(
                    "当前卡片不是盲盒签筒模式".to_string(),
                ));
            }
            if raffle.draws.contains_key(&local_uid_hex) {
                return Ok(local_extra.to_string());
            }
            if raffle.finalized || next_unclaimed_blind_box_slot(&raffle).is_none() {
                return Err(CoreError::InvalidArgument("盲盒签位已全部抽完".to_string()));
            }

            if msg.sender_uid == local_uid_hex {
                let Some(seed_hex) = raffle.host_seed_local.as_deref() else {
                    return Err(CoreError::InvalidArgument(
                        "当前设备未持有发起人原始种子，无法在本地派签".to_string(),
                    ));
                };
                let host_seed = hex_to_id(seed_hex)?;
                let Some(slot_index) = next_unclaimed_blind_box_slot(&raffle) else {
                    return Err(CoreError::InvalidArgument("盲盒签位已全部抽完".to_string()));
                };
                let deck = compute_blind_box_deck(&msg_id, &host_seed, &raffle.pool);
                let lot_text = if raffle.reveal_mode == Some(BlindBoxRevealMode::Immediate) {
                    deck.get(slot_index as usize).cloned()
                } else {
                    None
                };
                let now_ms = now_unix_ms();
                let assign_kind = RaffleActionKind::BlindBoxDrawAssign {
                    drawer_uid: local_uid,
                    slot_index,
                    lot_text,
                    drawn_at_ms: now_ms,
                };
                let mut latest_json = merge_raffle_action_into_extra(
                    &msg_id,
                    local_extra,
                    &msg.sender_uid,
                    &local_uid_hex,
                    &assign_kind,
                    now_ms as i64,
                )?
                .unwrap_or_else(|| local_extra.to_string());

                let assign_wire = RaffleAction {
                    msg_id: msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    user_id: local_uid,
                    action: assign_kind,
                    updated_at_ms: now_ms,
                };
                let mut reveal_wire: Option<RaffleAction> = None;

                if let Some(after) = RaffleCardExtra::parse(&latest_json)
                    && after.draws.len() >= after.pool.len()
                    && after.revealed_seed.is_none()
                {
                    let reveal_ms = now_unix_ms().max(now_ms + 1);
                    let reveal_kind = RaffleActionKind::BlindBoxReveal { host_seed };
                    if let Some(rev_json) = merge_raffle_action_into_extra(
                        &msg_id,
                        &latest_json,
                        &msg.sender_uid,
                        &local_uid_hex,
                        &reveal_kind,
                        reveal_ms as i64,
                    )? {
                        latest_json = rev_json;
                        reveal_wire = Some(RaffleAction {
                            msg_id: msg_id.clone(),
                            conv_id: msg.conv_id.clone(),
                            user_id: local_uid,
                            action: reveal_kind,
                            updated_at_ms: reveal_ms,
                        });
                    }
                }

                self.state
                    .storage
                    .update_message_extra_json(msg_id.clone(), Some(latest_json.clone()))
                    .await?;
                self.state.emit(CoreEvent::CardUpdated {
                    msg_id: msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    extra_json: latest_json.clone(),
                });
                drop(_guard);

                self.broadcast_raffle_action(&msg.conv_id, assign_wire)
                    .await?;
                if let Some(rev) = reveal_wire {
                    self.broadcast_raffle_action(&msg.conv_id, rev).await?;
                }
                return Ok(latest_json);
            }

            (msg.conv_id, msg.sender_uid, false)
        };

        let _ = is_host;
        let host_uid = hex_to_id(&host_uid_hex)?;
        let host_devices = self.state.online_devices_for_user(&host_uid);
        if host_devices.is_empty() {
            return Err(CoreError::InvalidArgument(
                "发起人当前离线，待对方上线后再抽签".to_string(),
            ));
        }

        let draw_nonce = *generate_pairing_secret();
        let req_frame = RaffleAction {
            msg_id: msg_id.clone(),
            conv_id: conv_id.clone(),
            user_id: local_uid,
            action: RaffleActionKind::BlindBoxDrawRequest { draw_nonce },
            updated_at_ms: now_unix_ms(),
        };

        let net = self.state.net()?;
        let mut reply_action: Option<RaffleAction> = None;
        for did in host_devices {
            match net
                .send_control_frame_to_peer_if_capable(
                    did,
                    CAP_INTERACTIVE_RAFFLE,
                    ControlFrame::RaffleAction(req_frame.clone()),
                    true,
                )
                .await
            {
                Ok(Some(ControlFrame::RaffleAction(act))) => {
                    reply_action = Some(act);
                    break;
                }
                _ => continue,
            }
        }

        let Some(reply) = reply_action else {
            return Err(CoreError::InvalidArgument(
                "未收到发起人签位响应（可能签已抽完或发起人刚离线）".to_string(),
            ));
        };
        reply
            .validate()
            .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
        if id_to_hex(&reply.user_id) != host_uid_hex {
            return Err(CoreError::InvalidArgument(
                "签位响应来源校验失败".to_string(),
            ));
        }

        let _guard = self.state.raffle_lock.lock().await;
        let Some(msg) = self.state.storage.get_message(msg_id.clone()).await? else {
            return Err(CoreError::InvalidArgument(format!(
                "message not found: {msg_id}"
            )));
        };
        let Some(local_extra) = msg.extra_json.as_deref() else {
            return Err(CoreError::InvalidArgument(
                "目标消息不是互动抓阄卡片".to_string(),
            ));
        };
        let updated_json = match merge_raffle_action_into_extra(
            &msg_id,
            local_extra,
            &msg.sender_uid,
            &host_uid_hex,
            &reply.action,
            reply.updated_at_ms as i64,
        )? {
            Some(merged) => {
                self.state
                    .storage
                    .update_message_extra_json(msg_id.clone(), Some(merged.clone()))
                    .await?;
                self.state.emit(CoreEvent::CardUpdated {
                    msg_id: msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    extra_json: merged.clone(),
                });
                merged
            }
            None => local_extra.to_string(),
        };

        Ok(updated_json)
    }

    /// Publishes `host_seed` for a Mode-2 Blind Box card (host only), revealing all lots and enabling
    /// independent commitment verification across the group.
    pub async fn reveal_blind_box_raffle(&self, msg_id: String) -> Result<String, CoreError> {
        let _guard = self.state.raffle_lock.lock().await;
        let Some(msg) = self.state.storage.get_message(msg_id.clone()).await? else {
            return Err(CoreError::InvalidArgument(format!(
                "message not found: {msg_id}"
            )));
        };
        let Some(local_extra) = msg.extra_json.as_deref() else {
            return Err(CoreError::InvalidArgument(
                "目标消息不是互动抓阄卡片".to_string(),
            ));
        };
        let Some(raffle) = RaffleCardExtra::parse(local_extra) else {
            return Err(CoreError::InvalidArgument(
                "目标消息不是互动抓阄卡片".to_string(),
            ));
        };
        if raffle.mode != RaffleCardMode::BlindBox {
            return Err(CoreError::InvalidArgument(
                "当前卡片不是盲盒签筒模式".to_string(),
            ));
        }
        let local_uid = self.user_id();
        let local_uid_hex = id_to_hex(&local_uid);
        if msg.sender_uid != local_uid_hex {
            return Err(CoreError::InvalidArgument(
                "仅盲盒发起人可公布种子揭晓".to_string(),
            ));
        }
        let seed_hex = raffle
            .host_seed_local
            .as_deref()
            .or(raffle.revealed_seed.as_deref())
            .ok_or_else(|| {
                CoreError::InvalidArgument("当前设备未持有发起人原始种子".to_string())
            })?;
        let host_seed = hex_to_id(seed_hex)?;
        let now_ms = now_unix_ms();
        let reveal_kind = RaffleActionKind::BlindBoxReveal { host_seed };
        let wire = RaffleAction {
            msg_id: msg_id.clone(),
            conv_id: msg.conv_id.clone(),
            user_id: local_uid,
            action: reveal_kind.clone(),
            updated_at_ms: now_ms,
        };

        let updated_json = match merge_raffle_action_into_extra(
            &msg_id,
            local_extra,
            &msg.sender_uid,
            &local_uid_hex,
            &reveal_kind,
            now_ms as i64,
        )? {
            Some(merged) => {
                self.state
                    .storage
                    .update_message_extra_json(msg_id.clone(), Some(merged.clone()))
                    .await?;
                self.state.emit(CoreEvent::CardUpdated {
                    msg_id: msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    extra_json: merged.clone(),
                });
                merged
            }
            None => local_extra.to_string(),
        };
        drop(_guard);

        self.broadcast_raffle_action(&msg.conv_id, wire).await?;
        Ok(updated_json)
    }

    // -----------------------------------------------------------------------
    // 7. Office Nudge (15s Sender & Receiver Cooldown + Presence Downgrade)
    // -----------------------------------------------------------------------

    /// Sends a high-priority `NudgeFrame` (with optional custom message `<= 200` chars) to
    /// `target_user_id`, enforcing the 15-second sender cooldown and returning the peer's `NudgeAck`.
    pub async fn send_nudge(
        &self,
        target_user_id: UserId,
        conv_id: Option<String>,
        message: String,
    ) -> Result<NudgeAck, CoreError> {
        if self.state.is_user_blocked(&target_user_id) {
            return Err(CoreError::PeerBlocked);
        }
        if message.chars().count() > MAX_NUDGE_MESSAGE_CHARS {
            return Err(CoreError::InvalidArgument(format!(
                "nudge message exceeds {MAX_NUDGE_MESSAGE_CHARS} characters"
            )));
        }
        if let Err(retry_after_secs) = self.state.nudge_check_send_cooldown(&target_user_id) {
            return Err(CoreError::NudgeRateLimited { retry_after_secs });
        }

        let devices = self.state.online_devices_for_user(&target_user_id);
        let target_did = devices.first().copied().ok_or(CoreError::PeerOffline)?;

        let nudge_id = ulid::Ulid::new().to_string();
        let frame = NudgeFrame {
            nudge_id: nudge_id.clone(),
            conv_id: conv_id.unwrap_or_else(|| dm_conv_id(&target_user_id)),
            sender_uid: self.user_id(),
            sender_did: self.device_id(),
            message,
            sent_at_ms: now_unix_ms(),
        };
        frame.validate()?;

        let net = self.state.net()?;
        let reply = net
            .send_control_frame_to_peer(target_did, ControlFrame::Nudge(frame), true)
            .await?;

        match reply {
            Some(ControlFrame::NudgeAck(ack)) => {
                if matches!(
                    ack.status,
                    lm_proto::NudgeAckStatus::Delivered
                        | lm_proto::NudgeAckStatus::SilencedByPresence
                ) {
                    self.state.nudge_record_sent(target_user_id);
                }
                self.state.emit(CoreEvent::NudgeAcked {
                    nudge_id,
                    target_uid: target_user_id,
                    status: ack.status,
                    retry_after_secs: ack.retry_after_secs,
                });
                Ok(ack)
            }
            other => Err(CoreError::UnexpectedReply {
                expected: "NudgeAck",
                actual: format!("{other:?}"),
            }),
        }
    }

    // -----------------------------------------------------------------------
    // 8. Team Isolation (`network_id`) & Local Blocklist (`is_blocked`)
    // -----------------------------------------------------------------------

    /// Updates the team isolation passphrase (`network_id`), immediately applying
    /// `BLAKE3("limes-net:" || network_id)` across UDP discovery & QUIC Stream `0x01`.
    pub fn set_network_id(&self, network_id: String) {
        let hash = derive_network_hash(&network_id);
        if let Ok(mut id_guard) = self.state.network_id.write() {
            *id_guard = network_id;
        }
        if let Ok(mut h_guard) = self.state.network_hash.write() {
            *h_guard = hash;
        }
        if let Ok(net) = self.state.net() {
            net.update_network_hash(hash);
        }
    }

    pub fn network_id(&self) -> String {
        self.state
            .network_id
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// Blocks or unblocks a colleague locally (`peers.is_blocked`), immediately enforcing rejection
    /// on Stream `0x01` handshakes, Stream `0x02` file offers, Stream `0x04` frames, and Nudges.
    pub async fn set_peer_blocked(&self, user_id: UserId, blocked: bool) -> Result<(), CoreError> {
        let now_ms = now_unix_ms() as i64;
        let uid_hex = id_to_hex(&user_id);
        if self
            .state
            .storage
            .get_peer(uid_hex.clone())
            .await?
            .is_none()
        {
            self.state
                .storage
                .upsert_peer(PeerRecord {
                    user_id: uid_hex.clone(),
                    display_name: uid_hex.chars().take(12).collect(),
                    department: String::new(),
                    avatar_hash: None,
                    remark: String::new(),
                    status_text: String::new(),
                    offline_notice: String::new(),
                    profile_version: 0,
                    is_blocked: blocked,
                    is_self: false,
                    updated_at: now_ms,
                })
                .await?;
        } else {
            self.state
                .storage
                .set_peer_blocked(uid_hex, blocked, now_ms)
                .await?;
        }

        if let Ok(mut set) = self.state.blocked_users.write() {
            if blocked {
                set.insert(user_id);
            } else {
                set.remove(&user_id);
            }
        }
        Ok(())
    }

    pub fn is_peer_blocked(&self, user_id: UserId) -> bool {
        self.state.is_user_blocked(&user_id)
    }

    /// Removes a non-self contact from local persistence (`peers`, `devices`, and optionally its
    /// `dm:<uid>` conversation + messages), evicts all of its in-memory routes / QUIC connections
    /// / caches, and broadcasts [`CoreEvent::ContactRemoved`].
    pub async fn remove_contact(
        &self,
        user_id: UserId,
        delete_chat_history: bool,
    ) -> Result<bool, CoreError> {
        if user_id == self.user_id() {
            return Err(CoreError::InvalidArgument(
                "cannot remove local self contact".to_string(),
            ));
        }

        let uid_hex = id_to_hex(&user_id);
        let mut device_ids: std::collections::HashSet<DeviceId> = std::collections::HashSet::new();

        if let Ok(devices) = self
            .state
            .storage
            .list_devices_for_user(uid_hex.clone())
            .await
        {
            for dev in devices {
                if let Ok(did) = hex_to_id(&dev.device_id) {
                    device_ids.insert(did);
                }
            }
        }
        if let Ok(map) = self.state.device_to_user.read() {
            for (&did, &uid) in map.iter() {
                if uid == user_id {
                    device_ids.insert(did);
                }
            }
        }
        if let Ok(map) = self.state.verified_device_to_user.read() {
            for (&did, &uid) in map.iter() {
                if uid == user_id {
                    device_ids.insert(did);
                }
            }
        }
        if let Ok(net) = self.state.net() {
            for route in net.routes() {
                if route.user_id == user_id {
                    device_ids.insert(route.device_id);
                }
            }
        }

        let removed = self
            .state
            .storage
            .remove_contact(uid_hex, delete_chat_history)
            .await?;

        if let Ok(mut set) = self.state.blocked_users.write() {
            set.remove(&user_id);
        }
        if let Ok(mut map) = self.state.peer_user_pks.write() {
            map.remove(&user_id);
        }
        if let Ok(mut map) = self.state.device_to_user.write() {
            map.retain(|did, uid| *uid != user_id && !device_ids.contains(did));
        }
        if let Ok(mut map) = self.state.verified_device_to_user.write() {
            map.retain(|did, uid| *uid != user_id && !device_ids.contains(did));
        }
        if let Ok(mut map) = self.state.nudge_sent_cooldown.lock() {
            map.remove(&user_id);
        }
        if let Ok(mut map) = self.state.nudge_recv_cooldown.lock() {
            map.remove(&user_id);
        }
        if let Ok(mut map) = self.state.auto_reply_cooldown.lock() {
            map.remove(&user_id);
        }

        let mut share_changed = false;
        if let Ok(mut share_mgr) = self.state.share_manager.lock() {
            for did in &device_ids {
                if share_mgr.remove_remote_device(did) {
                    share_changed = true;
                }
            }
        }

        if let Ok(net) = self.state.net() {
            for did in &device_ids {
                net.evict_peer(did).await;
            }
        }

        if share_changed {
            self.state.emit(CoreEvent::RemoteShareCabinetsUpdated);
        }
        if removed || !device_ids.is_empty() || delete_chat_history {
            self.state.emit(CoreEvent::ContactRemoved {
                user_id,
                deleted_chat_history: delete_chat_history,
            });
        }

        Ok(removed)
    }

    // -----------------------------------------------------------------------
    // 9. Presence, Profile / Status Text / Offline Notice Pre-Sync & Auto-Reply
    // -----------------------------------------------------------------------

    pub fn presence(&self) -> PresenceStatus {
        self.state.local_presence()
    }

    /// Updates local presence (`Online` / `Busy` / `Away` / `DoNotDisturb`), updates UDP beacons
    /// & Stream `0x01` profile, and pushes `ProfileSync` to online peers.
    pub async fn set_presence(&self, presence: PresenceStatus) -> Result<(), CoreError> {
        let now_ms = now_unix_ms().max(1);
        let ver = {
            let mut prof = self
                .state
                .profile
                .write()
                .map_err(|_| CoreError::ShuttingDown)?;
            prof.presence = presence;
            prof.profile_version = prof.profile_version.saturating_add(1);
            prof.updated_at_ms = now_ms.max(prof.updated_at_ms.saturating_add(1));
            prof.profile_version
        };
        if let Ok(net) = self.state.net() {
            net.update_local_profile(|p| {
                p.presence = presence;
                p.profile_version = ver;
            });
            net.update_discovery_profile(|p| {
                p.presence = presence;
                p.profile_version = ver;
            });
        }
        self.state.emit(CoreEvent::PresenceChanged { presence });
        push_profile_to_online_peers(&self.state, false).await;
        Ok(())
    }

    /// Updates local profile metadata (`display_name`, `department`, `status_text`,
    /// `offline_notice`, optional avatar), persists to SQLite/CAS, increments `profile_version`,
    /// refreshes UDP beacons, and pre-syncs `ProfileSync` to all currently online peers.
    ///
    /// Pass `avatar_bytes = Some(non_empty)` to replace the avatar (stored in pinned CAS),
    /// `avatar_bytes = Some(Vec::new())` to clear the custom avatar back to default initials,
    /// or `avatar_bytes = None` to keep the current avatar unchanged.
    pub async fn update_profile(
        &self,
        display_name: Option<String>,
        department: Option<String>,
        status_text: Option<String>,
        offline_notice: Option<String>,
        avatar_bytes: Option<Vec<u8>>,
    ) -> Result<ProfileSync, CoreError> {
        let now_ms = now_unix_ms() as i64;
        let avatar_update = match avatar_bytes {
            Some(bytes) if bytes.is_empty() => Some(None),
            Some(bytes) => {
                if bytes.len() > MAX_AVATAR_BYTES {
                    return Err(CoreError::InvalidArgument(
                        "avatar exceeds 512 KiB size limit".to_string(),
                    ));
                }
                let mime = detect_avatar_mime(&bytes).to_string();
                let (cas_rec, _) = self
                    .state
                    .storage
                    .put_cas_object(bytes, mime, true, now_ms)
                    .await?;
                Some(Some(hex_to_id(&cas_rec.hash)?))
            }
            None => None,
        };
        let include_avatar_bytes = matches!(avatar_update, Some(Some(_)));

        let updated_snap = {
            let mut prof = self
                .state
                .profile
                .write()
                .map_err(|_| CoreError::ShuttingDown)?;
            if let Some(dn) = display_name {
                prof.display_name = dn;
            }
            if let Some(dept) = department {
                prof.department = dept;
            }
            if let Some(st) = status_text {
                prof.status_text = st;
            }
            if let Some(notice) = offline_notice {
                prof.offline_notice = notice;
            }
            if let Some(next_hash) = avatar_update {
                prof.avatar_hash = next_hash;
            }
            prof.profile_version = prof.profile_version.saturating_add(1);
            prof.updated_at_ms = (now_ms.max(1) as u64).max(prof.updated_at_ms.saturating_add(1));
            prof.clone()
        };

        // Validate wire bounds before persisting/broadcasting.
        let sync_frame = self.state.build_profile_sync(false).await;
        sync_frame.validate()?;

        let uid_hex = id_to_hex(&self.user_id());
        self.state
            .storage
            .update_peer_profile(
                uid_hex,
                updated_snap.display_name.clone(),
                updated_snap.department.clone(),
                updated_snap.avatar_hash.map(|h| id_to_hex(&h)),
                updated_snap.status_text.clone(),
                updated_snap.offline_notice.clone(),
                updated_snap.profile_version as i64,
                updated_snap.updated_at_ms as i64,
            )
            .await?;

        if let Ok(mut id) = self.state.identity.write() {
            id.update_profile_names(
                updated_snap.display_name.clone(),
                updated_snap.department.clone(),
            );
            let _ = id.save_atomic(&self.state.storage.layout().identity_key_path());
        }

        if let Ok(net) = self.state.net() {
            net.update_local_profile(|p| {
                p.profile_version = updated_snap.profile_version;
            });
            net.update_discovery_profile(|p| {
                p.display_name = updated_snap.display_name.clone();
                p.department = updated_snap.department.clone();
                p.status_text = updated_snap.status_text.clone();
                p.profile_version = updated_snap.profile_version;
            });
        }

        self.state.emit(CoreEvent::SelfProfileUpdated {
            display_name: updated_snap.display_name,
            department: updated_snap.department,
            avatar_hash: updated_snap.avatar_hash.map(|h| id_to_hex(&h)),
            status_text: updated_snap.status_text,
            offline_notice: updated_snap.offline_notice,
            profile_version: updated_snap.profile_version,
            updated_at_ms: updated_snap.updated_at_ms,
        });

        push_profile_to_online_peers(&self.state, include_avatar_bytes).await;
        Ok(sync_frame)
    }

    /// Explicitly pulls `ProfileSync` from `peer_device_id` via `ProfileRequest`.
    pub async fn pull_peer_profile(
        &self,
        peer_device_id: DeviceId,
        need_avatar: bool,
    ) -> Result<ProfileSync, CoreError> {
        pull_peer_profile_inner(&self.state, peer_device_id, need_avatar).await
    }

    /// Updates away/busy/DND automatic reply settings (600s default cooldown, strict anti-loop).
    pub fn set_auto_reply(&self, config: AutoReplyConfig) {
        if let Ok(mut guard) = self.state.auto_reply_cfg.write() {
            *guard = config;
        }
    }

    pub fn auto_reply_config(&self) -> AutoReplyConfig {
        self.state
            .auto_reply_cfg
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// Dynamically toggles whether incoming Nudges are accepted and updates capability flags.
    pub fn set_allow_nudge(&self, allow: bool) {
        self.state.allow_nudge.store(allow, Ordering::Release);
        if let Ok(net) = self.state.net() {
            net.update_local_profile(|p| {
                if allow {
                    p.capability_flags |= CAP_NUDGE;
                } else {
                    p.capability_flags &= !CAP_NUDGE;
                }
            });
            net.update_discovery_profile(|p| {
                if allow {
                    p.capability_flags |= CAP_NUDGE;
                } else {
                    p.capability_flags &= !CAP_NUDGE;
                }
            });
        }
    }

    pub fn allow_nudge(&self) -> bool {
        self.state.allow_nudge.load(Ordering::Acquire)
    }

    /// Dynamically toggles whether read receipts are broadcast to peers.
    pub fn set_send_read_receipts(&self, enabled: bool) {
        self.state
            .send_read_receipts
            .store(enabled, Ordering::Release);
    }

    pub fn send_read_receipts(&self) -> bool {
        self.state.send_read_receipts.load(Ordering::Acquire)
    }

    /// Dynamically updates desktop file auto-accept threshold policy.
    pub fn set_desktop_file_policy(
        &self,
        desktop_auto_accept_max_mb: u64,
        desktop_auto_accept_all: bool,
    ) {
        if let Ok(mut guard) = self.state.file_policy.write() {
            guard.desktop_auto_accept_max_mb = desktop_auto_accept_max_mb;
            guard.desktop_auto_accept_all = desktop_auto_accept_all;
        }
    }

    /// Returns a snapshot of the persisted/synced multi-device incoming file routing policy.
    pub fn get_multi_device_file_policy(&self) -> MultiDeviceFileSettingsConfig {
        self.state.get_multi_device_file_policy()
    }

    /// Computes and refreshes the active primary device for the local account.
    pub async fn effective_primary_device_id(&self) -> Option<DeviceId> {
        self.state.refresh_primary_device_flag().await
    }

    /// Updates, persists, refreshes `CAP_PRIMARY_DEVICE`, and broadcasts the same-account
    /// multi-device incoming file routing policy (LWW `updated_at_ms`).
    pub async fn update_multi_device_file_policy(
        &self,
        mode: MultiDeviceFileMode,
        primary_device_id: Option<DeviceId>,
        per_device_auto_receive: BTreeMap<DeviceId, bool>,
    ) -> Result<MultiDeviceFileSettingsConfig, CoreError> {
        let local_uid = self.user_id();
        let local_did = self.device_id();
        let local_uid_hex = id_to_hex(&local_uid);

        if let Some(target_primary) = primary_device_id {
            if self
                .state
                .is_device_revoked_for_user(&local_uid, &target_primary)
            {
                return Err(CoreError::InvalidArgument(
                    "不能将已吊销设备设为主设备".to_string(),
                ));
            }
            let belongs_to_self = target_primary == local_did
                || self.state.verified_user_for_device(&target_primary) == Some(local_uid)
                || self
                    .state
                    .storage
                    .get_device(id_to_hex(&target_primary))
                    .await?
                    .is_some_and(|d| {
                        !d.is_revoked && d.user_id.eq_ignore_ascii_case(&local_uid_hex)
                    });
            if !belongs_to_self {
                return Err(CoreError::InvalidArgument(
                    "指定的主设备不属于当前账号或尚未完成配对验证".to_string(),
                ));
            }
        }

        let mut normalized_overrides: BTreeMap<String, bool> = BTreeMap::new();
        for (did, enabled) in per_device_auto_receive {
            if self.state.is_device_revoked_for_user(&local_uid, &did) {
                continue;
            }
            let canon = id_to_hex(&did);
            if normalized_overrides.len() < MAX_MULTI_DEVICE_POLICY_ENTRIES
                || normalized_overrides.contains_key(&canon)
            {
                normalized_overrides.insert(canon, enabled);
            }
        }

        let prev_ts = self.state.get_multi_device_file_policy().updated_at_ms;
        let updated_at_ms = now_unix_ms().max(prev_ts.saturating_add(1));
        let policy = MultiDeviceFileSettingsConfig {
            mode,
            primary_device_id: primary_device_id.map(|d| id_to_hex(&d)),
            per_device_auto_receive: normalized_overrides,
            updated_at_ms,
        };

        let mut cfg = self.state.storage.load_config()?;
        cfg.multi_device_file = policy.clone();
        self.state.storage.save_config(&cfg)?;

        if let Ok(mut guard) = self.state.multi_device_file_policy.write() {
            *guard = policy.clone();
        }
        let effective_primary_device_id = self.state.refresh_primary_device_flag().await;
        self.state.emit(CoreEvent::MultiDeviceFilePolicyUpdated {
            policy: policy.clone(),
            effective_primary_device_id,
        });

        let st_bg = Arc::clone(&self.state);
        tokio::spawn(async move {
            push_multi_device_file_policy_to_own_devices(st_bg).await;
        });

        Ok(policy)
    }

    /// Dynamically updates the active file receive root directory for subsequent incoming transfers.
    pub fn set_recv_root(&self, new_root: PathBuf) {
        if let Ok(net) = self.state.net() {
            net.set_recv_root(new_root);
        }
    }

    // -----------------------------------------------------------------------
    // 10. Client Access Password (App Lock) + 24-Char One-Time Recovery Code
    // -----------------------------------------------------------------------

    pub fn app_lock_status(&self) -> AppLockStatus {
        let enabled = storage_is_app_lock_enabled(&self.state.storage.layout().app_lock_path());
        let locked = enabled && self.state.app_locked.load(Ordering::Acquire);
        AppLockStatus { enabled, locked }
    }

    /// Enables or updates the client App Lock password (Argon2id salted hash), returning the
    /// one-time 24-character recovery code (`XXXX-XXXX-XXXX-XXXX-XXXX-XXXX`).
    pub async fn setup_app_lock(&self, password: String) -> Result<Zeroizing<String>, CoreError> {
        let path = self.state.storage.layout().app_lock_path();
        let code = tokio::task::spawn_blocking(move || storage_setup_app_lock(&path, &password))
            .await
            .map_err(|e| CoreError::TaskJoin(e.to_string()))??;

        // Freshly configured lock starts unlocked until the user locks or idle timeout fires.
        self.state.app_locked.store(false, Ordering::Release);
        self.state.emit(CoreEvent::AppLockChanged {
            enabled: true,
            locked: false,
        });
        Ok(code)
    }

    /// Locks the client UI while keeping `LimesCore` background discovery, message reception,
    /// file transfer, and dual-homed relay running uninterrupted.
    pub fn lock_app(&self) -> Result<(), CoreError> {
        if !storage_is_app_lock_enabled(&self.state.storage.layout().app_lock_path()) {
            return Err(CoreError::AppLockNotConfigured);
        }
        self.state.app_locked.store(true, Ordering::Release);
        self.state.emit(CoreEvent::AppLockChanged {
            enabled: true,
            locked: true,
        });
        Ok(())
    }

    /// Verifies `password` against the Argon2id hash and unlocks the UI if valid.
    pub async fn unlock_app(&self, password: String) -> Result<bool, CoreError> {
        let path = self.state.storage.layout().app_lock_path();
        let ok = tokio::task::spawn_blocking(move || storage_verify_app_lock(&path, &password))
            .await
            .map_err(|e| CoreError::TaskJoin(e.to_string()))?
            .map_err(map_app_lock_err)?;

        if ok {
            self.state.app_locked.store(false, Ordering::Release);
            self.state.emit(CoreEvent::AppLockChanged {
                enabled: true,
                locked: false,
            });
        }
        Ok(ok)
    }

    /// Disables App Lock after verifying `current_password`.
    pub async fn disable_app_lock(&self, current_password: String) -> Result<bool, CoreError> {
        let path = self.state.storage.layout().app_lock_path();
        let ok =
            tokio::task::spawn_blocking(move || storage_disable_app_lock(&path, &current_password))
                .await
                .map_err(|e| CoreError::TaskJoin(e.to_string()))?
                .map_err(map_app_lock_err)?;

        if ok {
            self.state.app_locked.store(false, Ordering::Release);
            self.state.emit(CoreEvent::AppLockChanged {
                enabled: false,
                locked: false,
            });
        }
        Ok(ok)
    }

    /// Resets App Lock offline using the one-time 24-character recovery code without touching
    /// any chat history. If `new_password` is `Some`, rotates to a fresh one-time recovery code.
    pub async fn reset_app_lock_with_recovery_code(
        &self,
        recovery_code: String,
        new_password: Option<String>,
    ) -> Result<AppLockResetResult, CoreError> {
        let path = self.state.storage.layout().app_lock_path();
        let res = tokio::task::spawn_blocking(move || {
            storage_reset_app_lock(&path, &recovery_code, new_password.as_deref())
        })
        .await
        .map_err(|e| CoreError::TaskJoin(e.to_string()))?
        .map_err(map_app_lock_err)?;

        match res {
            None => Ok(AppLockResetResult {
                valid: false,
                new_recovery_code: None,
            }),
            Some(new_code) => {
                let enabled = new_code.is_some();
                self.state.app_locked.store(false, Ordering::Release);
                self.state.emit(CoreEvent::AppLockChanged {
                    enabled,
                    locked: false,
                });
                Ok(AppLockResetResult {
                    valid: true,
                    new_recovery_code: new_code,
                })
            }
        }
    }

    // -----------------------------------------------------------------------
    // 11. V1.1-A LAN P2P Ed25519 Signed Auto-Update
    // -----------------------------------------------------------------------

    /// Returns a snapshot of the current LAN signed auto-update state (shared release, discovered
    /// higher version, active download progress, or ready-to-install package).
    pub fn update_status(&self) -> UpdateStatusSnapshot {
        let mgr = match self.state.update_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        mgr.snapshot()
    }

    /// Imports and cryptographically verifies an installer package + `.limes-release.json` manifest
    /// (Ed25519 publisher signature + full-file BLAKE3). Only after both checks pass is the release
    /// staged locally and broadcast to capable LAN peers.
    pub async fn import_signed_release(
        &self,
        package_path: PathBuf,
        manifest_path: PathBuf,
    ) -> Result<ReleaseManifest, CoreError> {
        let updates_dir = self.state.storage.layout().updates_dir();
        let trusted_pks = {
            let mgr = match self.state.update_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            mgr.trusted_publisher_pks.clone()
        };

        let verified = tokio::task::spawn_blocking(move || {
            stage_verified_release_sync(&updates_dir, &package_path, &manifest_path, &trusted_pks)
        })
        .await
        .map_err(|e| CoreError::TaskJoin(e.to_string()))??;

        let manifest = verified.manifest.clone();
        {
            let mut mgr = match self.state.update_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            mgr.shared_release = Some(verified);
        }

        set_update_seeder_capability(&self.state, true);
        broadcast_update_announce(&self.state, manifest.clone()).await;
        self.state.emit(CoreEvent::UpdateStatusChanged);
        Ok(manifest)
    }

    /// Stops sharing the currently staged LAN release package and removes its staged files.
    pub async fn clear_shared_release(&self) -> Result<(), CoreError> {
        let prev = {
            let mut mgr = match self.state.update_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            mgr.shared_release.take()
        };
        if let Some(rel) = prev {
            let _ = tokio::task::spawn_blocking(move || {
                let _ = std::fs::remove_file(&rel.package_path);
                let _ = std::fs::remove_file(&rel.manifest_path);
            })
            .await;
        }
        let still_seeding = {
            let mgr = match self.state.update_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            mgr.ready_to_install.is_some()
        };
        set_update_seeder_capability(&self.state, still_seeding);
        self.state.emit(CoreEvent::UpdateStatusChanged);
        Ok(())
    }

    /// Actively queries all online capable (`CAP_SIGNED_UPDATE`) LAN peers for newer signed releases.
    pub async fn check_lan_updates(&self) -> Result<UpdateStatusSnapshot, CoreError> {
        if let Ok(net) = self.state.net() {
            let local_did = self.device_id();
            for route in net.routes() {
                if route.device_id == local_did
                    || self.state.is_user_blocked(&route.user_id)
                    || self.state.is_device_revoked(&route.device_id)
                {
                    continue;
                }
                let _ = query_peer_for_update(&self.state, route.device_id).await;
            }
        }
        Ok(self.update_status())
    }

    /// Requests the discovered verified update package from an online LAN seeder over QUIC Stream
    /// `0x02` (supporting direct LAN transfer, Stream `0x03` E2EE relay, and `.part` resume).
    pub async fn download_available_update(&self) -> Result<String, CoreError> {
        let (manifest, seeders, trusted_pks) = {
            let mgr = match self.state.update_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            if let Some(active) = &mgr.active_download {
                return Ok(active.transfer_id.clone());
            }
            if let Some(ready) = &mgr.ready_to_install
                && ready.package_path.is_file()
            {
                return Ok("already_ready".to_string());
            }
            let Some(m) = mgr.available_update.clone() else {
                return Err(CoreError::InvalidArgument(
                    "当前未发现可获取的新版本".to_string(),
                ));
            };
            (
                m,
                mgr.available_seeders.iter().copied().collect::<Vec<_>>(),
                mgr.trusted_publisher_pks.clone(),
            )
        };

        let updates_dir = self.state.storage.layout().updates_dir();
        let (final_path, bitmap_path) = download_paths_for_manifest(&updates_dir, &manifest);

        // Fast path: if the final installer already exists on disk and passes full dual verification, mark ready!
        if final_path.is_file() {
            let m_check = manifest.clone();
            let p_check = final_path.clone();
            let pks_check = trusted_pks.clone();
            let verified_ok = tokio::task::spawn_blocking(move || {
                verify_release_package_file(&m_check, &p_check, &pks_check)
            })
            .await
            .map_err(|e| CoreError::TaskJoin(e.to_string()))?;
            if verified_ok.is_ok() {
                let manifest_path = write_verified_manifest_alongside(&final_path, &manifest)?;
                let rel = VerifiedLocalRelease {
                    manifest: manifest.clone(),
                    package_path: final_path.clone(),
                    manifest_path,
                    imported_at_ms: now_unix_ms(),
                };
                {
                    let mut mgr = match self.state.update_manager.lock() {
                        Ok(g) => g,
                        Err(p) => p.into_inner(),
                    };
                    mgr.ready_to_install = Some(rel.clone());
                    mgr.shared_release = Some(rel);
                    mgr.download_phase = UpdateDownloadPhase::ReadyToInstall;
                    mgr.last_error = None;
                }
                set_update_seeder_capability(&self.state, true);
                self.state.emit(CoreEvent::UpdateReadyToInstall {
                    manifest,
                    package_path: final_path,
                });
                return Ok("already_ready".to_string());
            } else {
                let _ = std::fs::remove_file(&final_path);
            }
        }

        // Choose the best currently reachable seeder (preferring Direct routes over Relayed).
        let net = self.state.net()?;
        let routes = net.routes();
        let mut best_seeder: Option<(u8, DeviceId)> = None;
        for did in &seeders {
            if let Some(route) = routes.iter().find(|r| r.device_id == *did) {
                let rank = match route.route {
                    Route::Direct(_) => 0u8,
                    Route::Relayed { .. } => 1u8,
                };
                if best_seeder.is_none_or(|(best_rank, _)| rank < best_rank) {
                    best_seeder = Some((rank, *did));
                }
            }
        }
        let Some((_, seeder_did)) = best_seeder else {
            return Err(CoreError::InvalidArgument(
                "提供更新包的局域网设备当前不在线，请稍后重试".to_string(),
            ));
        };

        let transfer_id = format!("upd-{}", ulid::Ulid::new());
        {
            let mut mgr = match self.state.update_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            mgr.active_download = Some(ActiveUpdateDownload {
                manifest: manifest.clone(),
                seeder_device_id: seeder_did,
                transfer_id: transfer_id.clone(),
                final_path,
                bitmap_path,
                downloaded_bytes: 0,
                total_bytes: manifest.file_size,
                resumed_bytes: 0,
            });
            mgr.download_phase = UpdateDownloadPhase::Downloading;
            mgr.last_error = None;
        }
        self.state.emit(CoreEvent::UpdateStatusChanged);

        let req = UpdatePackageRequest {
            version: manifest.version.clone(),
            blake3_hash: manifest.blake3_hash,
            transfer_id: transfer_id.clone(),
        };
        if let Err(err) = net
            .send_control_frame_to_peer_if_capable(
                seeder_did,
                CAP_SIGNED_UPDATE,
                ControlFrame::UpdatePackageRequest(req),
                false,
            )
            .await
        {
            let reason = format!("连接更新来源设备失败：{err}");
            {
                let mut mgr = match self.state.update_manager.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                mgr.active_download = None;
                mgr.download_phase = UpdateDownloadPhase::Failed;
                mgr.last_error = Some(reason.clone());
            }
            self.state.emit(CoreEvent::UpdateDownloadFailed {
                version: manifest.version,
                reason: reason.clone(),
            });
            return Err(CoreError::InvalidArgument(reason));
        }

        Ok(transfer_id)
    }

    /// Cancels tracking of an in-flight update download (retaining any `.part` chunks for resume).
    pub fn cancel_update_download(&self) {
        {
            let mut mgr = match self.state.update_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            mgr.active_download = None;
            if mgr.ready_to_install.is_none() {
                mgr.download_phase = UpdateDownloadPhase::Idle;
            }
        }
        self.state.emit(CoreEvent::UpdateStatusChanged);
    }

    /// Re-verifies the downloaded ready-to-install package (Ed25519 signature + full-file BLAKE3)
    /// immediately prior to shutting down `lm-core` and launching the installer.
    pub async fn verify_ready_update_package(
        &self,
    ) -> Result<(ReleaseManifest, PathBuf), CoreError> {
        let (manifest, package_path, trusted_pks) = {
            let mgr = match self.state.update_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let Some(ready) = mgr.ready_to_install.clone() else {
                return Err(CoreError::InvalidArgument(
                    "尚未准备好已校验的安装包".to_string(),
                ));
            };
            (
                ready.manifest,
                ready.package_path,
                mgr.trusted_publisher_pks.clone(),
            )
        };

        let m_check = manifest.clone();
        let p_check = package_path.clone();
        tokio::task::spawn_blocking(move || {
            verify_release_package_file(&m_check, &p_check, &trusted_pks)
        })
        .await
        .map_err(|e| CoreError::TaskJoin(e.to_string()))??;

        Ok((manifest, package_path))
    }

    // -----------------------------------------------------------------------
    // 14. V1.1-B LAN Read-Only Shared Cabinet (`临时共享柜`)
    // -----------------------------------------------------------------------

    /// Lists all configured local Shared Cabinets with their live status and cached file counts.
    pub fn list_local_share_cabinets(&self) -> Vec<LocalShareCabinetSnapshot> {
        let mgr = match self.state.share_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        mgr.local_cabinets
            .iter()
            .map(LocalShareCabinetRuntime::to_snapshot)
            .collect()
    }

    /// Creates a new local read-only Shared Cabinet or updates an existing one, persists to
    /// `limes.toml`, refreshes file counts, updates `CAP_SHARE_ACTIVE`, and notifies online peers.
    pub async fn upsert_local_share_cabinet(
        &self,
        input: UpsertShareCabinetInput,
    ) -> Result<LocalShareCabinetSnapshot, CoreError> {
        let (final_name, display_root) = validate_cabinet_input(&input)?;
        let now_ms = now_unix_ms();

        let mut allowed_user_ids = Vec::new();
        for uid in &input.allowed_user_ids {
            let trimmed = uid.trim().to_ascii_lowercase();
            if !trimmed.is_empty() && !allowed_user_ids.contains(&trimmed) {
                allowed_user_ids.push(trimmed);
            }
        }
        let mut allowed_group_ids = Vec::new();
        for gid in &input.allowed_group_ids {
            let trimmed = gid.trim().to_string();
            if !trimmed.is_empty() && !allowed_group_ids.contains(&trimmed) {
                allowed_group_ids.push(trimmed);
            }
        }

        let new_passcode_hash_opt = match &input.passcode {
            PasscodeUpdate::Keep => None,
            PasscodeUpdate::Clear => Some(None),
            PasscodeUpdate::Set(raw) => {
                if raw.trim().is_empty() {
                    Some(None)
                } else {
                    Some(Some(hash_share_passcode(raw)?))
                }
            }
        };

        let scan_root = display_root.clone();
        let (file_count, total_bytes, root_available) =
            tokio::task::spawn_blocking(move || scan_cabinet_stats_sync(&scan_root))
                .await
                .map_err(|e| CoreError::TaskJoin(e.to_string()))?;

        let (snapshot, persisted_list, has_active) = {
            let mut mgr = match self.state.share_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };

            let snap = if let Some(target_id) = input.share_id.as_deref().filter(|s| !s.is_empty())
            {
                let Some(existing) = mgr.find_local_mut(target_id) else {
                    return Err(CoreError::InvalidArgument("未找到指定的共享柜".to_string()));
                };
                existing.config.name = final_name;
                existing.config.root_path = display_root;
                existing.config.enabled = input.enabled;
                existing.config.visibility = input.visibility;
                existing.config.allowed_user_ids = allowed_user_ids;
                existing.config.allowed_group_ids = allowed_group_ids;
                if let Some(updated_hash) = new_passcode_hash_opt {
                    existing.config.passcode_hash = updated_hash;
                }
                existing.config.updated_at_ms = now_ms;
                existing.file_count = file_count;
                existing.total_bytes = total_bytes;
                existing.root_available = root_available;
                existing.to_snapshot()
            } else {
                if mgr.local_cabinets.len() >= MAX_SHARE_CABINETS_PER_NODE {
                    return Err(CoreError::InvalidArgument(format!(
                        "最多可同时配置 {MAX_SHARE_CABINETS_PER_NODE} 个共享柜"
                    )));
                }
                let share_id = ulid::Ulid::new().to_string();
                let passcode_hash = new_passcode_hash_opt.flatten();
                let cfg = ShareCabinetConfig {
                    share_id,
                    name: final_name,
                    root_path: display_root,
                    enabled: input.enabled,
                    visibility: input.visibility,
                    allowed_user_ids,
                    allowed_group_ids,
                    passcode_hash,
                    created_at_ms: now_ms,
                    updated_at_ms: now_ms,
                };
                let rt = LocalShareCabinetRuntime {
                    config: cfg,
                    file_count,
                    total_bytes,
                    root_available,
                };
                let snap = rt.to_snapshot();
                mgr.local_cabinets.push(rt);
                snap
            };

            (snap, mgr.persisted_configs(), mgr.has_any_active_cabinet())
        };

        persist_share_cabinets_to_config(&self.state, persisted_list)?;
        set_share_active_capability(&self.state, has_active);
        self.state.emit(CoreEvent::ShareCabinetsChanged);

        let st_bg = Arc::clone(&self.state);
        tokio::spawn(async move {
            broadcast_share_meta_to_online_peers(&st_bg).await;
        });

        Ok(snapshot)
    }

    /// Toggles a local Shared Cabinet between active (`enabled = true`) and paused (`enabled = false`).
    pub async fn set_local_share_cabinet_enabled(
        &self,
        share_id: &str,
        enabled: bool,
    ) -> Result<LocalShareCabinetSnapshot, CoreError> {
        let now_ms = now_unix_ms();
        let (snapshot, persisted_list, has_active) = {
            let mut mgr = match self.state.share_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let Some(existing) = mgr.find_local_mut(share_id) else {
                return Err(CoreError::InvalidArgument("未找到指定的共享柜".to_string()));
            };
            existing.config.enabled = enabled;
            existing.config.updated_at_ms = now_ms;
            existing.root_available = existing.config.root_path.is_dir();
            let snap = existing.to_snapshot();
            (snap, mgr.persisted_configs(), mgr.has_any_active_cabinet())
        };

        persist_share_cabinets_to_config(&self.state, persisted_list)?;
        set_share_active_capability(&self.state, has_active);
        self.state.emit(CoreEvent::ShareCabinetsChanged);

        let st_bg = Arc::clone(&self.state);
        tokio::spawn(async move {
            broadcast_share_meta_to_online_peers(&st_bg).await;
        });

        Ok(snapshot)
    }

    /// Permanently removes a local Shared Cabinet configuration (never touches files on disk).
    pub async fn remove_local_share_cabinet(&self, share_id: &str) -> Result<bool, CoreError> {
        let (removed, persisted_list, has_active) = {
            let mut mgr = match self.state.share_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let before = mgr.local_cabinets.len();
            mgr.local_cabinets.retain(|c| c.config.share_id != share_id);
            let removed = mgr.local_cabinets.len() != before;
            (
                removed,
                mgr.persisted_configs(),
                mgr.has_any_active_cabinet(),
            )
        };

        if removed {
            persist_share_cabinets_to_config(&self.state, persisted_list)?;
            set_share_active_capability(&self.state, has_active);
            self.state.emit(CoreEvent::ShareCabinetsChanged);

            let st_bg = Arc::clone(&self.state);
            tokio::spawn(async move {
                broadcast_share_meta_to_online_peers(&st_bg).await;
            });
        }

        Ok(removed)
    }

    /// Re-scans file count and total size for a local Shared Cabinet off the async runtime.
    pub async fn refresh_local_share_cabinet_stats(
        &self,
        share_id: &str,
    ) -> Result<LocalShareCabinetSnapshot, CoreError> {
        let root_path = {
            let mgr = match self.state.share_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            mgr.find_local(share_id)
                .map(|c| c.config.root_path.clone())
                .ok_or_else(|| CoreError::InvalidArgument("未找到指定的共享柜".to_string()))?
        };

        let (file_count, total_bytes, root_available) =
            tokio::task::spawn_blocking(move || scan_cabinet_stats_sync(&root_path))
                .await
                .map_err(|e| CoreError::TaskJoin(e.to_string()))?;

        let (snap, has_active) = {
            let mut mgr = match self.state.share_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let Some(existing) = mgr.find_local_mut(share_id) else {
                return Err(CoreError::InvalidArgument("未找到指定的共享柜".to_string()));
            };
            existing.file_count = file_count;
            existing.total_bytes = total_bytes;
            existing.root_available = root_available;
            (existing.to_snapshot(), mgr.has_any_active_cabinet())
        };

        set_share_active_capability(&self.state, has_active);
        self.state.emit(CoreEvent::ShareCabinetsChanged);
        Ok(snap)
    }

    /// Returns cached remote Shared Cabinets across currently online colleagues (Direct & Relayed).
    pub fn list_remote_share_cabinets(&self) -> Vec<RemoteShareCabinetInfo> {
        let Ok(net) = self.state.net() else {
            return Vec::new();
        };
        let local_did = self.device_id();
        let routes_by_did: HashMap<DeviceId, PeerRoute> = net
            .routes()
            .into_iter()
            .filter(|r| {
                r.device_id != local_did
                    && !self.state.is_user_blocked(&r.user_id)
                    && !self.state.is_device_revoked(&r.device_id)
            })
            .map(|r| (r.device_id, r))
            .collect();

        let mgr = match self.state.share_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };

        let mut out = Vec::new();
        for (did, summaries) in &mgr.remote_cabinets {
            let Some(route) = routes_by_did.get(did) else {
                continue;
            };
            for summary in summaries {
                out.push(RemoteShareCabinetInfo {
                    peer_user_id: route.user_id,
                    peer_device_id: route.device_id,
                    peer_display_name: route.display_name.clone(),
                    peer_device_name: route.device_name.clone(),
                    route: route.route.clone(),
                    summary: summary.clone(),
                });
            }
        }

        out.sort_by(|a, b| {
            a.peer_display_name
                .to_lowercase()
                .cmp(&b.peer_display_name.to_lowercase())
                .then_with(|| {
                    a.summary
                        .name
                        .to_lowercase()
                        .cmp(&b.summary.name.to_lowercase())
                })
        });
        out
    }

    /// Actively queries all currently online capable LAN peers (both direct and bridged/relayed)
    /// for their visible Shared Cabinets and returns the refreshed list.
    pub async fn discover_remote_share_cabinets(
        &self,
    ) -> Result<Vec<RemoteShareCabinetInfo>, CoreError> {
        let net = self.state.net()?;
        let local_did = self.device_id();
        let mut target_dids = Vec::new();
        let mut online_set = HashSet::new();

        for route in net.routes() {
            if route.device_id == local_did
                || self.state.is_user_blocked(&route.user_id)
                || self.state.is_device_revoked(&route.device_id)
            {
                continue;
            }
            online_set.insert(route.device_id);
            target_dids.push(route.device_id);
        }

        // Prune any stale offline devices from cache first.
        {
            let mut mgr = match self.state.share_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            mgr.remote_cabinets
                .retain(|did, _| online_set.contains(did));
        }

        let mut handles = Vec::with_capacity(target_dids.len());
        for did in target_dids {
            let st = Arc::clone(&self.state);
            handles.push(tokio::spawn(async move {
                let _ =
                    tokio::time::timeout(Duration::from_secs(4), query_peer_share_meta(&st, did))
                        .await;
            }));
        }
        for handle in handles {
            let _ = handle.await;
        }

        Ok(self.list_remote_share_cabinets())
    }

    /// Lists files and subdirectories inside a remote peer's Shared Cabinet (read-only).
    pub async fn browse_remote_share_dir(
        &self,
        peer_device_id: DeviceId,
        share_id: String,
        rel_path: String,
        passcode: Option<String>,
    ) -> Result<ShareListResponse, CoreError> {
        let req = ShareListRequest {
            share_id,
            rel_path,
            passcode,
        };
        req.validate()?;
        let net = self.state.net()?;
        let reply = net
            .send_control_frame_to_peer_if_capable(
                peer_device_id,
                CAP_SHARE_CABINET,
                ControlFrame::ShareListRequest(req),
                true,
            )
            .await?;

        match reply {
            Some(ControlFrame::ShareListResponse(resp)) => {
                resp.validate()?;
                Ok(resp)
            }
            None => Err(CoreError::InvalidArgument(
                "对方当前版本暂不支持文件共享柜".to_string(),
            )),
            other => Err(CoreError::UnexpectedReply {
                expected: "ShareListResponse",
                actual: format!("{other:?}"),
            }),
        }
    }

    /// Searches files and folders by filename keyword inside a remote peer's Shared Cabinet.
    pub async fn search_remote_share_files(
        &self,
        peer_device_id: DeviceId,
        share_id: String,
        query: String,
        base_rel_path: String,
        passcode: Option<String>,
        limit: u32,
    ) -> Result<ShareSearchResponse, CoreError> {
        let req = ShareSearchRequest {
            share_id,
            query,
            base_rel_path,
            passcode,
            limit: limit.clamp(1, 200),
        };
        req.validate()?;
        let net = self.state.net()?;
        let reply = net
            .send_control_frame_to_peer_if_capable(
                peer_device_id,
                CAP_SHARE_CABINET,
                ControlFrame::ShareSearchRequest(req),
                true,
            )
            .await?;

        match reply {
            Some(ControlFrame::ShareSearchResponse(resp)) => {
                resp.validate()?;
                Ok(resp)
            }
            None => Err(CoreError::InvalidArgument(
                "对方当前版本暂不支持文件共享柜".to_string(),
            )),
            other => Err(CoreError::UnexpectedReply {
                expected: "ShareSearchResponse",
                actual: format!("{other:?}"),
            }),
        }
    }

    /// Initiates a high-speed read-only file pull from a remote colleague's Shared Cabinet over
    /// QUIC Stream `0x02` (reusing chunked `.part` resume, 512 MiB disk guard, BLAKE3 integrity
    /// verification, dual-NIC Stream `0x03` E2EE relay, and Transfer Center tracking).
    pub async fn pull_remote_share_file(
        &self,
        peer_device_id: DeviceId,
        share_id: String,
        rel_path: String,
        passcode: Option<String>,
    ) -> Result<SharePullStartResult, CoreError> {
        let (_, canonical_rel) = sanitize_share_rel_path(&rel_path, false)
            .map_err(|code| CoreError::InvalidArgument(humanize_share_error(code)))?;

        let transfer_id = ulid::Ulid::new().to_string();
        let msg_id = format!("__limes_share__:{transfer_id}");
        let file_name_hint = canonical_rel
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("shared_file")
            .to_string();

        let now_ms = now_unix_ms() as i64;
        let peer_did_hex = id_to_hex(&peer_device_id);
        let peer_uid_hex = self
            .state
            .user_for_device(&peer_device_id)
            .map(|u| id_to_hex(&u))
            .unwrap_or_else(|| peer_did_hex.clone());

        // Ensure hidden FK anchor conversation & placeholder message exist so `file_transfers`
        // tracks progress/resume in Transfer Center without polluting chat lists or requiring v3.
        ensure_share_cabinet_hidden_conv(&self.state, now_ms).await?;
        self.state
            .storage
            .insert_message(
                MessageRecord {
                    msg_id: msg_id.clone(),
                    conv_id: SHARE_CABINET_CONV_ID.to_string(),
                    sender_uid: peer_uid_hex,
                    sender_did: peer_did_hex.clone(),
                    msg_type: MessageType::File,
                    content: file_name_hint.clone(),
                    reply_to_id: None,
                    status: MessageStatus::Delivered,
                    created_at: now_ms,
                    sort_ts: now_ms,
                    extra_json: None,
                },
                Some(String::new()),
            )
            .await?;

        self.state
            .storage
            .upsert_file_transfer(FileTransferRecord {
                transfer_id: transfer_id.clone(),
                msg_id: msg_id.clone(),
                direction: TransferDirection::Recv,
                peer_did: peer_did_hex.clone(),
                file_name: file_name_hint.clone(),
                rel_path: canonical_rel.clone(),
                total_size: 0,
                chunk_size: DEFAULT_CHUNK_SIZE,
                blake3_hash: None,
                local_path: String::new(),
                chunk_bitmap: Vec::new(),
                transferred: 0,
                state: TransferState::Queued,
                updated_at: now_ms,
                has_remote_copy: false,
            })
            .await?;

        // Authorize the forthcoming Stream 0x02 FileOffer BEFORE sending SharePullRequest.
        {
            let mut mgr = match self.state.share_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            mgr.register_requested_download(
                transfer_id.clone(),
                peer_device_id,
                share_id.clone(),
                canonical_rel.clone(),
            );
        }

        let req = SharePullRequest {
            share_id,
            rel_path: canonical_rel,
            transfer_id: transfer_id.clone(),
            passcode,
        };
        let net = self.state.net()?;
        let reply_res = net
            .send_control_frame_to_peer_if_capable(
                peer_device_id,
                CAP_SHARE_CABINET,
                ControlFrame::SharePullRequest(req),
                true,
            )
            .await;

        let resp = match reply_res {
            Ok(Some(ControlFrame::SharePullResponse(resp))) => resp,
            Ok(None) => {
                cleanup_failed_share_pull_placeholder(&self.state, &transfer_id, &msg_id).await;
                return Err(CoreError::InvalidArgument(
                    "对方当前版本暂不支持文件共享柜".to_string(),
                ));
            }
            Ok(other) => {
                cleanup_failed_share_pull_placeholder(&self.state, &transfer_id, &msg_id).await;
                return Err(CoreError::UnexpectedReply {
                    expected: "SharePullResponse",
                    actual: format!("{other:?}"),
                });
            }
            Err(err) => {
                cleanup_failed_share_pull_placeholder(&self.state, &transfer_id, &msg_id).await;
                return Err(CoreError::Net(err));
            }
        };

        if let Err(err) = resp.validate() {
            cleanup_failed_share_pull_placeholder(&self.state, &transfer_id, &msg_id).await;
            return Err(CoreError::Proto(err));
        }

        if !resp.accepted {
            cleanup_failed_share_pull_placeholder(&self.state, &transfer_id, &msg_id).await;
            let msg = resp
                .error
                .map(humanize_share_error)
                .unwrap_or_else(|| "对方拒绝了文件下载请求".to_string());
            return Err(CoreError::InvalidArgument(msg));
        }

        // Update queued placeholder with authoritative filename/size ONLY if Stream 0x02 hasn't
        // already transitioned it to Transferring/Done.
        if let Ok(Some(mut existing)) = self
            .state
            .storage
            .get_file_transfer(transfer_id.clone())
            .await
            && existing.state == TransferState::Queued
        {
            existing.file_name = resp.file_name.clone();
            existing.total_size = resp.file_size;
            existing.updated_at = now_unix_ms() as i64;
            let _ = self.state.storage.upsert_file_transfer(existing).await;
        }

        Ok(SharePullStartResult {
            transfer_id,
            file_name: resp.file_name,
            file_size: resp.file_size,
        })
    }

    /// Initiates batch read-only file pulls from a remote colleague's Shared Cabinet.
    pub async fn pull_remote_share_files_batch(
        &self,
        peer_device_id: DeviceId,
        share_id: String,
        rel_paths: Vec<String>,
        passcode: Option<String>,
    ) -> Result<Vec<ShareBatchPullItemResult>, CoreError> {
        let mut seen = HashSet::new();
        let mut deduped = Vec::new();
        for p in rel_paths {
            let trimmed = p.trim().to_string();
            if !trimmed.is_empty() && seen.insert(trimmed.clone()) {
                deduped.push(trimmed);
            }
            if deduped.len() >= 100 {
                break;
            }
        }
        if deduped.is_empty() {
            return Err(CoreError::InvalidArgument("请至少选择一个文件".to_string()));
        }

        let mut results = Vec::with_capacity(deduped.len());
        for rel_path in deduped {
            match self
                .pull_remote_share_file(
                    peer_device_id,
                    share_id.clone(),
                    rel_path.clone(),
                    passcode.clone(),
                )
                .await
            {
                Ok(started) => results.push(ShareBatchPullItemResult {
                    rel_path,
                    transfer_id: Some(started.transfer_id),
                    file_name: Some(started.file_name),
                    file_size: started.file_size,
                    error: None,
                }),
                Err(err) => results.push(ShareBatchPullItemResult {
                    rel_path,
                    transfer_id: None,
                    file_name: None,
                    file_size: 0,
                    error: Some(err.to_string()),
                }),
            }
        }
        Ok(results)
    }

    // -----------------------------------------------------------------------
    // LAN Clock Monitoring & Controlled Calibration (Stream 0x04)
    // -----------------------------------------------------------------------

    /// Returns the effective local clock authority snapshot evaluated at the current epoch time.
    pub fn local_clock_authority(&self) -> LocalClockAuthority {
        self.state.local_clock_authority()
    }

    /// Updates local OS clock provenance (e.g., `w32tm` inspection) and optional L1 manual
    /// reference toggle without modifying system time.
    pub fn set_local_clock_authority(
        &self,
        os_source_kind: ClockSourceKind,
        is_domain_joined: bool,
        manual_reference: Option<bool>,
    ) -> LocalClockAuthority {
        self.state
            .set_local_clock_authority(os_source_kind, is_domain_joined, manual_reference)
    }

    /// Records a successful user-confirmed local clock calibration timestamp, temporarily
    /// upgrading an `LocalCmos` L4 desktop to `LanCalibrated` L3 for 24 hours.
    pub fn mark_clock_calibrated(&self, calibrated_at_ms: u64) -> LocalClockAuthority {
        self.state.mark_clock_calibrated(calibrated_at_ms)
    }

    /// Probes all reachable online LAN peers over Stream `0x04` using four-timestamp SNTP-style
    /// frames (`3` samples per peer, `1500ms` timeout per sample), silently skipping unsupported
    /// older peers, and evaluates anti-drift consensus strictly over trusted higher-stratum peers.
    pub async fn probe_lan_clocks(
        &self,
        trusted_device_ids: Vec<DeviceId>,
    ) -> Result<ClockProbeReport, CoreError> {
        static PROBE_NONCE_SEQ: AtomicU64 = AtomicU64::new(1);

        let net = self.state.net()?;
        let local_uid = self.user_id();
        let local_did = self.device_id();
        let local_authority = self.state.local_clock_authority();
        let trusted_set: HashSet<DeviceId> = trusted_device_ids.into_iter().collect();

        let mut seen = HashSet::new();
        let mut target_routes = Vec::new();
        for route in net.routes() {
            if route.device_id == local_did
                || !seen.insert(route.device_id)
                || self.state.is_device_revoked(&route.device_id)
                || self.state.is_user_blocked(&route.user_id)
            {
                continue;
            }
            target_routes.push(route);
        }

        let mut join_set = tokio::task::JoinSet::new();
        for route in target_routes {
            let state = Arc::clone(&self.state);
            let net = Arc::clone(&net);
            let is_explicitly_trusted = trusted_set.contains(&route.device_id);
            join_set.spawn(async move {
                let is_own_device = state
                    .is_verified_same_account_device(&route.device_id, &local_uid)
                    .await;
                let is_trusted = is_own_device || is_explicitly_trusted;
                let mut samples: Vec<ClockSample> = Vec::with_capacity(CLOCK_PROBE_SAMPLES);
                let mut observed_stratum: Option<u8> = None;
                let mut observed_source: Option<ClockSourceKind> = None;

                for _ in 0..CLOCK_PROBE_SAMPLES {
                    let t1 = now_unix_ms();
                    let nonce = PROBE_NONCE_SEQ
                        .fetch_add(1, Ordering::Relaxed)
                        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
                        ^ t1;
                    let req = EphemeralFrame::ClockProbeRequest {
                        nonce,
                        client_send_ms: t1,
                    };
                    let res = tokio::time::timeout(
                        Duration::from_millis(CLOCK_PROBE_TIMEOUT_MS),
                        net.send_ephemeral_to_peer(route.device_id, req, true),
                    )
                    .await;
                    let t4 = now_unix_ms();

                    match res {
                        Ok(Ok(Some(EphemeralFrame::ClockProbeResponse {
                            nonce: r_nonce,
                            client_send_ms: r_t1,
                            server_recv_ms: t2,
                            server_send_ms: t3,
                            stratum,
                            source_kind,
                        }))) if r_nonce == nonce && r_t1 == t1 && stratum > 0 => {
                            observed_stratum = Some(stratum);
                            observed_source = Some(source_kind);
                            if let Some(sample) = compute_ntp_sample(t1, t2, t3, t4) {
                                samples.push(sample);
                            }
                        }
                        // Unsupported older peers, closed streams, decode failures, or timeouts
                        // are silently skipped without blocking the rest of the scan.
                        Ok(Ok(_)) | Ok(Err(_)) | Err(_) => {
                            if samples.is_empty() {
                                break;
                            }
                        }
                    }
                }

                let rejected_sample_count = samples
                    .iter()
                    .filter(|s| s.rtt_ms > MAX_ACCEPTABLE_RTT_MS)
                    .count();
                let aggregated = aggregate_peer_samples(&samples);
                let supported = observed_stratum.is_some();
                let eligible_as_reference = is_trusted
                    && aggregated.is_some()
                    && observed_stratum.is_some_and(|s| s > 0 && s < local_authority.stratum);

                let device_type = match route.device_type {
                    DeviceType::Desktop => "desktop",
                    DeviceType::Android => "android",
                }
                .to_string();

                let measurement = PeerClockMeasurement {
                    user_id: id_to_hex(&route.user_id),
                    device_id: id_to_hex(&route.device_id),
                    display_name: route.display_name,
                    device_name: route.device_name,
                    device_type,
                    is_own_device,
                    is_trusted,
                    supported,
                    stratum: observed_stratum,
                    source_kind: observed_source,
                    offset_ms: aggregated.map(|s| s.offset_ms),
                    rtt_ms: aggregated.map(|s| s.rtt_ms),
                    sample_count: samples.len(),
                    rejected_sample_count,
                    eligible_as_reference,
                };

                let consensus_input = match (aggregated, observed_stratum, observed_source) {
                    (Some(agg), Some(stratum), Some(source_kind)) => Some(ClockPeerInput {
                        device_id: measurement.device_id.clone(),
                        stratum,
                        source_kind,
                        offset_ms: agg.offset_ms,
                        rtt_ms: agg.rtt_ms,
                        is_own_device,
                        is_explicitly_trusted,
                    }),
                    _ => None,
                };

                (measurement, consensus_input)
            });
        }

        let mut peers = Vec::new();
        let mut inputs = Vec::new();
        while let Some(joined) = join_set.join_next().await {
            if let Ok((measurement, maybe_input)) = joined {
                peers.push(measurement);
                if let Some(input) = maybe_input {
                    inputs.push(input);
                }
            }
        }

        peers.sort_by(|a, b| {
            b.eligible_as_reference
                .cmp(&a.eligible_as_reference)
                .then_with(|| {
                    a.stratum
                        .unwrap_or(u8::MAX)
                        .cmp(&b.stratum.unwrap_or(u8::MAX))
                })
                .then_with(|| {
                    a.rtt_ms
                        .unwrap_or(u64::MAX)
                        .cmp(&b.rtt_ms.unwrap_or(u64::MAX))
                })
                .then_with(|| a.display_name.cmp(&b.display_name))
        });

        let checked_at_ms = now_unix_ms();
        let consensus = evaluate_clock_consensus(&local_authority, &inputs, checked_at_ms);

        Ok(ClockProbeReport {
            checked_at_ms,
            local_authority: local_authority.effective_at(checked_at_ms),
            consensus,
            peers,
        })
    }

    // -----------------------------------------------------------------------
    // Graceful Shutdown & Safe Installer Handoff
    // -----------------------------------------------------------------------

    /// Non-consuming safe shutdown for process exit / auto-update installer handoff:
    /// stops background workers & network sockets, then executes SQLite
    /// `PRAGMA wal_checkpoint(TRUNCATE)` so `limes.db` is completely flushed before exiting.
    pub async fn prepare_for_exit(&self) -> Result<(), CoreError> {
        let _ = self.shutdown_tx.send(true);
        self.state.clear_transient_transfer_state();
        let net_arc = self.state.net.write().ok().and_then(|mut g| g.take());
        if let Some(net) = net_arc {
            net.stop();
        }
        let db = self.state.storage.db().clone();
        tokio::task::spawn_blocking(move || db.checkpoint_wal_truncate())
            .await
            .map_err(|e| CoreError::TaskJoin(e.to_string()))??;
        Ok(())
    }

    /// Gracefully stops background tasks and shuts down `lm-net` (`DirectNetNode`).
    pub async fn shutdown(mut self) {
        self.state.clear_transient_transfer_state();
        let _ = self.shutdown_tx.send(true);
        if let Some(h) = self.net_event_task.take() {
            let _ = h.await;
        }
        if let Some(h) = self.outbox_task.take() {
            let _ = h.await;
        }
        if let Some(h) = self.send_queue_task.take() {
            let _ = h.await;
        }
        self.state.clear_transient_transfer_state();
        // Break the Arc<SharedCoreState> <-> Arc<DirectNetNode> reference cycle and stop all sockets.
        let net_arc = self.state.net.write().ok().and_then(|mut g| g.take());
        if let Some(net) = net_arc {
            net.stop();
            if let Ok(owned) = Arc::try_unwrap(net) {
                owned.shutdown().await;
            }
        }
    }
}

fn map_app_lock_err(err: StorageError) -> CoreError {
    match err {
        StorageError::AppLockNotConfigured => CoreError::AppLockNotConfigured,
        other => CoreError::Storage(other),
    }
}

// ---------------------------------------------------------------------------
// Background Workers: NetEvent Bridge, Outbox Retry, Folder Send Queue
// ---------------------------------------------------------------------------

fn spawn_net_event_bridge(
    state: Arc<SharedCoreState>,
    net: Arc<DirectNetNode>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    let mut net_rx = net.subscribe();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                res = net_rx.recv() => {
                    match res {
                        Ok(ev) => handle_net_event(&state, ev).await,
                        Err(broadcast::error::RecvError::Lagged(n)) => {
                            debug!(skipped = n, "lm-core NetEvent bridge lagged");
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        }
    })
}

async fn handle_net_event(state: &Arc<SharedCoreState>, ev: NetEvent) {
    match ev {
        NetEvent::Discovery(DiscoveryEvent::PeerDiscovered(peer)) => {
            state.register_device_user(peer.device_id, peer.user_id);
            if state.is_user_blocked(&peer.user_id) || state.is_device_revoked(&peer.device_id) {
                return;
            }
            let now_ms = now_unix_ms() as i64;
            let uid_hex = id_to_hex(&peer.user_id);
            let existing = state.storage.get_peer(uid_hex.clone()).await.ok().flatten();
            let need_profile_pull = match &existing {
                None => {
                    let _ = state
                        .storage
                        .upsert_peer(PeerRecord {
                            user_id: uid_hex,
                            display_name: peer.display_name.clone(),
                            department: peer.department.clone(),
                            avatar_hash: None,
                            remark: String::new(),
                            status_text: peer.status_text.clone(),
                            offline_notice: String::new(),
                            profile_version: 0,
                            is_blocked: false,
                            is_self: peer.user_id == state.local_user_id(),
                            updated_at: now_ms,
                        })
                        .await;
                    true
                }
                Some(rec) => (peer.profile_version as i64) > rec.profile_version,
            };

            state.emit(CoreEvent::PeerDiscovered {
                user_id: peer.user_id,
                device_id: peer.device_id,
                display_name: peer.display_name,
                device_name: peer.device_name,
                device_type: peer.device_type,
                presence: peer.presence,
                route: Route::Direct(peer.quic_addr),
            });

            on_peer_device_online(state, peer.user_id, peer.device_id, need_profile_pull);
        }
        NetEvent::Discovery(DiscoveryEvent::PeerUpdated(peer)) => {
            let prev_uid = state
                .device_to_user
                .read()
                .ok()
                .and_then(|m| m.get(&peer.device_id).copied());
            state.register_device_user(peer.device_id, peer.user_id);
            if state.is_user_blocked(&peer.user_id) || state.is_device_revoked(&peer.device_id) {
                return;
            }
            let uid_hex = id_to_hex(&peer.user_id);
            let is_same_account =
                peer.user_id == state.local_user_id() && peer.device_id != state.local_device_id();
            let transitioned_to_same_account = is_same_account && prev_uid != Some(peer.user_id);
            let need_pull = if is_same_account {
                let snap = state.local_profile_snapshot();
                peer.profile_version > snap.profile_version
                    || (peer.profile_version == snap.profile_version
                        && (peer.display_name != snap.display_name
                            || peer.department != snap.department
                            || peer.status_text != snap.status_text))
            } else {
                state
                    .storage
                    .get_peer(uid_hex)
                    .await
                    .ok()
                    .flatten()
                    .is_none_or(|rec| (peer.profile_version as i64) > rec.profile_version)
            };

            state.emit(CoreEvent::PeerUpdated {
                user_id: peer.user_id,
                device_id: peer.device_id,
                display_name: peer.display_name,
                presence: peer.presence,
                status_text: peer.status_text,
                route: Route::Direct(peer.quic_addr),
            });

            if transitioned_to_same_account {
                on_peer_device_online(state, peer.user_id, peer.device_id, true);
            } else if need_pull {
                let st = Arc::clone(state);
                tokio::spawn(async move {
                    let _ = pull_peer_profile_inner(&st, peer.device_id, false).await;
                });
            }

            if has_capability(peer.capability_flags, CAP_UPDATE_SEEDER) {
                let already_tracked = state
                    .update_manager
                    .lock()
                    .map(|m| m.available_seeders.contains(&peer.device_id))
                    .unwrap_or(false);
                if !already_tracked {
                    let st = Arc::clone(state);
                    tokio::spawn(async move {
                        let _ = query_peer_for_update(&st, peer.device_id).await;
                    });
                }
            }

            if has_capability(peer.capability_flags, CAP_SHARE_ACTIVE) {
                let already_tracked = state
                    .share_manager
                    .lock()
                    .map(|m| m.remote_cabinets.contains_key(&peer.device_id))
                    .unwrap_or(false);
                if !already_tracked {
                    let st = Arc::clone(state);
                    tokio::spawn(async move {
                        let _ = query_peer_share_meta(&st, peer.device_id).await;
                    });
                }
            } else {
                let removed = state
                    .share_manager
                    .lock()
                    .map(|mut m| m.remove_remote_device(&peer.device_id))
                    .unwrap_or(false);
                if removed {
                    state.emit(CoreEvent::RemoteShareCabinetsUpdated);
                }
            }
        }
        NetEvent::Discovery(DiscoveryEvent::PeerOffline {
            device_id,
            user_id,
            display_name,
        }) => {
            let removed = state
                .share_manager
                .lock()
                .map(|mut m| m.remove_remote_device(&device_id))
                .unwrap_or(false);
            if removed {
                state.emit(CoreEvent::RemoteShareCabinetsUpdated);
            }
            state.emit(CoreEvent::PeerOffline {
                user_id,
                device_id,
                display_name,
            });
        }
        NetEvent::Discovery(DiscoveryEvent::RouteChanged(route_ev)) => match route_ev {
            RouteEvent::PeerAvailable(pr) => {
                state.register_device_user(pr.device_id, pr.user_id);
                if state.is_user_blocked(&pr.user_id) || state.is_device_revoked(&pr.device_id) {
                    return;
                }
                if pr.route.is_relayed() {
                    let now_ms = now_unix_ms() as i64;
                    let uid_hex = id_to_hex(&pr.user_id);
                    if state
                        .storage
                        .get_peer(uid_hex.clone())
                        .await
                        .ok()
                        .flatten()
                        .is_none()
                    {
                        let _ = state
                            .storage
                            .upsert_peer(PeerRecord {
                                user_id: uid_hex,
                                display_name: pr.display_name.clone(),
                                department: String::new(),
                                avatar_hash: None,
                                remark: String::new(),
                                status_text: String::new(),
                                offline_notice: String::new(),
                                profile_version: 0,
                                is_blocked: false,
                                is_self: pr.user_id == state.local_user_id(),
                                updated_at: now_ms,
                            })
                            .await;
                    }
                    state.emit(CoreEvent::PeerDiscovered {
                        user_id: pr.user_id,
                        device_id: pr.device_id,
                        display_name: pr.display_name,
                        device_name: pr.device_name,
                        device_type: pr.device_type,
                        presence: pr.presence,
                        route: pr.route,
                    });
                    on_peer_device_online(state, pr.user_id, pr.device_id, true);
                }
            }
            RouteEvent::RouteUpdated(pr) => {
                state.register_device_user(pr.device_id, pr.user_id);
                if state.is_user_blocked(&pr.user_id) || state.is_device_revoked(&pr.device_id) {
                    return;
                }
                state.emit(CoreEvent::PeerUpdated {
                    user_id: pr.user_id,
                    device_id: pr.device_id,
                    display_name: pr.display_name,
                    presence: pr.presence,
                    status_text: String::new(),
                    route: pr.route,
                });
            }
            RouteEvent::PeerLost {
                device_id,
                user_id,
                display_name,
            } => {
                let removed = state
                    .share_manager
                    .lock()
                    .map(|mut m| m.remove_remote_device(&device_id))
                    .unwrap_or(false);
                if removed {
                    state.emit(CoreEvent::RemoteShareCabinetsUpdated);
                }
                state.emit(CoreEvent::PeerOffline {
                    user_id,
                    device_id,
                    display_name,
                });
            }
        },
        NetEvent::Discovery(DiscoveryEvent::NetworkTopologyChanged { nic_snapshot, .. }) => {
            state.emit(CoreEvent::NetworkHealed {
                is_bridge: nic_snapshot.is_bridge,
                nic_count: nic_snapshot.nics.len(),
            });
        }
        NetEvent::FileProgress(prog) => {
            let update_prog = {
                let mut mgr = match state.update_manager.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                if let Some(dl) = &mut mgr.active_download
                    && dl.transfer_id == prog.transfer_id
                {
                    dl.downloaded_bytes = prog.transferred_bytes;
                    dl.total_bytes = prog.total_bytes;
                    dl.resumed_bytes = prog.resumed_bytes;
                    Some((
                        dl.manifest.version.clone(),
                        prog.transferred_bytes,
                        prog.total_bytes,
                        prog.resumed_bytes,
                    ))
                } else {
                    None
                }
            };
            if let Some((version, downloaded_bytes, total_bytes, resumed_bytes)) = update_prog {
                state.emit(CoreEvent::UpdateDownloadProgress {
                    version,
                    downloaded_bytes,
                    total_bytes,
                    resumed_bytes,
                });
            } else {
                state.emit(CoreEvent::FileTransferProgress(prog));
            }
        }
        NetEvent::FileReceived {
            peer_device_id,
            result,
        } => {
            let matched_update = {
                let mut mgr = match state.update_manager.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                if mgr
                    .active_download
                    .as_ref()
                    .is_some_and(|dl| dl.transfer_id == result.transfer_id)
                {
                    mgr.download_phase = UpdateDownloadPhase::Verifying;
                    mgr.active_download.take()
                } else {
                    None
                }
            };
            if let Some(dl) = matched_update {
                let st = Arc::clone(state);
                let final_path = result.final_path;
                tokio::spawn(async move {
                    finalize_downloaded_update(st, dl, final_path).await;
                });
            } else {
                if let Ok(mut mgr) = state.share_manager.lock() {
                    mgr.remove_requested_download(&result.transfer_id);
                }
                // Heal any Stream 0x02 placeholder message BEFORE emitting FileTransferCompleted
                // so UI refreshes immediately observe the real conversation (e.g. SELF_CONV_ID or
                // dm:<peer_uid>) with no lingering dm:<peer_did> ghost conversation.
                if let Ok(Some(mut ft)) = state
                    .storage
                    .get_file_transfer(result.transfer_id.clone())
                    .await
                    && !is_system_transfer_msg_id(&ft.msg_id)
                {
                    if ft.blake3_hash.is_none() {
                        ft.blake3_hash = Some(id_to_hex(&result.blake3_file_hash));
                    }
                    if ft.total_size == 0 && result.total_size > 0 {
                        ft.total_size = result.total_size;
                    }
                    if let Ok(Some(mut msg)) = state.storage.get_message(ft.msg_id.clone()).await {
                        let msg_sender_did =
                            hex_to_id(&msg.sender_did).ok().unwrap_or(peer_device_id);
                        let resolved_uid = match state.user_for_device(&msg_sender_did) {
                            Some(uid) => Some(uid),
                            None => state
                                .storage
                                .get_device(id_to_hex(&msg_sender_did))
                                .await
                                .ok()
                                .flatten()
                                .and_then(|d| hex_to_id(&d.user_id).ok()),
                        };
                        if let Some(uid) = resolved_uid {
                            let target_conv_id = if uid == state.local_user_id() {
                                SELF_CONV_ID.to_string()
                            } else {
                                dm_conv_id(&uid)
                            };
                            let sender_uid_hex = id_to_hex(&uid);
                            if let Err(err) = state
                                .ensure_conversation_for_id(&target_conv_id, msg.created_at)
                                .await
                            {
                                warn!(
                                    %err,
                                    conv_id = %target_conv_id,
                                    "failed ensuring target conversation while healing file message"
                                );
                            } else {
                                match state
                                    .storage
                                    .heal_placeholder_file_message(
                                        msg.msg_id.clone(),
                                        target_conv_id.clone(),
                                        sender_uid_hex.clone(),
                                    )
                                    .await
                                {
                                    Ok(true) => {
                                        msg.conv_id = target_conv_id;
                                        msg.sender_uid = sender_uid_hex;
                                    }
                                    Ok(false) => {}
                                    Err(err) => {
                                        warn!(
                                            %err,
                                            msg_id = %msg.msg_id,
                                            "failed healing placeholder file message on FileReceived"
                                        );
                                    }
                                }
                            }
                        }

                        let st_meta = Arc::clone(state);
                        let claim_tid = ft.transfer_id.clone();
                        tokio::spawn(async move {
                            if let Some(item) = build_file_transfer_meta_item(
                                &st_meta,
                                &msg,
                                &ft,
                                Some(peer_device_id),
                            )
                            .await
                            {
                                push_file_transfer_meta_to_own_devices(
                                    Arc::clone(&st_meta),
                                    vec![item],
                                )
                                .await;
                            }
                            let now_ms = now_unix_ms();
                            let local_did = st_meta.local_device_id();
                            st_meta.record_transfer_claimed(&claim_tid, local_did, true, now_ms);
                            let claim = FileTransferClaimSync {
                                transfer_id: claim_tid,
                                claimed_by_device_id: local_did,
                                completed: true,
                                blake3_hash: Some(result.blake3_file_hash),
                                updated_at_ms: now_ms,
                            };
                            push_file_transfer_claim_to_own_devices(st_meta, claim).await;
                        });
                    }
                }
                state.emit(CoreEvent::FileTransferCompleted {
                    transfer_id: result.transfer_id,
                    direction: TransferDirection::Recv,
                    file_name: result.file_name,
                    rel_path: String::new(),
                    total_size: result.total_size,
                    local_path: result.final_path,
                    instant_matched: result.instant_matched,
                });
            }
        }
        NetEvent::FileFailed {
            peer_device_id,
            reason,
        } => {
            let matched_update_ver = {
                let mut mgr = match state.update_manager.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                if mgr
                    .active_download
                    .as_ref()
                    .is_some_and(|dl| dl.seeder_device_id == peer_device_id)
                {
                    let dl = mgr.active_download.take();
                    mgr.download_phase = UpdateDownloadPhase::Failed;
                    mgr.last_error = Some(reason.clone());
                    dl.map(|d| d.manifest.version)
                } else {
                    None
                }
            };
            if let Some(version) = matched_update_ver {
                state.emit(CoreEvent::UpdateDownloadFailed { version, reason });
            } else {
                state.emit(CoreEvent::FileTransferFailed {
                    transfer_id: None,
                    peer_device_id,
                    reason,
                });
            }
        }
        NetEvent::ChatReceived { .. } | NetEvent::ControlFrameReceived { .. } => {
            // Handled directly by `CoreControlHandler` on the active Stream 0x01.
        }
    }
}

fn on_peer_device_online(
    state: &Arc<SharedCoreState>,
    peer_uid: UserId,
    peer_did: DeviceId,
    pull_profile: bool,
) {
    // 1. Immediately wake Outbox worker for this colleague.
    let _ = state.outbox_wake_tx.try_send(Some(peer_uid));

    // 2. Pull updated profile (status_text + offline_notice) if newer (for colleagues).
    if pull_profile && peer_uid != state.local_user_id() {
        let st = Arc::clone(state);
        tokio::spawn(async move {
            let _ = pull_peer_profile_inner(&st, peer_did, false).await;
        });
    }

    // 2b. V1.1-A LAN P2P signed update discovery: push our verified shared release (if any) and
    // query capable peers for any newer signed release.
    {
        let st = Arc::clone(state);
        tokio::spawn(async move {
            let shared_manifest = st
                .update_manager
                .lock()
                .ok()
                .and_then(|m| m.shared_release.as_ref().map(|r| r.manifest.clone()));
            if let Some(manifest) = shared_manifest
                && let Ok(net) = st.net()
            {
                let _ = net
                    .send_control_frame_to_peer_if_capable(
                        peer_did,
                        CAP_SIGNED_UPDATE,
                        ControlFrame::UpdateAnnounce(UpdateAnnounce {
                            manifest: Some(manifest),
                        }),
                        false,
                    )
                    .await;
            }
            let _ = query_peer_for_update(&st, peer_did).await;
        });
    }

    // 2c. V1.1-B Shared Cabinet discovery: query capable peer for visible active cabinets.
    {
        let st = Arc::clone(state);
        tokio::spawn(async move {
            let _ = query_peer_share_meta(&st, peer_did).await;
        });
    }

    // 3. Same-account device came online -> trigger automatic incremental history, profile & policy sync!
    if peer_uid == state.local_user_id() && peer_did != state.local_device_id() {
        let st = Arc::clone(state);
        tokio::spawn(async move {
            let _ = pull_peer_profile_inner(&st, peer_did, false).await;
            let _ = sync_with_own_device_inner(&st, peer_did).await;
            push_multi_device_file_policy_to_device(st, peer_did).await;
        });
        return;
    }

    // 4. Colleague came online -> push any cached group meta & catch up shared groups!
    let st = Arc::clone(state);
    tokio::spawn(async move {
        let peer_uid_hex = id_to_hex(&peer_uid);
        let Ok(groups) = st.storage.list_groups().await else {
            return;
        };
        let Ok(net) = st.net() else {
            return;
        };
        for group in groups {
            let Ok(members) = st.storage.list_group_members(group.group_id.clone()).await else {
                continue;
            };
            if !members.iter().any(|m| m.user_id == peer_uid_hex) {
                continue;
            }
            // If we hold signed GroupMetaSync, push it so rejoining peers stay consistent.
            let cached_meta = st
                .group_meta_cache
                .read()
                .ok()
                .and_then(|c| c.get(&group.group_id).cloned());
            if let Some(meta) = cached_meta {
                let _ = net
                    .send_control_frame_to_peer(peer_did, ControlFrame::GroupMetaSync(meta), false)
                    .await;
            }
            // Catch up any messages we missed while offline!
            let _ = sync_group_from_device_inner(&st, &group.group_id, peer_did).await;
        }
    });
}

fn spawn_outbox_worker(
    state: Arc<SharedCoreState>,
    mut wake_rx: mpsc::Receiver<Option<UserId>>,
    sweep_interval: Duration,
    mut shutdown_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(sweep_interval.max(Duration::from_millis(100)));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                Some(target_uid) = wake_rx.recv() => {
                    let _ = drain_outbox_once(&state, target_uid).await;
                }
                _ = ticker.tick() => {
                    state.prune_expired_authorized_pulls();
                    let _ = drain_outbox_once(&state, None).await;
                }
            }
        }
    })
}

async fn drain_outbox_once(
    state: &Arc<SharedCoreState>,
    target_uid_filter: Option<UserId>,
) -> Result<usize, CoreError> {
    let now_ms = now_unix_ms() as i64;
    // When explicitly woken for a peer that just came online, look ahead past backoff timers!
    let query_now = if target_uid_filter.is_some() {
        i64::MAX
    } else {
        now_ms
    };
    let entries = state
        .storage
        .list_due_outbox(target_uid_filter.map(|u| id_to_hex(&u)), query_now, 64)
        .await?;
    if entries.is_empty() {
        return Ok(0);
    }

    let net = state.net()?;
    let mut delivered_count = 0usize;

    for entry in entries {
        let Ok(target_uid) = hex_to_id(&entry.target_user_id) else {
            let _ = state
                .storage
                .remove_outbox_entry(entry.msg_id, entry.target_user_id)
                .await;
            continue;
        };
        if state.is_user_blocked(&target_uid) {
            let _ = state
                .storage
                .remove_outbox_entry(entry.msg_id, entry.target_user_id)
                .await;
            continue;
        }

        let online_dids = state.online_devices_for_user(&target_uid);
        if online_dids.is_empty() {
            continue;
        }

        let Some(msg_rec) = state.storage.get_message(entry.msg_id.clone()).await? else {
            let _ = state
                .storage
                .remove_outbox_entry(entry.msg_id, entry.target_user_id)
                .await;
            continue;
        };
        let Some(wire) = state.record_to_wire_message_with_cas(&msg_rec).await else {
            let _ = state
                .storage
                .remove_outbox_entry(entry.msg_id, entry.target_user_id)
                .await;
            continue;
        };

        let mut delivered = false;
        for did in online_dids {
            if net.send_chat_to_peer(did, wire.clone()).await.is_ok() {
                delivered = true;
            }
        }

        if delivered {
            delivered_count += 1;
            let _ = state
                .storage
                .remove_outbox_entry(entry.msg_id.clone(), entry.target_user_id)
                .await;
            let _ = state
                .storage
                .update_message_status(entry.msg_id.clone(), MessageStatus::Delivered)
                .await;
            state.emit(CoreEvent::MessageStatusUpdated {
                msg_id: entry.msg_id,
                conv_id: msg_rec.conv_id,
                status: MessageStatus::Delivered,
            });
        } else {
            let shift = (entry.attempts.clamp(0, 6)) as u32;
            let backoff_ms = (1000i64 << shift).min(OUTBOX_MAX_BACKOFF_MS);
            let _ = state
                .storage
                .mark_outbox_attempt(entry.msg_id, entry.target_user_id, now_ms + backoff_ms)
                .await;
        }
    }

    Ok(delivered_count)
}

fn spawn_send_queue_worker(
    state: Arc<SharedCoreState>,
    mut rx: mpsc::Receiver<QueuedSendJob>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                maybe_job = rx.recv() => {
                    let Some(job) = maybe_job else {
                        break;
                    };
                    process_queued_send_job(&state, job).await;
                }
            }
        }
    })
}

async fn process_queued_send_job(state: &Arc<SharedCoreState>, job: QueuedSendJob) {
    run_outbound_send_job(state, job, true).await;
}

pub(crate) struct SendStopGuard {
    state: Arc<SharedCoreState>,
    transfer_id: String,
    token: lm_net::TransferStopToken,
}

impl SendStopGuard {
    pub(crate) fn new(
        state: Arc<SharedCoreState>,
        transfer_id: String,
        token: lm_net::TransferStopToken,
    ) -> Self {
        Self {
            state,
            transfer_id,
            token,
        }
    }
}

impl Drop for SendStopGuard {
    fn drop(&mut self) {
        self.state
            .unregister_transfer_stop(&self.transfer_id, &self.token);
    }
}

pub(crate) async fn run_outbound_send_job(
    state: &Arc<SharedCoreState>,
    job: QueuedSendJob,
    respect_queue_state: bool,
) {
    run_outbound_send_job_with_token(state, job, respect_queue_state, None).await;
}

pub(crate) async fn run_outbound_send_job_with_token(
    state: &Arc<SharedCoreState>,
    job: QueuedSendJob,
    respect_queue_state: bool,
    pre_registered_token: Option<lm_net::TransferStopToken>,
) {
    let is_canceled = state
        .canceled_transfers
        .lock()
        .map(|mut set| set.remove(&job.transfer_id))
        .unwrap_or(false);
    if is_canceled {
        return;
    }

    if respect_queue_state
        && let Ok(Some(rec)) = state
            .storage
            .get_file_transfer(job.transfer_id.clone())
            .await
        && matches!(
            rec.state,
            TransferState::Paused | TransferState::Canceled | TransferState::Done
        )
    {
        return;
    }

    let (stop_token, _owned_guard) = match pre_registered_token {
        Some(tok) => (tok, None),
        None => {
            let Some(tok) = state.try_register_transfer_stop(job.transfer_id.clone()) else {
                debug!(
                    transfer_id = %job.transfer_id,
                    "skipping outbound send job because transfer_id is already active"
                );
                return;
            };
            let guard = SendStopGuard::new(Arc::clone(state), job.transfer_id.clone(), tok.clone());
            (tok, Some(guard))
        }
    };

    let now_ms = now_unix_ms() as i64;
    let _ = state
        .storage
        .update_transfer_state(
            job.transfer_id.clone(),
            TransferState::Transferring,
            None,
            now_ms,
        )
        .await;

    let Ok(net) = state.net() else {
        return;
    };

    let req = SendFileRequest {
        source_path: job.source_path.clone(),
        transfer_id: job.transfer_id.clone(),
        msg_id: job.msg_id.clone(),
        file_id: job.transfer_id.clone(),
        file_name: job.file_name.clone(),
        rel_path: job.rel_path.clone(),
        chunk_size: job.chunk_size,
        is_cas_media: job.is_cas_media,
        mime_type: job.mime_type.clone(),
    };

    let st_prog = Arc::clone(state);
    match net
        .send_file_to_peer_with_stop(
            job.target_device_id,
            req,
            Some(stop_token.clone()),
            move |prog| {
                st_prog.emit(CoreEvent::FileTransferProgress(prog));
            },
        )
        .await
    {
        Ok(res) => {
            let done_ts = now_unix_ms() as i64;
            let hash_hex = id_to_hex(&res.blake3_file_hash);
            if let Ok(Some(mut ft)) = state
                .storage
                .get_file_transfer(job.transfer_id.clone())
                .await
            {
                ft.state = TransferState::Done;
                ft.updated_at = done_ts;
                ft.has_remote_copy = true;
                if ft.blake3_hash.is_none() {
                    ft.blake3_hash = Some(hash_hex);
                }
                if ft.total_size == 0 && res.total_size > 0 {
                    ft.total_size = res.total_size;
                }
                let _ = state.storage.upsert_file_transfer(ft.clone()).await;
                if !is_system_transfer_msg_id(&ft.msg_id) {
                    let st_meta = Arc::clone(state);
                    tokio::spawn(async move {
                        let Ok(Some(msg)) = st_meta.storage.get_message(ft.msg_id.clone()).await
                        else {
                            return;
                        };
                        if let Some(item) =
                            build_file_transfer_meta_item(&st_meta, &msg, &ft, None).await
                        {
                            push_file_transfer_meta_to_own_devices(st_meta, vec![item]).await;
                        }
                    });
                }
            } else {
                let _ = state
                    .storage
                    .update_transfer_state(
                        job.transfer_id.clone(),
                        TransferState::Done,
                        None,
                        done_ts,
                    )
                    .await;
                let _ = state
                    .storage
                    .mark_transfer_has_remote_copy(job.transfer_id.clone(), done_ts)
                    .await;
            }
            let _ = state
                .storage
                .update_message_status(job.msg_id.clone(), MessageStatus::Delivered)
                .await;
            state.emit(CoreEvent::FileTransferCompleted {
                transfer_id: job.transfer_id,
                direction: TransferDirection::Send,
                file_name: res.file_name,
                rel_path: job.rel_path,
                total_size: res.total_size,
                local_path: job.source_path,
                instant_matched: res.instant_matched,
            });
        }
        Err(NetError::TransferPaused { .. }) => {
            // Only transition Transferring -> Paused so we never clobber a concurrent Queued resume.
            if let Ok(Some(cur)) = state
                .storage
                .get_file_transfer(job.transfer_id.clone())
                .await
                && cur.state == TransferState::Transferring
            {
                let _ = state
                    .storage
                    .update_transfer_state(
                        job.transfer_id.clone(),
                        TransferState::Paused,
                        None,
                        now_unix_ms() as i64,
                    )
                    .await;
            }
        }
        Err(NetError::TransferCanceled { .. }) => {
            let current_state = state
                .storage
                .get_file_transfer(job.transfer_id.clone())
                .await
                .ok()
                .flatten()
                .map(|r| r.state);
            if current_state != Some(TransferState::Done) {
                let _ = state
                    .storage
                    .update_transfer_state(
                        job.transfer_id.clone(),
                        TransferState::Canceled,
                        None,
                        now_unix_ms() as i64,
                    )
                    .await;
            }
        }
        Err(NetError::TransferRejected { reason, detail }) => {
            let _ = state
                .storage
                .update_transfer_state(
                    job.transfer_id.clone(),
                    TransferState::Failed,
                    None,
                    now_unix_ms() as i64,
                )
                .await;
            state.emit(CoreEvent::FileTransferRejected {
                transfer_id: Some(job.transfer_id),
                peer_device_id: job.target_device_id,
                file_name: job.file_name,
                reason,
                detail,
            });
        }
        Err(err) => {
            if stop_token.kind() == lm_net::TransferAbortKind::Pause {
                if let Ok(Some(cur)) = state
                    .storage
                    .get_file_transfer(job.transfer_id.clone())
                    .await
                    && cur.state == TransferState::Transferring
                {
                    let _ = state
                        .storage
                        .update_transfer_state(
                            job.transfer_id.clone(),
                            TransferState::Paused,
                            None,
                            now_unix_ms() as i64,
                        )
                        .await;
                }
                return;
            }
            if stop_token.kind() == lm_net::TransferAbortKind::Cancel {
                let current_state = state
                    .storage
                    .get_file_transfer(job.transfer_id.clone())
                    .await
                    .ok()
                    .flatten()
                    .map(|r| r.state);
                if current_state != Some(TransferState::Done) {
                    let _ = state
                        .storage
                        .update_transfer_state(
                            job.transfer_id.clone(),
                            TransferState::Canceled,
                            None,
                            now_unix_ms() as i64,
                        )
                        .await;
                }
                return;
            }
            let current_state = state
                .storage
                .get_file_transfer(job.transfer_id.clone())
                .await
                .ok()
                .flatten()
                .map(|r| r.state);
            if matches!(
                current_state,
                Some(TransferState::Paused | TransferState::Canceled)
            ) {
                return;
            }
            let _ = state
                .storage
                .update_transfer_state(
                    job.transfer_id.clone(),
                    TransferState::Failed,
                    None,
                    now_unix_ms() as i64,
                )
                .await;
            state.emit(CoreEvent::FileTransferFailed {
                transfer_id: Some(job.transfer_id),
                peer_device_id: job.target_device_id,
                reason: err.to_string(),
            });
        }
    }
}

enum IncomingSaveTarget {
    Default,
    Dir(PathBuf),
    FilePath(PathBuf),
}

fn resolve_incoming_save_path(target: &IncomingSaveTarget, file_name: &str) -> Option<PathBuf> {
    match target {
        IncomingSaveTarget::Default => None,
        IncomingSaveTarget::Dir(dir) => (!dir.as_os_str().is_empty())
            .then(|| dir.join(lm_storage::sanitize_sender_name(file_name))),
        IncomingSaveTarget::FilePath(path) => (!path.as_os_str().is_empty()).then(|| path.clone()),
    }
}

async fn rollback_failed_file_pull(
    state: &Arc<SharedCoreState>,
    transfer_id: &str,
    prev_record: &FileTransferRecord,
) {
    state.remove_authorized_pull(transfer_id);
    if let Ok(Some(cur)) = state
        .storage
        .get_file_transfer(transfer_id.to_string())
        .await
        && cur.state == TransferState::Queued
    {
        if prev_record.state == TransferState::Done {
            let mut restored = prev_record.clone();
            restored.updated_at = now_unix_ms() as i64;
            let _ = state.storage.upsert_file_transfer(restored).await;
        } else {
            let _ = state
                .storage
                .update_transfer_state(
                    transfer_id.to_string(),
                    prev_record.state,
                    None,
                    now_unix_ms() as i64,
                )
                .await;
        }
    }
}

pub(crate) async fn request_incoming_file_auto(
    state: &Arc<SharedCoreState>,
    transfer_id: String,
) -> Result<(), CoreError> {
    request_incoming_file_with_state(state, transfer_id, IncomingSaveTarget::Default).await
}

async fn request_incoming_file_with_state(
    state: &Arc<SharedCoreState>,
    transfer_id: String,
    custom_save_target: IncomingSaveTarget,
) -> Result<(), CoreError> {
    // 1. Fast path: initial Stream 0x02 is still open awaiting manual confirmation.
    let pending_entry = {
        let mut guard = match state.pending_transfers.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.remove(&transfer_id)
    };
    if let Some(entry) = pending_entry {
        let custom_path = resolve_incoming_save_path(&custom_save_target, &entry.file_name);
        let _ = entry.decision_tx.send(FileOfferDecision::Accept {
            custom_final_path: custom_path,
        });
        if !is_system_transfer_msg_id(&entry.msg_id) {
            let now_ms = now_unix_ms();
            let local_did = state.local_device_id();
            state.record_transfer_claimed(&entry.transfer_id, local_did, false, now_ms);
            let st_claim = Arc::clone(state);
            let claim = FileTransferClaimSync {
                transfer_id: entry.transfer_id,
                claimed_by_device_id: local_did,
                completed: false,
                blake3_hash: None,
                updated_at_ms: now_ms,
            };
            tokio::spawn(async move {
                push_file_transfer_claim_to_own_devices(st_claim, claim).await;
            });
        }
        return Ok(());
    }

    // 2. On-demand pull path: look up persisted transfer metadata and request sender re-stream.
    let Some(rec) = state.storage.get_file_transfer(transfer_id.clone()).await? else {
        return Err(CoreError::TransferNotFound(transfer_id));
    };
    if rec.direction != TransferDirection::Recv {
        return Err(CoreError::InvalidArgument(
            "仅支持拉取接收方向的文件记录".to_string(),
        ));
    }
    let is_redownload = rec.state == TransferState::Done;
    if is_redownload {
        let exists_on_disk = !rec.local_path.trim().is_empty()
            && tokio::fs::metadata(&rec.local_path)
                .await
                .is_ok_and(|m| m.is_file());
        if exists_on_disk {
            return Ok(());
        }
    }
    if rec.state == TransferState::Canceled {
        return Err(CoreError::InvalidArgument("该传输已取消".to_string()));
    }
    if state.is_transfer_active(&transfer_id) {
        return Ok(());
    }

    let net = state.net()?;
    let local_did = state.local_device_id();
    let online_routes: HashSet<DeviceId> = net
        .routes()
        .into_iter()
        .filter(|r| {
            r.device_id != local_did
                && !state.is_user_blocked(&r.user_id)
                && !state.is_device_revoked_for_user(&r.user_id, &r.device_id)
        })
        .map(|r| r.device_id)
        .collect();

    // Ordered multi-source candidate list (deduplicated, excluding local device):
    // Tier 1: own other online devices (Primary > others, Desktop > Android, Direct > Relayed).
    // Tier 2: persisted `file_transfers.peer_did` if online.
    // Tier 3: immutable original `messages.sender_did` if online (enables cross-source fallback
    //         even after an interrupted pull rewrote `file_transfers.peer_did`).
    let mut candidates = Vec::new();
    for did in state.own_other_online_devices() {
        if did != local_did && online_routes.contains(&did) && !candidates.contains(&did) {
            candidates.push(did);
        }
    }
    if let Ok(rec_peer_did) = hex_to_id(&rec.peer_did)
        && rec_peer_did != local_did
        && online_routes.contains(&rec_peer_did)
        && !candidates.contains(&rec_peer_did)
    {
        candidates.push(rec_peer_did);
    }
    if !rec.msg_id.trim().is_empty()
        && let Ok(Some(msg)) = state.storage.get_message(rec.msg_id.clone()).await
        && let Ok(sender_did) = hex_to_id(&msg.sender_did)
        && sender_did != local_did
        && online_routes.contains(&sender_did)
        && !candidates.contains(&sender_did)
    {
        candidates.push(sender_did);
    }

    if candidates.is_empty() {
        return Err(CoreError::InvalidArgument(
            "暂无在线的可用文件来源设备（己方已收设备与原发送方均不在线）".to_string(),
        ));
    }

    let has_partial_progress =
        !is_redownload && (!rec.chunk_bitmap.is_empty() || rec.transferred > 0);
    let custom_save_path = if !has_partial_progress {
        resolve_incoming_save_path(&custom_save_target, &rec.file_name)
    } else {
        None
    };

    let expected_size = (rec.total_size > 0).then_some(rec.total_size);
    let expected_blake3 = rec.blake3_hash.clone();
    let prev_record = rec.clone();
    if is_redownload {
        let mut reset_rec = rec.clone();
        reset_rec.chunk_bitmap = Vec::new();
        reset_rec.transferred = 0;
        reset_rec.state = TransferState::Queued;
        reset_rec.updated_at = now_unix_ms() as i64;
        let _ = state.storage.upsert_file_transfer(reset_rec).await;
    } else {
        let _ = state
            .storage
            .update_transfer_state(
                transfer_id.clone(),
                TransferState::Queued,
                None,
                now_unix_ms() as i64,
            )
            .await;
    }

    let mut last_error: Option<String> = None;
    for candidate_did in candidates {
        // Authorize incoming Stream 0x02 offer BEFORE sending FilePullRequest to avoid races,
        // pinning expected size and BLAKE3 digest to block bait-and-switch responses.
        state.register_authorized_pull_expected(
            transfer_id.clone(),
            candidate_did,
            custom_save_path.clone(),
            expected_size,
            expected_blake3.clone(),
        );

        let req = FilePullRequest {
            transfer_id: transfer_id.clone(),
        };
        let reply = tokio::time::timeout(
            Duration::from_secs(5),
            net.send_control_frame_to_peer_if_capable(
                candidate_did,
                CAP_ON_DEMAND_FILE_PULL,
                ControlFrame::FilePullRequest(req),
                true,
            ),
        )
        .await;

        match reply {
            Ok(Ok(Some(ControlFrame::FilePullResponse(FilePullResponse::Accepted { .. })))) => {
                if !is_system_transfer_msg_id(&rec.msg_id) {
                    let now_ms = now_unix_ms();
                    state.record_transfer_claimed(&transfer_id, local_did, false, now_ms);
                    let claim_hash = expected_blake3.as_deref().and_then(|h| hex_to_id(h).ok());
                    let st_claim = Arc::clone(state);
                    let claim = FileTransferClaimSync {
                        transfer_id,
                        claimed_by_device_id: local_did,
                        completed: false,
                        blake3_hash: claim_hash,
                        updated_at_ms: now_ms,
                    };
                    tokio::spawn(async move {
                        push_file_transfer_claim_to_own_devices(st_claim, claim).await;
                    });
                }
                return Ok(());
            }
            Ok(Ok(Some(ControlFrame::FilePullResponse(FilePullResponse::Rejected {
                reason,
                ..
            })))) => {
                state.remove_authorized_pull(&transfer_id);
                last_error = Some(reason);
            }
            Ok(Ok(None)) => {
                state.remove_authorized_pull(&transfer_id);
                last_error = Some("对方当前版本暂不支持按需拉取，请让发送端重新发送".to_string());
            }
            Ok(Ok(other)) => {
                state.remove_authorized_pull(&transfer_id);
                last_error = Some(format!("来源设备返回异常响应：{other:?}"));
            }
            Ok(Err(err)) => {
                state.remove_authorized_pull(&transfer_id);
                last_error = Some(format!("连接来源设备失败：{err}"));
            }
            Err(_) => {
                state.remove_authorized_pull(&transfer_id);
                last_error = Some("请求来源设备超时（5 秒）".to_string());
            }
        }
    }

    rollback_failed_file_pull(state, &transfer_id, &prev_record).await;
    Err(CoreError::InvalidArgument(last_error.unwrap_or_else(
        || "暂无在线的可用文件来源设备（己方已收设备与原发送方均不在线）".to_string(),
    )))
}

pub(crate) async fn finalize_local_only_self_transfer(
    state: &Arc<SharedCoreState>,
    ft_record: FileTransferRecord,
    hashed_size: u64,
    blake3_bytes: lm_proto::HashBytes,
    done_ts: i64,
) -> Option<FileTransferRecord> {
    let tid = ft_record.transfer_id.clone();
    let is_canceled_mem = state
        .canceled_transfers
        .lock()
        .map(|mut set| set.remove(&tid))
        .unwrap_or(false);
    let current = state
        .storage
        .get_file_transfer(tid.clone())
        .await
        .ok()
        .flatten();
    if is_canceled_mem
        || current
            .as_ref()
            .is_some_and(|r| r.state == TransferState::Canceled)
    {
        debug!(
            transfer_id = %tid,
            "skipping local self-transfer completion because task was canceled during hashing"
        );
        return None;
    }

    let mut updated = current.unwrap_or(ft_record);
    updated.total_size = hashed_size;
    updated.transferred = hashed_size;
    updated.blake3_hash = Some(id_to_hex(&blake3_bytes));
    updated.state = TransferState::Done;
    updated.updated_at = done_ts;
    if let Err(err) = state.storage.upsert_file_transfer(updated.clone()).await {
        warn!(%err, transfer_id = %tid, "failed marking local self-transfer Done");
        return None;
    }
    Some(updated)
}

fn hash_file_blake3_sync(path: &Path) -> Result<(u64, lm_proto::HashBytes), std::io::Error> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total = total.saturating_add(n as u64);
    }
    Ok((total, *hasher.finalize().as_bytes()))
}

// ---------------------------------------------------------------------------
// Sync & Profile Internal Helpers
// ---------------------------------------------------------------------------

async fn sync_with_own_device_inner(
    state: &Arc<SharedCoreState>,
    peer_device_id: DeviceId,
) -> Result<SyncReport, CoreError> {
    let cursor_scope = format!("self:{}", id_to_hex(&peer_device_id));
    let saved_ts = state
        .storage
        .get_sync_cursor(cursor_scope.clone())
        .await?
        .map(|c| c.last_msg_ts.max(0) as u64)
        .unwrap_or(0);
    // Clock-skew-tolerant 10-minute overlap window.
    let mut since_ts = saved_ts.saturating_sub(SYNC_OVERLAP_WINDOW_MS);

    let net = state.net()?;
    let mut report = SyncReport {
        messages_inserted: 0,
        receipts_recorded: 0,
        recalls_applied: 0,
        batches: 0,
    };

    for _ in 0..32 {
        let req = SyncRequest {
            scope: SyncScope::SelfAccount,
            since_ts_ms: since_ts,
            limit: SYNC_PAGE_LIMIT,
        };
        let reply = net
            .send_control_frame_to_peer(peer_device_id, ControlFrame::SyncRequest(req), true)
            .await?;
        let batch = match reply {
            Some(ControlFrame::SyncBatch(b)) => b,
            None => break,
            other => {
                return Err(CoreError::UnexpectedReply {
                    expected: "SyncBatch",
                    actual: format!("{other:?}"),
                });
            }
        };
        let has_more = batch.has_more;
        let next_since = batch.next_since_ts_ms;
        let (ins, rcpt, rec) = state
            .apply_sync_batch(batch, &cursor_scope, peer_device_id)
            .await?;
        report.messages_inserted += ins;
        report.receipts_recorded += rcpt;
        report.recalls_applied += rec;
        report.batches += 1;

        if !has_more || next_since <= since_ts {
            break;
        }
        since_ts = next_since;
    }

    Ok(report)
}

async fn sync_with_own_device_at_inner(
    state: &Arc<SharedCoreState>,
    addr: SocketAddr,
    expected_dev_pk: Option<PublicKeyBytes>,
    peer_device_id: DeviceId,
) -> Result<SyncReport, CoreError> {
    let cursor_scope = format!("self:{}", id_to_hex(&peer_device_id));
    let saved_ts = state
        .storage
        .get_sync_cursor(cursor_scope.clone())
        .await?
        .map(|c| c.last_msg_ts.max(0) as u64)
        .unwrap_or(0);
    let mut since_ts = saved_ts.saturating_sub(SYNC_OVERLAP_WINDOW_MS);

    let net = state.net()?;
    let mut report = SyncReport {
        messages_inserted: 0,
        receipts_recorded: 0,
        recalls_applied: 0,
        batches: 0,
    };

    for _ in 0..32 {
        let req = SyncRequest {
            scope: SyncScope::SelfAccount,
            since_ts_ms: since_ts,
            limit: SYNC_PAGE_LIMIT,
        };
        let reply = net
            .send_control_frame_to_addr(addr, expected_dev_pk, ControlFrame::SyncRequest(req), true)
            .await?;
        let batch = match reply {
            Some(ControlFrame::SyncBatch(b)) => b,
            None => break,
            other => {
                return Err(CoreError::UnexpectedReply {
                    expected: "SyncBatch",
                    actual: format!("{other:?}"),
                });
            }
        };
        let has_more = batch.has_more;
        let next_since = batch.next_since_ts_ms;
        let (ins, rcpt, rec) = state
            .apply_sync_batch(batch, &cursor_scope, peer_device_id)
            .await?;
        report.messages_inserted += ins;
        report.receipts_recorded += rcpt;
        report.recalls_applied += rec;
        report.batches += 1;

        if !has_more || next_since <= since_ts {
            break;
        }
        since_ts = next_since;
    }

    Ok(report)
}

async fn sync_group_from_device_inner(
    state: &Arc<SharedCoreState>,
    group_id: &str,
    peer_device_id: DeviceId,
) -> Result<SyncReport, CoreError> {
    let cursor_scope = format!("grp:{group_id}");
    let saved_ts = state
        .storage
        .get_sync_cursor(cursor_scope.clone())
        .await?
        .map(|c| c.last_msg_ts.max(0) as u64)
        .unwrap_or(0);
    let mut since_ts = saved_ts.saturating_sub(SYNC_OVERLAP_WINDOW_MS);

    let net = state.net()?;
    let mut report = SyncReport {
        messages_inserted: 0,
        receipts_recorded: 0,
        recalls_applied: 0,
        batches: 0,
    };

    for _ in 0..32 {
        let req = SyncRequest {
            scope: SyncScope::Group {
                group_id: group_id.to_string(),
            },
            since_ts_ms: since_ts,
            limit: SYNC_PAGE_LIMIT,
        };
        let reply = net
            .send_control_frame_to_peer(peer_device_id, ControlFrame::SyncRequest(req), true)
            .await?;
        let batch = match reply {
            Some(ControlFrame::SyncBatch(b)) => b,
            None => break,
            other => {
                return Err(CoreError::UnexpectedReply {
                    expected: "SyncBatch",
                    actual: format!("{other:?}"),
                });
            }
        };
        let has_more = batch.has_more;
        let next_since = batch.next_since_ts_ms;
        let (ins, rcpt, rec) = state
            .apply_sync_batch(batch, &cursor_scope, peer_device_id)
            .await?;
        report.messages_inserted += ins;
        report.receipts_recorded += rcpt;
        report.recalls_applied += rec;
        report.batches += 1;

        if !has_more || next_since <= since_ts {
            break;
        }
        since_ts = next_since;
    }

    Ok(report)
}

pub(crate) async fn pull_peer_profile_inner(
    state: &Arc<SharedCoreState>,
    peer_device_id: DeviceId,
    need_avatar: bool,
) -> Result<ProfileSync, CoreError> {
    let net = state.net()?;
    let reply = net
        .send_control_frame_to_peer(
            peer_device_id,
            ControlFrame::ProfileRequest(ProfileRequest { need_avatar }),
            true,
        )
        .await?;
    let mut profile = match reply {
        Some(ControlFrame::ProfileSync(p)) => p,
        other => {
            return Err(CoreError::UnexpectedReply {
                expected: "ProfileSync",
                actual: format!("{other:?}"),
            });
        }
    };
    profile.validate()?;

    // If we requested metadata-only (`need_avatar = false`), check whether the peer has an avatar
    // we haven't cached locally yet; if so, pull the bytes immediately in one follow-up roundtrip.
    if !need_avatar
        && profile.avatar_bytes.as_deref().is_none_or(|b| b.is_empty())
        && let Some(hash) = profile.avatar_hash
    {
        let hex = id_to_hex(&hash);
        let cached = lm_storage::cas_object_path(&state.storage.layout().cas_dir(), &hex)
            .map(|p| p.is_file())
            .unwrap_or(false);
        if !cached
            && let Ok(Some(ControlFrame::ProfileSync(full))) = net
                .send_control_frame_to_peer(
                    peer_device_id,
                    ControlFrame::ProfileRequest(ProfileRequest { need_avatar: true }),
                    true,
                )
                .await
            && full.validate().is_ok()
        {
            profile = full;
        }
    }

    let outcome = state.apply_incoming_profile_sync(&profile).await?;

    // If we pulled from another own device and our local profile is strictly newer under LWW,
    // push our authoritative profile back so both devices converge automatically.
    if outcome.should_push_local_newer {
        let include_avatar = state.local_profile_snapshot().avatar_hash.is_some();
        let local_sync = state.build_profile_sync(include_avatar).await;
        let _ = net
            .send_control_frame_to_peer(
                peer_device_id,
                ControlFrame::ProfileSync(local_sync),
                false,
            )
            .await;
    }

    Ok(profile)
}

fn set_update_seeder_capability(state: &Arc<SharedCoreState>, seeding: bool) {
    if let Ok(net) = state.net() {
        net.update_local_profile(|p| {
            if seeding {
                p.capability_flags |= CAP_UPDATE_SEEDER;
            } else {
                p.capability_flags &= !CAP_UPDATE_SEEDER;
            }
        });
        net.update_discovery_profile(|p| {
            if seeding {
                p.capability_flags |= CAP_UPDATE_SEEDER;
            } else {
                p.capability_flags &= !CAP_UPDATE_SEEDER;
            }
        });
    }
}

fn set_share_active_capability(state: &Arc<SharedCoreState>, active: bool) {
    if let Ok(net) = state.net() {
        net.update_local_profile(|p| {
            if active {
                p.capability_flags |= CAP_SHARE_ACTIVE;
            } else {
                p.capability_flags &= !CAP_SHARE_ACTIVE;
            }
        });
        net.update_discovery_profile(|p| {
            if active {
                p.capability_flags |= CAP_SHARE_ACTIVE;
            } else {
                p.capability_flags &= !CAP_SHARE_ACTIVE;
            }
        });
    }
}

fn persist_share_cabinets_to_config(
    state: &Arc<SharedCoreState>,
    cabinets: Vec<ShareCabinetConfig>,
) -> Result<(), CoreError> {
    let mut cfg = state.storage.load_config()?;
    cfg.share.cabinets = cabinets;
    state.storage.save_config(&cfg)?;
    Ok(())
}

async fn refresh_all_local_share_stats(state: &Arc<SharedCoreState>) {
    let items: Vec<(String, PathBuf)> = {
        let mgr = match state.share_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        mgr.local_cabinets
            .iter()
            .map(|c| (c.config.share_id.clone(), c.config.root_path.clone()))
            .collect()
    };

    let mut changed = false;
    for (share_id, path) in items {
        let Ok((file_count, total_bytes, root_available)) =
            tokio::task::spawn_blocking(move || scan_cabinet_stats_sync(&path)).await
        else {
            continue;
        };
        let mut mgr = match state.share_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if let Some(rt) = mgr.find_local_mut(&share_id)
            && (rt.file_count != file_count
                || rt.total_bytes != total_bytes
                || rt.root_available != root_available)
        {
            rt.file_count = file_count;
            rt.total_bytes = total_bytes;
            rt.root_available = root_available;
            changed = true;
        }
    }

    if changed {
        let has_active = state
            .share_manager
            .lock()
            .map(|m| m.has_any_active_cabinet())
            .unwrap_or(false);
        set_share_active_capability(state, has_active);
        state.emit(CoreEvent::ShareCabinetsChanged);
    }
}

async fn broadcast_share_meta_to_online_peers(state: &Arc<SharedCoreState>) {
    let Ok(net) = state.net() else {
        return;
    };
    let local_did = state.local_device_id();
    let local_snapshot = {
        let mgr = match state.share_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        mgr.local_cabinets.clone()
    };

    for route in net.routes() {
        if route.device_id == local_did
            || state.is_user_blocked(&route.user_id)
            || state.is_device_revoked(&route.device_id)
        {
            continue;
        }
        let mut visible = Vec::new();
        for rt in &local_snapshot {
            if !rt.config.enabled || !rt.root_available || !rt.config.root_path.is_dir() {
                continue;
            }
            if is_peer_allowed_for_cabinet(state, route.user_id, &rt.config).await {
                visible.push(rt.to_summary());
            }
        }
        let _ = net
            .send_control_frame_to_peer_if_capable(
                route.device_id,
                CAP_SHARE_CABINET,
                ControlFrame::ShareMetaResponse(ShareMetaResponse { cabinets: visible }),
                false,
            )
            .await;
    }
}

async fn query_peer_share_meta(
    state: &Arc<SharedCoreState>,
    peer_device_id: DeviceId,
) -> Result<(), CoreError> {
    let net = state.net()?;
    let reply = net
        .send_control_frame_to_peer_if_capable(
            peer_device_id,
            CAP_SHARE_CABINET,
            ControlFrame::ShareMetaRequest(ShareMetaRequest { share_id: None }),
            true,
        )
        .await?;

    if let Some(ControlFrame::ShareMetaResponse(resp)) = reply
        && resp.validate().is_ok()
    {
        let changed = {
            let mut mgr = match state.share_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            mgr.update_remote_cabinets(peer_device_id, resp.cabinets)
        };
        if changed {
            state.emit(CoreEvent::RemoteShareCabinetsUpdated);
        }
    }
    Ok(())
}

async fn ensure_share_cabinet_hidden_conv(
    state: &Arc<SharedCoreState>,
    now_ms: i64,
) -> Result<(), CoreError> {
    if state
        .storage
        .get_conversation(SHARE_CABINET_CONV_ID.to_string())
        .await?
        .is_none()
    {
        state
            .storage
            .upsert_conversation(ConversationRecord {
                conv_id: SHARE_CABINET_CONV_ID.to_string(),
                conv_type: ConversationType::SelfChat,
                title: "文件共享柜".to_string(),
                is_pinned: false,
                is_muted: true,
                unread_count: 0,
                last_msg_id: None,
                last_msg_at: now_ms,
            })
            .await?;
    }
    Ok(())
}

async fn cleanup_failed_share_pull_placeholder(
    state: &Arc<SharedCoreState>,
    transfer_id: &str,
    msg_id: &str,
) {
    if let Ok(mut mgr) = state.share_manager.lock() {
        mgr.remove_requested_download(transfer_id);
    }
    let _ = state
        .storage
        .update_transfer_state(
            transfer_id.to_string(),
            TransferState::Failed,
            None,
            now_unix_ms() as i64,
        )
        .await;
    let _ = state
        .storage
        .delete_ended_file_transfer(transfer_id.to_string())
        .await;
    let _ = state.storage.delete_message(msg_id.to_string()).await;
}

async fn broadcast_update_announce(state: &Arc<SharedCoreState>, manifest: ReleaseManifest) {
    let Ok(net) = state.net() else {
        return;
    };
    let local_did = state.local_device_id();
    let frame = ControlFrame::UpdateAnnounce(UpdateAnnounce {
        manifest: Some(manifest),
    });
    for route in net.routes() {
        if route.device_id == local_did
            || state.is_user_blocked(&route.user_id)
            || state.is_device_revoked(&route.device_id)
        {
            continue;
        }
        let _ = net
            .send_control_frame_to_peer_if_capable(
                route.device_id,
                CAP_SIGNED_UPDATE,
                frame.clone(),
                false,
            )
            .await;
    }
}

async fn query_peer_for_update(
    state: &Arc<SharedCoreState>,
    peer_device_id: DeviceId,
) -> Result<(), CoreError> {
    let (target_platform, current_version) = {
        let mgr = match state.update_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        (mgr.target_platform.clone(), mgr.current_version.clone())
    };
    let net = state.net()?;
    let reply = net
        .send_control_frame_to_peer_if_capable(
            peer_device_id,
            CAP_SIGNED_UPDATE,
            ControlFrame::UpdateQuery(UpdateQuery {
                target_platform,
                current_version,
            }),
            true,
        )
        .await?;
    if let Some(ControlFrame::UpdateAnnounce(UpdateAnnounce {
        manifest: Some(manifest),
    })) = reply
    {
        let res = {
            let mut mgr = match state.update_manager.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            mgr.record_discovered_manifest(manifest, peer_device_id)
        };
        if let Ok(Some((verified_manifest, seeder_count))) = res {
            state.emit(CoreEvent::UpdateAvailable {
                manifest: verified_manifest,
                seeder_count,
            });
        }
    }
    Ok(())
}

async fn finalize_downloaded_update(
    state: Arc<SharedCoreState>,
    dl: ActiveUpdateDownload,
    final_path: PathBuf,
) {
    let trusted_pks = {
        let mgr = match state.update_manager.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        mgr.trusted_publisher_pks.clone()
    };

    let m_check = dl.manifest.clone();
    let p_check = final_path.clone();
    let verify_res = tokio::task::spawn_blocking(move || {
        verify_release_package_file(&m_check, &p_check, &trusted_pks)
    })
    .await;

    match verify_res {
        Ok(Ok(())) => {
            let manifest_path = match write_verified_manifest_alongside(&final_path, &dl.manifest) {
                Ok(p) => p,
                Err(err) => {
                    let reason = format!("保存更新清单失败：{err}");
                    {
                        let mut mgr = match state.update_manager.lock() {
                            Ok(g) => g,
                            Err(p) => p.into_inner(),
                        };
                        mgr.download_phase = UpdateDownloadPhase::Failed;
                        mgr.last_error = Some(reason.clone());
                    }
                    state.emit(CoreEvent::UpdateDownloadFailed {
                        version: dl.manifest.version,
                        reason,
                    });
                    return;
                }
            };

            let verified = VerifiedLocalRelease {
                manifest: dl.manifest.clone(),
                package_path: final_path.clone(),
                manifest_path,
                imported_at_ms: now_unix_ms(),
            };
            {
                let mut mgr = match state.update_manager.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                mgr.ready_to_install = Some(verified.clone());
                // Also become a verified seeder on the LAN once downloaded & doubly verified!
                let replace_shared = match &mgr.shared_release {
                    None => true,
                    Some(prev) => lm_proto::compare_versions(
                        &verified.manifest.version,
                        &prev.manifest.version,
                    )
                    .map(|ord| ord != std::cmp::Ordering::Less)
                    .unwrap_or(true),
                };
                if replace_shared {
                    mgr.shared_release = Some(verified);
                }
                mgr.download_phase = UpdateDownloadPhase::ReadyToInstall;
                mgr.last_error = None;
            }
            set_update_seeder_capability(&state, true);
            broadcast_update_announce(&state, dl.manifest.clone()).await;
            state.emit(CoreEvent::UpdateReadyToInstall {
                manifest: dl.manifest,
                package_path: final_path,
            });
        }
        Ok(Err(err)) => {
            let _ = std::fs::remove_file(&final_path);
            let reason = format!("安装包未通过安全校验，已自动拦截并清理：{err}");
            {
                let mut mgr = match state.update_manager.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                mgr.download_phase = UpdateDownloadPhase::Failed;
                mgr.last_error = Some(reason.clone());
            }
            state.emit(CoreEvent::UpdateDownloadFailed {
                version: dl.manifest.version,
                reason,
            });
        }
        Err(err) => {
            let reason = format!("安装包校验任务异常：{err}");
            {
                let mut mgr = match state.update_manager.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                mgr.download_phase = UpdateDownloadPhase::Failed;
                mgr.last_error = Some(reason.clone());
            }
            state.emit(CoreEvent::UpdateDownloadFailed {
                version: dl.manifest.version,
                reason,
            });
        }
    }
}

async fn push_profile_to_online_peers(state: &Arc<SharedCoreState>, include_avatar: bool) {
    let Ok(net) = state.net() else {
        return;
    };
    let profile = state.build_profile_sync(include_avatar).await;
    let local_did = state.local_device_id();
    for route in net.routes() {
        if route.device_id == local_did
            || state.is_user_blocked(&route.user_id)
            || state.is_device_revoked(&route.device_id)
        {
            continue;
        }
        let _ = net
            .send_control_frame_to_peer(
                route.device_id,
                ControlFrame::ProfileSync(profile.clone()),
                false,
            )
            .await;
    }
}

async fn broadcast_group_meta(
    state: &Arc<SharedCoreState>,
    meta: &GroupMetaSync,
    members: &[UserId],
) {
    let Ok(net) = state.net() else {
        return;
    };
    let local_uid = state.local_user_id();
    for &uid in members {
        if uid == local_uid || state.is_user_blocked(&uid) {
            continue;
        }
        for did in state.online_devices_for_user(&uid) {
            let _ = net
                .send_control_frame_to_peer(did, ControlFrame::GroupMetaSync(meta.clone()), false)
                .await;
        }
    }
    for own_did in state.own_other_online_devices() {
        let _ = net
            .send_control_frame_to_peer(own_did, ControlFrame::GroupMetaSync(meta.clone()), false)
            .await;
    }
}

// ---------------------------------------------------------------------------
// Recursive Folder Collector
// ---------------------------------------------------------------------------

struct CollectedFolderEntry {
    abs_path: PathBuf,
    file_name: String,
    rel_path: String,
    size: u64,
}

fn collect_folder_entries(
    folder_path: &Path,
) -> Result<(String, Vec<CollectedFolderEntry>), CoreError> {
    let meta = std::fs::metadata(folder_path)?;
    if !meta.is_dir() {
        return Err(CoreError::InvalidArgument(format!(
            "path is not a directory: {}",
            folder_path.display()
        )));
    }
    let root_name = folder_path
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Folder")
        .to_string();

    let mut out = Vec::new();
    walk_dir_recursive(folder_path, &root_name, &mut out)?;
    out.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Ok((root_name, out))
}

fn walk_dir_recursive(
    dir: &Path,
    rel_prefix: &str,
    out: &mut Vec<CollectedFolderEntry>,
) -> Result<(), CoreError> {
    let mut entries: Vec<std::fs::DirEntry> =
        std::fs::read_dir(dir)?.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            // Never follow symlinks outside the user's selected folder.
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(ToString::to_string) else {
            continue;
        };
        if file_type.is_dir() {
            let next_prefix = format!("{rel_prefix}/{name}");
            walk_dir_recursive(&path, &next_prefix, out)?;
        } else if file_type.is_file() {
            let size = entry.metadata()?.len();
            let rel_path = format!("{rel_prefix}/{name}");
            out.push(CollectedFolderEntry {
                abs_path: path,
                file_name: name,
                rel_path,
                size,
            });
        }
    }
    Ok(())
}
