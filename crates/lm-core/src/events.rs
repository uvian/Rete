//! Unified `CoreEvent` stream and strongly-typed operation reports emitted by [`crate::LimesCore`].

use std::path::PathBuf;

use lm_net::{Route, TransferProgress};
use lm_proto::{
    ClipboardPayload, DeviceId, DeviceType, FileRejectReason, NudgeAckStatus, PresenceStatus,
    ReleaseManifest, SyncScope, UserId,
};
use lm_storage::{GroupRecord, MessageRecord, MessageStatus, TransferDirection};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// Unified application-level event broadcast from `LimesCore` to desktop UI, Android FFI, and CLI.
#[derive(Debug, Clone)]
pub enum CoreEvent {
    PeerDiscovered {
        user_id: UserId,
        device_id: DeviceId,
        display_name: String,
        device_name: String,
        device_type: DeviceType,
        presence: PresenceStatus,
        route: Route,
    },
    PeerUpdated {
        user_id: UserId,
        device_id: DeviceId,
        display_name: String,
        presence: PresenceStatus,
        status_text: String,
        route: Route,
    },
    PeerOffline {
        user_id: UserId,
        device_id: DeviceId,
        display_name: String,
    },
    ContactRemoved {
        user_id: UserId,
        deleted_chat_history: bool,
    },
    PeerProfileUpdated {
        user_id: UserId,
        display_name: String,
        department: String,
        status_text: String,
        offline_notice: String,
        profile_version: u64,
    },
    /// Emitted when our own account profile changes (locally or synced from another own device).
    SelfProfileUpdated {
        display_name: String,
        department: String,
        avatar_hash: Option<String>,
        status_text: String,
        offline_notice: String,
        profile_version: u64,
        updated_at_ms: u64,
    },
    PresenceChanged {
        presence: PresenceStatus,
    },
    MessageReceived {
        message: MessageRecord,
        is_auto_reply: bool,
    },
    MessageStatusUpdated {
        msg_id: String,
        conv_id: String,
        status: MessageStatus,
    },
    MessageRecalled {
        msg_id: String,
        conv_id: String,
        sender_uid: UserId,
    },
    MessageReactionUpdated {
        msg_id: String,
        conv_id: String,
        user_id: UserId,
        emoji: String,
        removed: bool,
        updated_at_ms: i64,
    },
    /// Emitted when a collaborative card (strong-ack notice, poll, or jielong) updates its state.
    CardUpdated {
        msg_id: String,
        conv_id: String,
        extra_json: String,
    },
    /// Emitted when sending a DM to a currently offline colleague who pre-synced an `offline_notice`.
    OfflineNoticeShown {
        user_id: UserId,
        notice: String,
    },
    ReadReceiptReceived {
        conv_id: String,
        msg_ids: Vec<String>,
        reader_uid: UserId,
        read_at_ms: i64,
    },
    NudgeReceived {
        nudge_id: String,
        conv_id: String,
        sender_uid: UserId,
        sender_did: DeviceId,
        message: String,
        /// `true` when downgraded to silent notification because local presence is `Busy` or `DoNotDisturb`.
        silenced: bool,
        sent_at_ms: u64,
    },
    NudgeAcked {
        nudge_id: String,
        target_uid: UserId,
        status: NudgeAckStatus,
        retry_after_secs: u16,
    },
    GroupUpdated {
        group: GroupRecord,
        members: Vec<UserId>,
    },
    GroupAnnouncementUpdated {
        group_id: String,
        msg_id: String,
        publisher_uid: UserId,
        announcement: String,
        announcement_at_ms: i64,
    },
    DevicePaired {
        user_id: UserId,
        device_id: DeviceId,
        device_name: String,
        device_type: DeviceType,
    },
    DeviceRevoked {
        user_id: UserId,
        device_id: DeviceId,
    },
    SyncCompleted {
        scope: SyncScope,
        peer_device_id: DeviceId,
        messages_inserted: usize,
        receipts_recorded: usize,
        recalls_applied: usize,
    },
    ClipboardReceived {
        sender_uid: UserId,
        sender_did: DeviceId,
        payload: ClipboardPayload,
        sent_at_ms: u64,
    },
    TypingReceived {
        conv_id: String,
        sender_uid: UserId,
        is_typing: bool,
    },
    /// Emitted when an incoming file exceeds the desktop/Android auto-accept threshold and enters `pending_manual`.
    FileOfferPending {
        transfer_id: String,
        msg_id: String,
        peer_user_id: Option<UserId>,
        peer_device_id: DeviceId,
        file_name: String,
        rel_path: String,
        total_size: u64,
        blake3_hash: String,
    },
    FileTransferProgress(TransferProgress),
    FileTransferCompleted {
        transfer_id: String,
        direction: TransferDirection,
        file_name: String,
        rel_path: String,
        total_size: u64,
        local_path: PathBuf,
        instant_matched: bool,
    },
    FileTransferRejected {
        transfer_id: Option<String>,
        peer_device_id: DeviceId,
        file_name: String,
        reason: FileRejectReason,
        detail: String,
    },
    FileTransferFailed {
        transfer_id: Option<String>,
        peer_device_id: DeviceId,
        reason: String,
    },
    AppLockChanged {
        enabled: bool,
        locked: bool,
    },
    NetworkHealed {
        is_bridge: bool,
        nic_count: usize,
    },
    /// Emitted when a verified, higher-version signed release is discovered on the LAN.
    UpdateAvailable {
        manifest: ReleaseManifest,
        seeder_count: usize,
    },
    /// Emitted while downloading a verified release package over Stream `0x02`.
    UpdateDownloadProgress {
        version: String,
        downloaded_bytes: u64,
        total_bytes: u64,
        resumed_bytes: u64,
    },
    /// Emitted after a downloaded release package passes Ed25519 + full-file BLAKE3 verification.
    UpdateReadyToInstall {
        manifest: ReleaseManifest,
        package_path: PathBuf,
    },
    /// Emitted if downloading or verifying a release package failed.
    UpdateDownloadFailed {
        version: String,
        reason: String,
    },
    /// Emitted when local release sharing state changes (imported / cleared).
    UpdateStatusChanged,
    /// Emitted when local Shared Cabinet configuration or stats change (V1.1-B).
    ShareCabinetsChanged,
    /// Emitted when discovered remote peers' Shared Cabinets list changes (V1.1-B).
    RemoteShareCabinetsUpdated,
}

/// Outcome of sending a direct message (including offline outbox & pre-synced notice info).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendMessageReport {
    pub msg_id: String,
    pub conv_id: String,
    pub delivered_devices: usize,
    pub queued_offline: bool,
    pub offline_notice: Option<String>,
}

/// Per-recipient status in a group-less broadcast message/file send.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BroadcastStatus {
    Delivered { delivered_devices: usize },
    QueuedOffline { offline_notice: Option<String> },
    QueuedTransfer { transfer_id: String },
    Failed(String),
}

/// Per-recipient outcome entry returned by broadcast APIs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BroadcastRecipientOutcome {
    pub user_id: UserId,
    pub msg_id: Option<String>,
    pub status: BroadcastStatus,
}

/// Summary report returned by `broadcast_text_message` / `broadcast_file`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BroadcastReport {
    pub outcomes: Vec<BroadcastRecipientOutcome>,
}

/// Metadata for a single file enqueued into the streaming outbound send queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedTransferInfo {
    pub transfer_id: String,
    pub msg_id: String,
    pub file_name: String,
    pub rel_path: String,
    pub total_size: u64,
}

/// Summary returned when enqueueing a recursive folder streaming send job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderSendReport {
    pub msg_id: String,
    pub conv_id: String,
    pub folder_name: String,
    pub total_files: usize,
    pub total_bytes: u64,
    pub transfers: Vec<QueuedTransferInfo>,
}

/// Result of an incremental `SelfAccount` or `Group` catch-up sync operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncReport {
    pub messages_inserted: usize,
    pub receipts_recorded: usize,
    pub recalls_applied: usize,
    pub batches: usize,
}

/// Current local App Lock configuration & lock state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppLockStatus {
    pub enabled: bool,
    pub locked: bool,
}

/// Result of attempting to reset App Lock via the one-time 24-character recovery code.
#[derive(Debug)]
pub struct AppLockResetResult {
    pub valid: bool,
    /// Fresh rotated 24-character recovery code when a new password was set; `None` if lock was disabled or code was invalid.
    pub new_recovery_code: Option<Zeroizing<String>>,
}
