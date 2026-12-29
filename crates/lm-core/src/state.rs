//! Shared runtime state, rate limiters, auto-reply loop guard, and storage sync helpers.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use lm_crypto::verify_device_cert;
use lm_net::{DirectNetNode, FileOfferDecision, TransferStopToken};
use lm_proto::{
    CAP_MULTI_DEVICE_FILE_POLICY, CAP_MULTI_DEVICE_FILE_PULL, CAP_PRIMARY_DEVICE, CardAction,
    CardActionKind, ChatMessage, ClockSourceKind, ControlFrame, DeviceCert, DeviceId, DeviceType,
    FileTransferClaimSync, FileTransferMetaItem, FileTransferMetaSync, GroupMetaSync,
    GroupMetaSyncV2, HashBytes, MAX_CARD_TEXT_CHARS, MAX_CHUNK_SIZE, MAX_FILE_TRANSFER_META_ITEMS,
    MAX_MULTI_DEVICE_POLICY_ENTRIES, MAX_POLL_OPTIONS, MessageKind, MessageReaction,
    MultiDeviceFileMode, MultiDeviceFilePolicySync, PresenceStatus, ProfileSync, PublicKeyBytes,
    ReadReceipt, SyncBatch, SyncScope, UserId, has_capability,
};
use lm_storage::{
    ConversationRecord, ConversationType, DeviceKind, DeviceRecord, FileTransferRecord,
    MessageReactionRecord, MessageRecord, MessageStatus, MessageType,
    MultiDeviceFileSettingsConfig, PeerRecord, Storage, SyncCursorRecord, TransferDirection,
};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc, oneshot};
use tracing::debug;
use zeroize::Zeroizing;

use crate::burn::{
    BURN_IMAGE_PLACEHOLDER, BurnExtra, BurnImageWireEnvelope, BurnTextWireEnvelope,
    MAX_BURN_IMAGE_WIRE_BYTES, burn_message_now, burn_message_now_with_timestamps,
    detect_burn_image_mime, is_burn_eligible_conv_id, merge_burn_extra_states,
    resolve_safe_burn_media_path, schedule_burn_deadline, validate_burn_ttl,
    write_burn_media_atomic,
};
use crate::clock::LocalClockAuthority;
use crate::config::{AutoReplyConfig, CoreConfig, FileTransferPolicyConfig};
use crate::error::CoreError;
use crate::events::CoreEvent;
use crate::identity::{
    CoreIdentity, SELF_CONV_ID, dm_conv_id, group_conv_id, hex_to_id, id_to_hex, now_unix_ms,
};
use crate::raffle::{RaffleCardExtra, merge_raffle_action_into_extra, merge_raffle_extra_states};
use crate::share::ShareManagerState;
use crate::update::UpdateManagerState;

/// Mutable local user profile broadcast via UDP beacons and Stream `0x01` `ProfileSync`.
#[derive(Debug, Clone)]
pub struct LocalProfileState {
    pub display_name: String,
    pub department: String,
    pub avatar_hash: Option<HashBytes>,
    pub presence: PresenceStatus,
    pub status_text: String,
    pub offline_notice: String,
    pub profile_version: u64,
    pub updated_at_ms: u64,
}

/// Outcome of applying an incoming or pulled `ProfileSync` with deterministic LWW conflict resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfileApplyOutcome {
    pub should_fetch_avatar: bool,
    pub should_push_local_newer: bool,
}

/// Active one-time Stream `0x05` QR pairing secret held on the primary desktop device.
pub struct ActivePairingSession {
    pub pairing_secret: Zeroizing<[u8; 32]>,
    pub expires_at_ms: u64,
}

/// Pending incoming file transfer awaiting user `[Accept]` / `[Save As]` / `[Decline]`.
pub struct PendingTransferEntry {
    pub decision_tx: oneshot::Sender<FileOfferDecision>,
    pub transfer_id: String,
    pub msg_id: String,
    pub file_name: String,
    pub total_size: u64,
    pub default_final_path: PathBuf,
}

/// Time-to-live for an explicit on-demand pull authorization (`FilePullRequest`).
pub const AUTHORIZED_PULL_TTL: Duration = Duration::from_secs(600);

/// Hard cap on simultaneously pending on-demand pull authorizations.
pub const MAX_AUTHORIZED_PULLS: usize = 256;

/// Pre-authorized incoming Stream `0x02` transfer triggered by `request_incoming_file` /
/// `resume_transfer` after the initial offer stream closed (e.g., Android `>20MB` card).
#[derive(Debug, Clone)]
pub struct AuthorizedPullEntry {
    pub peer_device_id: DeviceId,
    pub custom_save_path: Option<PathBuf>,
    pub expected_size: Option<u64>,
    pub expected_blake3_hash: Option<String>,
    pub created_at: Instant,
}

/// Result of checking an incoming Stream `0x02` offer against `authorized_pulls`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthorizedPullMatch {
    /// No active authorization matched `(transfer_id, peer_device_id)`.
    NotAuthorized,
    /// Authorization matched `(transfer_id, peer_device_id)`, but offer size/hash differed.
    Mismatch,
    /// Authorization matched sender identity and expected metadata.
    Matched(Option<PathBuf>),
}

/// Hard cap on in-memory tracked claimed transfers (prevents unbounded growth).
pub const MAX_CLAIMED_TRANSFERS: usize = 4096;

/// Tracks that a `transfer_id` has been claimed (started or completed) by a same-account device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClaimedTransferEntry {
    pub claimed_by_device_id: DeviceId,
    pub completed: bool,
    pub updated_at_ms: u64,
}

/// Outbound file or folder-entry transfer queued for the streaming send worker.
#[derive(Debug, Clone)]
pub struct QueuedSendJob {
    pub transfer_id: String,
    pub msg_id: String,
    pub target_device_id: DeviceId,
    pub source_path: PathBuf,
    pub file_name: String,
    pub rel_path: String,
    pub total_size: u64,
    pub chunk_size: u32,
    pub mime_type: String,
    pub is_cas_media: bool,
}

/// Central shared state referenced by [`crate::LimesCore`], stream handlers, and background tasks.
pub struct SharedCoreState {
    pub config: CoreConfig,
    pub storage: Storage,
    pub identity: RwLock<CoreIdentity>,
    pub profile: RwLock<LocalProfileState>,
    pub network_id: RwLock<String>,
    pub network_hash: RwLock<HashBytes>,
    pub blocked_users: RwLock<HashSet<UserId>>,
    pub revoked_devices: RwLock<HashSet<DeviceId>>,
    /// Scoped revocations for devices not yet present in `devices` / `verified_device_to_user`,
    /// preventing cross-account revocation DoS while still blocking future handshakes.
    pub pending_revocations: RwLock<HashSet<(UserId, DeviceId)>>,
    /// Hints populated from discovery & verified certs (for routing/UI/blocklist lookup).
    pub device_to_user: RwLock<HashMap<DeviceId, UserId>>,
    /// Strictly populated ONLY from cryptographically verified `DeviceCert`s / local pairing.
    /// Used for security-critical checks such as same-account `ClipboardSync` and device revocation.
    pub verified_device_to_user: RwLock<HashMap<DeviceId, UserId>>,
    pub peer_user_pks: RwLock<HashMap<UserId, PublicKeyBytes>>,
    pub group_meta_cache: RwLock<HashMap<String, GroupMetaSync>>,
    /// Cached `GroupMetaSyncV2` snapshots (always stored without `avatar_bytes`).
    pub group_meta_v2_cache: RwLock<HashMap<String, GroupMetaSyncV2>>,
    pub active_pairing: Mutex<Option<ActivePairingSession>>,
    pub nudge_sent_cooldown: Mutex<HashMap<UserId, Instant>>,
    pub nudge_recv_cooldown: Mutex<HashMap<UserId, Instant>>,
    pub auto_reply_cfg: RwLock<AutoReplyConfig>,
    pub file_policy: RwLock<FileTransferPolicyConfig>,
    pub multi_device_file_policy: RwLock<MultiDeviceFileSettingsConfig>,
    pub effective_primary_device: RwLock<Option<DeviceId>>,
    pub claimed_transfers: Mutex<HashMap<String, ClaimedTransferEntry>>,
    /// Per-conversation monotonic high-water mark for local display/sort timestamps (`messages.sort_ts`).
    pub max_sort_ts_by_conv: Mutex<HashMap<String, i64>>,
    pub allow_nudge: AtomicBool,
    pub send_read_receipts: AtomicBool,
    pub auto_reply_cooldown: Mutex<HashMap<UserId, Instant>>,
    pub pending_transfers: Mutex<HashMap<String, PendingTransferEntry>>,
    pub authorized_pulls: Mutex<HashMap<String, AuthorizedPullEntry>>,
    pub active_transfer_stops: Mutex<HashMap<String, TransferStopToken>>,
    pub canceled_transfers: Mutex<HashSet<String>>,
    /// Active burn-after-reading deadlines (`msg_id -> expires_at_ms`).
    pub burn_deadlines: Mutex<HashMap<String, i64>>,
    pub raffle_lock: tokio::sync::Mutex<()>,
    pub update_manager: Mutex<UpdateManagerState>,
    pub share_manager: Mutex<ShareManagerState>,
    pub clock_authority: RwLock<LocalClockAuthority>,
    pub app_locked: AtomicBool,
    pub events_tx: broadcast::Sender<CoreEvent>,
    pub outbox_wake_tx: mpsc::Sender<Option<UserId>>,
    pub send_queue_tx: mpsc::Sender<QueuedSendJob>,
    pub net: RwLock<Option<Arc<DirectNetNode>>>,
}

impl SharedCoreState {
    pub fn net(&self) -> Result<Arc<DirectNetNode>, CoreError> {
        self.net
            .read()
            .ok()
            .and_then(|g| g.clone())
            .ok_or(CoreError::ShuttingDown)
    }

    /// Registers a one-shot authorization for an upcoming Stream `0x02` offer triggered by a
    /// local `FilePullRequest` (for deferred `pending_manual` >20MB cards or paused transfers).
    pub fn register_authorized_pull(
        &self,
        transfer_id: String,
        peer_device_id: DeviceId,
        custom_save_path: Option<PathBuf>,
    ) {
        self.register_authorized_pull_expected(
            transfer_id,
            peer_device_id,
            custom_save_path,
            None,
            None,
        );
    }

    /// Same as [`Self::register_authorized_pull`], pinning expected file size and BLAKE3 digest
    /// so a compromised sender cannot swap a different file under the same `transfer_id`.
    pub fn register_authorized_pull_expected(
        &self,
        transfer_id: String,
        peer_device_id: DeviceId,
        custom_save_path: Option<PathBuf>,
        expected_size: Option<u64>,
        expected_blake3_hash: Option<String>,
    ) {
        let now = Instant::now();
        let mut guard = match self.authorized_pulls.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.retain(|_, v| now.saturating_duration_since(v.created_at) < AUTHORIZED_PULL_TTL);
        if !guard.contains_key(&transfer_id) && guard.len() >= MAX_AUTHORIZED_PULLS {
            let oldest = guard
                .iter()
                .min_by_key(|(_, v)| v.created_at)
                .map(|(k, _)| k.clone());
            if let Some(key) = oldest {
                guard.remove(&key);
            }
        }
        guard.insert(
            transfer_id,
            AuthorizedPullEntry {
                peer_device_id,
                custom_save_path,
                expected_size,
                expected_blake3_hash,
                created_at: now,
            },
        );
    }

    /// Consumes an active on-demand pull authorization if it exists, has not expired, and matches
    /// the authenticated sender `peer_device_id`.
    pub fn take_authorized_pull(
        &self,
        transfer_id: &str,
        peer_device_id: DeviceId,
    ) -> Option<Option<PathBuf>> {
        let now = Instant::now();
        let mut guard = match self.authorized_pulls.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.retain(|_, v| now.saturating_duration_since(v.created_at) < AUTHORIZED_PULL_TTL);
        match guard.get(transfer_id) {
            Some(entry) if entry.peer_device_id == peer_device_id => {
                guard.remove(transfer_id).map(|e| e.custom_save_path)
            }
            _ => None,
        }
    }

    /// Consumes an active on-demand pull authorization while strictly verifying sender identity
    /// plus any pinned `expected_size` and `expected_blake3_hash`.
    pub fn take_authorized_pull_for_offer(
        &self,
        transfer_id: &str,
        peer_device_id: DeviceId,
        offer_size: u64,
        offer_hash_hex: &str,
    ) -> AuthorizedPullMatch {
        let now = Instant::now();
        let mut guard = match self.authorized_pulls.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.retain(|_, v| now.saturating_duration_since(v.created_at) < AUTHORIZED_PULL_TTL);
        let Some(entry) = guard.get(transfer_id) else {
            return AuthorizedPullMatch::NotAuthorized;
        };
        if entry.peer_device_id != peer_device_id {
            return AuthorizedPullMatch::NotAuthorized;
        }
        let size_ok = entry.expected_size.is_none_or(|sz| sz == offer_size);
        let hash_ok = entry
            .expected_blake3_hash
            .as_deref()
            .is_none_or(|h| h.eq_ignore_ascii_case(offer_hash_hex));
        let removed = guard.remove(transfer_id);
        if size_ok && hash_ok {
            AuthorizedPullMatch::Matched(removed.and_then(|e| e.custom_save_path))
        } else {
            AuthorizedPullMatch::Mismatch
        }
    }

    /// Evicts expired entries from `authorized_pulls` (called periodically even when idle).
    pub fn prune_expired_authorized_pulls(&self) {
        let now = Instant::now();
        let mut guard = match self.authorized_pulls.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.retain(|_, v| now.saturating_duration_since(v.created_at) < AUTHORIZED_PULL_TTL);
    }

    pub fn remove_authorized_pull(&self, transfer_id: &str) {
        let mut guard = match self.authorized_pulls.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.remove(transfer_id);
    }

    /// Registers a fresh cooperative stop token for an active Stream `0x02` send/receive loop.
    pub fn register_transfer_stop(&self, transfer_id: String) -> TransferStopToken {
        let token = TransferStopToken::new();
        let mut guard = match self.active_transfer_stops.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.insert(transfer_id, token.clone());
        token
    }

    /// Atomically registers a fresh cooperative stop token ONLY if no transfer loop currently
    /// owns `transfer_id`. Returns `None` if `transfer_id` is already active.
    pub fn try_register_transfer_stop(&self, transfer_id: String) -> Option<TransferStopToken> {
        let mut guard = match self.active_transfer_stops.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if guard.contains_key(&transfer_id) {
            return None;
        }
        let token = TransferStopToken::new();
        guard.insert(transfer_id, token.clone());
        Some(token)
    }

    /// Returns `true` if `transfer_id` currently has an active stop token registered.
    pub fn is_transfer_active(&self, transfer_id: &str) -> bool {
        let guard = match self.active_transfer_stops.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.contains_key(transfer_id)
    }

    /// Unregisters a stop token only if it is still the active instance (preventing a finishing
    /// attempt from clearing a newer resumed attempt's token).
    pub fn unregister_transfer_stop(&self, transfer_id: &str, token: &TransferStopToken) {
        let mut guard = match self.active_transfer_stops.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if guard
            .get(transfer_id)
            .is_some_and(|existing| existing.same_instance(token))
        {
            guard.remove(transfer_id);
        }
    }

    pub fn request_transfer_pause(&self, transfer_id: &str) -> bool {
        let token = {
            let guard = match self.active_transfer_stops.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.get(transfer_id).cloned()
        };
        if let Some(tok) = token {
            tok.request_pause();
            true
        } else {
            false
        }
    }

    pub fn request_transfer_cancel(&self, transfer_id: &str) -> bool {
        let prefix = format!("group_fanout:{transfer_id}:");
        let tokens: Vec<TransferStopToken> = {
            let guard = match self.active_transfer_stops.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard
                .iter()
                .filter(|(k, _)| k.as_str() == transfer_id || k.starts_with(&prefix))
                .map(|(_, tok)| tok.clone())
                .collect()
        };
        let mut signaled = false;
        for tok in tokens {
            tok.request_cancel();
            signaled = true;
        }
        signaled
    }

    /// Signals pause on all active transfers (preserving `.part` files) and clears transient maps
    /// during graceful shutdown or exit handoff.
    pub fn clear_transient_transfer_state(&self) {
        let tokens: Vec<TransferStopToken> = {
            let guard = match self.active_transfer_stops.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.values().cloned().collect()
        };
        for tok in tokens {
            tok.request_pause();
        }
        {
            let mut pending = match self.pending_transfers.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            pending.clear();
        }
        {
            let mut pulls = match self.authorized_pulls.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            pulls.clear();
        }
        {
            let mut canceled = match self.canceled_transfers.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            canceled.clear();
        }
        {
            let mut deadlines = match self.burn_deadlines.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            deadlines.clear();
        }
    }

    /// Allocates a strictly monotonic local `sort_ts` for `conv_id`:
    /// `max(now_local_ms, prev_conv_max_sort_ts + 1)`, reconciling the in-memory cache with
    /// SQLite's `MAX(sort_ts)` so concurrent tasks and direct `lm-net` inserts never tie or invert.
    pub async fn next_sort_ts(&self, conv_id: &str, now_local_ms: i64) -> i64 {
        let db_max = self
            .storage
            .get_conversation_max_sort_ts(conv_id.to_string())
            .await
            .ok()
            .flatten()
            .unwrap_or(0);
        let mut guard = match self.max_sort_ts_by_conv.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let prev = guard.get(conv_id).copied().unwrap_or(0).max(db_max);
        let next = if prev > 0 {
            now_local_ms.max(prev.saturating_add(1))
        } else {
            now_local_ms
        };
        guard.insert(conv_id.to_string(), next);
        next
    }

    /// Advances the cached `max_sort_ts_by_conv` high-water mark when a message (e.g. from
    /// `SyncBatch`) is persisted with a larger `sort_ts`.
    pub fn observe_conv_sort_ts(&self, conv_id: &str, sort_ts: i64) {
        if sort_ts <= 0 {
            return;
        }
        let mut guard = match self.max_sort_ts_by_conv.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let entry = guard.entry(conv_id.to_string()).or_insert(0);
        if sort_ts > *entry {
            *entry = sort_ts;
        }
    }

    pub fn emit(&self, event: CoreEvent) {
        let _ = self.events_tx.send(event);
    }

    pub fn local_user_id(&self) -> UserId {
        self.identity
            .read()
            .map(|id| id.user_id())
            .unwrap_or([0u8; 32])
    }

    pub fn local_device_id(&self) -> DeviceId {
        self.identity
            .read()
            .map(|id| id.device_id())
            .unwrap_or([0u8; 32])
    }

    pub fn local_device_cert(&self) -> DeviceCert {
        match self.identity.read() {
            Ok(id) => id.device_cert(),
            Err(poisoned) => poisoned.into_inner().device_cert(),
        }
    }

    pub fn local_presence(&self) -> PresenceStatus {
        self.profile
            .read()
            .map(|p| p.presence)
            .unwrap_or(PresenceStatus::Online)
    }

    pub fn local_clock_authority(&self) -> LocalClockAuthority {
        let now_ms = now_unix_ms();
        match self.clock_authority.read() {
            Ok(g) => g.effective_at(now_ms),
            Err(p) => p.into_inner().effective_at(now_ms),
        }
    }

    pub fn set_local_clock_authority(
        &self,
        os_source_kind: ClockSourceKind,
        is_domain_joined: bool,
        manual_reference: Option<bool>,
    ) -> LocalClockAuthority {
        let now_ms = now_unix_ms();
        let mut guard = match self.clock_authority.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.update_authority(os_source_kind, is_domain_joined, manual_reference, now_ms);
        guard.clone()
    }

    pub fn mark_clock_calibrated(&self, calibrated_at_ms: u64) -> LocalClockAuthority {
        let mut guard = match self.clock_authority.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.mark_calibrated(calibrated_at_ms);
        guard.clone()
    }

    pub fn local_profile_snapshot(&self) -> LocalProfileState {
        self.profile
            .read()
            .map(|p| p.clone())
            .unwrap_or(LocalProfileState {
                display_name: self.config.display_name.clone(),
                department: self.config.department.clone(),
                avatar_hash: None,
                presence: PresenceStatus::Online,
                status_text: String::new(),
                offline_notice: String::new(),
                profile_version: 1,
                updated_at_ms: 0,
            })
    }

    pub fn is_user_blocked(&self, user_id: &UserId) -> bool {
        self.blocked_users
            .read()
            .map(|set| set.contains(user_id))
            .unwrap_or(false)
    }

    pub fn is_device_revoked(&self, device_id: &DeviceId) -> bool {
        self.revoked_devices
            .read()
            .map(|set| set.contains(device_id))
            .unwrap_or(false)
    }

    pub fn is_device_revoked_for_user(&self, user_id: &UserId, device_id: &DeviceId) -> bool {
        if self.is_device_revoked(device_id) {
            return true;
        }
        self.pending_revocations
            .read()
            .map(|set| set.contains(&(*user_id, *device_id)))
            .unwrap_or(false)
    }

    pub fn record_pending_revocation(&self, user_id: UserId, device_id: DeviceId) {
        const MAX_PENDING_REVOCATIONS: usize = 4096;
        let mut set = match self.pending_revocations.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if set.len() < MAX_PENDING_REVOCATIONS || set.contains(&(user_id, device_id)) {
            set.insert((user_id, device_id));
        }
    }

    pub fn register_device_user(&self, device_id: DeviceId, user_id: UserId) {
        if let Ok(mut map) = self.device_to_user.write() {
            map.insert(device_id, user_id);
        }
    }

    /// Records a cryptographically verified `DeviceId -> UserId` binding (from `DeviceCert`).
    pub fn register_verified_device_user(&self, device_id: DeviceId, user_id: UserId) {
        if let Ok(mut map) = self.verified_device_to_user.write() {
            map.insert(device_id, user_id);
        }
        self.register_device_user(device_id, user_id);
    }

    pub fn verified_user_for_device(&self, device_id: &DeviceId) -> Option<UserId> {
        self.verified_device_to_user
            .read()
            .ok()
            .and_then(|map| map.get(device_id).copied())
    }

    pub fn user_for_device(&self, device_id: &DeviceId) -> Option<UserId> {
        if let Ok(map) = self.device_to_user.read()
            && let Some(uid) = map.get(device_id).copied()
        {
            return Some(uid);
        }
        if let Ok(net) = self.net()
            && let Some(route) = net.resolve_route(device_id)
        {
            self.register_device_user(*device_id, route.user_id);
            return Some(route.user_id);
        }
        None
    }

    pub fn register_user_pk(&self, user_id: UserId, user_pk: PublicKeyBytes) {
        if let Ok(mut map) = self.peer_user_pks.write() {
            map.insert(user_id, user_pk);
        }
    }

    pub fn user_pk_for(&self, user_id: &UserId) -> Option<PublicKeyBytes> {
        if *user_id == self.local_user_id() {
            return self.identity.read().ok().map(|id| id.user_pk());
        }
        self.peer_user_pks
            .read()
            .ok()
            .and_then(|map| map.get(user_id).copied())
    }

    /// Returns all currently reachable, non-revoked online `DeviceId`s belonging to `user_id`
    /// (excluding our own local device), deterministically ordered by:
    /// 1. Primary device priority:
    ///    - For colleagues: `CAP_PRIMARY_DEVICE` advertised (`0`) before others (`1`).
    ///    - For own account: `effective_primary_did` or `CAP_PRIMARY_DEVICE` (`0`) before others (`1`).
    /// 2. `DeviceType::Desktop` before `DeviceType::Android`
    /// 3. `Route::Direct(_)` before `Route::Relayed { .. }`
    /// 4. `device_id` lexicographic order
    pub fn online_devices_for_user(&self, user_id: &UserId) -> Vec<DeviceId> {
        let Ok(net) = self.net() else {
            return Vec::new();
        };
        let local_uid = self.local_user_id();
        let local_did = self.local_device_id();
        let is_self_user = *user_id == local_uid;
        let effective_primary_did = if is_self_user {
            self.cached_effective_primary_device()
        } else {
            None
        };
        let caps_by_did: HashMap<DeviceId, u32> = net
            .peers()
            .into_iter()
            .map(|p| (p.device_id, p.capability_flags))
            .collect();
        let mut matched: Vec<_> = net
            .routes()
            .into_iter()
            .filter(|route| {
                route.user_id == *user_id
                    && route.device_id != local_did
                    && !self.is_device_revoked_for_user(user_id, &route.device_id)
            })
            .collect();
        matched.sort_by_key(|route| {
            let caps = caps_by_did.get(&route.device_id).copied().unwrap_or(0);
            let has_primary_cap = has_capability(caps, CAP_PRIMARY_DEVICE);
            let primary_rank = if is_self_user {
                if effective_primary_did == Some(route.device_id) || has_primary_cap {
                    0u8
                } else {
                    1u8
                }
            } else if has_primary_cap {
                0u8
            } else {
                1u8
            };
            let type_rank = match route.device_type {
                DeviceType::Desktop => 0u8,
                DeviceType::Android => 1u8,
            };
            let route_rank = match route.route {
                lm_net::Route::Direct(_) => 0u8,
                lm_net::Route::Relayed { .. } => 1u8,
            };
            (primary_rank, type_rank, route_rank, route.device_id)
        });
        matched.into_iter().map(|route| route.device_id).collect()
    }

    /// Returns a snapshot of the persisted/synced multi-device incoming file policy.
    pub fn get_multi_device_file_policy(&self) -> MultiDeviceFileSettingsConfig {
        self.multi_device_file_policy
            .read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    /// Returns the cached effective primary `DeviceId` (for synchronous routing priority checks).
    pub fn cached_effective_primary_device(&self) -> Option<DeviceId> {
        self.effective_primary_device.read().ok().and_then(|g| *g)
    }

    /// Elects the effective primary device for the local account:
    /// 1. Configured `primary_device_id` if valid, belonging to this account, and not revoked;
    /// 2. Otherwise the earliest-issued (`issued_at` asc, tie-break `device_id` asc) non-revoked
    ///    `Desktop` device across local device + `storage.list_devices_for_user(local_uid)`;
    /// 3. If no desktop exists, the earliest-issued non-revoked `Android` device.
    pub async fn resolve_effective_primary_device(&self) -> Option<DeviceId> {
        let local_uid = self.local_user_id();
        let local_did = self.local_device_id();
        let local_uid_hex = id_to_hex(&local_uid);
        let local_cert = self.local_device_cert();
        let policy = self.get_multi_device_file_policy();

        let mut candidates: HashMap<DeviceId, (DeviceKind, i64)> = HashMap::new();
        if !self.is_device_revoked_for_user(&local_uid, &local_did) {
            candidates.insert(
                local_did,
                (
                    device_type_to_kind(local_cert.device_type),
                    local_cert.issued_at as i64,
                ),
            );
        }

        if let Ok(devices) = self
            .storage
            .list_devices_for_user(local_uid_hex.clone())
            .await
        {
            for dev in devices {
                if dev.is_revoked || !dev.user_id.eq_ignore_ascii_case(&local_uid_hex) {
                    continue;
                }
                if let Ok(did) = hex_to_id(&dev.device_id)
                    && !self.is_device_revoked_for_user(&local_uid, &did)
                {
                    candidates
                        .entry(did)
                        .and_modify(|entry| {
                            if dev.issued_at < entry.1 {
                                *entry = (dev.device_type, dev.issued_at);
                            }
                        })
                        .or_insert((dev.device_type, dev.issued_at));
                }
            }
        }

        if let Some(raw) = policy.primary_device_id.as_deref()
            && let Ok(cfg_did) = hex_to_id(raw.trim())
            && !self.is_device_revoked_for_user(&local_uid, &cfg_did)
            && (candidates.contains_key(&cfg_did)
                || self.verified_user_for_device(&cfg_did) == Some(local_uid))
        {
            return Some(cfg_did);
        }

        candidates
            .into_iter()
            .min_by_key(|(did, (kind, issued_at))| {
                let kind_rank = match kind {
                    DeviceKind::Desktop => 0u8,
                    DeviceKind::Android => 1u8,
                };
                (kind_rank, *issued_at, *did)
            })
            .map(|(did, _)| did)
    }

    /// Recomputes `effective_primary_device`, updates the cached value, and dynamically toggles
    /// `CAP_PRIMARY_DEVICE` on `DirectNetNode` whenever the local device's role changes.
    pub async fn refresh_primary_device_flag(&self) -> Option<DeviceId> {
        let elected = self.resolve_effective_primary_device().await;
        if let Ok(mut guard) = self.effective_primary_device.write() {
            *guard = elected;
        }
        let is_local_primary = elected == Some(self.local_device_id());
        if let Ok(net) = self.net() {
            let currently_set =
                has_capability(net.local_profile().capability_flags, CAP_PRIMARY_DEVICE);
            if currently_set != is_local_primary {
                net.set_primary_device_flag(is_local_primary);
            }
        }
        elected
    }

    /// Counts distinct non-revoked devices belonging to the local account across:
    /// local device + stored `devices` rows + currently online own devices.
    pub async fn own_non_revoked_device_count(&self) -> usize {
        let local_uid = self.local_user_id();
        let local_did = self.local_device_id();
        let local_uid_hex = id_to_hex(&local_uid);
        let mut seen: HashSet<DeviceId> = HashSet::new();
        if !self.is_device_revoked_for_user(&local_uid, &local_did) {
            seen.insert(local_did);
        }
        if let Ok(devices) = self
            .storage
            .list_devices_for_user(local_uid_hex.clone())
            .await
        {
            for dev in devices {
                if !dev.is_revoked
                    && dev.user_id.eq_ignore_ascii_case(&local_uid_hex)
                    && let Ok(did) = hex_to_id(&dev.device_id)
                    && !self.is_device_revoked_for_user(&local_uid, &did)
                {
                    seen.insert(did);
                }
            }
        }
        for did in self.own_other_online_devices() {
            seen.insert(did);
        }
        seen.len()
    }

    /// Records a transfer claim (started or completed) with bounded capacity.
    /// Returns `true` if this `transfer_id` was NOT previously recorded as claimed.
    pub fn record_transfer_claimed(
        &self,
        transfer_id: &str,
        claimed_by_device_id: DeviceId,
        completed: bool,
        updated_at_ms: u64,
    ) -> bool {
        let mut guard = match self.claimed_transfers.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if let Some(existing) = guard.get_mut(transfer_id) {
            let should_update = (completed && !existing.completed)
                || (completed == existing.completed && updated_at_ms >= existing.updated_at_ms);
            if should_update {
                existing.claimed_by_device_id = claimed_by_device_id;
                existing.completed = existing.completed || completed;
                existing.updated_at_ms = existing.updated_at_ms.max(updated_at_ms);
            }
            return false;
        }
        if guard.len() >= MAX_CLAIMED_TRANSFERS
            && let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, v)| v.updated_at_ms)
                .map(|(k, _)| k.clone())
        {
            guard.remove(&oldest_key);
        }
        guard.insert(
            transfer_id.to_string(),
            ClaimedTransferEntry {
                claimed_by_device_id,
                completed,
                updated_at_ms,
            },
        );
        true
    }

    pub fn is_transfer_claimed(&self, transfer_id: &str) -> bool {
        let guard = match self.claimed_transfers.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.contains_key(transfer_id)
    }

    /// Returns the device ID recorded as having completed receiving `transfer_id`, if any.
    pub fn completed_claim_device(&self, transfer_id: &str) -> Option<DeviceId> {
        let guard = match self.claimed_transfers.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard
            .get(transfer_id)
            .filter(|entry| entry.completed)
            .map(|entry| entry.claimed_by_device_id)
    }

    /// Returns all currently reachable, non-revoked online own devices (same `UserID`, different `DeviceID`).
    pub fn own_other_online_devices(&self) -> Vec<DeviceId> {
        let uid = self.local_user_id();
        self.online_devices_for_user(&uid)
    }

    /// Verifies that `peer_device_id` is a non-revoked device belonging to our exact own `UserID`
    /// (enforcing the strict Stream `0x04` ClipboardSync trust boundary).
    ///
    /// Security invariant: NEVER trusts unsigned UDP `DiscoveryBeacon` / `BridgeGossip` `user_id`
    /// claims; relies strictly on cryptographically verified `DeviceCert` bindings.
    pub async fn is_verified_same_account_device(
        &self,
        peer_device_id: &DeviceId,
        claimed_uid: &UserId,
    ) -> bool {
        let local_uid = self.local_user_id();
        if *claimed_uid != local_uid || self.is_device_revoked_for_user(&local_uid, peer_device_id)
        {
            return false;
        }
        let did_hex = id_to_hex(peer_device_id);
        let local_uid_hex = id_to_hex(&local_uid);
        if let Ok(Some(dev)) = self.storage.get_device(did_hex).await {
            return !dev.is_revoked && dev.user_id == local_uid_hex;
        }
        // Only trust the verified DeviceCert map — never unverified UDP discovery claims.
        self.verified_user_for_device(peer_device_id) == Some(local_uid)
    }

    /// Computes the active receive auto-accept threshold in bytes based on device platform & config.
    pub fn auto_accept_threshold_bytes(&self) -> u64 {
        let fp = self
            .file_policy
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| self.config.file_policy.clone());
        if let Some(exact) = fp.auto_accept_max_bytes_override {
            return exact;
        }
        match self.config.device_type {
            DeviceType::Desktop => {
                if fp.desktop_auto_accept_all {
                    u64::MAX
                } else {
                    fp.desktop_auto_accept_max_mb.saturating_mul(1024 * 1024)
                }
            }
            DeviceType::Android => fp.android_auto_accept_max_mb.saturating_mul(1024 * 1024),
        }
    }

    /// Checks sender-side Nudge 15s cooldown. Returns `Err(retry_after_secs)` if still cooling down.
    pub fn nudge_check_send_cooldown(&self, target_uid: &UserId) -> Result<(), u16> {
        let cooldown = Duration::from_secs(self.config.nudge_cooldown_secs);
        if cooldown.is_zero() {
            return Ok(());
        }
        let guard = match self.nudge_sent_cooldown.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if let Some(last) = guard.get(target_uid) {
            let elapsed = last.elapsed();
            if elapsed < cooldown {
                let rem = cooldown.saturating_sub(elapsed).as_secs().max(1);
                return Err(u16::try_from(rem).unwrap_or(u16::MAX));
            }
        }
        Ok(())
    }

    pub fn nudge_record_sent(&self, target_uid: UserId) {
        let mut guard = match self.nudge_sent_cooldown.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.insert(target_uid, Instant::now());
    }

    /// Atomically checks and updates receiver-side Nudge 15s cooldown.
    pub fn nudge_check_and_record_recv(&self, sender_uid: UserId) -> Result<(), u16> {
        let cooldown = Duration::from_secs(self.config.nudge_cooldown_secs);
        let mut guard = match self.nudge_recv_cooldown.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if !cooldown.is_zero()
            && let Some(last) = guard.get(&sender_uid)
        {
            let elapsed = last.elapsed();
            if elapsed < cooldown {
                let rem = cooldown.saturating_sub(elapsed).as_secs().max(1);
                return Err(u16::try_from(rem).unwrap_or(u16::MAX));
            }
        }
        guard.insert(sender_uid, Instant::now());
        Ok(())
    }

    /// Checks whether an incoming DM from `sender_uid` should trigger an automatic reply,
    /// enforcing BOTH anti-loop rules:
    /// 1. `incoming_is_auto_reply == true` NEVER triggers an auto-reply.
    /// 2. At most 1 auto-reply per colleague within `cooldown_secs` (default 600s).
    pub fn check_and_consume_auto_reply(
        &self,
        sender_uid: UserId,
        incoming_is_auto_reply: bool,
    ) -> Option<String> {
        if incoming_is_auto_reply {
            return None;
        }
        let cfg = self.auto_reply_cfg.read().ok()?.clone();
        if !cfg.enabled || cfg.message.trim().is_empty() {
            return None;
        }
        let presence = self.local_presence();
        if !cfg.trigger_presences.contains(&presence) {
            return None;
        }
        let cooldown = Duration::from_secs(cfg.cooldown_secs);
        let mut guard = match self.auto_reply_cooldown.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if !cooldown.is_zero()
            && let Some(last) = guard.get(&sender_uid)
            && last.elapsed() < cooldown
        {
            return None;
        }
        guard.insert(sender_uid, Instant::now());
        Some(cfg.message)
    }

    pub async fn build_profile_sync(&self, include_avatar: bool) -> ProfileSync {
        let local_uid = self.local_user_id();
        let snap = self.local_profile_snapshot();
        let avatar_bytes = if include_avatar && let Some(hash) = snap.avatar_hash {
            let hex = id_to_hex(&hash);
            self.storage
                .get_cas_object(hex, now_unix_ms() as i64)
                .await
                .ok()
                .flatten()
                .map(|(_, bytes)| bytes)
        } else {
            None
        };

        ProfileSync {
            user_id: local_uid,
            profile_version: snap.profile_version,
            display_name: snap.display_name,
            department: snap.department,
            avatar_hash: snap.avatar_hash,
            avatar_bytes,
            presence: snap.presence,
            status_text: snap.status_text,
            offline_notice: snap.offline_notice,
            updated_at_ms: snap.updated_at_ms,
        }
    }

    /// Applies an incoming or pulled `ProfileSync` with deterministic LWW conflict resolution
    /// (`profile_version`, then `updated_at_ms`), pinning any received avatar bytes into CAS.
    ///
    /// When `profile.user_id == local_user_id()`, also hot-updates in-memory `profile`, persisted
    /// `identity.key` (`display_name` / `department`), live QUIC/UDP beacon metadata, and emits
    /// `CoreEvent::SelfProfileUpdated`.
    pub async fn apply_incoming_profile_sync(
        &self,
        profile: &ProfileSync,
    ) -> Result<ProfileApplyOutcome, CoreError> {
        let now_ms = now_unix_ms() as i64;
        let local_uid = self.local_user_id();
        let uid_hex = id_to_hex(&profile.user_id);
        let incoming_ts = profile.updated_at_ms.max(1);
        let incoming_ver_i64 = i64::try_from(profile.profile_version).unwrap_or(i64::MAX);
        let incoming_ts_i64 = i64::try_from(incoming_ts).unwrap_or(i64::MAX);

        // Verify optional avatar digest before trusting or storing bytes into pinned CAS.
        let validated_avatar_bytes = profile.avatar_bytes.as_ref().and_then(|bytes| {
            if bytes.is_empty() || bytes.len() > 512 * 1024 {
                return None;
            }
            if let Some(expected_hash) = profile.avatar_hash {
                let actual = lm_crypto::blake3_hash(bytes);
                if !lm_crypto::ct_eq_hash(&actual, &expected_hash) {
                    tracing::warn!(
                        "rejected ProfileSync avatar_bytes with mismatched BLAKE3 digest"
                    );
                    return None;
                }
            }
            Some(bytes)
        });

        let mut avatar_hash_hex = profile.avatar_hash.map(|h| id_to_hex(&h));
        let mut received_avatar_bytes = false;

        if profile.user_id == local_uid {
            let local_snap = self.local_profile_snapshot();
            let incoming_wins = profile.profile_version > local_snap.profile_version
                || (profile.profile_version == local_snap.profile_version
                    && incoming_ts > local_snap.updated_at_ms);
            let local_is_newer = local_snap.profile_version > profile.profile_version
                || (local_snap.profile_version == profile.profile_version
                    && local_snap.updated_at_ms > incoming_ts);
            let avatar_matches_current = profile.profile_version == local_snap.profile_version
                && avatar_hash_hex == local_snap.avatar_hash.map(|h| id_to_hex(&h));

            // Only pin avatar bytes into CAS when the update is accepted or supplies the current avatar.
            if (incoming_wins || avatar_matches_current)
                && let Some(bytes) = validated_avatar_bytes
                && let Ok((cas_rec, _)) = self
                    .storage
                    .put_cas_object(
                        bytes.clone(),
                        detect_avatar_mime(bytes).to_string(),
                        true,
                        now_ms,
                    )
                    .await
            {
                avatar_hash_hex = Some(cas_rec.hash);
                received_avatar_bytes = true;
            }

            let should_fetch_avatar = !received_avatar_bytes
                && avatar_hash_hex.as_deref().is_some_and(|hex| {
                    !lm_storage::cas_object_path(&self.storage.layout().cas_dir(), hex)
                        .map(|p| p.is_file())
                        .unwrap_or(false)
                });

            if incoming_wins {
                let parsed_avatar_hash = avatar_hash_hex.as_deref().and_then(|h| hex_to_id(h).ok());

                if self.storage.get_peer(uid_hex.clone()).await?.is_none() {
                    self.storage
                        .upsert_peer(PeerRecord {
                            user_id: uid_hex,
                            display_name: profile.display_name.clone(),
                            department: profile.department.clone(),
                            avatar_hash: avatar_hash_hex.clone(),
                            remark: String::new(),
                            status_text: profile.status_text.clone(),
                            offline_notice: profile.offline_notice.clone(),
                            profile_version: incoming_ver_i64,
                            is_blocked: false,
                            is_self: true,
                            updated_at: incoming_ts_i64,
                        })
                        .await?;
                } else {
                    let _ = self
                        .storage
                        .update_peer_profile(
                            uid_hex,
                            profile.display_name.clone(),
                            profile.department.clone(),
                            avatar_hash_hex.clone(),
                            profile.status_text.clone(),
                            profile.offline_notice.clone(),
                            incoming_ver_i64,
                            incoming_ts_i64,
                        )
                        .await?;
                }

                // Re-check LWW under the write lock so concurrent ProfileSync updates cannot regress.
                let (applied_in_mem, presence_changed) = if let Ok(mut prof) = self.profile.write()
                {
                    let still_newer = profile.profile_version > prof.profile_version
                        || (profile.profile_version == prof.profile_version
                            && incoming_ts > prof.updated_at_ms);
                    let mut pres_changed = false;
                    if still_newer {
                        pres_changed = prof.presence != profile.presence;
                        prof.display_name = profile.display_name.clone();
                        prof.department = profile.department.clone();
                        prof.avatar_hash = parsed_avatar_hash;
                        prof.presence = profile.presence;
                        prof.status_text = profile.status_text.clone();
                        prof.offline_notice = profile.offline_notice.clone();
                        prof.profile_version = profile.profile_version;
                        prof.updated_at_ms = incoming_ts;
                    }
                    (still_newer, pres_changed)
                } else {
                    (false, false)
                };

                if applied_in_mem {
                    // Hot-update identity.key (display_name / department) atomically.
                    if let Ok(mut id) = self.identity.write() {
                        id.update_profile_names(
                            profile.display_name.clone(),
                            profile.department.clone(),
                        );
                        let _ = id.save_atomic(&self.storage.layout().identity_key_path());
                    }

                    // Hot-update live QUIC Stream 0x01 profile & UDP DiscoveryBeacon parameters.
                    if let Ok(net) = self.net() {
                        net.update_local_profile(|p| {
                            p.presence = profile.presence;
                            p.profile_version = profile.profile_version;
                        });
                        net.update_discovery_profile(|p| {
                            p.display_name = profile.display_name.clone();
                            p.department = profile.department.clone();
                            p.presence = profile.presence;
                            p.status_text = profile.status_text.clone();
                            p.profile_version = profile.profile_version;
                        });
                    }

                    if presence_changed {
                        self.emit(CoreEvent::PresenceChanged {
                            presence: profile.presence,
                        });
                    }
                    self.emit(CoreEvent::SelfProfileUpdated {
                        display_name: profile.display_name.clone(),
                        department: profile.department.clone(),
                        avatar_hash: avatar_hash_hex,
                        status_text: profile.status_text.clone(),
                        offline_notice: profile.offline_notice.clone(),
                        profile_version: profile.profile_version,
                        updated_at_ms: incoming_ts,
                    });
                    self.emit(CoreEvent::PeerProfileUpdated {
                        user_id: profile.user_id,
                        display_name: profile.display_name.clone(),
                        department: profile.department.clone(),
                        status_text: profile.status_text.clone(),
                        offline_notice: profile.offline_notice.clone(),
                        profile_version: profile.profile_version,
                    });
                }
            } else if received_avatar_bytes && avatar_matches_current {
                // Same version follow-up avatar bytes arrived into CAS: refresh UI immediately.
                self.emit(CoreEvent::SelfProfileUpdated {
                    display_name: local_snap.display_name,
                    department: local_snap.department,
                    avatar_hash: avatar_hash_hex,
                    status_text: local_snap.status_text,
                    offline_notice: local_snap.offline_notice,
                    profile_version: local_snap.profile_version,
                    updated_at_ms: local_snap.updated_at_ms,
                });
            }

            return Ok(ProfileApplyOutcome {
                should_fetch_avatar: should_fetch_avatar && !local_is_newer,
                should_push_local_newer: local_is_newer,
            });
        }

        // Colleague profile sync (deterministic LWW by profile_version, then updated_at_ms).
        let existing = self.storage.get_peer(uid_hex.clone()).await?;
        let should_update = match &existing {
            None => true,
            Some(rec) => {
                let ex_ver = rec.profile_version.max(0) as u64;
                let ex_ts = rec.updated_at.max(0) as u64;
                profile.profile_version > ex_ver
                    || (profile.profile_version == ex_ver && incoming_ts > ex_ts)
            }
        };
        let avatar_matches_existing = existing.as_ref().is_some_and(|rec| {
            rec.profile_version.max(0) as u64 == profile.profile_version
                && rec.avatar_hash == avatar_hash_hex
        });

        // Only pin avatar bytes into CAS when accepted or filling the current version's avatar.
        if (should_update || avatar_matches_existing)
            && let Some(bytes) = validated_avatar_bytes
            && let Ok((cas_rec, _)) = self
                .storage
                .put_cas_object(
                    bytes.clone(),
                    detect_avatar_mime(bytes).to_string(),
                    true,
                    now_ms,
                )
                .await
        {
            avatar_hash_hex = Some(cas_rec.hash);
            received_avatar_bytes = true;
        }

        let should_fetch_avatar = !received_avatar_bytes
            && avatar_hash_hex.as_deref().is_some_and(|hex| {
                !lm_storage::cas_object_path(&self.storage.layout().cas_dir(), hex)
                    .map(|p| p.is_file())
                    .unwrap_or(false)
            });

        if existing.is_none() {
            self.storage
                .upsert_peer(PeerRecord {
                    user_id: uid_hex,
                    display_name: profile.display_name.clone(),
                    department: profile.department.clone(),
                    avatar_hash: avatar_hash_hex,
                    remark: String::new(),
                    status_text: profile.status_text.clone(),
                    offline_notice: profile.offline_notice.clone(),
                    profile_version: incoming_ver_i64,
                    is_blocked: self.is_user_blocked(&profile.user_id),
                    is_self: false,
                    updated_at: incoming_ts_i64,
                })
                .await?;
            self.emit(CoreEvent::PeerProfileUpdated {
                user_id: profile.user_id,
                display_name: profile.display_name.clone(),
                department: profile.department.clone(),
                status_text: profile.status_text.clone(),
                offline_notice: profile.offline_notice.clone(),
                profile_version: profile.profile_version,
            });
        } else if should_update {
            if self
                .storage
                .update_peer_profile(
                    uid_hex,
                    profile.display_name.clone(),
                    profile.department.clone(),
                    avatar_hash_hex,
                    profile.status_text.clone(),
                    profile.offline_notice.clone(),
                    incoming_ver_i64,
                    incoming_ts_i64,
                )
                .await?
            {
                self.emit(CoreEvent::PeerProfileUpdated {
                    user_id: profile.user_id,
                    display_name: profile.display_name.clone(),
                    department: profile.department.clone(),
                    status_text: profile.status_text.clone(),
                    offline_notice: profile.offline_notice.clone(),
                    profile_version: profile.profile_version,
                });
            }
        } else if received_avatar_bytes {
            self.emit(CoreEvent::PeerProfileUpdated {
                user_id: profile.user_id,
                display_name: profile.display_name.clone(),
                department: profile.department.clone(),
                status_text: profile.status_text.clone(),
                offline_notice: profile.offline_notice.clone(),
                profile_version: profile.profile_version,
            });
        }

        Ok(ProfileApplyOutcome {
            should_fetch_avatar,
            should_push_local_newer: false,
        })
    }

    /// Persists a cryptographically verified peer `DeviceCert` into `peers` & `devices` tables
    /// and updates the in-memory `device_to_user` and `peer_user_pks` caches.
    pub async fn record_verified_peer_cert(
        &self,
        cert: &DeviceCert,
        display_name_hint: Option<&str>,
        now_ms: i64,
    ) -> Result<(UserId, DeviceId), CoreError> {
        let (uid, did) = verify_device_cert(cert)?;
        self.register_verified_device_user(did, uid);
        self.register_user_pk(uid, cert.user_pk);

        let uid_hex = id_to_hex(&uid);
        let did_hex = id_to_hex(&did);
        let is_self = uid == self.local_user_id();

        if self.storage.get_peer(uid_hex.clone()).await?.is_none() {
            let name = display_name_hint
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| cert.device_name.clone());
            self.storage
                .upsert_peer(PeerRecord {
                    user_id: uid_hex.clone(),
                    display_name: name,
                    department: String::new(),
                    avatar_hash: None,
                    remark: String::new(),
                    status_text: String::new(),
                    offline_notice: String::new(),
                    profile_version: 0,
                    is_blocked: false,
                    is_self,
                    updated_at: now_ms,
                })
                .await?;
        }

        let is_revoked = self.is_device_revoked_for_user(&uid, &did);
        if is_revoked && let Ok(mut set) = self.revoked_devices.write() {
            set.insert(did);
        }
        self.storage
            .upsert_device(DeviceRecord {
                device_id: did_hex,
                user_id: uid_hex,
                device_name: cert.device_name.clone(),
                device_type: device_type_to_kind(cert.device_type),
                pub_key: cert.dev_pk.to_vec(),
                dh_pub_key: cert.dev_dh_pk.to_vec(),
                cert_sig: cert.signature.to_vec(),
                issued_at: cert.issued_at as i64,
                is_revoked,
                last_seen_at: now_ms,
            })
            .await?;

        Ok((uid, did))
    }

    pub async fn ensure_dm_conversation(
        &self,
        peer_uid: &UserId,
        title_hint: Option<&str>,
        now_ms: i64,
    ) -> Result<String, CoreError> {
        let conv_id = dm_conv_id(peer_uid);
        if self
            .storage
            .get_conversation(conv_id.clone())
            .await?
            .is_none()
        {
            let uid_hex = id_to_hex(peer_uid);
            let title = match title_hint.filter(|s| !s.is_empty()) {
                Some(t) => t.to_string(),
                None => self
                    .storage
                    .get_peer(uid_hex.clone())
                    .await?
                    .map(|p| p.display_name)
                    .unwrap_or_else(|| uid_hex.chars().take(12).collect()),
            };
            self.storage
                .upsert_conversation(ConversationRecord {
                    conv_id: conv_id.clone(),
                    conv_type: ConversationType::Dm,
                    title,
                    is_pinned: false,
                    is_muted: false,
                    unread_count: 0,
                    last_msg_id: None,
                    last_msg_at: now_ms,
                    is_hidden: false,
                })
                .await?;
        }
        Ok(conv_id)
    }

    pub async fn ensure_self_conversation(&self, now_ms: i64) -> Result<String, CoreError> {
        let conv_id = SELF_CONV_ID.to_string();
        if self
            .storage
            .get_conversation(conv_id.clone())
            .await?
            .is_none()
        {
            self.storage
                .upsert_conversation(ConversationRecord {
                    conv_id: conv_id.clone(),
                    conv_type: ConversationType::SelfChat,
                    title: "文件传输助手".to_string(),
                    is_pinned: true,
                    is_muted: false,
                    unread_count: 0,
                    last_msg_id: None,
                    last_msg_at: now_ms,
                    is_hidden: false,
                })
                .await?;
        }
        Ok(conv_id)
    }

    pub async fn ensure_conversation_for_id(
        &self,
        conv_id: &str,
        now_ms: i64,
    ) -> Result<(), CoreError> {
        if self
            .storage
            .get_conversation(conv_id.to_string())
            .await?
            .is_some()
        {
            return Ok(());
        }
        let (conv_type, title) = if conv_id == SELF_CONV_ID {
            (ConversationType::SelfChat, "文件传输助手".to_string())
        } else if let Some(rest) = conv_id.strip_prefix("dm:") {
            let title = self
                .storage
                .get_peer(rest.to_string())
                .await?
                .map(|p| p.display_name)
                .unwrap_or_else(|| rest.chars().take(12).collect());
            (ConversationType::Dm, title)
        } else if let Some(gid) = conv_id.strip_prefix("grp:") {
            let short_gid: String = gid.chars().take(8).collect();
            (ConversationType::Group, format!("Group {short_gid}"))
        } else {
            (ConversationType::Dm, conv_id.to_string())
        };
        self.storage
            .upsert_conversation(ConversationRecord {
                conv_id: conv_id.to_string(),
                conv_type,
                title,
                is_pinned: conv_type == ConversationType::SelfChat,
                is_muted: false,
                unread_count: 0,
                last_msg_id: None,
                last_msg_at: now_ms,
                is_hidden: false,
            })
            .await?;
        Ok(())
    }

    /// Resolves the local SQLite `conv_id` for an incoming `ChatMessage`.
    pub fn resolve_local_conv_id(&self, msg: &ChatMessage, peer_user_id: UserId) -> String {
        if let Some(gid) = &msg.group_id {
            return group_conv_id(gid);
        }
        if msg.conv_id.starts_with("grp:") {
            return msg.conv_id.clone();
        }
        let local_uid = self.local_user_id();
        if peer_user_id == local_uid {
            // Same-account mirror/sync preserves the account-local conv_id ("self", "dm:<peer>", "grp:<gid>").
            return msg.conv_id.clone();
        }
        if msg.conv_id == SELF_CONV_ID && msg.sender_uid == local_uid {
            return SELF_CONV_ID.to_string();
        }
        // Standard DM from a colleague: local conv_id is always `dm:<sender_uid>`.
        dm_conv_id(&msg.sender_uid)
    }

    /// Applies an incoming `SyncBatch` idempotently (messages via `INSERT OR IGNORE`, recalls,
    /// read receipts, and monotonic `sync_cursors` advance).
    pub async fn apply_sync_batch(
        &self,
        batch: SyncBatch,
        cursor_scope_id: &str,
        peer_device_id: DeviceId,
    ) -> Result<(usize, usize, usize), CoreError> {
        let now_ms = now_unix_ms() as i64;
        let expected_group_conv = match &batch.scope {
            SyncScope::SelfAccount => None,
            SyncScope::Group { group_id } => Some(group_conv_id(group_id)),
        };
        const FUTURE_CLOCK_CLAMP_MS: i64 = 30_000;
        let mut max_ts: i64 = 0;
        let mut records = Vec::with_capacity(batch.messages.len());

        for msg in &batch.messages {
            let conv_id = match &expected_group_conv {
                None => msg.conv_id.clone(),
                Some(gconv) => gconv.clone(),
            };
            let created_at = i64::try_from(msg.created_at_ms).unwrap_or(i64::MAX);
            // Preserve raw `created_at` for sync cursors, while clamping implausibly far-future
            // remote timestamps on `sort_ts` so a skewed peer cannot pin old messages to the bottom.
            let clamped_sort_ts = if created_at > now_ms.saturating_add(FUTURE_CLOCK_CLAMP_MS) {
                now_ms
            } else if created_at > 0 {
                created_at
            } else {
                now_ms
            };
            self.ensure_conversation_for_id(&conv_id, clamped_sort_ts)
                .await?;
            if created_at < i64::MAX && created_at > max_ts {
                max_ts = created_at;
            }
            if let Some(rec) = self
                .hydrate_incoming_chat_record(msg, conv_id, now_ms, clamped_sort_ts)
                .await
            {
                records.push(rec);
            }
        }

        let mut messages_inserted = if records.is_empty() {
            0
        } else {
            let count = self.storage.insert_messages_batch(records.clone()).await?;
            for rec in &records {
                self.observe_conv_sort_ts(&rec.conv_id, rec.effective_sort_ts());
            }
            count
        };

        // Heal out-of-order group file placeholders and materialize PendingManual transfer cards
        // so offline members catching up via `SyncScope::Group` can pull files on demand.
        let local_uid_hex = id_to_hex(&self.local_user_id());
        for rec in &records {
            if let Some(gid) = rec.conv_id.strip_prefix("grp:")
                && rec
                    .extra_json
                    .as_deref()
                    .and_then(GroupFileExtra::parse)
                    .is_some()
            {
                if is_sender_member_of_group_in_storage(&self.storage, gid, &rec.sender_uid).await
                    && self
                        .storage
                        .heal_file_message_to_group(
                            rec.msg_id.clone(),
                            rec.conv_id.clone(),
                            rec.sender_uid.clone(),
                            rec.sender_did.clone(),
                            rec.msg_type,
                            rec.content.clone(),
                            rec.extra_json.clone(),
                        )
                        .await
                        .unwrap_or(false)
                {
                    messages_inserted += 1;
                }
                if rec.sender_uid != local_uid_hex {
                    ensure_group_file_pending_transfers_in_storage(&self.storage, rec).await;
                }
            }
        }

        // For already-existing collaborative card & burn messages, merge newer states from `batch.messages`.
        for rec in &records {
            if let Some(remote_extra) = rec.extra_json.as_deref()
                && let Some(remote_burn) = BurnExtra::parse(remote_extra)
                && let Ok(Some(local_msg)) = self.storage.get_message(rec.msg_id.clone()).await
                && let Some(local_extra) = local_msg.extra_json.as_deref()
            {
                if let Some((merged_json, merged_burn, should_burn)) =
                    merge_burn_extra_states(local_extra, remote_extra, now_ms)
                {
                    if should_burn {
                        // Do NOT persist `burned = true` before `burn_message_now_with_timestamps`,
                        // otherwise it would return early without wiping `content` or files.
                        // Preserve merged reveal timestamps so a third offline device still converges.
                        let _ = burn_message_now_with_timestamps(
                            self,
                            &rec.msg_id,
                            merged_burn.revealed_at_ms,
                            merged_burn.expires_at_ms,
                        )
                        .await;
                    } else {
                        let _ = self
                            .storage
                            .update_message_extra_json(
                                rec.msg_id.clone(),
                                Some(merged_json.clone()),
                            )
                            .await;
                        if let Some(exp) = merged_burn.expires_at_ms {
                            schedule_burn_deadline(self, rec.msg_id.clone(), exp);
                        }
                        self.emit(CoreEvent::BurnStateUpdated {
                            conv_id: local_msg.conv_id,
                            msg_id: rec.msg_id.clone(),
                            extra_json: merged_json,
                        });
                    }
                } else if !remote_burn.burned
                    && let Some(local_burn) = BurnExtra::parse(local_extra)
                    && !local_burn.burned
                    && let Some(exp) = local_burn.expires_at_ms
                {
                    if now_ms >= exp {
                        let _ = burn_message_now(self, &rec.msg_id).await;
                    } else {
                        schedule_burn_deadline(self, rec.msg_id.clone(), exp);
                    }
                }
                continue;
            }
            if let Some(remote_extra) = rec.extra_json.as_deref()
                && (AckNoticeExtra::parse(remote_extra).is_some()
                    || PollCardExtra::parse(remote_extra).is_some()
                    || RaffleCardExtra::parse(remote_extra).is_some())
                && let Ok(Some(local_msg)) = self.storage.get_message(rec.msg_id.clone()).await
                && let Some(local_extra) = local_msg.extra_json.as_deref()
                && let Some(merged) = merge_card_extra_states(local_extra, remote_extra)
                    .or_else(|| merge_raffle_extra_states(&rec.msg_id, local_extra, remote_extra))
            {
                let _ = self
                    .storage
                    .update_message_extra_json(rec.msg_id.clone(), Some(merged.clone()))
                    .await;
                self.emit(CoreEvent::CardUpdated {
                    msg_id: rec.msg_id.clone(),
                    conv_id: local_msg.conv_id,
                    extra_json: merged,
                });
            }
        }

        let mut recalls_applied = 0usize;
        for recall in &batch.recalls {
            let Ok(Some(msg)) = self.storage.get_message(recall.msg_id.clone()).await else {
                continue;
            };
            if let Some(ref gconv) = expected_group_conv
                && msg.conv_id != *gconv
            {
                continue;
            }
            if msg.sender_uid != id_to_hex(&recall.sender_uid) {
                continue;
            }
            // Clean up `burn_media/` and deadline BEFORE `recall_message`, because SQLite
            // `recall_message` clears `extra_json = NULL`.
            crate::burn::cleanup_burn_media_for_message(self, &recall.msg_id).await;
            if self.storage.recall_message(recall.msg_id.clone()).await? {
                recalls_applied += 1;
            }
        }

        let mut receipts_recorded = 0usize;
        for receipt in &batch.read_receipts {
            let reader_hex = id_to_hex(&receipt.reader_uid);
            // Filter to msg_ids present locally (and matching group scope) to satisfy FK & isolation.
            let mut present = Vec::new();
            for mid in &receipt.msg_ids {
                if let Some(msg) = self.storage.get_message(mid.clone()).await? {
                    if let Some(ref gconv) = expected_group_conv
                        && msg.conv_id != *gconv
                    {
                        continue;
                    }
                    present.push(mid.clone());
                }
            }
            if !present.is_empty() {
                let read_at_i64 = i64::try_from(receipt.read_at_ms).unwrap_or(i64::MAX);
                receipts_recorded += self
                    .storage
                    .record_read_receipts(present, reader_hex, read_at_i64)
                    .await?;
            }
        }

        for rxn in &batch.reactions {
            if rxn.validate().is_err() {
                continue;
            }
            if let Ok(Some(msg)) = self.storage.get_message(rxn.msg_id.clone()).await {
                if let Some(ref gconv) = expected_group_conv
                    && msg.conv_id != *gconv
                {
                    continue;
                }
                if msg
                    .extra_json
                    .as_deref()
                    .and_then(BurnExtra::parse)
                    .is_some()
                {
                    continue;
                }
                let updated_at = i64::try_from(rxn.updated_at_ms).unwrap_or(i64::MAX);
                if let Ok(true) = self
                    .storage
                    .upsert_message_reaction(MessageReactionRecord {
                        msg_id: rxn.msg_id.clone(),
                        user_id: id_to_hex(&rxn.user_id),
                        emoji: rxn.emoji.clone(),
                        removed: rxn.removed,
                        updated_at,
                    })
                    .await
                {
                    self.emit(CoreEvent::MessageReactionUpdated {
                        msg_id: rxn.msg_id.clone(),
                        conv_id: msg.conv_id,
                        user_id: rxn.user_id,
                        emoji: rxn.emoji.clone(),
                        removed: rxn.removed,
                        updated_at_ms: updated_at,
                    });
                }
            }
        }

        for action in &batch.card_actions {
            if action.validate().is_err() {
                continue;
            }
            if let Ok(Some(msg)) = self.storage.get_message(action.msg_id.clone()).await
                && expected_group_conv
                    .as_deref()
                    .is_none_or(|gconv| msg.conv_id == gconv)
                && let Some(local_extra) = msg.extra_json.as_deref()
            {
                let actor_hex = id_to_hex(&action.user_id);
                let action_ts = i64::try_from(action.updated_at_ms).unwrap_or(i64::MAX);
                if let Ok(Some(merged)) = merge_card_action_into_extra(
                    local_extra,
                    &msg.sender_uid,
                    &actor_hex,
                    &action.action,
                    action_ts,
                ) {
                    let _ = self
                        .storage
                        .update_message_extra_json(msg.msg_id.clone(), Some(merged.clone()))
                        .await;
                    self.emit(CoreEvent::CardUpdated {
                        msg_id: msg.msg_id,
                        conv_id: msg.conv_id,
                        extra_json: merged,
                    });
                }
            }
        }

        if !batch.raffle_actions.is_empty() {
            let _guard = self.raffle_lock.lock().await;
            for action in &batch.raffle_actions {
                if action.validate().is_err() {
                    continue;
                }
                if let Ok(Some(msg)) = self.storage.get_message(action.msg_id.clone()).await
                    && expected_group_conv
                        .as_deref()
                        .is_none_or(|gconv| msg.conv_id == gconv)
                    && let Some(local_extra) = msg.extra_json.as_deref()
                {
                    let actor_hex = id_to_hex(&action.user_id);
                    let action_ts = i64::try_from(action.updated_at_ms).unwrap_or(i64::MAX);
                    if let Ok(Some(merged)) = merge_raffle_action_into_extra(
                        &msg.msg_id,
                        local_extra,
                        &msg.sender_uid,
                        &actor_hex,
                        &action.action,
                        action_ts,
                    ) {
                        let _ = self
                            .storage
                            .update_message_extra_json(msg.msg_id.clone(), Some(merged.clone()))
                            .await;
                        self.emit(CoreEvent::CardUpdated {
                            msg_id: msg.msg_id,
                            conv_id: msg.conv_id,
                            extra_json: merged,
                        });
                    }
                }
            }
        }

        let next_since_i64 = i64::try_from(batch.next_since_ts_ms)
            .ok()
            .filter(|&v| v < i64::MAX)
            .unwrap_or(0);
        let cursor_ts = max_ts.max(next_since_i64);
        if cursor_ts > 0 {
            self.storage
                .upsert_sync_cursor(SyncCursorRecord {
                    scope_id: cursor_scope_id.to_string(),
                    last_msg_ts: cursor_ts,
                    updated_at: now_ms,
                })
                .await?;
        }

        debug!(
            scope = ?batch.scope,
            messages_inserted,
            receipts_recorded,
            recalls_applied,
            "applied SyncBatch"
        );
        self.emit(CoreEvent::SyncCompleted {
            scope: batch.scope,
            peer_device_id,
            messages_inserted,
            receipts_recorded,
            recalls_applied,
        });

        Ok((messages_inserted, receipts_recorded, recalls_applied))
    }

    /// Converts stored `MessageRecord`s into wire `ChatMessage` frames, automatically
    /// embedding CAS bytes into a sticker wire envelope when `extra_json` identifies a sticker.
    pub async fn record_to_wire_message_with_cas(
        &self,
        rec: &MessageRecord,
    ) -> Option<ChatMessage> {
        let mut wire = Self::record_to_wire_message(rec)?;
        if let Some(burn) = rec.extra_json.as_deref().and_then(BurnExtra::parse) {
            if rec.msg_type == MessageType::Image {
                let data_b64 = if burn.burned {
                    String::new()
                } else if let Some(media_file) = burn.media_file.as_deref()
                    && let Some(path) = resolve_safe_burn_media_path(
                        &self.storage.layout().burn_media_dir(),
                        media_file,
                    )
                    && let Ok(bytes) = std::fs::read(&path)
                    && bytes.len() <= MAX_BURN_IMAGE_WIRE_BYTES
                {
                    encode_base64(&bytes)
                } else {
                    String::new()
                };
                if let Ok(envelope_json) = serde_json::to_string(&BurnImageWireEnvelope {
                    limes_kind: "burn_image".to_string(),
                    ttl_secs: burn.ttl_secs,
                    mime_type: burn.media_mime.unwrap_or_default(),
                    size_bytes: burn.media_size.unwrap_or(0),
                    data_b64,
                    revealed_at_ms: burn.revealed_at_ms,
                    expires_at_ms: burn.expires_at_ms,
                    burned: burn.burned,
                }) {
                    wire.content = envelope_json;
                }
            } else if let Ok(envelope_json) = serde_json::to_string(&BurnTextWireEnvelope {
                limes_kind: "burn_text".to_string(),
                ttl_secs: burn.ttl_secs,
                text: if burn.burned {
                    String::new()
                } else {
                    rec.content.clone()
                },
                revealed_at_ms: burn.revealed_at_ms,
                expires_at_ms: burn.expires_at_ms,
                burned: burn.burned,
            }) {
                wire.content = envelope_json;
            }
        } else if let Some(extra) = rec.extra_json.as_deref().and_then(StickerExtra::parse)
            && let Ok(Some((_, bytes))) = self
                .storage
                .get_cas_object(extra.cas_hash.clone(), now_unix_ms() as i64)
                .await
            && bytes.len() <= MAX_STICKER_BYTES
            && let Ok(envelope_json) = serde_json::to_string(&StickerWireEnvelope {
                limes_kind: "sticker".to_string(),
                cas_hash: extra.cas_hash,
                mime_type: extra.mime_type,
                width: extra.width,
                height: extra.height,
                name: extra.name,
                data_b64: encode_base64(&bytes),
            })
        {
            wire.content = envelope_json;
        } else if let Some(ack) = rec.extra_json.as_deref().and_then(AckNoticeExtra::parse)
            && let Ok(envelope_json) = serde_json::to_string(&CardWireEnvelope::AckNotice {
                title: ack.title,
                body: rec.content.clone(),
                acks: ack.acks,
            })
        {
            wire.content = envelope_json;
        } else if let Some(poll) = rec.extra_json.as_deref().and_then(PollCardExtra::parse)
            && let Ok(envelope_json) = serde_json::to_string(&CardWireEnvelope::Poll {
                mode: poll.mode,
                title: poll.title,
                description: poll.description,
                options: poll.options,
                closed: poll.closed,
                closed_at: poll.closed_at,
                votes: poll.votes,
                entries: poll.entries,
            })
        {
            wire.content = envelope_json;
        } else if let Some(raffle) = rec.extra_json.as_deref().and_then(RaffleCardExtra::parse)
            && let Ok(envelope_json) = serde_json::to_string(&CardWireEnvelope::Raffle(Box::new(
                raffle.sanitized_for_wire(),
            )))
        {
            wire.content = envelope_json;
        } else if matches!(
            rec.msg_type,
            MessageType::Image | MessageType::File | MessageType::Folder
        ) && let Some(group_file) =
            rec.extra_json.as_deref().and_then(GroupFileExtra::parse)
        {
            let env = GroupFileWireEnvelope {
                limes_kind: "group_file".to_string(),
                content: rec.content.clone(),
                limes_group_file: group_file.clone(),
            };
            if let Ok(envelope_json) = serde_json::to_string(&env) {
                if envelope_json.len() <= lm_proto::MAX_CONTROL_FRAME_BYTES / 2 {
                    wire.content = envelope_json;
                } else {
                    let compact_env = GroupFileWireEnvelope {
                        limes_kind: "group_file".to_string(),
                        content: rec.content.clone(),
                        limes_group_file: group_file.without_entries(),
                    };
                    if let Ok(compact_json) = serde_json::to_string(&compact_env) {
                        wire.content = compact_json;
                    }
                }
            }
        }
        Some(wire)
    }

    /// Converts an incoming wire `ChatMessage` into a local `MessageRecord`, transparently
    /// extracting embedded custom sticker payloads into local CAS + compact `extra_json`.
    ///
    /// Returns `None` for malformed or disallowed burn-after-reading envelopes so they can NEVER
    /// fall back to plain unmasked `extra_json = None` messages.
    pub async fn hydrate_incoming_chat_record(
        &self,
        msg: &ChatMessage,
        conv_id: String,
        now_ms: i64,
        sort_ts: i64,
    ) -> Option<MessageRecord> {
        let mut content = msg.content.clone();
        let mut extra_json: Option<String> = None;

        // Detect any JSON payload declaring itself as a burn envelope before typed parsing so
        // corrupt/invalid-TTL/non-DM burn frames NEVER degrade to plaintext `extra_json = None`.
        let detected_burn_kind: Option<&'static str> =
            serde_json::from_str::<serde_json::Value>(&msg.content)
                .ok()
                .and_then(
                    |v| match v.get("limes_kind").and_then(serde_json::Value::as_str) {
                        Some("burn_text") => Some("burn_text"),
                        Some("burn_image") => Some("burn_image"),
                        _ => None,
                    },
                );

        if let Some(burn_kind) = detected_burn_kind {
            if !is_burn_eligible_conv_id(&conv_id) {
                return None;
            }
            let existing = self
                .storage
                .get_message(msg.msg_id.clone())
                .await
                .ok()
                .flatten();
            let existing_recalled = existing
                .as_ref()
                .is_some_and(|m| m.status == MessageStatus::Recalled);
            let existing_burn = existing
                .as_ref()
                .and_then(|m| m.extra_json.as_deref())
                .and_then(BurnExtra::parse);
            let existing_burned = existing_burn.as_ref().is_some_and(|b| b.burned);
            let existing_expired = existing_burn
                .as_ref()
                .is_some_and(|b| b.is_expired_at(now_ms));

            match burn_kind {
                "burn_image" => {
                    if msg.msg_type != MessageKind::Image {
                        return None;
                    }
                    let Ok(env) = serde_json::from_str::<BurnImageWireEnvelope>(&msg.content)
                    else {
                        return None;
                    };
                    if validate_burn_ttl(env.ttl_secs).is_err() {
                        return None;
                    }
                    let max_ttl_ms = i64::from(env.ttl_secs).saturating_mul(1000);
                    let clamped_rev = env.revealed_at_ms.map(|r| r.min(now_ms));
                    let clamped_exp = match (clamped_rev, env.expires_at_ms) {
                        (Some(r), Some(e)) => Some(
                            e.max(r)
                                .min(r.saturating_add(max_ttl_ms))
                                .min(now_ms.saturating_add(max_ttl_ms)),
                        ),
                        (None, Some(e)) => Some(e.min(now_ms.saturating_add(max_ttl_ms))),
                        _ => None,
                    };
                    let env_expired = clamped_exp.is_some_and(|exp| now_ms >= exp);
                    let tombstone = || {
                        let burn = BurnExtra {
                            ttl_secs: env.ttl_secs,
                            revealed_at_ms: clamped_rev
                                .or_else(|| existing_burn.as_ref().and_then(|b| b.revealed_at_ms)),
                            expires_at_ms: clamped_exp
                                .or_else(|| existing_burn.as_ref().and_then(|b| b.expires_at_ms)),
                            burned: true,
                            media_file: None,
                            media_mime: None,
                            media_size: None,
                        };
                        burn.to_extra_json().ok().map(|j| (String::new(), j))
                    };

                    if env.burned
                        || existing_burned
                        || existing_recalled
                        || existing_expired
                        || env_expired
                    {
                        let (c, ej) = tombstone()?;
                        content = c;
                        extra_json = Some(ej);
                    } else if let Some(bytes) = decode_base64(&env.data_b64)
                        && !bytes.is_empty()
                        && bytes.len() <= MAX_BURN_IMAGE_WIRE_BYTES
                        && let Some((mime, ext)) = detect_burn_image_mime(&bytes)
                        && let Ok(file_name) = write_burn_media_atomic(
                            &self.storage.layout().burn_media_dir(),
                            &msg.msg_id,
                            ext,
                            &bytes,
                        )
                    {
                        let mut burn = BurnExtra::new_unrevealed_image(
                            env.ttl_secs,
                            file_name,
                            mime.to_string(),
                            bytes.len() as u64,
                        );
                        burn.revealed_at_ms = clamped_rev;
                        burn.expires_at_ms = clamped_exp;
                        content = BURN_IMAGE_PLACEHOLDER.to_string();
                        extra_json = Some(burn.to_extra_json().ok()?);
                    } else {
                        // Missing/corrupt image payload must become a burned tombstone, never raw JSON.
                        let (c, ej) = tombstone()?;
                        content = c;
                        extra_json = Some(ej);
                    }
                }
                "burn_text" => {
                    if msg.msg_type != MessageKind::Text {
                        return None;
                    }
                    let Ok(env) = serde_json::from_str::<BurnTextWireEnvelope>(&msg.content) else {
                        return None;
                    };
                    if validate_burn_ttl(env.ttl_secs).is_err() {
                        return None;
                    }
                    let max_ttl_ms = i64::from(env.ttl_secs).saturating_mul(1000);
                    let clamped_rev = env.revealed_at_ms.map(|r| r.min(now_ms));
                    let clamped_exp = match (clamped_rev, env.expires_at_ms) {
                        (Some(r), Some(e)) => Some(
                            e.max(r)
                                .min(r.saturating_add(max_ttl_ms))
                                .min(now_ms.saturating_add(max_ttl_ms)),
                        ),
                        (None, Some(e)) => Some(e.min(now_ms.saturating_add(max_ttl_ms))),
                        _ => None,
                    };
                    let env_expired = clamped_exp.is_some_and(|exp| now_ms >= exp);

                    if env.burned
                        || existing_burned
                        || existing_recalled
                        || existing_expired
                        || env_expired
                    {
                        let burn = BurnExtra {
                            ttl_secs: env.ttl_secs,
                            revealed_at_ms: clamped_rev
                                .or_else(|| existing_burn.as_ref().and_then(|b| b.revealed_at_ms)),
                            expires_at_ms: clamped_exp
                                .or_else(|| existing_burn.as_ref().and_then(|b| b.expires_at_ms)),
                            burned: true,
                            media_file: None,
                            media_mime: None,
                            media_size: None,
                        };
                        content = String::new();
                        extra_json = Some(burn.to_extra_json().ok()?);
                    } else {
                        let mut burn = BurnExtra::new_unrevealed(env.ttl_secs);
                        burn.revealed_at_ms = clamped_rev;
                        burn.expires_at_ms = clamped_exp;
                        content = env.text;
                        extra_json = Some(burn.to_extra_json().ok()?);
                    }
                }
                _ => return None,
            }
        } else if msg.msg_type == MessageKind::Image
            && let Ok(env) = serde_json::from_str::<StickerWireEnvelope>(&msg.content)
            && env.limes_kind == "sticker"
            && let Some(bytes) = decode_base64(&env.data_b64)
            && !bytes.is_empty()
            && bytes.len() <= MAX_STICKER_BYTES
        {
            let actual_hash = blake3::hash(&bytes).to_hex().to_string();
            if actual_hash == env.cas_hash {
                let mime = if env.mime_type.starts_with("image/") {
                    env.mime_type.clone()
                } else {
                    detect_avatar_mime(&bytes).to_string()
                };
                if self
                    .storage
                    .put_cas_object(bytes, mime.clone(), true, now_ms)
                    .await
                    .is_ok()
                {
                    let clean_name = env.name.trim().to_string();
                    content = if clean_name.is_empty() {
                        "自定义表情".to_string()
                    } else {
                        clean_name.clone()
                    };
                    let extra = StickerExtra {
                        kind: "sticker".to_string(),
                        cas_hash: env.cas_hash,
                        mime_type: mime,
                        width: env.width,
                        height: env.height,
                        name: clean_name,
                    };
                    extra_json = serde_json::to_string(&extra).ok();
                }
            }
        } else if msg.msg_type == MessageKind::Text
            && let Ok(card_env) = serde_json::from_str::<CardWireEnvelope>(&msg.content)
        {
            match card_env {
                CardWireEnvelope::AckNotice { title, body, acks } => {
                    let clean_title: String = title.trim().chars().take(80).collect();
                    content = body;
                    let extra = AckNoticeExtra {
                        kind: "ack_notice".to_string(),
                        title: clean_title,
                        require_ack: true,
                        acks,
                    };
                    extra_json = serde_json::to_string(&extra).ok();
                }
                CardWireEnvelope::Poll {
                    mode,
                    title,
                    description,
                    options,
                    closed,
                    closed_at,
                    votes,
                    entries,
                } => {
                    let clean_title: String = title.trim().chars().take(120).collect();
                    let clean_desc: String = description.trim().chars().take(300).collect();
                    content = if clean_desc.is_empty() {
                        clean_title.clone()
                    } else {
                        format!("{clean_title}\n{clean_desc}")
                    };
                    let extra = PollCardExtra {
                        kind: "poll".to_string(),
                        mode,
                        title: clean_title,
                        description: clean_desc,
                        options: options.into_iter().take(MAX_POLL_OPTIONS).collect(),
                        closed,
                        closed_at,
                        votes,
                        entries,
                    };
                    extra_json = serde_json::to_string(&extra).ok();
                }
                CardWireEnvelope::Raffle(mut raffle) => {
                    raffle.kind = "raffle".to_string();
                    raffle.title = raffle.title.trim().chars().take(120).collect();
                    raffle.description = raffle.description.trim().chars().take(300).collect();
                    raffle.host_seed_local = None;
                    content = if raffle.description.is_empty() {
                        raffle.title.clone()
                    } else {
                        format!("{}\n{}", raffle.title, raffle.description)
                    };
                    extra_json = serde_json::to_string(&*raffle).ok();
                }
            }
        } else if matches!(
            msg.msg_type,
            MessageKind::Image | MessageKind::File | MessageKind::Folder
        ) && let Ok(env) = serde_json::from_str::<GroupFileWireEnvelope>(&msg.content)
            && env.limes_kind == "group_file"
            && let Some(clean_meta) = env.limes_group_file.sanitized()
        {
            content = if env.content.trim().is_empty() {
                clean_meta.file_name.clone()
            } else {
                env.content
            };
            extra_json = GroupFileExtra::merge_into_extra_json(extra_json, &clean_meta);
        }

        if detected_burn_kind.is_none() {
            extra_json = MentionsExtra::merge_into_extra_json(
                extra_json,
                &msg.mentions,
                msg.mention_all,
                &msg.sender_uid,
            );
        }

        Some(MessageRecord {
            msg_id: msg.msg_id.clone(),
            conv_id,
            sender_uid: id_to_hex(&msg.sender_uid),
            sender_did: id_to_hex(&msg.sender_did),
            msg_type: msg_kind_to_type(msg.msg_type),
            content,
            reply_to_id: msg.reply_to_id.clone(),
            status: MessageStatus::Delivered,
            created_at: i64::try_from(msg.created_at_ms).unwrap_or(i64::MAX),
            sort_ts,
            extra_json,
        })
    }

    /// Converts stored `MessageRecord`s into wire `ChatMessage` frames for `SyncBatch` responses.
    pub fn record_to_wire_message(rec: &MessageRecord) -> Option<ChatMessage> {
        let sender_uid = hex_to_id(&rec.sender_uid).ok()?;
        let sender_did = hex_to_id(&rec.sender_did).ok()?;
        let group_id = rec.conv_id.strip_prefix("grp:").map(ToString::to_string);
        let (raw_mentions, mention_all) = rec
            .extra_json
            .as_deref()
            .map(MentionsExtra::parse_wire)
            .unwrap_or_default();
        let mentions = MentionsExtra::sanitize_wire_uids(&raw_mentions, &sender_uid);
        Some(ChatMessage {
            msg_id: rec.msg_id.clone(),
            conv_id: rec.conv_id.clone(),
            group_id,
            sender_uid,
            sender_did,
            msg_type: msg_type_to_kind(rec.msg_type),
            content: rec.content.clone(),
            reply_to_id: rec.reply_to_id.clone(),
            mentions,
            mention_all,
            is_auto_reply: false,
            created_at_ms: rec.created_at.max(0) as u64,
        })
    }

    /// Groups raw `(conv_id, ReadReceiptRecord)` rows into wire `ReadReceipt` frames.
    pub fn group_receipts_for_wire(
        rows: Vec<(String, lm_storage::ReadReceiptRecord)>,
    ) -> Vec<ReadReceipt> {
        let mut grouped: HashMap<(String, String), (Vec<String>, i64)> = HashMap::new();
        for (conv_id, rec) in rows {
            let entry = grouped
                .entry((conv_id, rec.user_id))
                .or_insert_with(|| (Vec::new(), rec.read_at));
            entry.0.push(rec.msg_id);
            entry.1 = entry.1.max(rec.read_at);
        }
        let mut out = Vec::with_capacity(grouped.len());
        for ((conv_id, uid_hex), (msg_ids, read_at)) in grouped {
            if let Ok(reader_uid) = hex_to_id(&uid_hex) {
                out.push(ReadReceipt {
                    conv_id,
                    msg_ids,
                    reader_uid,
                    read_at_ms: read_at.max(0) as u64,
                });
            }
        }
        out
    }

    /// Converts stored `(conv_id, MessageReactionRecord)` rows into wire `MessageReaction` frames.
    pub fn reactions_for_wire(rows: Vec<(String, MessageReactionRecord)>) -> Vec<MessageReaction> {
        let mut out = Vec::with_capacity(rows.len());
        for (conv_id, rec) in rows {
            if let Ok(user_id) = hex_to_id(&rec.user_id) {
                out.push(MessageReaction {
                    msg_id: rec.msg_id,
                    conv_id,
                    user_id,
                    emoji: rec.emoji,
                    removed: rec.removed,
                    updated_at_ms: rec.updated_at.max(0) as u64,
                });
            }
        }
        out
    }
}

/// Maximum accepted raw sticker payload size (2 MiB, fits safely under Stream 0x01 4 MiB frame cap).
pub const MAX_STICKER_BYTES: usize = 2 * 1024 * 1024;

/// Maximum number of deduplicated `@` user mentions stored and forwarded per group message.
pub const MAX_MENTIONS: usize = 64;

/// JSON key nested inside `messages.extra_json` for group `@` mentions.
pub const MENTIONS_EXTRA_KEY: &str = "limes_mentions";

/// JSON key nested inside `messages.extra_json` for single-bubble group file/image/folder metadata.
pub const GROUP_FILE_EXTRA_KEY: &str = "limes_group_file";

/// Hard cap on per-file metadata entries embedded inside a single group folder `ChatMessage`.
pub const MAX_GROUP_FILE_ENTRIES: usize = 512;

/// Returns `true` for image extensions rendered inline as image bubbles in desktop/mobile UIs.
pub fn is_image_file_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".webp")
        || lower.ends_with(".gif")
        || lower.ends_with(".bmp")
}

/// Per-file metadata entry stored inside `GroupFileExtra.entries` for group folder transfers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupFileEntryMeta {
    pub transfer_id: String,
    pub file_name: String,
    #[serde(default)]
    pub rel_path: String,
    pub total_size: u64,
    pub chunk_size: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blake3_hash: Option<String>,
}

impl GroupFileEntryMeta {
    pub fn sanitized(mut self) -> Option<Self> {
        self.transfer_id = self.transfer_id.trim().to_string();
        self.file_name = self.file_name.trim().to_string();
        if self.transfer_id.is_empty() || self.file_name.is_empty() || self.chunk_size == 0 {
            return None;
        }
        self.chunk_size = self.chunk_size.clamp(1, MAX_CHUNK_SIZE);
        self.blake3_hash = self
            .blake3_hash
            .as_deref()
            .map(str::trim)
            .filter(|h| hex_to_id(h).is_ok())
            .map(|h| h.to_ascii_lowercase());
        Some(self)
    }
}

/// Structured group file/image/folder metadata persisted under `{"limes_group_file": ...}` in
/// `messages.extra_json` (zero wire change to `FileOffer` or SQLite schema).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupFileExtra {
    pub transfer_id: String,
    pub file_name: String,
    #[serde(default)]
    pub rel_path: String,
    pub total_size: u64,
    pub chunk_size: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blake3_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entries: Vec<GroupFileEntryMeta>,
}

impl GroupFileExtra {
    pub fn sanitized(mut self) -> Option<Self> {
        self.transfer_id = self.transfer_id.trim().to_string();
        self.file_name = self.file_name.trim().to_string();
        if self.transfer_id.is_empty() || self.file_name.is_empty() || self.chunk_size == 0 {
            return None;
        }
        self.chunk_size = self.chunk_size.clamp(1, MAX_CHUNK_SIZE);
        self.blake3_hash = self
            .blake3_hash
            .as_deref()
            .map(str::trim)
            .filter(|h| hex_to_id(h).is_ok())
            .map(|h| h.to_ascii_lowercase());
        self.entries = self
            .entries
            .into_iter()
            .filter_map(GroupFileEntryMeta::sanitized)
            .take(MAX_GROUP_FILE_ENTRIES)
            .collect();
        Some(self)
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(raw).ok()?;
        let nested = value.get(GROUP_FILE_EXTRA_KEY)?;
        let parsed: Self = serde_json::from_value(nested.clone()).ok()?;
        parsed.sanitized()
    }

    pub fn without_entries(&self) -> Self {
        Self {
            transfer_id: self.transfer_id.clone(),
            file_name: self.file_name.clone(),
            rel_path: self.rel_path.clone(),
            total_size: self.total_size,
            chunk_size: self.chunk_size,
            blake3_hash: self.blake3_hash.clone(),
            entries: Vec::new(),
        }
    }

    pub fn all_entries(&self) -> Vec<GroupFileEntryMeta> {
        if !self.entries.is_empty() {
            return self.entries.clone();
        }
        vec![GroupFileEntryMeta {
            transfer_id: self.transfer_id.clone(),
            file_name: self.file_name.clone(),
            rel_path: self.rel_path.clone(),
            total_size: self.total_size,
            chunk_size: self.chunk_size,
            blake3_hash: self.blake3_hash.clone(),
        }]
    }

    pub fn merge_into_extra_json(existing: Option<String>, extra: &Self) -> Option<String> {
        let clean = extra.clone().sanitized()?;
        let extra_val = serde_json::to_value(&clean).ok()?;
        match existing {
            None => {
                let mut map = serde_json::Map::with_capacity(1);
                map.insert(GROUP_FILE_EXTRA_KEY.to_string(), extra_val);
                serde_json::to_string(&serde_json::Value::Object(map)).ok()
            }
            Some(raw) => match serde_json::from_str::<serde_json::Value>(&raw) {
                Ok(serde_json::Value::Object(mut map)) => {
                    map.insert(GROUP_FILE_EXTRA_KEY.to_string(), extra_val);
                    serde_json::to_string(&serde_json::Value::Object(map)).ok()
                }
                _ => Some(raw),
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct GroupFileWireEnvelope {
    pub limes_kind: String,
    pub content: String,
    pub limes_group_file: GroupFileExtra,
}

pub(crate) async fn is_sender_member_of_group_in_storage(
    storage: &Storage,
    group_id: &str,
    sender_uid_hex: &str,
) -> bool {
    let Ok(members) = storage.list_group_members(group_id.to_string()).await else {
        return false;
    };
    members
        .iter()
        .any(|m| m.user_id.eq_ignore_ascii_case(sender_uid_hex))
}

pub(crate) async fn is_sender_member_of_group(
    state: &Arc<SharedCoreState>,
    group_id: &str,
    sender_uid_hex: &str,
) -> bool {
    is_sender_member_of_group_in_storage(&state.storage, group_id, sender_uid_hex).await
}

pub(crate) async fn ensure_group_file_pending_transfers_in_storage(
    storage: &Storage,
    msg: &MessageRecord,
) {
    if !msg.conv_id.starts_with("grp:") {
        return;
    }
    let Some(group_file) = msg.extra_json.as_deref().and_then(GroupFileExtra::parse) else {
        return;
    };
    for entry in group_file.all_entries() {
        let rec = FileTransferRecord {
            transfer_id: entry.transfer_id,
            msg_id: msg.msg_id.clone(),
            direction: TransferDirection::Recv,
            peer_did: msg.sender_did.clone(),
            file_name: entry.file_name,
            rel_path: entry.rel_path,
            total_size: entry.total_size,
            chunk_size: entry.chunk_size.clamp(1, MAX_CHUNK_SIZE),
            blake3_hash: entry.blake3_hash,
            local_path: String::new(),
            chunk_bitmap: Vec::new(),
            transferred: 0,
            state: lm_storage::TransferState::PendingManual,
            updated_at: msg.created_at,
            has_remote_copy: false,
        };
        if let Err(err) = storage.insert_file_transfer_if_absent(rec).await {
            debug!(%err, msg_id = %msg.msg_id, "failed inserting PendingManual group file card");
        }
    }
}

pub(crate) async fn ensure_group_file_pending_transfers(
    state: &Arc<SharedCoreState>,
    msg: &MessageRecord,
) {
    ensure_group_file_pending_transfers_in_storage(&state.storage, msg).await;
}

/// Backward-compatible structured `@` mention payload nested under `{"limes_mentions": ...}` in
/// `messages.extra_json`. Coexists safely with sticker / ack / poll / raffle JSON objects.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MentionsExtra {
    #[serde(default)]
    pub user_ids: Vec<String>,
    #[serde(default)]
    pub all: bool,
}

impl MentionsExtra {
    /// Filters invalid (`[0u8; 32]`) and self (`sender_uid`) IDs, deduplicates while preserving
    /// order, and caps the result at [`MAX_MENTIONS`].
    pub fn sanitize_wire_uids(mentions: &[UserId], sender_uid: &UserId) -> Vec<UserId> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for &uid in mentions {
            if uid == [0u8; 32] || uid == *sender_uid {
                continue;
            }
            if seen.insert(uid) {
                out.push(uid);
                if out.len() >= MAX_MENTIONS {
                    break;
                }
            }
        }
        out
    }

    /// Constructs a sanitized [`MentionsExtra`] from wire fields, or `None` if empty.
    pub fn from_wire(mentions: &[UserId], mention_all: bool, sender_uid: &UserId) -> Option<Self> {
        let sanitized = Self::sanitize_wire_uids(mentions, sender_uid);
        if sanitized.is_empty() && !mention_all {
            return None;
        }
        Some(Self {
            user_ids: sanitized.iter().map(id_to_hex).collect(),
            all: mention_all,
        })
    }

    /// Parses and sanitizes `limes_mentions` from a message's `extra_json` string.
    pub fn parse(raw: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(raw).ok()?;
        let nested = value.get(MENTIONS_EXTRA_KEY)?;
        let parsed: Self = serde_json::from_value(nested.clone()).ok()?;
        let mut user_ids = Vec::new();
        let mut seen = HashSet::new();
        for raw_hex in parsed.user_ids {
            if let Ok(uid) = hex_to_id(raw_hex.trim())
                && uid != [0u8; 32]
                && seen.insert(uid)
            {
                user_ids.push(id_to_hex(&uid));
                if user_ids.len() >= MAX_MENTIONS {
                    break;
                }
            }
        }
        if user_ids.is_empty() && !parsed.all {
            None
        } else {
            Some(Self {
                user_ids,
                all: parsed.all,
            })
        }
    }

    /// Decodes `limes_mentions` back into wire `(Vec<UserId>, bool)`.
    pub fn parse_wire(raw: &str) -> (Vec<UserId>, bool) {
        let Some(parsed) = Self::parse(raw) else {
            return (Vec::new(), false);
        };
        let uids = parsed
            .user_ids
            .iter()
            .filter_map(|hex| hex_to_id(hex).ok())
            .collect();
        (uids, parsed.all)
    }

    /// Safely inserts or merges `limes_mentions` into an optional `extra_json` object without
    /// disturbing existing sticker / ack / poll / raffle fields.
    ///
    /// Returns `existing` unchanged if there are no valid mentions and `!mention_all`, or if an
    /// existing non-object string is present.
    pub fn merge_into_extra_json(
        existing: Option<String>,
        mentions: &[UserId],
        mention_all: bool,
        sender_uid: &UserId,
    ) -> Option<String> {
        let Some(extra) = Self::from_wire(mentions, mention_all, sender_uid) else {
            return existing;
        };
        let Ok(extra_val) = serde_json::to_value(&extra) else {
            return existing;
        };
        match existing {
            None => {
                let mut map = serde_json::Map::with_capacity(1);
                map.insert(MENTIONS_EXTRA_KEY.to_string(), extra_val);
                serde_json::to_string(&serde_json::Value::Object(map)).ok()
            }
            Some(raw) => match serde_json::from_str::<serde_json::Value>(&raw) {
                Ok(serde_json::Value::Object(mut map)) => {
                    map.insert(MENTIONS_EXTRA_KEY.to_string(), extra_val);
                    serde_json::to_string(&serde_json::Value::Object(map)).ok()
                }
                _ => Some(raw),
            },
        }
    }

    /// Evaluates whether a message targets `local_uid_hex` directly (`Some("me")`) or via
    /// `@所有人` (`Some("all")`). Direct `@me` takes precedence over `@所有人`; self-sent
    /// messages never trigger a mention badge/override for their own sender.
    pub fn mention_kind_for(
        extra_json: Option<&str>,
        local_uid_hex: &str,
        sender_uid_hex: &str,
    ) -> Option<&'static str> {
        if sender_uid_hex.eq_ignore_ascii_case(local_uid_hex) {
            return None;
        }
        let extra = extra_json.and_then(Self::parse)?;
        if extra
            .user_ids
            .iter()
            .any(|uid| uid.eq_ignore_ascii_case(local_uid_hex))
        {
            Some("me")
        } else if extra.all {
            Some("all")
        } else {
            None
        }
    }
}

/// Structured JSON metadata persisted in `messages.extra_json` for custom sticker messages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StickerExtra {
    pub kind: String,
    pub cas_hash: String,
    pub mime_type: String,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub name: String,
}

impl StickerExtra {
    pub fn parse(raw: &str) -> Option<Self> {
        let parsed: Self = serde_json::from_str(raw).ok()?;
        if parsed.kind == "sticker" && !parsed.cas_hash.is_empty() {
            Some(parsed)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct StickerWireEnvelope {
    pub limes_kind: String,
    pub cas_hash: String,
    pub mime_type: String,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub name: String,
    pub data_b64: String,
}

// ---------------------------------------------------------------------------
// Collaborative Micro-App Cards (Fix-5): Strong-Ack Notice & Poll / Jielong
// ---------------------------------------------------------------------------

/// Confirmation timestamp for a single recipient on a strong-ack notice card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AckEntry {
    pub acked_at: i64,
}

/// Structured JSON metadata persisted in `messages.extra_json` for strong-ack notification cards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AckNoticeExtra {
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default = "default_true")]
    pub require_ack: bool,
    #[serde(default)]
    pub acks: BTreeMap<String, AckEntry>,
}

const fn default_true() -> bool {
    true
}

impl AckNoticeExtra {
    pub fn parse(raw: &str) -> Option<Self> {
        let parsed: Self = serde_json::from_str(raw).ok()?;
        if parsed.kind == "ack_notice" {
            Some(parsed)
        } else {
            None
        }
    }
}

/// Mode for lightweight office Poll / Jielong collaborative cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PollMode {
    Single,
    Multi,
    Jielong,
}

/// Option definition inside a single- or multi-choice poll card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollOptionItem {
    pub id: String,
    pub label: String,
}

/// Per-user vote record stored in `PollCardExtra.votes` (LWW by `updated_at`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollVoteEntry {
    pub option_ids: Vec<String>,
    pub updated_at: i64,
}

/// Per-user jielong submission stored in `PollCardExtra.entries` (LWW by `updated_at`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JielongEntry {
    pub text: String,
    pub updated_at: i64,
}

/// Structured JSON metadata persisted in `messages.extra_json` for Poll / Jielong cards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollCardExtra {
    pub kind: String,
    pub mode: PollMode,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub options: Vec<PollOptionItem>,
    #[serde(default)]
    pub closed: bool,
    #[serde(default)]
    pub closed_at: i64,
    #[serde(default)]
    pub votes: BTreeMap<String, PollVoteEntry>,
    #[serde(default)]
    pub entries: BTreeMap<String, JielongEntry>,
}

impl PollCardExtra {
    pub fn parse(raw: &str) -> Option<Self> {
        let parsed: Self = serde_json::from_str(raw).ok()?;
        if parsed.kind == "poll" && !parsed.title.trim().is_empty() {
            Some(parsed)
        } else {
            None
        }
    }
}

/// Wire JSON envelope carried inside `ChatMessage.content` (`MessageKind::Text`) for Fix-5 cards.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "limes_kind", rename_all = "snake_case")]
pub(crate) enum CardWireEnvelope {
    AckNotice {
        #[serde(default)]
        title: String,
        body: String,
        #[serde(default)]
        acks: BTreeMap<String, AckEntry>,
    },
    Poll {
        mode: PollMode,
        title: String,
        #[serde(default)]
        description: String,
        #[serde(default)]
        options: Vec<PollOptionItem>,
        #[serde(default)]
        closed: bool,
        #[serde(default)]
        closed_at: i64,
        #[serde(default)]
        votes: BTreeMap<String, PollVoteEntry>,
        #[serde(default)]
        entries: BTreeMap<String, JielongEntry>,
    },
    Raffle(Box<RaffleCardExtra>),
}

/// Applies a single `CardActionKind` onto a card message's `extra_json` using deterministic LWW
/// conflict resolution. Returns `Ok(Some(updated_json))` if the state changed, or `Ok(None)` if
/// the incoming update was older or a no-op.
pub(crate) fn merge_card_action_into_extra(
    extra_json: &str,
    msg_sender_uid: &str,
    actor_uid_hex: &str,
    action: &CardActionKind,
    updated_at: i64,
) -> Result<Option<String>, CoreError> {
    if let Some(mut ack) = AckNoticeExtra::parse(extra_json) {
        match action {
            CardActionKind::AckConfirm => {
                if let Some(prev) = ack.acks.get(actor_uid_hex)
                    && prev.acked_at >= updated_at
                {
                    return Ok(None);
                }
                ack.acks.insert(
                    actor_uid_hex.to_string(),
                    AckEntry {
                        acked_at: updated_at,
                    },
                );
                let serialized = serde_json::to_string(&ack)
                    .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
                return Ok(Some(serialized));
            }
            _ => {
                return Err(CoreError::InvalidArgument(
                    "action does not match ack_notice card".to_string(),
                ));
            }
        }
    }

    if let Some(mut poll) = PollCardExtra::parse(extra_json) {
        match action {
            CardActionKind::PollClose => {
                if actor_uid_hex != msg_sender_uid {
                    return Err(CoreError::InvalidArgument(
                        "only the card author can close a poll or jielong".to_string(),
                    ));
                }
                if poll.closed && poll.closed_at >= updated_at {
                    return Ok(None);
                }
                poll.closed = true;
                poll.closed_at = updated_at.max(poll.closed_at);
                let serialized = serde_json::to_string(&poll)
                    .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
                return Ok(Some(serialized));
            }
            CardActionKind::PollVote { option_ids } => {
                if poll.mode == PollMode::Jielong {
                    return Err(CoreError::InvalidArgument(
                        "jielong cards accept text entries rather than option votes".to_string(),
                    ));
                }
                if poll.closed {
                    return Err(CoreError::InvalidArgument(
                        "poll has already been closed".to_string(),
                    ));
                }
                if let Some(prev) = poll.votes.get(actor_uid_hex)
                    && prev.updated_at > updated_at
                {
                    return Ok(None);
                }
                let valid_ids: HashSet<&str> = poll.options.iter().map(|o| o.id.as_str()).collect();
                let mut deduped = Vec::new();
                for opt in option_ids {
                    if valid_ids.contains(opt.as_str()) && !deduped.contains(opt) {
                        deduped.push(opt.clone());
                    }
                }
                if poll.mode == PollMode::Single && deduped.len() > 1 {
                    deduped.truncate(1);
                }
                if let Some(prev) = poll.votes.get(actor_uid_hex)
                    && prev.updated_at == updated_at
                    && prev.option_ids == deduped
                {
                    return Ok(None);
                }
                poll.votes.insert(
                    actor_uid_hex.to_string(),
                    PollVoteEntry {
                        option_ids: deduped,
                        updated_at,
                    },
                );
                let serialized = serde_json::to_string(&poll)
                    .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
                return Ok(Some(serialized));
            }
            CardActionKind::JielongSubmit { text } => {
                if poll.mode != PollMode::Jielong {
                    return Err(CoreError::InvalidArgument(
                        "only jielong cards accept jielong text submissions".to_string(),
                    ));
                }
                if poll.closed {
                    return Err(CoreError::InvalidArgument(
                        "jielong has already been closed".to_string(),
                    ));
                }
                let clean: String = text.trim().chars().take(MAX_CARD_TEXT_CHARS).collect();
                if let Some(prev) = poll.entries.get(actor_uid_hex)
                    && (prev.updated_at > updated_at
                        || (prev.updated_at == updated_at && prev.text == clean))
                {
                    return Ok(None);
                }
                poll.entries.insert(
                    actor_uid_hex.to_string(),
                    JielongEntry {
                        text: clean,
                        updated_at,
                    },
                );
                let serialized = serde_json::to_string(&poll)
                    .map_err(|e| CoreError::InvalidArgument(e.to_string()))?;
                return Ok(Some(serialized));
            }
            CardActionKind::AckConfirm => {
                return Err(CoreError::InvalidArgument(
                    "ack action is not valid on poll/jielong card".to_string(),
                ));
            }
        }
    }

    Err(CoreError::InvalidArgument(
        "target message is not an interactive card".to_string(),
    ))
}

/// Merges two serialized card `extra_json` payloads using per-user LWW timestamps (for `SyncBatch`).
pub(crate) fn merge_card_extra_states(local_extra: &str, remote_extra: &str) -> Option<String> {
    if let (Some(mut local), Some(remote)) = (
        AckNoticeExtra::parse(local_extra),
        AckNoticeExtra::parse(remote_extra),
    ) {
        let mut changed = false;
        for (uid, entry) in remote.acks {
            let replace = local
                .acks
                .get(&uid)
                .is_none_or(|prev| entry.acked_at > prev.acked_at);
            if replace {
                local.acks.insert(uid, entry);
                changed = true;
            }
        }
        if changed {
            return serde_json::to_string(&local).ok();
        }
        return None;
    }

    if let (Some(mut local), Some(remote)) = (
        PollCardExtra::parse(local_extra),
        PollCardExtra::parse(remote_extra),
    ) {
        let mut changed = false;
        if remote.closed && (!local.closed || remote.closed_at > local.closed_at) {
            local.closed = true;
            local.closed_at = remote.closed_at.max(local.closed_at);
            changed = true;
        }
        for (uid, vote) in remote.votes {
            let replace = local
                .votes
                .get(&uid)
                .is_none_or(|prev| vote.updated_at > prev.updated_at);
            if replace {
                local.votes.insert(uid, vote);
                changed = true;
            }
        }
        for (uid, entry) in remote.entries {
            let replace = local
                .entries
                .get(&uid)
                .is_none_or(|prev| entry.updated_at > prev.updated_at);
            if replace {
                local.entries.insert(uid, entry);
                changed = true;
            }
        }
        if changed {
            return serde_json::to_string(&local).ok();
        }
    }

    None
}

/// Extracts all collaborative card actions updated at `>= since_ts` from a stored message for
/// incremental `SyncBatch.card_actions` catch-up.
pub(crate) fn extract_card_actions_since(msg: &MessageRecord, since_ts: i64) -> Vec<CardAction> {
    let Some(raw) = msg.extra_json.as_deref() else {
        return Vec::new();
    };
    let mut out = Vec::new();

    if let Some(ack) = AckNoticeExtra::parse(raw) {
        for (uid_hex, entry) in ack.acks {
            if entry.acked_at >= since_ts
                && let Ok(user_id) = hex_to_id(&uid_hex)
            {
                out.push(CardAction {
                    msg_id: msg.msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    user_id,
                    action: CardActionKind::AckConfirm,
                    updated_at_ms: entry.acked_at.max(0) as u64,
                });
            }
        }
        return out;
    }

    if let Some(poll) = PollCardExtra::parse(raw) {
        for (uid_hex, vote) in poll.votes {
            if vote.updated_at >= since_ts
                && let Ok(user_id) = hex_to_id(&uid_hex)
            {
                out.push(CardAction {
                    msg_id: msg.msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    user_id,
                    action: CardActionKind::PollVote {
                        option_ids: vote.option_ids,
                    },
                    updated_at_ms: vote.updated_at.max(0) as u64,
                });
            }
        }
        for (uid_hex, entry) in poll.entries {
            if entry.updated_at >= since_ts
                && let Ok(user_id) = hex_to_id(&uid_hex)
            {
                out.push(CardAction {
                    msg_id: msg.msg_id.clone(),
                    conv_id: msg.conv_id.clone(),
                    user_id,
                    action: CardActionKind::JielongSubmit { text: entry.text },
                    updated_at_ms: entry.updated_at.max(0) as u64,
                });
            }
        }
        if poll.closed
            && poll.closed_at >= since_ts
            && let Ok(author_uid) = hex_to_id(&msg.sender_uid)
        {
            out.push(CardAction {
                msg_id: msg.msg_id.clone(),
                conv_id: msg.conv_id.clone(),
                user_id: author_uid,
                action: CardActionKind::PollClose,
                updated_at_ms: poll.closed_at.max(0) as u64,
            });
        }
    }

    out
}

pub(crate) fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let (chunks, remainder) = input.as_chunks::<3>();
    for chunk in chunks {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(chunk[1]) << 8) | u32::from(chunk[2]);
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3F) as usize] as char);
        out.push(TABLE[(n & 0x3F) as usize] as char);
    }
    match remainder {
        [a] => {
            let n = u32::from(*a) << 16;
            out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
            out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
            out.push('=');
            out.push('=');
        }
        [a, b] => {
            let n = (u32::from(*a) << 16) | (u32::from(*b) << 8);
            out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
            out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
            out.push(TABLE[((n >> 6) & 0x3F) as usize] as char);
            out.push('=');
        }
        _ => {}
    }
    out
}

pub(crate) fn decode_base64(input: &str) -> Option<Vec<u8>> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let bytes = input.as_bytes();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    for quad in bytes.as_chunks::<4>().0 {
        let a = val(quad[0])?;
        let b = val(quad[1])?;
        out.push((a << 2) | (b >> 4));
        if quad[2] != b'=' {
            let c = val(quad[2])?;
            out.push((b << 4) | (c >> 2));
            if quad[3] != b'=' {
                let d = val(quad[3])?;
                out.push((c << 6) | d);
            }
        } else if quad[3] != b'=' {
            return None;
        }
    }
    Some(out)
}

pub fn device_type_to_kind(dt: DeviceType) -> DeviceKind {
    match dt {
        DeviceType::Desktop => DeviceKind::Desktop,
        DeviceType::Android => DeviceKind::Android,
    }
}

pub fn msg_kind_to_type(kind: MessageKind) -> MessageType {
    match kind {
        MessageKind::Text => MessageType::Text,
        MessageKind::Image => MessageType::Image,
        MessageKind::File => MessageType::File,
        MessageKind::Folder => MessageType::Folder,
        MessageKind::System => MessageType::System,
    }
}

pub fn msg_type_to_kind(mt: MessageType) -> MessageKind {
    match mt {
        MessageType::Text => MessageKind::Text,
        MessageType::Image => MessageKind::Image,
        MessageType::File => MessageKind::File,
        MessageType::Folder => MessageKind::Folder,
        MessageType::System => MessageKind::System,
    }
}

/// Detects common image MIME types from raw magic bytes (used for avatar CAS storage).
pub fn detect_avatar_mime(bytes: &[u8]) -> &'static str {
    detect_strict_image_mime(bytes).unwrap_or("image/png")
}

/// Strictly checks image magic bytes (PNG, WebP, JPEG, GIF) without falling back to a default MIME.
pub fn detect_strict_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else {
        None
    }
}

/// Returns `true` for empty or internal reserved transfer message IDs that must never be
/// synchronized across same-account devices as user file cards.
pub(crate) fn is_system_transfer_msg_id(msg_id: &str) -> bool {
    let trimmed = msg_id.trim();
    trimmed.is_empty()
        || trimmed.starts_with("__limes_update__:")
        || trimmed.starts_with("__limes_share__:")
}

/// Builds a validated [`FileTransferMetaItem`] from a persisted message + transfer pair,
/// healing `lm-net`'s `sender_uid == sender_did` placeholder when the sender's `UserId` can be
/// resolved from runtime routing state or the local `devices` table.
pub(crate) async fn build_file_transfer_meta_item(
    state: &Arc<SharedCoreState>,
    msg: &MessageRecord,
    ft: &FileTransferRecord,
    fallback_peer_did: Option<DeviceId>,
) -> Option<FileTransferMetaItem> {
    if is_system_transfer_msg_id(&ft.msg_id) || ft.transfer_id.trim().is_empty() {
        return None;
    }

    let local_uid = state.local_user_id();
    let local_did = state.local_device_id();
    let raw_sender_did = hex_to_id(&msg.sender_did).ok().or(fallback_peer_did);

    let (conv_id, sender_uid, sender_did) = if msg.sender_uid.eq_ignore_ascii_case(&msg.sender_did)
    {
        let resolved_uid = if let Some(did) = raw_sender_did {
            match state.user_for_device(&did) {
                Some(uid) => Some(uid),
                None => state
                    .storage
                    .get_device(id_to_hex(&did))
                    .await
                    .ok()
                    .flatten()
                    .and_then(|d| hex_to_id(&d.user_id).ok()),
            }
        } else {
            None
        };
        if let (Some(uid), Some(did)) = (resolved_uid, raw_sender_did) {
            let placeholder_conv = format!("dm:{}", msg.sender_did);
            let conv = if msg.conv_id.eq_ignore_ascii_case(&placeholder_conv) {
                if uid == local_uid {
                    SELF_CONV_ID.to_string()
                } else {
                    dm_conv_id(&uid)
                }
            } else {
                msg.conv_id.clone()
            };
            (conv, uid, did)
        } else {
            let uid = hex_to_id(&msg.sender_uid).ok()?;
            (
                msg.conv_id.clone(),
                uid,
                raw_sender_did.unwrap_or(local_did),
            )
        }
    } else {
        let uid = hex_to_id(&msg.sender_uid).ok()?;
        (
            msg.conv_id.clone(),
            uid,
            raw_sender_did.unwrap_or(local_did),
        )
    };

    let origin_peer_did = match ft.direction {
        TransferDirection::Send => local_did,
        TransferDirection::Recv => hex_to_id(&ft.peer_did)
            .ok()
            .or(fallback_peer_did)
            .unwrap_or(sender_did),
    };

    let blake3_hash = ft.blake3_hash.as_deref().and_then(|h| hex_to_id(h).ok());
    let chunk_size = ft.chunk_size.clamp(1, MAX_CHUNK_SIZE);
    let created_at_ms = msg.created_at.max(0) as u64;

    let item = FileTransferMetaItem {
        transfer_id: ft.transfer_id.clone(),
        msg_id: ft.msg_id.clone(),
        conv_id,
        sender_uid,
        sender_did,
        origin_peer_did,
        file_name: ft.file_name.clone(),
        rel_path: ft.rel_path.clone(),
        total_size: ft.total_size,
        chunk_size,
        blake3_hash,
        created_at_ms,
    };
    item.validate().ok()?;
    Some(item)
}

/// Pushes chunked `FileTransferMetaSync` batches to a single own device gated by
/// `CAP_MULTI_DEVICE_FILE_PULL`.
pub(crate) async fn push_file_transfer_meta_to_device(
    state: Arc<SharedCoreState>,
    target_did: DeviceId,
    items: Vec<FileTransferMetaItem>,
) {
    if items.is_empty() || target_did == state.local_device_id() {
        return;
    }
    let Ok(net) = state.net() else {
        return;
    };
    for chunk in items.chunks(MAX_FILE_TRANSFER_META_ITEMS) {
        let sync = FileTransferMetaSync {
            items: chunk.to_vec(),
        };
        if let Err(err) = sync.validate() {
            tracing::warn!(%err, "skipping invalid outbound FileTransferMetaSync batch");
            continue;
        }
        if let Err(err) = net
            .send_control_frame_to_peer_if_capable(
                target_did,
                CAP_MULTI_DEVICE_FILE_PULL,
                ControlFrame::FileTransferMetaSync(sync),
                false,
            )
            .await
        {
            debug!(
                target_did = %id_to_hex(&target_did),
                %err,
                "failed pushing FileTransferMetaSync to own device"
            );
        }
    }
}

/// Broadcasts chunked `FileTransferMetaSync` batches to all other online devices belonging to
/// our own `UserId` that advertise `CAP_MULTI_DEVICE_FILE_PULL`.
pub(crate) async fn push_file_transfer_meta_to_own_devices(
    state: Arc<SharedCoreState>,
    items: Vec<FileTransferMetaItem>,
) {
    push_file_transfer_meta_to_own_devices_except(state, items, None).await;
}

/// Same as [`push_file_transfer_meta_to_own_devices`], optionally skipping `exclude_did` (e.g.
/// when Stream `0x02` is being pushed directly to the primary device so it never receives a
/// duplicate premature metadata card).
pub(crate) async fn push_file_transfer_meta_to_own_devices_except(
    state: Arc<SharedCoreState>,
    items: Vec<FileTransferMetaItem>,
    exclude_did: Option<DeviceId>,
) {
    if items.is_empty() {
        return;
    }
    let targets: Vec<DeviceId> = state
        .own_other_online_devices()
        .into_iter()
        .filter(|did| exclude_did != Some(*did))
        .collect();
    if targets.is_empty() {
        return;
    }
    let Ok(net) = state.net() else {
        return;
    };
    for chunk in items.chunks(MAX_FILE_TRANSFER_META_ITEMS) {
        let sync = FileTransferMetaSync {
            items: chunk.to_vec(),
        };
        if let Err(err) = sync.validate() {
            tracing::warn!(%err, "skipping invalid outbound FileTransferMetaSync batch");
            continue;
        }
        for target_did in &targets {
            if let Err(err) = net
                .send_control_frame_to_peer_if_capable(
                    *target_did,
                    CAP_MULTI_DEVICE_FILE_PULL,
                    ControlFrame::FileTransferMetaSync(sync.clone()),
                    false,
                )
                .await
            {
                debug!(
                    target_did = %id_to_hex(target_did),
                    %err,
                    "failed broadcasting FileTransferMetaSync to own device"
                );
            }
        }
    }
}

/// Normalizes a [`MultiDeviceFileSettingsConfig`]: lowercases valid hex IDs, skips invalid or
/// revoked devices, and caps `per_device_auto_receive` at `MAX_MULTI_DEVICE_POLICY_ENTRIES` (64).
pub(crate) fn normalize_multi_device_policy(
    raw: &MultiDeviceFileSettingsConfig,
    local_uid: &UserId,
    is_revoked: impl Fn(&UserId, &DeviceId) -> bool,
) -> MultiDeviceFileSettingsConfig {
    let primary_device_id = raw
        .primary_device_id
        .as_deref()
        .and_then(|s| hex_to_id(s.trim()).ok())
        .filter(|did| !is_revoked(local_uid, did))
        .map(|did| id_to_hex(&did));

    let mut per_device_auto_receive: BTreeMap<String, bool> = BTreeMap::new();
    for (k, v) in &raw.per_device_auto_receive {
        if let Ok(did) = hex_to_id(k.trim())
            && !is_revoked(local_uid, &did)
        {
            let canon = id_to_hex(&did);
            if per_device_auto_receive.len() < MAX_MULTI_DEVICE_POLICY_ENTRIES
                || per_device_auto_receive.contains_key(&canon)
            {
                per_device_auto_receive.insert(canon, *v);
            }
        }
    }

    MultiDeviceFileSettingsConfig {
        mode: raw.mode,
        primary_device_id,
        per_device_auto_receive,
        updated_at_ms: raw.updated_at_ms,
    }
}

/// Converts persisted policy config into a validated wire [`MultiDeviceFilePolicySync`] frame,
/// normalizing keys to lowercase hex, skipping invalid/revoked devices, and capping at 64 entries.
pub(crate) fn policy_config_to_wire(
    cfg: &MultiDeviceFileSettingsConfig,
    local_uid: &UserId,
    is_revoked: impl Fn(&UserId, &DeviceId) -> bool,
) -> MultiDeviceFilePolicySync {
    let norm = normalize_multi_device_policy(cfg, local_uid, &is_revoked);
    let primary_device_id = norm
        .primary_device_id
        .as_deref()
        .and_then(|s| hex_to_id(s).ok());
    let per_device_auto_receive: Vec<(DeviceId, bool)> = norm
        .per_device_auto_receive
        .iter()
        .filter_map(|(k, v)| hex_to_id(k).ok().map(|did| (did, *v)))
        .take(MAX_MULTI_DEVICE_POLICY_ENTRIES)
        .collect();
    MultiDeviceFilePolicySync {
        mode: norm.mode,
        primary_device_id,
        per_device_auto_receive,
        updated_at_ms: norm.updated_at_ms,
    }
}

/// Converts a wire [`MultiDeviceFilePolicySync`] frame into normalized storage config, skipping
/// revoked devices and capping entries at `MAX_MULTI_DEVICE_POLICY_ENTRIES` (64).
pub(crate) fn policy_wire_to_config(
    wire: &MultiDeviceFilePolicySync,
    local_uid: &UserId,
    is_revoked: impl Fn(&UserId, &DeviceId) -> bool,
) -> MultiDeviceFileSettingsConfig {
    let primary_device_id = wire
        .primary_device_id
        .filter(|did| !is_revoked(local_uid, did))
        .map(|did| id_to_hex(&did));
    let mut per_device_auto_receive: BTreeMap<String, bool> = BTreeMap::new();
    for (did, enabled) in &wire.per_device_auto_receive {
        if !is_revoked(local_uid, did) {
            let canon = id_to_hex(did);
            if per_device_auto_receive.len() < MAX_MULTI_DEVICE_POLICY_ENTRIES
                || per_device_auto_receive.contains_key(&canon)
            {
                per_device_auto_receive.insert(canon, *enabled);
            }
        }
    }
    MultiDeviceFileSettingsConfig {
        mode: wire.mode,
        primary_device_id,
        per_device_auto_receive,
        updated_at_ms: wire.updated_at_ms,
    }
}

/// Deterministic total-order tie-break key for equal-`updated_at_ms` LWW policy conflicts.
pub(crate) fn policy_tie_key(
    cfg: &MultiDeviceFileSettingsConfig,
) -> (u8, Option<String>, Vec<(String, bool)>) {
    let mode_rank = match cfg.mode {
        MultiDeviceFileMode::PrimaryDevice => 0u8,
        MultiDeviceFileMode::AskAll => 1u8,
    };
    let primary = cfg
        .primary_device_id
        .as_deref()
        .map(|s| s.to_ascii_lowercase());
    let mut rules: BTreeMap<String, bool> = BTreeMap::new();
    for (k, v) in &cfg.per_device_auto_receive {
        rules.insert(k.to_ascii_lowercase(), *v);
    }
    (mode_rank, primary, rules.into_iter().collect())
}

/// Evaluates whether `device_id` is allowed to auto-receive in `PrimaryDevice` mode.
/// Primary defaults to `true`; secondary defaults to `false`; explicit overrides win.
pub(crate) fn is_device_auto_receive_enabled(
    policy: &MultiDeviceFileSettingsConfig,
    device_id: &DeviceId,
    is_primary: bool,
) -> bool {
    let did_hex = id_to_hex(device_id);
    for (k, enabled) in &policy.per_device_auto_receive {
        if k.trim().eq_ignore_ascii_case(&did_hex) {
            return *enabled;
        }
    }
    is_primary
}

/// Pushes a [`FileTransferClaimSync`] frame to all other online same-account devices capable of
/// `CAP_MULTI_DEVICE_FILE_POLICY`.
pub(crate) async fn push_file_transfer_claim_to_own_devices(
    state: Arc<SharedCoreState>,
    claim: FileTransferClaimSync,
) {
    if let Err(err) = claim.validate() {
        tracing::warn!(%err, "skipping invalid outbound FileTransferClaimSync frame");
        return;
    }
    let targets = state.own_other_online_devices();
    if targets.is_empty() {
        return;
    }
    let Ok(net) = state.net() else {
        return;
    };
    for target_did in targets {
        if let Err(err) = net
            .send_control_frame_to_peer_if_capable(
                target_did,
                CAP_MULTI_DEVICE_FILE_POLICY,
                ControlFrame::FileTransferClaimSync(claim.clone()),
                false,
            )
            .await
        {
            debug!(
                target_did = %id_to_hex(&target_did),
                %err,
                "failed broadcasting FileTransferClaimSync to own device"
            );
        }
    }
}

/// Sends our current normalized [`MultiDeviceFilePolicySync`] to a single own device.
pub(crate) async fn push_multi_device_file_policy_to_device(
    state: Arc<SharedCoreState>,
    target_did: DeviceId,
) {
    if target_did == state.local_device_id() {
        return;
    }
    let local_uid = state.local_user_id();
    let policy = state.get_multi_device_file_policy();
    let wire = policy_config_to_wire(&policy, &local_uid, |u, d| {
        state.is_device_revoked_for_user(u, d)
    });
    if let Err(err) = wire.validate() {
        tracing::warn!(%err, "skipping invalid outbound MultiDeviceFilePolicySync");
        return;
    }
    let Ok(net) = state.net() else {
        return;
    };
    if let Err(err) = net
        .send_control_frame_to_peer_if_capable(
            target_did,
            CAP_MULTI_DEVICE_FILE_POLICY,
            ControlFrame::MultiDeviceFilePolicySync(wire),
            false,
        )
        .await
    {
        debug!(
            target_did = %id_to_hex(&target_did),
            %err,
            "failed pushing MultiDeviceFilePolicySync to own device"
        );
    }
}

/// Broadcasts our current normalized [`MultiDeviceFilePolicySync`] to all other online own devices.
pub(crate) async fn push_multi_device_file_policy_to_own_devices(state: Arc<SharedCoreState>) {
    let targets = state.own_other_online_devices();
    if targets.is_empty() {
        return;
    }
    let local_uid = state.local_user_id();
    let policy = state.get_multi_device_file_policy();
    let wire = policy_config_to_wire(&policy, &local_uid, |u, d| {
        state.is_device_revoked_for_user(u, d)
    });
    if let Err(err) = wire.validate() {
        tracing::warn!(%err, "skipping invalid outbound MultiDeviceFilePolicySync");
        return;
    }
    let Ok(net) = state.net() else {
        return;
    };
    for target_did in targets {
        if let Err(err) = net
            .send_control_frame_to_peer_if_capable(
                target_did,
                CAP_MULTI_DEVICE_FILE_POLICY,
                ControlFrame::MultiDeviceFilePolicySync(wire.clone()),
                false,
            )
            .await
        {
            debug!(
                target_did = %id_to_hex(&target_did),
                %err,
                "failed broadcasting MultiDeviceFilePolicySync to own device"
            );
        }
    }
}

#[cfg(test)]
mod multi_device_policy_tests {
    use super::*;

    #[test]
    fn policy_normalization_lowercases_skips_invalid_revoked_and_caps_at_64() {
        let local_uid: UserId = [0x01; 32];
        let revoked_did: DeviceId = [0xEE; 32];
        let valid_upper_did: DeviceId = [0xAB; 32];

        let mut map = BTreeMap::new();
        map.insert("not-a-hex-id".to_string(), true);
        map.insert(id_to_hex(&revoked_did).to_ascii_uppercase(), true);
        map.insert(id_to_hex(&valid_upper_did).to_ascii_uppercase(), true);
        for i in 0u8..80 {
            let mut did = [0u8; 32];
            did[0] = i;
            did[31] = 0x55;
            map.insert(id_to_hex(&did).to_ascii_uppercase(), i % 2 == 0);
        }

        let raw = MultiDeviceFileSettingsConfig {
            mode: MultiDeviceFileMode::AskAll,
            primary_device_id: Some(id_to_hex(&revoked_did).to_ascii_uppercase()),
            per_device_auto_receive: map,
            updated_at_ms: 42_000,
        };

        let wire = policy_config_to_wire(&raw, &local_uid, |_, d| *d == revoked_did);
        assert!(wire.validate().is_ok());
        assert_eq!(
            wire.primary_device_id, None,
            "revoked primary must be stripped"
        );
        assert_eq!(
            wire.per_device_auto_receive.len(),
            MAX_MULTI_DEVICE_POLICY_ENTRIES,
            "entries must be capped at 64"
        );
        assert!(
            !wire
                .per_device_auto_receive
                .iter()
                .any(|(d, _)| *d == revoked_did)
        );

        let roundtrip = policy_wire_to_config(&wire, &local_uid, |_, d| *d == revoked_did);
        assert!(roundtrip.per_device_auto_receive.len() <= MAX_MULTI_DEVICE_POLICY_ENTRIES);
        for key in roundtrip.per_device_auto_receive.keys() {
            assert_eq!(key, &key.to_ascii_lowercase(), "keys must be lowercase hex");
        }
    }

    #[test]
    fn mentions_extra_sanitizes_merges_and_preserves_cards() {
        let sender: UserId = [0x01; 32];
        let bob: UserId = [0x02; 32];
        let charlie: UserId = [0x03; 32];
        let zero: UserId = [0u8; 32];

        // Deduplicates, removes sender and zero UID, caps at 64.
        let mut raw_mentions = vec![sender, zero, bob, bob, charlie];
        for i in 10u8..90 {
            let mut u = [0u8; 32];
            u[0] = i;
            raw_mentions.push(u);
        }
        let sanitized = MentionsExtra::sanitize_wire_uids(&raw_mentions, &sender);
        assert_eq!(sanitized.len(), MAX_MENTIONS);
        assert!(!sanitized.contains(&sender));
        assert!(!sanitized.contains(&zero));
        assert_eq!(sanitized[0], bob);
        assert_eq!(sanitized[1], charlie);

        // Plain message with no mentions stays None.
        assert_eq!(
            MentionsExtra::merge_into_extra_json(None, &[], false, &sender),
            None
        );
        assert_eq!(
            MentionsExtra::merge_into_extra_json(None, &[sender, zero], false, &sender),
            None
        );

        // Merging into empty creates {"limes_mentions":{"user_ids":[...],"all":true}}.
        let merged = MentionsExtra::merge_into_extra_json(None, &[bob, charlie], true, &sender)
            .expect("merged json");
        let parsed = MentionsExtra::parse(&merged).expect("parse mentions");
        assert!(parsed.all);
        assert_eq!(parsed.user_ids, vec![id_to_hex(&bob), id_to_hex(&charlie)]);
        assert!(StickerExtra::parse(&merged).is_none());
        assert!(AckNoticeExtra::parse(&merged).is_none());
        assert!(PollCardExtra::parse(&merged).is_none());
        assert!(RaffleCardExtra::parse(&merged).is_none());

        // Priority: direct @me > @all, and sender never sees own mention alert.
        assert_eq!(
            MentionsExtra::mention_kind_for(Some(&merged), &id_to_hex(&bob), &id_to_hex(&sender)),
            Some("me")
        );
        let dave: UserId = [0x04; 32];
        assert_eq!(
            MentionsExtra::mention_kind_for(Some(&merged), &id_to_hex(&dave), &id_to_hex(&sender)),
            Some("all")
        );
        assert_eq!(
            MentionsExtra::mention_kind_for(
                Some(&merged),
                &id_to_hex(&sender),
                &id_to_hex(&sender)
            ),
            None
        );

        // Coexists safely with existing card JSON objects without breaking card parsers.
        let poll_json = serde_json::to_string(&PollCardExtra {
            kind: "poll".to_string(),
            mode: PollMode::Single,
            title: "评审时间".to_string(),
            description: String::new(),
            options: vec![PollOptionItem {
                id: "opt_1".to_string(),
                label: "上午".to_string(),
            }],
            closed: false,
            closed_at: 0,
            votes: BTreeMap::new(),
            entries: BTreeMap::new(),
        })
        .expect("serialize poll");
        let coexisting =
            MentionsExtra::merge_into_extra_json(Some(poll_json), &[bob], false, &sender)
                .expect("coexisting json");
        assert!(PollCardExtra::parse(&coexisting).is_some());
        let (wire_uids, wire_all) = MentionsExtra::parse_wire(&coexisting);
        assert_eq!(wire_uids, vec![bob]);
        assert!(!wire_all);

        // Non-object string is preserved untouched.
        assert_eq!(
            MentionsExtra::merge_into_extra_json(
                Some("legacy-text".to_string()),
                &[bob],
                false,
                &sender
            ),
            Some("legacy-text".to_string())
        );
    }
}
