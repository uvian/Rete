//! Strongly-typed database record models matching `migrations/0001_init.sql`.

use serde::{Deserialize, Serialize};

use crate::StorageError;

/// Device platform stored in `devices.device_type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Desktop,
    Android,
}

impl DeviceKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Android => "android",
        }
    }

    pub fn from_db(s: &str) -> Result<Self, StorageError> {
        match s {
            "desktop" => Ok(Self::Desktop),
            "android" => Ok(Self::Android),
            other => Err(StorageError::InvalidDbEnum {
                column: "devices.device_type",
                value: other.to_string(),
            }),
        }
    }
}

/// Conversation type stored in `conversations.conv_type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationType {
    SelfChat,
    Dm,
    Group,
}

impl ConversationType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SelfChat => "self",
            Self::Dm => "dm",
            Self::Group => "group",
        }
    }

    pub fn from_db(s: &str) -> Result<Self, StorageError> {
        match s {
            "self" => Ok(Self::SelfChat),
            "dm" => Ok(Self::Dm),
            "group" => Ok(Self::Group),
            other => Err(StorageError::InvalidDbEnum {
                column: "conversations.conv_type",
                value: other.to_string(),
            }),
        }
    }
}

/// Group member role stored in `group_members.role`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupRole {
    Owner,
    Member,
}

impl GroupRole {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Member => "member",
        }
    }

    pub fn from_db(s: &str) -> Result<Self, StorageError> {
        match s {
            "owner" => Ok(Self::Owner),
            "member" => Ok(Self::Member),
            other => Err(StorageError::InvalidDbEnum {
                column: "group_members.role",
                value: other.to_string(),
            }),
        }
    }
}

/// Message content kind stored in `messages.msg_type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageType {
    Text,
    Image,
    File,
    Folder,
    System,
}

impl MessageType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Image => "image",
            Self::File => "file",
            Self::Folder => "folder",
            Self::System => "system",
        }
    }

    pub fn from_db(s: &str) -> Result<Self, StorageError> {
        match s {
            "text" => Ok(Self::Text),
            "image" => Ok(Self::Image),
            "file" => Ok(Self::File),
            "folder" => Ok(Self::Folder),
            "system" => Ok(Self::System),
            other => Err(StorageError::InvalidDbEnum {
                column: "messages.msg_type",
                value: other.to_string(),
            }),
        }
    }
}

/// Delivery lifecycle state stored in `messages.status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageStatus {
    Sending,
    Sent,
    Delivered,
    Read,
    Recalled,
    Failed,
}

impl MessageStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sending => "sending",
            Self::Sent => "sent",
            Self::Delivered => "delivered",
            Self::Read => "read",
            Self::Recalled => "recalled",
            Self::Failed => "failed",
        }
    }

    pub fn from_db(s: &str) -> Result<Self, StorageError> {
        match s {
            "sending" => Ok(Self::Sending),
            "sent" => Ok(Self::Sent),
            "delivered" => Ok(Self::Delivered),
            "read" => Ok(Self::Read),
            "recalled" => Ok(Self::Recalled),
            "failed" => Ok(Self::Failed),
            other => Err(StorageError::InvalidDbEnum {
                column: "messages.status",
                value: other.to_string(),
            }),
        }
    }
}

/// File transfer direction stored in `file_transfers.direction`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferDirection {
    Send,
    Recv,
}

impl TransferDirection {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Send => "send",
            Self::Recv => "recv",
        }
    }

    pub fn from_db(s: &str) -> Result<Self, StorageError> {
        match s {
            "send" => Ok(Self::Send),
            "recv" => Ok(Self::Recv),
            other => Err(StorageError::InvalidDbEnum {
                column: "file_transfers.direction",
                value: other.to_string(),
            }),
        }
    }
}

/// File transfer state stored in `file_transfers.state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferState {
    PendingManual,
    Queued,
    Transferring,
    Paused,
    Done,
    Failed,
    Canceled,
}

impl TransferState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PendingManual => "pending_manual",
            Self::Queued => "queued",
            Self::Transferring => "transferring",
            Self::Paused => "paused",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Canceled => "canceled",
        }
    }

    pub fn from_db(s: &str) -> Result<Self, StorageError> {
        match s {
            "pending_manual" => Ok(Self::PendingManual),
            "queued" => Ok(Self::Queued),
            "transferring" => Ok(Self::Transferring),
            "paused" => Ok(Self::Paused),
            "done" => Ok(Self::Done),
            "failed" => Ok(Self::Failed),
            "canceled" => Ok(Self::Canceled),
            other => Err(StorageError::InvalidDbEnum {
                column: "file_transfers.state",
                value: other.to_string(),
            }),
        }
    }

    /// Returns `true` when the transfer has reached a terminal state and its history record
    /// can be safely removed without interrupting an active transfer.
    pub const fn is_ended(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Canceled)
    }
}

/// Contact record (`peers` table).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerRecord {
    pub user_id: String,
    pub display_name: String,
    pub department: String,
    pub avatar_hash: Option<String>,
    pub remark: String,
    pub status_text: String,
    pub offline_notice: String,
    pub profile_version: i64,
    pub is_blocked: bool,
    pub is_self: bool,
    pub updated_at: i64,
}

/// Device record (`devices` table).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceRecord {
    pub device_id: String,
    pub user_id: String,
    pub device_name: String,
    pub device_type: DeviceKind,
    pub pub_key: Vec<u8>,
    pub dh_pub_key: Vec<u8>,
    pub cert_sig: Vec<u8>,
    pub issued_at: i64,
    pub is_revoked: bool,
    pub last_seen_at: i64,
}

/// Conversation record (`conversations` table).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationRecord {
    pub conv_id: String,
    pub conv_type: ConversationType,
    pub title: String,
    pub is_pinned: bool,
    pub is_muted: bool,
    pub unread_count: i64,
    pub last_msg_id: Option<String>,
    pub last_msg_at: i64,
    /// Schema v5: hidden from the visible conversation list without deleting history or group metadata.
    #[serde(default)]
    pub is_hidden: bool,
}

/// Group metadata record (`groups` table).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupRecord {
    pub group_id: String,
    pub conv_id: String,
    pub owner_uid: String,
    pub member_version: i64,
    pub announcement: String,
    pub announcement_at: i64,
    pub updated_at: i64,
    #[serde(default)]
    pub avatar_hash: Option<String>,
    #[serde(default)]
    pub description: String,
}

/// Group membership record (`group_members` table).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupMemberRecord {
    pub group_id: String,
    pub user_id: String,
    pub role: GroupRole,
    pub joined_at: i64,
}

/// Message record (`messages` table).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageRecord {
    pub msg_id: String,
    pub conv_id: String,
    pub sender_uid: String,
    pub sender_did: String,
    pub msg_type: MessageType,
    pub content: String,
    pub reply_to_id: Option<String>,
    pub status: MessageStatus,
    pub created_at: i64,
    /// Monotonic local display/ordering timestamp (UTC ms on this device, schema v4).
    /// Falls back to `created_at` when `0`.
    #[serde(default)]
    pub sort_ts: i64,
    #[serde(default)]
    pub extra_json: Option<String>,
}

impl MessageRecord {
    /// Returns `sort_ts` when positive, otherwise falls back to `created_at`.
    pub const fn effective_sort_ts(&self) -> i64 {
        if self.sort_ts > 0 {
            self.sort_ts
        } else {
            self.created_at
        }
    }
}

/// Full-text search hit joining `messages_fts` and `messages`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    pub message: MessageRecord,
}

/// File transfer state record (`file_transfers` table).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileTransferRecord {
    pub transfer_id: String,
    pub msg_id: String,
    pub direction: TransferDirection,
    pub peer_did: String,
    pub file_name: String,
    pub rel_path: String,
    pub total_size: u64,
    pub chunk_size: u32,
    pub blake3_hash: Option<String>,
    pub local_path: String,
    pub chunk_bitmap: Vec<u8>,
    pub transferred: u64,
    pub state: TransferState,
    pub updated_at: i64,
    /// Schema v3: `true` once a `send` transfer has been fully received and persisted by at least
    /// one other device (protects Android sender caches from premature deletion).
    #[serde(default)]
    pub has_remote_copy: bool,
}

/// Offline delivery retry queue entry (`delivery_outbox` table).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryOutboxRecord {
    pub msg_id: String,
    pub target_user_id: String,
    pub attempts: i64,
    pub next_retry_at: i64,
    pub created_at: i64,
}

/// CAS media object metadata (`cas_objects` table).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CasObjectRecord {
    pub hash: String,
    pub size_bytes: u64,
    pub mime_type: String,
    pub is_pinned: bool,
    pub last_accessed_at: i64,
    pub created_at: i64,
}

/// Multi-device / group catch-up cursor (`sync_cursors` table).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncCursorRecord {
    pub scope_id: String,
    pub last_msg_ts: i64,
    pub updated_at: i64,
}

/// Unsent conversation draft (`drafts` table).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftRecord {
    pub conv_id: String,
    pub content: String,
    pub reply_to_id: Option<String>,
    pub updated_at: i64,
}

/// Read receipt entry (`message_read_receipts` table).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadReceiptRecord {
    pub msg_id: String,
    pub user_id: String,
    pub read_at: i64,
}

/// Per-member read timestamp for group message read-receipt inspection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupReadMember {
    pub user_id: String,
    pub read_at: i64,
}

/// Detailed read/unread member breakdown for a group message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupReadStatus {
    pub group_id: String,
    pub msg_id: String,
    pub read_members: Vec<GroupReadMember>,
    pub unread_members: Vec<String>,
    pub read_count: usize,
    pub unread_count: usize,
    pub total_target_count: usize,
}

/// Media category filter for unified search and conversation media/file wall queries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKindFilter {
    #[default]
    All,
    Images,
    Files,
}

/// Query parameters for filtering messages by optional CJK FTS5 keyword, conversation,
/// sender, and UTC millisecond timestamp range.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageSearchFilter {
    pub query: Option<String>,
    pub conv_id: Option<String>,
    pub sender_uid: Option<String>,
    pub start_ts_ms: Option<i64>,
    pub end_ts_ms_exclusive: Option<i64>,
    pub limit: usize,
    pub offset: usize,
}

/// Query parameters for filtering file & image transfers by conversation, media kind,
/// filename keyword, sender, and UTC millisecond timestamp range.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaQuery {
    pub conv_id: Option<String>,
    pub media_kind: MediaKindFilter,
    pub query: Option<String>,
    pub sender_uid: Option<String>,
    pub start_ts_ms: Option<i64>,
    pub end_ts_ms_exclusive: Option<i64>,
    pub limit: usize,
    pub offset: usize,
}

/// Enriched media/file transfer row joined with parent message metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaTransferRow {
    pub transfer: FileTransferRecord,
    pub conv_id: String,
    pub created_at: i64,
    pub sender_uid: String,
}

/// Telegram-style emoji reaction record (`message_reactions` table, Schema v2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageReactionRecord {
    pub msg_id: String,
    pub user_id: String,
    pub emoji: String,
    pub removed: bool,
    pub updated_at: i64,
}

/// Custom sticker metadata backed by a pinned CAS object (`custom_stickers` table, Schema v2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomStickerRecord {
    pub sticker_id: String,
    pub cas_hash: String,
    pub name: String,
    pub mime_type: String,
    pub width: u32,
    pub height: u32,
    pub sort_order: i64,
    pub created_at: i64,
}

/// Content kind stored in `clipboard_history.content_kind` (Schema v2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipboardContentKind {
    Text,
    Image,
}

impl ClipboardContentKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Image => "image",
        }
    }

    pub fn from_db(s: &str) -> Result<Self, StorageError> {
        match s {
            "text" => Ok(Self::Text),
            "image" => Ok(Self::Image),
            other => Err(StorageError::InvalidDbEnum {
                column: "clipboard_history.content_kind",
                value: other.to_string(),
            }),
        }
    }
}

/// Local workbench clipboard history entry (`clipboard_history` table, Schema v2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardHistoryRecord {
    pub entry_id: String,
    pub content_kind: ClipboardContentKind,
    pub text_content: String,
    pub cas_hash: Option<String>,
    pub content_hash: String,
    pub byte_size: u64,
    pub is_pinned: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Local workbench reusable text template (`quick_phrases` table, Schema v2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickPhraseRecord {
    pub phrase_id: String,
    pub category: String,
    pub title: String,
    pub content: String,
    pub sort_order: i64,
    pub use_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}
