//! [`LimesCore`]: Headless application engine orchestrating `lm-crypto`, `lm-storage`, and `lm-net`.

mod files;
mod groups;
mod messaging;
mod share_and_update;
mod sync_and_presence;

#[cfg(test)]
pub(crate) use files::PullErrorTracker;
#[cfg(test)]
pub(crate) use files::finalize_local_only_self_transfer;
pub(crate) use files::{
    SendStopGuard, cancel_and_cleanup_transfers_for_conv, cancel_and_cleanup_transfers_for_message,
    request_incoming_file_auto, run_outbound_send_job_with_token,
};
pub(crate) use groups::build_signed_group_meta_v2_from_storage;
pub(crate) use sync_and_presence::pull_peer_profile_inner;

use files::run_outbound_send_job;
use share_and_update::{
    finalize_downloaded_update, query_peer_for_update, query_peer_share_meta,
    refresh_all_local_share_stats,
};
use sync_and_presence::{sync_group_from_device_inner, sync_with_own_device_inner};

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
    BurnRevealSync, CAP_ALLOW_RELAY, CAP_BURN_MESSAGE, CAP_COLLAB_CARDS, CAP_DEFAULT_ANDROID,
    CAP_DEFAULT_DESKTOP, CAP_GROUP_PROFILE, CAP_INTERACTIVE_RAFFLE, CAP_NUDGE,
    CAP_ON_DEMAND_FILE_PULL, CAP_PRIMARY_DEVICE, CAP_REACTIONS, CAP_SHARE_ACTIVE,
    CAP_SHARE_CABINET, CAP_SIGNED_UPDATE, CAP_UPDATE_SEEDER, CardAction, CardActionKind,
    ChatMessage, ClipboardPayload, ClipboardSync, ClockSourceKind, ControlFrame,
    DEFAULT_CHUNK_SIZE, DeliveryAck, DeviceCert, DeviceId, DeviceRevocation, DeviceType,
    EphemeralFrame, FilePullRequest, FilePullResponse, FileRejectReason, FileTransferClaimSync,
    FileTransferMetaItem, GroupAnnouncement, GroupMetaSync, GroupMetaSyncV2,
    MAX_GROUP_AVATAR_BYTES, MAX_GROUP_DESCRIPTION_BYTES, MAX_GROUP_NAME_BYTES,
    MAX_MULTI_DEVICE_POLICY_ENTRIES, MAX_NUDGE_MESSAGE_CHARS, MAX_POLL_OPTIONS,
    MAX_RAFFLE_PARTICIPANTS, MAX_REACTION_EMOJI_BYTES, MAX_SHARE_CABINETS_PER_NODE, MessageKind,
    MessageReaction, MessageRecall, MultiDeviceFileMode, NudgeAck, NudgeFrame, PROTO_VERSION,
    PairingQrPayload, PairingRequest, PairingResponse, PresenceStatus, ProfileRequest, ProfileSync,
    PublicKeyBytes, RaffleAction, RaffleActionKind, ReadReceipt, ReleaseManifest,
    SYNC_OVERLAP_WINDOW_MS, ShareListRequest, ShareListResponse, ShareMetaRequest,
    ShareMetaResponse, SharePullRequest, ShareSearchRequest, ShareSearchResponse, SyncRequest,
    SyncScope, TypingIndicator, UpdateAnnounce, UpdatePackageRequest, UpdateQuery, UserId,
    has_capability,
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

use crate::burn::{
    BURN_IMAGE_PLACEHOLDER, BURN_PEER_UNSUPPORTED_ERR, BurnExtra, BurnImageWireEnvelope,
    BurnTextWireEnvelope, MAX_BURN_IMAGE_INPUT_BYTES, MAX_BURN_IMAGE_WIRE_BYTES,
    broadcast_burn_reveal_sync, burn_message_now, cleanup_burn_media_for_conv,
    cleanup_burn_media_for_message, detect_burn_image_mime, is_burn_eligible_conv_id,
    remove_burn_media_if_safe, scan_and_schedule_pending_burns, schedule_burn_deadline,
    spawn_burn_reaper_task, sync_pending_burn_states_to_peer, validate_burn_ttl,
    write_burn_media_atomic,
};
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
    AckNoticeExtra, ActivePairingSession, CardWireEnvelope, GroupFileEntryMeta, GroupFileExtra,
    LocalProfileState, MAX_GROUP_FILE_ENTRIES, MAX_STICKER_BYTES, MentionsExtra, PollCardExtra,
    PollMode, PollOptionItem, QueuedSendJob, SharedCoreState, StickerExtra, StickerWireEnvelope,
    build_file_transfer_meta_item, detect_avatar_mime, detect_strict_image_mime,
    device_type_to_kind, encode_base64, is_device_auto_receive_enabled, is_image_file_name,
    is_system_transfer_msg_id, merge_card_action_into_extra, normalize_multi_device_policy,
    push_file_transfer_claim_to_own_devices, push_file_transfer_meta_to_own_devices,
    push_file_transfer_meta_to_own_devices_except, push_multi_device_file_policy_to_device,
    push_multi_device_file_policy_to_own_devices,
};
use crate::update::{
    ActiveUpdateDownload, UpdateDownloadPhase, UpdateManagerState, UpdateStatusSnapshot,
    VerifiedLocalRelease, download_paths_for_manifest, load_persisted_verified_releases_sync,
    stage_verified_release_sync, write_verified_manifest_alongside,
};

pub(super) const OUTBOX_MAX_BACKOFF_MS: i64 = 30_000;
pub(super) const SYNC_PAGE_LIMIT: u32 = 200;
pub(super) const MAX_AVATAR_BYTES: usize = 512 * 1024;
/// Tolerate modest clock skew between offline devices during the client-side pre-check; the
/// desktop host's `CorePairingHandler` enforces the strict 120s authoritative expiry.
pub(super) const PAIRING_CLIENT_CLOCK_SKEW_MS: u64 = 10 * 60 * 1000;

/// Unified headless core engine for Desktop, Android FFI, and `cli-node`.
pub struct LimesCore {
    state: Arc<SharedCoreState>,
    shutdown_tx: watch::Sender<bool>,
    net_event_task: Option<tokio::task::JoinHandle<()>>,
    outbox_task: Option<tokio::task::JoinHandle<()>>,
    send_queue_task: Option<tokio::task::JoinHandle<()>>,
    burn_task: Option<tokio::task::JoinHandle<()>>,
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
            group_meta_v2_cache: RwLock::new(HashMap::new()),
            active_pairing: Mutex::new(None),
            nudge_sent_cooldown: Mutex::new(HashMap::new()),
            nudge_recv_cooldown: Mutex::new(HashMap::new()),
            auto_reply_cooldown: Mutex::new(HashMap::new()),
            pending_transfers: Mutex::new(HashMap::new()),
            authorized_pulls: Mutex::new(HashMap::new()),
            active_transfer_stops: Mutex::new(HashMap::new()),
            canceled_transfers: Mutex::new(HashSet::new()),
            burn_deadlines: Mutex::new(HashMap::new()),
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
        // Destroy any burn-after-reading messages that expired while offline before launching UI.
        scan_and_schedule_pending_burns(&state).await;

        let send_queue_task =
            spawn_send_queue_worker(Arc::clone(&state), send_queue_rx, shutdown_rx.clone());
        let burn_task = spawn_burn_reaper_task(Arc::clone(&state), shutdown_rx);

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
            burn_task: Some(burn_task),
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
        if let Some(h) = self.burn_task.take() {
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

pub(super) fn map_app_lock_err(err: StorageError) -> CoreError {
    match err {
        StorageError::AppLockNotConfigured => CoreError::AppLockNotConfigured,
        other => CoreError::Storage(other),
    }
}

// ---------------------------------------------------------------------------
// Background Workers: NetEvent Bridge, Outbox Retry, Folder Send Queue
// ---------------------------------------------------------------------------

pub(super) fn spawn_net_event_bridge(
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

pub(super) async fn handle_net_event(state: &Arc<SharedCoreState>, ev: NetEvent) {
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
                if pr.device_id != state.local_device_id() {
                    let uid_hex = id_to_hex(&pr.user_id);
                    let should_pull_profile =
                        match state.storage.get_peer(uid_hex).await.ok().flatten() {
                            None => true,
                            Some(existing) => {
                                !pr.display_name.is_empty()
                                    && pr.display_name != existing.display_name
                            }
                        };
                    if should_pull_profile {
                        let st = Arc::clone(state);
                        let did = pr.device_id;
                        tokio::spawn(async move {
                            let _ = pull_peer_profile_inner(&st, did, false).await;
                        });
                    }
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
                let mut completed_conv_id: Option<String> = None;
                let mut completed_msg_id: Option<String> = None;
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
                                        msg.conv_id = target_conv_id.clone();
                                        msg.sender_uid = sender_uid_hex;
                                        if uid != state.local_user_id()
                                            && target_conv_id != SHARE_CABINET_CONV_ID
                                        {
                                            let _ = state
                                                .storage
                                                .increment_unread(target_conv_id, 1)
                                                .await;
                                        }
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

                        completed_conv_id = Some(msg.conv_id.clone());
                        completed_msg_id = Some(msg.msg_id.clone());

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
                    conv_id: completed_conv_id,
                    msg_id: completed_msg_id,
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

pub(super) fn on_peer_device_online(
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

    // 2d. Converge any revealed/expired burn-after-reading countdown states with reconnected peer.
    {
        let st = Arc::clone(state);
        tokio::spawn(async move {
            sync_pending_burn_states_to_peer(st, peer_uid, peer_did).await;
        });
    }

    // 3. Same-account device came online -> trigger automatic incremental history, profile, group meta & policy sync!
    if peer_uid == state.local_user_id() && peer_did != state.local_device_id() {
        let st = Arc::clone(state);
        tokio::spawn(async move {
            let _ = pull_peer_profile_inner(&st, peer_did, false).await;
            let _ = sync_with_own_device_inner(&st, peer_did).await;
            push_multi_device_file_policy_to_device(st.clone(), peer_did).await;
            push_known_groups_to_device(&st, peer_uid, peer_did).await;
        });
        return;
    }

    // 4. Colleague came online -> push any cached group meta & catch up shared groups!
    let st = Arc::clone(state);
    tokio::spawn(async move {
        push_known_groups_to_device(&st, peer_uid, peer_did).await;
        let peer_uid_hex = id_to_hex(&peer_uid);
        let Ok(groups) = st.storage.list_groups().await else {
            return;
        };
        for group in groups {
            let Ok(members) = st.storage.list_group_members(group.group_id.clone()).await else {
                continue;
            };
            if !members.iter().any(|m| m.user_id == peer_uid_hex) {
                continue;
            }
            // Catch up any messages we missed while offline!
            let _ = sync_group_from_device_inner(&st, &group.group_id, peer_did).await;
        }
    });
}

async fn push_known_groups_to_device(
    state: &Arc<SharedCoreState>,
    peer_uid: UserId,
    peer_did: DeviceId,
) {
    let Ok(net) = state.net() else {
        return;
    };
    let Ok(groups) = state.storage.list_groups().await else {
        return;
    };
    let local_uid = state.local_user_id();
    let is_same_account = peer_uid == local_uid;
    let peer_uid_hex = id_to_hex(&peer_uid);
    let peer_cap_v2 = net
        .get_peer(&peer_did)
        .map(|p| has_capability(p.capability_flags, CAP_GROUP_PROFILE));

    for group in groups {
        if !is_same_account {
            let Ok(members) = state
                .storage
                .list_group_members(group.group_id.clone())
                .await
            else {
                continue;
            };
            if !members.iter().any(|m| m.user_id == peer_uid_hex) {
                continue;
            }
        }

        let cached_v2 = state
            .group_meta_v2_cache
            .read()
            .ok()
            .and_then(|c| c.get(&group.group_id).cloned());
        let meta_v2 = match cached_v2 {
            Some(m) => Some(m),
            None if group.owner_uid == id_to_hex(&local_uid) => {
                groups::build_signed_group_meta_v2_from_storage(state, &group.group_id, false).await
            }
            None => None,
        };
        let cached_v1 = state
            .group_meta_cache
            .read()
            .ok()
            .and_then(|c| c.get(&group.group_id).cloned());

        if let Some(v2) = meta_v2
            && peer_cap_v2 != Some(false)
        {
            let _ = tokio::time::timeout(
                Duration::from_millis(2500),
                net.send_control_frame_to_peer_if_capable(
                    peer_did,
                    CAP_GROUP_PROFILE,
                    ControlFrame::GroupMetaSyncV2(Box::new(v2)),
                    false,
                ),
            )
            .await;
        }
        if peer_cap_v2 != Some(true)
            && let Some(v1) = cached_v1
        {
            let _ = tokio::time::timeout(
                Duration::from_millis(2500),
                net.send_control_frame_to_peer(peer_did, ControlFrame::GroupMetaSync(v1), false),
            )
            .await;
        }
    }
}

pub(super) fn spawn_outbox_worker(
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

pub(super) async fn drain_outbox_once(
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
        let burn_meta = msg_rec.extra_json.as_deref().and_then(BurnExtra::parse);
        if let Some(burn) = &burn_meta {
            if burn.burned {
                let _ = state
                    .storage
                    .remove_outbox_entry(entry.msg_id, entry.target_user_id)
                    .await;
                continue;
            }
            if burn.is_expired_at(now_ms) {
                let _ = burn_message_now(state, &entry.msg_id).await;
                continue;
            }
        }
        let Some(wire) = state.record_to_wire_message_with_cas(&msg_rec).await else {
            let _ = state
                .storage
                .remove_outbox_entry(entry.msg_id, entry.target_user_id)
                .await;
            continue;
        };

        let mut delivered = false;
        let is_burn = burn_meta.is_some();
        for did in online_dids {
            if is_burn {
                if matches!(
                    net.send_control_frame_to_peer_if_capable(
                        did,
                        CAP_BURN_MESSAGE,
                        ControlFrame::ChatMessage(wire.clone()),
                        true,
                    )
                    .await,
                    Ok(Some(ControlFrame::DeliveryAck(_)))
                ) {
                    delivered = true;
                }
            } else if net.send_chat_to_peer(did, wire.clone()).await.is_ok() {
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

pub(super) fn spawn_send_queue_worker(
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

pub(super) async fn process_queued_send_job(state: &Arc<SharedCoreState>, job: QueuedSendJob) {
    run_outbound_send_job(state, job, true).await;
}
