//! UniFFI records, enums, and callback interfaces exported to Kotlin.

use lm_net::Route;
use lm_proto::{DeviceType, MultiDeviceFileMode, PresenceStatus};
use lm_storage::{
    ConversationRecord, ConversationType, DeviceKind, DeviceRecord, DraftRecord,
    FileTransferRecord, MediaKindFilter, MediaTransferRow, MessageReactionRecord, MessageRecord,
    MessageStatus, MessageType, ReadReceiptRecord, TransferDirection, TransferState,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiDeviceType {
    Desktop,
    Android,
}

impl From<DeviceType> for FfiDeviceType {
    fn from(v: DeviceType) -> Self {
        match v {
            DeviceType::Desktop => Self::Desktop,
            DeviceType::Android => Self::Android,
        }
    }
}

impl From<DeviceKind> for FfiDeviceType {
    fn from(v: DeviceKind) -> Self {
        match v {
            DeviceKind::Desktop => Self::Desktop,
            DeviceKind::Android => Self::Android,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiPresenceStatus {
    Online,
    Busy,
    Away,
    DoNotDisturb,
    Invisible,
}

impl From<PresenceStatus> for FfiPresenceStatus {
    fn from(v: PresenceStatus) -> Self {
        match v {
            PresenceStatus::Online => Self::Online,
            PresenceStatus::Busy => Self::Busy,
            PresenceStatus::Away => Self::Away,
            PresenceStatus::DoNotDisturb => Self::DoNotDisturb,
            PresenceStatus::Invisible => Self::Invisible,
        }
    }
}

impl From<FfiPresenceStatus> for PresenceStatus {
    fn from(v: FfiPresenceStatus) -> Self {
        match v {
            FfiPresenceStatus::Online => Self::Online,
            FfiPresenceStatus::Busy => Self::Busy,
            FfiPresenceStatus::Away => Self::Away,
            FfiPresenceStatus::DoNotDisturb => Self::DoNotDisturb,
            FfiPresenceStatus::Invisible => Self::Invisible,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiRouteKind {
    Offline,
    Direct,
    Relayed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiConversationType {
    SelfChat,
    Dm,
    Group,
}

impl From<ConversationType> for FfiConversationType {
    fn from(v: ConversationType) -> Self {
        match v {
            ConversationType::SelfChat => Self::SelfChat,
            ConversationType::Dm => Self::Dm,
            ConversationType::Group => Self::Group,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiMessageType {
    Text,
    Image,
    File,
    Folder,
    System,
}

impl From<MessageType> for FfiMessageType {
    fn from(v: MessageType) -> Self {
        match v {
            MessageType::Text => Self::Text,
            MessageType::Image => Self::Image,
            MessageType::File => Self::File,
            MessageType::Folder => Self::Folder,
            MessageType::System => Self::System,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiMessageStatus {
    Sending,
    Sent,
    Delivered,
    Read,
    Recalled,
    Failed,
}

impl From<MessageStatus> for FfiMessageStatus {
    fn from(v: MessageStatus) -> Self {
        match v {
            MessageStatus::Sending => Self::Sending,
            MessageStatus::Sent => Self::Sent,
            MessageStatus::Delivered => Self::Delivered,
            MessageStatus::Read => Self::Read,
            MessageStatus::Recalled => Self::Recalled,
            MessageStatus::Failed => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiTransferDirection {
    Send,
    Recv,
}

impl From<TransferDirection> for FfiTransferDirection {
    fn from(v: TransferDirection) -> Self {
        match v {
            TransferDirection::Send => Self::Send,
            TransferDirection::Recv => Self::Recv,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiTransferState {
    PendingManual,
    Queued,
    Transferring,
    Paused,
    Done,
    Failed,
    Canceled,
}

impl From<TransferState> for FfiTransferState {
    fn from(v: TransferState) -> Self {
        match v {
            TransferState::PendingManual => Self::PendingManual,
            TransferState::Queued => Self::Queued,
            TransferState::Transferring => Self::Transferring,
            TransferState::Paused => Self::Paused,
            TransferState::Done => Self::Done,
            TransferState::Failed => Self::Failed,
            TransferState::Canceled => Self::Canceled,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiNicInfo {
    pub name: String,
    pub ip: String,
    pub netmask: String,
    pub prefix_len: u8,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiNetworkStatus {
    pub quic_port: u16,
    pub discovery_port: u16,
    pub is_bridge: bool,
    pub relay_enabled: bool,
    pub relay_bytes_per_sec: u64,
    pub network_id: String,
    pub nics: Vec<FfiNicInfo>,
    pub online_peer_count: u32,
    pub online_device_count: u32,
    pub android_auto_accept_max_mb: u64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiSelfProfile {
    pub user_id: String,
    pub device_id: String,
    pub user_pk_hex: String,
    pub display_name: String,
    pub department: String,
    pub device_name: String,
    pub device_type: FfiDeviceType,
    pub presence: FfiPresenceStatus,
    pub status_text: String,
    pub offline_notice: String,
    pub avatar_hash: Option<String>,
    pub has_master_user_key: bool,
    pub network_id: String,
    pub app_version: String,
    pub relay_enabled: bool,
    pub android_auto_accept_max_mb: u64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiPeerInfo {
    pub user_id: String,
    pub display_name: String,
    pub department: String,
    pub remark: String,
    pub status_text: String,
    pub offline_notice: String,
    pub avatar_hash: Option<String>,
    pub is_blocked: bool,
    pub is_self: bool,
    pub is_online: bool,
    pub presence: FfiPresenceStatus,
    pub route_kind: FfiRouteKind,
    pub route_label: String,
    pub online_device_count: u32,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiPeerRoute {
    pub user_id: String,
    pub device_id: String,
    pub display_name: String,
    pub device_name: String,
    pub device_type: FfiDeviceType,
    pub presence: FfiPresenceStatus,
    pub route_kind: FfiRouteKind,
    pub route_label: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiConversation {
    pub conv_id: String,
    pub conv_type: FfiConversationType,
    pub title: String,
    pub avatar_hash: Option<String>,
    pub is_pinned: bool,
    pub is_muted: bool,
    pub unread_count: i64,
    pub last_msg_id: Option<String>,
    pub last_msg_preview: Option<String>,
    pub last_msg_at_ms: i64,
    pub unread_mention_type: Option<String>,
}

impl From<ConversationRecord> for FfiConversation {
    fn from(r: ConversationRecord) -> Self {
        Self {
            conv_id: r.conv_id,
            conv_type: r.conv_type.into(),
            title: r.title,
            avatar_hash: None,
            is_pinned: r.is_pinned,
            is_muted: r.is_muted,
            unread_count: r.unread_count,
            last_msg_id: r.last_msg_id,
            last_msg_preview: None,
            last_msg_at_ms: r.last_msg_at,
            unread_mention_type: None,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiGroupDetail {
    pub group_id: String,
    pub conv_id: String,
    pub title: String,
    pub description: String,
    pub avatar_hash: Option<String>,
    pub owner_uid: String,
    pub member_user_ids: Vec<String>,
    pub announcement: String,
    pub announcement_at_ms: i64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiGroupReadMember {
    pub user_id: String,
    pub read_at_ms: i64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiGroupReadStatus {
    pub group_id: String,
    pub msg_id: String,
    pub read_members: Vec<FfiGroupReadMember>,
    pub unread_user_ids: Vec<String>,
    pub read_count: u32,
    pub unread_count: u32,
    pub total_target_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiGroupReadCount {
    pub msg_id: String,
    pub read_count: u32,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiBurnImageData {
    pub mime: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiRevealBurnResult {
    pub content: String,
    pub extra_json: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiMessage {
    pub msg_id: String,
    pub conv_id: String,
    pub sender_uid: String,
    pub sender_did: String,
    pub msg_type: FfiMessageType,
    pub content: String,
    pub reply_to_id: Option<String>,
    pub status: FfiMessageStatus,
    pub created_at_ms: i64,
    pub extra_json: Option<String>,
}

impl From<MessageRecord> for FfiMessage {
    fn from(r: MessageRecord) -> Self {
        let created_at_ms = r.effective_sort_ts();
        Self {
            msg_id: r.msg_id,
            conv_id: r.conv_id,
            sender_uid: r.sender_uid,
            sender_did: r.sender_did,
            msg_type: r.msg_type.into(),
            content: r.content,
            reply_to_id: r.reply_to_id,
            status: r.status.into(),
            created_at_ms,
            extra_json: r.extra_json,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiDraft {
    pub conv_id: String,
    pub content: String,
    pub reply_to_id: Option<String>,
    pub updated_at_ms: i64,
}

impl From<DraftRecord> for FfiDraft {
    fn from(r: DraftRecord) -> Self {
        Self {
            conv_id: r.conv_id,
            content: r.content,
            reply_to_id: r.reply_to_id,
            updated_at_ms: r.updated_at,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiTransferCleanupScope {
    Done,
    FailedAndCanceled,
    AllEnded,
}

impl From<FfiTransferCleanupScope> for lm_core::TransferCleanupScope {
    fn from(v: FfiTransferCleanupScope) -> Self {
        match v {
            FfiTransferCleanupScope::Done => Self::Done,
            FfiTransferCleanupScope::FailedAndCanceled => Self::FailedAndCanceled,
            FfiTransferCleanupScope::AllEnded => Self::AllEnded,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiMediaKindFilter {
    All,
    Images,
    Files,
}

impl From<FfiMediaKindFilter> for MediaKindFilter {
    fn from(v: FfiMediaKindFilter) -> Self {
        match v {
            FfiMediaKindFilter::All => Self::All,
            FfiMediaKindFilter::Images => Self::Images,
            FfiMediaKindFilter::Files => Self::Files,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiMediaItem {
    pub transfer: FfiTransfer,
    pub conv_id: String,
    pub created_at_ms: i64,
    pub sender_uid: String,
}

impl From<MediaTransferRow> for FfiMediaItem {
    fn from(row: MediaTransferRow) -> Self {
        let conv_id = row.conv_id;
        Self {
            transfer: FfiTransfer::from_record(row.transfer, Some(conv_id.clone())),
            conv_id,
            created_at_ms: row.created_at,
            sender_uid: row.sender_uid,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiPollMode {
    Single,
    Multi,
    Jielong,
}

impl From<FfiPollMode> for lm_core::PollMode {
    fn from(v: FfiPollMode) -> Self {
        match v {
            FfiPollMode::Single => Self::Single,
            FfiPollMode::Multi => Self::Multi,
            FfiPollMode::Jielong => Self::Jielong,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiRaffleSubMode {
    Draw,
    Order,
    Group,
}

impl From<FfiRaffleSubMode> for lm_core::RaffleSubMode {
    fn from(v: FfiRaffleSubMode) -> Self {
        match v {
            FfiRaffleSubMode::Draw => Self::Draw,
            FfiRaffleSubMode::Order => Self::Order,
            FfiRaffleSubMode::Group => Self::Group,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiBlindBoxRevealMode {
    Immediate,
    AfterAllDrawn,
}

impl From<FfiBlindBoxRevealMode> for lm_core::BlindBoxRevealMode {
    fn from(v: FfiBlindBoxRevealMode) -> Self {
        match v {
            FfiBlindBoxRevealMode::Immediate => Self::Immediate,
            FfiBlindBoxRevealMode::AfterAllDrawn => Self::AfterAllDrawn,
        }
    }
}

#[derive(Debug, Clone, uniffi::Enum)]
pub enum FfiBroadcastStatus {
    Delivered { delivered_devices: u32 },
    QueuedOffline { offline_notice: Option<String> },
    QueuedTransfer { transfer_id: String },
    Failed { reason: String },
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiBroadcastRecipientOutcome {
    pub user_id: String,
    pub msg_id: Option<String>,
    pub status: FfiBroadcastStatus,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiBroadcastReport {
    pub outcomes: Vec<FfiBroadcastRecipientOutcome>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiSendResult {
    pub msg_id: String,
    pub conv_id: String,
    pub delivered_devices: u32,
    pub queued_offline: bool,
    pub offline_notice: Option<String>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiNudgeAck {
    pub nudge_id: String,
    pub status: String,
    pub retry_after_secs: u16,
    pub acked_at_ms: u64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiReadReceipt {
    pub msg_id: String,
    pub user_id: String,
    pub read_at_ms: i64,
}

impl From<ReadReceiptRecord> for FfiReadReceipt {
    fn from(r: ReadReceiptRecord) -> Self {
        Self {
            msg_id: r.msg_id,
            user_id: r.user_id,
            read_at_ms: r.read_at,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiMessageReaction {
    pub msg_id: String,
    pub user_id: String,
    pub emoji: String,
    pub removed: bool,
    pub updated_at_ms: i64,
}

impl From<MessageReactionRecord> for FfiMessageReaction {
    fn from(r: MessageReactionRecord) -> Self {
        Self {
            msg_id: r.msg_id,
            user_id: r.user_id,
            emoji: r.emoji,
            removed: r.removed,
            updated_at_ms: r.updated_at,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiQueuedTransfer {
    pub transfer_id: String,
    pub msg_id: String,
    pub file_name: String,
    pub rel_path: String,
    pub total_size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiMultiDeviceFileMode {
    PrimaryDevice,
    AskAll,
}

impl From<MultiDeviceFileMode> for FfiMultiDeviceFileMode {
    fn from(v: MultiDeviceFileMode) -> Self {
        match v {
            MultiDeviceFileMode::PrimaryDevice => Self::PrimaryDevice,
            MultiDeviceFileMode::AskAll => Self::AskAll,
        }
    }
}

impl From<FfiMultiDeviceFileMode> for MultiDeviceFileMode {
    fn from(v: FfiMultiDeviceFileMode) -> Self {
        match v {
            FfiMultiDeviceFileMode::PrimaryDevice => Self::PrimaryDevice,
            FfiMultiDeviceFileMode::AskAll => Self::AskAll,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiDeviceAutoReceiveRule {
    pub device_id: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiMultiDeviceFilePolicy {
    pub mode: FfiMultiDeviceFileMode,
    pub primary_device_id: Option<String>,
    pub effective_primary_device_id: Option<String>,
    pub per_device_auto_receive: Vec<FfiDeviceAutoReceiveRule>,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiTransfer {
    pub transfer_id: String,
    pub msg_id: String,
    pub conv_id: Option<String>,
    pub direction: FfiTransferDirection,
    pub peer_did: String,
    pub file_name: String,
    pub rel_path: String,
    pub total_size: u64,
    pub transferred: u64,
    pub state: FfiTransferState,
    pub local_path: String,
    pub blake3_hash: Option<String>,
    pub has_remote_copy: bool,
    pub updated_at_ms: i64,
}

impl FfiTransfer {
    pub(crate) fn from_record(r: FileTransferRecord, conv_id: Option<String>) -> Self {
        Self {
            transfer_id: r.transfer_id,
            msg_id: r.msg_id,
            conv_id,
            direction: r.direction.into(),
            peer_did: r.peer_did,
            file_name: r.file_name,
            rel_path: r.rel_path,
            total_size: r.total_size,
            transferred: r.transferred,
            state: r.state.into(),
            local_path: r.local_path,
            blake3_hash: r.blake3_hash,
            has_remote_copy: r.has_remote_copy,
            updated_at_ms: r.updated_at,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiPairingQrInfo {
    pub proto_version: u16,
    pub user_id: String,
    pub device_id: String,
    pub direct_addrs: Vec<String>,
    pub bridge_addrs: Vec<String>,
    pub expires_at_ms: u64,
    pub is_expired: bool,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiPairingResult {
    pub user_id: String,
    pub display_name: String,
    pub department: String,
    pub device_name: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiOwnDevice {
    pub device_id: String,
    pub device_name: String,
    pub device_type: FfiDeviceType,
    pub is_current: bool,
    pub is_online: bool,
    pub is_revoked: bool,
    pub route_label: String,
    pub last_seen_at_ms: i64,
}

impl FfiOwnDevice {
    pub(crate) fn from_record(
        r: DeviceRecord,
        is_current: bool,
        is_online: bool,
        route_label: String,
    ) -> Self {
        Self {
            device_id: r.device_id,
            device_name: r.device_name,
            device_type: r.device_type.into(),
            is_current,
            is_online,
            is_revoked: r.is_revoked,
            route_label,
            last_seen_at_ms: r.last_seen_at,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiAppLockStatus {
    pub enabled: bool,
    pub locked: bool,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiAppLockResetResult {
    pub valid: bool,
    pub new_recovery_code: Option<String>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiRemoteShareCabinet {
    pub peer_user_id: String,
    pub peer_device_id: String,
    pub peer_display_name: String,
    pub peer_device_name: String,
    pub route_kind: FfiRouteKind,
    pub route_label: String,
    pub share_id: String,
    pub name: String,
    pub requires_passcode: bool,
    pub file_count: u64,
    pub total_bytes: u64,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiShareEntry {
    pub name: String,
    pub rel_path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_at_ms: u64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiShareListResponse {
    pub share_id: String,
    pub rel_path: String,
    pub entries: Vec<FfiShareEntry>,
    pub truncated: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct FfiSharePullStart {
    pub transfer_id: String,
    pub file_name: String,
    pub file_size: u64,
}

/// Real-time event pushed from `lm-core` to Kotlin via [`CoreEventListener`].
#[derive(Debug, Clone, uniffi::Enum)]
pub enum FfiCoreEvent {
    PeerChanged {
        user_id: String,
        device_id: String,
        display_name: String,
        presence: FfiPresenceStatus,
        is_online: bool,
        route_kind: FfiRouteKind,
        route_label: String,
    },
    PeerProfileUpdated {
        user_id: String,
        display_name: String,
        department: String,
        status_text: String,
        offline_notice: String,
    },
    SelfProfileUpdated {
        display_name: String,
        department: String,
        status_text: String,
        offline_notice: String,
        avatar_hash: Option<String>,
    },
    PresenceChanged {
        presence: FfiPresenceStatus,
    },
    MessageReceived {
        message: FfiMessage,
        is_auto_reply: bool,
    },
    MessageStatusUpdated {
        msg_id: String,
        conv_id: String,
        status: FfiMessageStatus,
    },
    MessageRecalled {
        msg_id: String,
        conv_id: String,
        sender_uid: String,
    },
    MessageReactionUpdated {
        msg_id: String,
        conv_id: String,
        user_id: String,
        emoji: String,
        removed: bool,
        updated_at_ms: i64,
    },
    CardUpdated {
        msg_id: String,
        conv_id: String,
        extra_json: String,
    },
    BurnStateUpdated {
        msg_id: String,
        conv_id: String,
        extra_json: String,
    },
    MessageBurned {
        msg_id: String,
        conv_id: String,
        extra_json: String,
    },
    GroupUpdated {
        group_id: String,
    },
    GroupAnnouncementUpdated {
        group_id: String,
        announcement: String,
    },
    ReadReceiptReceived {
        conv_id: String,
        msg_ids: Vec<String>,
        reader_uid: String,
        read_at_ms: i64,
    },
    NudgeReceived {
        nudge_id: String,
        conv_id: String,
        sender_uid: String,
        sender_did: String,
        message: String,
        silenced: bool,
        sent_at_ms: u64,
    },
    FileOfferPending {
        transfer_id: String,
        msg_id: String,
        peer_user_id: Option<String>,
        peer_device_id: String,
        file_name: String,
        rel_path: String,
        total_size: u64,
        blake3_hash: String,
        should_prompt: bool,
    },
    FileOfferDismissed {
        transfer_id: String,
        claimed_by_device_id: String,
    },
    MultiDeviceFilePolicyUpdated {
        policy: FfiMultiDeviceFilePolicy,
    },
    FileTransferProgress {
        transfer_id: String,
        file_name: String,
        transferred_bytes: u64,
        total_bytes: u64,
        resumed_bytes: u64,
    },
    FileTransferCompleted {
        transfer_id: String,
        direction: FfiTransferDirection,
        file_name: String,
        total_size: u64,
        local_path: String,
        instant_matched: bool,
    },
    FileTransferFailed {
        transfer_id: Option<String>,
        peer_device_id: String,
        reason: String,
    },
    FileTransferRejected {
        transfer_id: Option<String>,
        peer_device_id: String,
        file_name: String,
        reason: String,
        detail: String,
    },
    DevicePaired {
        user_id: String,
        device_id: String,
        device_name: String,
        device_type: FfiDeviceType,
    },
    DeviceRevoked {
        user_id: String,
        device_id: String,
    },
    SyncCompleted {
        peer_device_id: String,
        messages_inserted: u32,
        receipts_recorded: u32,
        recalls_applied: u32,
    },
    ClipboardTextReceived {
        sender_uid: String,
        sender_did: String,
        text: String,
        sent_at_ms: u64,
    },
    AppLockChanged {
        enabled: bool,
        locked: bool,
    },
    NetworkHealed {
        is_bridge: bool,
        nic_count: u32,
    },
    ShareCabinetsUpdated,
    EventsLagged {
        skipped: u64,
    },
}

#[uniffi::export(callback_interface)]
pub trait CoreEventListener: Send + Sync {
    fn on_event(&self, event: FfiCoreEvent);
}

pub(crate) fn classify_route(route: &Route) -> (FfiRouteKind, String) {
    match route {
        Route::Direct(addr) => (FfiRouteKind::Direct, format!("直连 {}", addr.ip())),
        Route::Relayed {
            bridge_addr,
            bridge_load,
            rtt_ms,
            ..
        } => (
            FfiRouteKind::Relayed,
            format!(
                "中继 {} · 负载{}% · {}ms",
                bridge_addr.ip(),
                bridge_load,
                rtt_ms
            ),
        ),
    }
}
