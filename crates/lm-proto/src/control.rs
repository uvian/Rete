//! Stream `0x01` Control & Chat wire frames.

use serde::{Deserialize, Serialize};

use crate::{
    DOMAIN_GROUP_MEMBERS_V1, DOMAIN_GROUP_META_V2, DeviceCert, DeviceId, DeviceRevocation,
    HashBytes, MAX_ANNOUNCEMENT_BYTES, MAX_APP_VERSION_BYTES, MAX_CARD_TEXT_CHARS, MAX_CHUNK_SIZE,
    MAX_DEPARTMENT_BYTES, MAX_DISPLAY_NAME_BYTES, MAX_FILE_TRANSFER_META_ITEMS,
    MAX_GROUP_AVATAR_BYTES, MAX_GROUP_DESCRIPTION_BYTES, MAX_GROUP_NAME_BYTES,
    MAX_MULTI_DEVICE_POLICY_ENTRIES, MAX_NUDGE_MESSAGE_CHARS, MAX_OFFLINE_NOTICE_BYTES,
    MAX_POLL_OPTIONS, MAX_RAFFLE_ITEM_CHARS, MAX_RAFFLE_PARTICIPANTS, MAX_RAFFLE_POOL_ITEMS,
    MAX_REACTION_EMOJI_BYTES, MAX_STATUS_TEXT_BYTES, PresenceStatus, ProtoError, PublicKeyBytes,
    ShareListRequest, ShareListResponse, ShareMetaRequest, ShareMetaResponse, SharePullRequest,
    SharePullResponse, ShareSearchRequest, ShareSearchResponse, SignatureBytes, UpdateAnnounce,
    UpdatePackageRequest, UpdateQuery, UserId,
};

/// Top-level enum for all frames exchanged over Stream `0x01` (Control & Chat).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ControlFrame {
    Hello(ControlHello),
    HelloAck(ControlHelloAck),
    ProfileRequest(ProfileRequest),
    ProfileSync(ProfileSync),
    ChatMessage(ChatMessage),
    DeliveryAck(DeliveryAck),
    ReadReceipt(ReadReceipt),
    MessageRecall(MessageRecall),
    Nudge(NudgeFrame),
    NudgeAck(NudgeAck),
    GroupAnnouncement(GroupAnnouncement),
    GroupMetaSync(GroupMetaSync),
    SyncRequest(SyncRequest),
    SyncBatch(SyncBatch),
    DeviceRevocation(DeviceRevocation),
    /// Appended at end for backward compatibility (gated by `CAP_REACTIONS`).
    MessageReaction(MessageReaction),
    /// Appended at end for backward compatibility (gated by `CAP_COLLAB_CARDS`).
    CardAction(CardAction),
    /// Appended at end for backward compatibility (gated by `CAP_INTERACTIVE_RAFFLE`).
    RaffleAction(RaffleAction),
    /// Appended at end for backward compatibility (gated by `CAP_SIGNED_UPDATE`).
    UpdateAnnounce(UpdateAnnounce),
    /// Appended at end for backward compatibility (gated by `CAP_SIGNED_UPDATE`).
    UpdateQuery(UpdateQuery),
    /// Appended at end for backward compatibility (gated by `CAP_SIGNED_UPDATE`).
    UpdatePackageRequest(UpdatePackageRequest),
    /// Appended at end for backward compatibility (gated by `CAP_SHARE_CABINET`).
    ShareMetaRequest(ShareMetaRequest),
    /// Appended at end for backward compatibility (gated by `CAP_SHARE_CABINET`).
    ShareMetaResponse(ShareMetaResponse),
    /// Appended at end for backward compatibility (gated by `CAP_SHARE_CABINET`).
    ShareListRequest(ShareListRequest),
    /// Appended at end for backward compatibility (gated by `CAP_SHARE_CABINET`).
    ShareListResponse(ShareListResponse),
    /// Appended at end for backward compatibility (gated by `CAP_SHARE_CABINET`).
    ShareSearchRequest(ShareSearchRequest),
    /// Appended at end for backward compatibility (gated by `CAP_SHARE_CABINET`).
    ShareSearchResponse(ShareSearchResponse),
    /// Appended at end for backward compatibility (gated by `CAP_SHARE_CABINET`).
    SharePullRequest(SharePullRequest),
    /// Appended at end for backward compatibility (gated by `CAP_SHARE_CABINET`).
    SharePullResponse(SharePullResponse),
    /// Appended at end for backward compatibility (gated by `CAP_ON_DEMAND_FILE_PULL`).
    FilePullRequest(FilePullRequest),
    /// Appended at end for backward compatibility (gated by `CAP_ON_DEMAND_FILE_PULL`).
    FilePullResponse(FilePullResponse),
    /// Appended at end for backward compatibility (gated by `CAP_MULTI_DEVICE_FILE_PULL`).
    FileTransferMetaSync(FileTransferMetaSync),
    /// Appended at end for backward compatibility (gated by `CAP_MULTI_DEVICE_FILE_POLICY`).
    MultiDeviceFilePolicySync(MultiDeviceFilePolicySync),
    /// Appended at end for backward compatibility (gated by `CAP_MULTI_DEVICE_FILE_POLICY`).
    FileTransferClaimSync(FileTransferClaimSync),
    /// Appended at end for backward compatibility (gated by `CAP_BURN_MESSAGE`).
    BurnRevealSync(BurnRevealSync),
    /// Appended at end for backward compatibility (gated by `CAP_GROUP_PROFILE`).
    GroupMetaSyncV2(Box<GroupMetaSyncV2>),
    /// Appended at end for backward compatibility (gated by `CAP_GROUP_PROFILE`).
    GroupAvatarRequest(GroupAvatarRequest),
}

/// Synchronizes burn-after-reading reveal countdown state between DM participants and own devices
/// (gated by `CAP_BURN_MESSAGE`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BurnRevealSync {
    pub msg_id: String,
    pub conv_id: String,
    pub reader_uid: UserId,
    pub revealed_at_ms: i64,
    pub expires_at_ms: i64,
}

impl BurnRevealSync {
    pub fn validate(&self) -> Result<(), ProtoError> {
        if self.msg_id.is_empty()
            || self.msg_id.len() > 128
            || self.msg_id.trim() != self.msg_id
            || self.msg_id.contains('\0')
        {
            return Err(ProtoError::InvalidField {
                field: "msg_id",
                reason: "must be trimmed, contain no NUL, and be 1..=128 bytes",
            });
        }
        if self.conv_id.is_empty()
            || self.conv_id.len() > 128
            || self.conv_id.trim() != self.conv_id
            || self.conv_id.contains('\0')
        {
            return Err(ProtoError::InvalidField {
                field: "conv_id",
                reason: "must be trimmed, contain no NUL, and be 1..=128 bytes",
            });
        }
        if self.revealed_at_ms <= 0 || self.expires_at_ms < self.revealed_at_ms {
            return Err(ProtoError::InvalidField {
                field: "expires_at_ms",
                reason: "must satisfy 0 < revealed_at_ms <= expires_at_ms",
            });
        }
        Ok(())
    }
}

/// Incoming file routing mode synchronized across devices belonging to the same `UserId`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MultiDeviceFileMode {
    /// Route incoming files to the primary device (and explicitly enabled secondary devices);
    /// other devices only receive metadata cards unless claimed or pulled on demand.
    #[default]
    PrimaryDevice,
    /// Present incoming file prompts on all online devices; first device to accept/claim wins.
    AskAll,
}

/// Same-account multi-device incoming file policy snapshot (gated by `CAP_MULTI_DEVICE_FILE_POLICY`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MultiDeviceFilePolicySync {
    pub mode: MultiDeviceFileMode,
    /// `None` means automatically elect the earliest joined/installed desktop device.
    pub primary_device_id: Option<DeviceId>,
    /// Explicit per-device auto-receive overrides `(device_id, enabled)`, deduplicated and `<= 64`.
    pub per_device_auto_receive: Vec<(DeviceId, bool)>,
    /// Unix timestamp in milliseconds for Last-Write-Wins (LWW) conflict convergence.
    pub updated_at_ms: u64,
}

impl MultiDeviceFilePolicySync {
    pub fn validate(&self) -> Result<(), ProtoError> {
        if self.per_device_auto_receive.len() > MAX_MULTI_DEVICE_POLICY_ENTRIES {
            return Err(ProtoError::FieldTooLong {
                field: "per_device_auto_receive",
                actual: self.per_device_auto_receive.len(),
                max: MAX_MULTI_DEVICE_POLICY_ENTRIES,
            });
        }
        let mut seen = std::collections::HashSet::with_capacity(self.per_device_auto_receive.len());
        for (device_id, _) in &self.per_device_auto_receive {
            if !seen.insert(*device_id) {
                return Err(ProtoError::InvalidField {
                    field: "per_device_auto_receive",
                    reason: "duplicate device_id",
                });
            }
        }
        Ok(())
    }
}

/// Claim/completion notification for a file transfer (gated by `CAP_MULTI_DEVICE_FILE_POLICY`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileTransferClaimSync {
    pub transfer_id: String,
    pub claimed_by_device_id: DeviceId,
    /// `false` = transfer claimed/started (dismiss prompts on sibling devices);
    /// `true` = transfer completely received and persisted on disk (sender may mark `has_remote_copy`).
    pub completed: bool,
    pub blake3_hash: Option<HashBytes>,
    /// Unix timestamp in milliseconds for Last-Write-Wins (LWW) conflict convergence.
    pub updated_at_ms: u64,
}

impl FileTransferClaimSync {
    pub fn validate(&self) -> Result<(), ProtoError> {
        if self.transfer_id.is_empty()
            || self.transfer_id.len() > 128
            || self.transfer_id.trim() != self.transfer_id
            || self.transfer_id.contains('\0')
        {
            return Err(ProtoError::InvalidField {
                field: "transfer_id",
                reason: "must be trimmed, contain no NUL, and be 1..=128 bytes",
            });
        }
        Ok(())
    }
}

/// Single file or folder-entry metadata card synchronized across devices belonging to the same `UserId`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileTransferMetaItem {
    pub transfer_id: String,
    pub msg_id: String,
    pub conv_id: String,
    pub sender_uid: UserId,
    pub sender_did: DeviceId,
    pub origin_peer_did: DeviceId,
    pub file_name: String,
    pub rel_path: String,
    pub total_size: u64,
    pub chunk_size: u32,
    pub blake3_hash: Option<HashBytes>,
    pub created_at_ms: u64,
}

impl FileTransferMetaItem {
    pub fn validate(&self) -> Result<(), ProtoError> {
        if self.transfer_id.trim().is_empty() || self.transfer_id.len() > 128 {
            return Err(ProtoError::InvalidField {
                field: "transfer_id",
                reason: "must be non-empty and <= 128 bytes",
            });
        }
        if self.msg_id.trim().is_empty() || self.msg_id.len() > 128 {
            return Err(ProtoError::InvalidField {
                field: "msg_id",
                reason: "must be non-empty and <= 128 bytes",
            });
        }
        if self.conv_id.trim().is_empty() || self.conv_id.len() > 128 {
            return Err(ProtoError::InvalidField {
                field: "conv_id",
                reason: "must be non-empty and <= 128 bytes",
            });
        }
        if self.file_name.trim().is_empty() || self.file_name.len() > 255 {
            return Err(ProtoError::InvalidField {
                field: "file_name",
                reason: "must be non-empty and <= 255 bytes",
            });
        }
        if self.file_name.contains('\0')
            || self.file_name.contains('/')
            || self.file_name.contains('\\')
        {
            return Err(ProtoError::InvalidField {
                field: "file_name",
                reason: "must not contain path separators or NUL",
            });
        }
        if !(1..=MAX_CHUNK_SIZE).contains(&self.chunk_size) {
            return Err(ProtoError::InvalidField {
                field: "chunk_size",
                reason: "must be within 1..=MAX_CHUNK_SIZE",
            });
        }
        if self.rel_path.len() > 512 {
            return Err(ProtoError::FieldTooLong {
                field: "rel_path",
                actual: self.rel_path.len(),
                max: 512,
            });
        }
        if !self.rel_path.is_empty() {
            if self.rel_path.contains('\0') {
                return Err(ProtoError::InvalidField {
                    field: "rel_path",
                    reason: "must not contain NUL",
                });
            }
            if self.rel_path.starts_with('/') || self.rel_path.starts_with('\\') {
                return Err(ProtoError::InvalidField {
                    field: "rel_path",
                    reason: "must not start with an absolute path separator",
                });
            }
            let bytes = self.rel_path.as_bytes();
            if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
                return Err(ProtoError::InvalidField {
                    field: "rel_path",
                    reason: "must not start with a drive letter prefix",
                });
            }
            if self.rel_path.split(['/', '\\']).any(|seg| seg == "..") {
                return Err(ProtoError::InvalidField {
                    field: "rel_path",
                    reason: "must not contain parent directory traversal '..'",
                });
            }
        }
        Ok(())
    }
}

/// Batch of same-account file transfer metadata items (gated by `CAP_MULTI_DEVICE_FILE_PULL`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileTransferMetaSync {
    pub items: Vec<FileTransferMetaItem>,
}

impl FileTransferMetaSync {
    pub fn validate(&self) -> Result<(), ProtoError> {
        if self.items.len() > MAX_FILE_TRANSFER_META_ITEMS {
            return Err(ProtoError::FieldTooLong {
                field: "items",
                actual: self.items.len(),
                max: MAX_FILE_TRANSFER_META_ITEMS,
            });
        }
        for item in &self.items {
            item.validate()?;
        }
        Ok(())
    }
}

/// Request asking the original sender to re-stream a previously offered (`pending_manual`)
/// or paused file transfer over Stream `0x02`, reusing `transfer_id` for `.part` chunk resume.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilePullRequest {
    pub transfer_id: String,
}

impl FilePullRequest {
    pub fn validate(&self) -> Result<(), ProtoError> {
        let trimmed = self.transfer_id.trim();
        if trimmed.is_empty() || trimmed.len() > 128 {
            return Err(ProtoError::InvalidField {
                field: "transfer_id",
                reason: "must be 1..=128 bytes",
            });
        }
        Ok(())
    }
}

/// Response to [`FilePullRequest`] indicating whether the sender accepted and spawned a
/// resumable Stream `0x02` re-transfer or rejected with a readable error reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilePullResponse {
    /// Sender verified requester & source file and started streaming Stream `0x02`.
    Accepted {
        transfer_id: String,
        file_name: String,
        total_size: u64,
    },
    /// Sender declined the pull request with a human-readable error message.
    Rejected { transfer_id: String, reason: String },
}

impl FilePullResponse {
    pub fn transfer_id(&self) -> &str {
        match self {
            Self::Accepted { transfer_id, .. } | Self::Rejected { transfer_id, .. } => transfer_id,
        }
    }
}

/// Initial control handshake carrying `network_hash` isolation and `DeviceCert`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlHello {
    pub proto_version: u16,
    pub app_version: String,
    pub network_hash: HashBytes,
    pub device_cert: DeviceCert,
    pub capability_flags: u32,
    pub presence: PresenceStatus,
    pub profile_version: u64,
}

impl ControlHello {
    pub fn validate(&self) -> Result<(), ProtoError> {
        if self.proto_version == 0 {
            return Err(ProtoError::InvalidProtoVersion(self.proto_version));
        }
        if self.app_version.len() > MAX_APP_VERSION_BYTES {
            return Err(ProtoError::FieldTooLong {
                field: "app_version",
                actual: self.app_version.len(),
                max: MAX_APP_VERSION_BYTES,
            });
        }
        self.device_cert.validate()
    }
}

/// Reason a peer rejected a `ControlHello` handshake.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HandshakeRejectReason {
    NetworkMismatch,
    Blocked,
    InvalidCert,
    RevokedDevice,
    UnsupportedVersion,
}

/// Response to `ControlHello`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlHelloAck {
    pub accepted: bool,
    pub reject_reason: Option<HandshakeRejectReason>,
    pub proto_version: u16,
    pub app_version: String,
    pub device_cert: Option<DeviceCert>,
    pub capability_flags: u32,
    pub presence: PresenceStatus,
    pub profile_version: u64,
}

/// Pull request for updated peer profile metadata and optional avatar bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileRequest {
    pub need_avatar: bool,
}

/// Peer profile synchronization payload including status text and pre-cached offline notice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileSync {
    pub user_id: UserId,
    pub profile_version: u64,
    pub display_name: String,
    pub department: String,
    pub avatar_hash: Option<HashBytes>,
    pub avatar_bytes: Option<Vec<u8>>,
    pub presence: PresenceStatus,
    pub status_text: String,
    pub offline_notice: String,
    pub updated_at_ms: u64,
}

impl ProfileSync {
    pub fn validate(&self) -> Result<(), ProtoError> {
        if self.display_name.len() > MAX_DISPLAY_NAME_BYTES {
            return Err(ProtoError::FieldTooLong {
                field: "display_name",
                actual: self.display_name.len(),
                max: MAX_DISPLAY_NAME_BYTES,
            });
        }
        if self.department.len() > MAX_DEPARTMENT_BYTES {
            return Err(ProtoError::FieldTooLong {
                field: "department",
                actual: self.department.len(),
                max: MAX_DEPARTMENT_BYTES,
            });
        }
        if self.status_text.len() > MAX_STATUS_TEXT_BYTES {
            return Err(ProtoError::FieldTooLong {
                field: "status_text",
                actual: self.status_text.len(),
                max: MAX_STATUS_TEXT_BYTES,
            });
        }
        if self.offline_notice.len() > MAX_OFFLINE_NOTICE_BYTES {
            return Err(ProtoError::FieldTooLong {
                field: "offline_notice",
                actual: self.offline_notice.len(),
                max: MAX_OFFLINE_NOTICE_BYTES,
            });
        }
        Ok(())
    }
}

/// Message content kind matching `messages.msg_type` in SQLite schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum MessageKind {
    Text = 0,
    Image = 1,
    File = 2,
    Folder = 3,
    System = 4,
}

/// Chat message wire payload for direct messages, group chats, and self-sync.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub msg_id: String,
    pub conv_id: String,
    pub group_id: Option<String>,
    pub sender_uid: UserId,
    pub sender_did: DeviceId,
    pub msg_type: MessageKind,
    pub content: String,
    pub reply_to_id: Option<String>,
    pub mentions: Vec<UserId>,
    pub mention_all: bool,
    /// Loop-prevention flag: receiving an auto-reply must never trigger another auto-reply.
    pub is_auto_reply: bool,
    pub created_at_ms: u64,
}

/// Delivery acknowledgement sent when a peer persists an incoming message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryAck {
    pub msg_id: String,
    pub receiver_uid: UserId,
    pub receiver_did: DeviceId,
    pub delivered_at_ms: u64,
}

/// Read receipt covering one or more messages in a DM or group conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadReceipt {
    pub conv_id: String,
    pub msg_ids: Vec<String>,
    pub reader_uid: UserId,
    pub read_at_ms: u64,
}

/// Recall notification instructing peers to mark a previously sent message as recalled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageRecall {
    pub msg_id: String,
    pub conv_id: String,
    pub sender_uid: UserId,
    pub recalled_at_ms: u64,
}

/// High-priority office nudge/attention frame with optional custom message (`<= 200` chars).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NudgeFrame {
    pub nudge_id: String,
    pub conv_id: String,
    pub sender_uid: UserId,
    pub sender_did: DeviceId,
    pub message: String,
    pub sent_at_ms: u64,
}

impl NudgeFrame {
    pub fn validate(&self) -> Result<(), ProtoError> {
        if self.nudge_id.is_empty() {
            return Err(ProtoError::InvalidField {
                field: "nudge_id",
                reason: "must not be empty",
            });
        }
        let char_count = self.message.chars().count();
        if char_count > MAX_NUDGE_MESSAGE_CHARS {
            return Err(ProtoError::FieldTooLong {
                field: "message",
                actual: char_count,
                max: MAX_NUDGE_MESSAGE_CHARS,
            });
        }
        Ok(())
    }
}

/// Outcome reported back to the sender of a `NudgeFrame`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NudgeAckStatus {
    Delivered,
    SilencedByPresence,
    RateLimited,
    Disabled,
    Blocked,
}

/// Acknowledgement frame for a received `NudgeFrame`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NudgeAck {
    pub nudge_id: String,
    pub status: NudgeAckStatus,
    pub retry_after_secs: u16,
    pub acked_at_ms: u64,
}

/// Pinned group announcement update (linked with `msg_id` for read/unread member tracking).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupAnnouncement {
    pub group_id: String,
    pub msg_id: String,
    pub publisher_uid: UserId,
    pub announcement: String,
    pub announcement_at_ms: u64,
}

impl GroupAnnouncement {
    pub fn validate(&self) -> Result<(), ProtoError> {
        if self.group_id.is_empty() {
            return Err(ProtoError::InvalidField {
                field: "group_id",
                reason: "must not be empty",
            });
        }
        if self.announcement.len() > MAX_ANNOUNCEMENT_BYTES {
            return Err(ProtoError::FieldTooLong {
                field: "announcement",
                actual: self.announcement.len(),
                max: MAX_ANNOUNCEMENT_BYTES,
            });
        }
        Ok(())
    }
}

/// Decentralized group membership and metadata snapshot signed by the group owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupMetaSync {
    pub group_id: String,
    pub group_name: String,
    pub owner_uid: UserId,
    pub member_version: u64,
    pub members: Vec<UserId>,
    pub announcement: String,
    pub announcement_at_ms: u64,
    pub updated_at_ms: u64,
    #[serde(with = "crate::bytes64")]
    pub owner_signature: SignatureBytes,
}

#[derive(Serialize)]
struct GroupMetaSigningPayload<'a> {
    group_id: &'a str,
    group_name: &'a str,
    owner_uid: &'a UserId,
    member_version: u64,
    members: &'a [UserId],
    announcement: &'a str,
    announcement_at_ms: u64,
    updated_at_ms: u64,
}

impl GroupMetaSync {
    pub fn signing_bytes(&self) -> Result<Vec<u8>, ProtoError> {
        let payload = GroupMetaSigningPayload {
            group_id: &self.group_id,
            group_name: &self.group_name,
            owner_uid: &self.owner_uid,
            member_version: self.member_version,
            members: &self.members,
            announcement: &self.announcement,
            announcement_at_ms: self.announcement_at_ms,
            updated_at_ms: self.updated_at_ms,
        };
        let encoded = postcard::to_allocvec(&payload)?;
        let mut out = Vec::with_capacity(DOMAIN_GROUP_MEMBERS_V1.len() + encoded.len());
        out.extend_from_slice(DOMAIN_GROUP_MEMBERS_V1);
        out.extend_from_slice(&encoded);
        Ok(out)
    }
}

/// Decentralized group metadata V2 snapshot signed by any authorized device belonging to
/// `owner_uid` via `signer_cert` + `dev_sk` (gated by `CAP_GROUP_PROFILE`).
///
/// Enables paired secondary devices (without `user_sk`) to create groups and update group
/// membership, while carrying group `description` and `avatar_hash` (plus optional `avatar_bytes`
/// during avatar updates or in response to [`GroupAvatarRequest`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupMetaSyncV2 {
    pub group_id: String,
    pub group_name: String,
    pub description: String,
    pub avatar_hash: Option<HashBytes>,
    pub avatar_bytes: Option<Vec<u8>>,
    pub owner_uid: UserId,
    pub member_version: u64,
    pub members: Vec<UserId>,
    pub announcement: String,
    pub announcement_at_ms: u64,
    pub updated_at_ms: u64,
    pub signer_cert: DeviceCert,
    #[serde(with = "crate::bytes64")]
    pub signer_signature: SignatureBytes,
}

#[derive(Serialize)]
struct GroupMetaV2SigningPayload<'a> {
    group_id: &'a str,
    group_name: &'a str,
    description: &'a str,
    avatar_hash: &'a Option<HashBytes>,
    owner_uid: &'a UserId,
    member_version: u64,
    members: &'a [UserId],
    announcement: &'a str,
    announcement_at_ms: u64,
    updated_at_ms: u64,
    signer_dev_pk: &'a PublicKeyBytes,
}

impl GroupMetaSyncV2 {
    pub fn validate(&self) -> Result<(), ProtoError> {
        validate_group_id(&self.group_id)?;
        let trimmed_name = self.group_name.trim();
        if trimmed_name.is_empty() {
            return Err(ProtoError::InvalidField {
                field: "group_name",
                reason: "must not be empty",
            });
        }
        if self.group_name.len() > MAX_GROUP_NAME_BYTES {
            return Err(ProtoError::FieldTooLong {
                field: "group_name",
                actual: self.group_name.len(),
                max: MAX_GROUP_NAME_BYTES,
            });
        }
        if self.description.len() > MAX_GROUP_DESCRIPTION_BYTES {
            return Err(ProtoError::FieldTooLong {
                field: "description",
                actual: self.description.len(),
                max: MAX_GROUP_DESCRIPTION_BYTES,
            });
        }
        if self.announcement.len() > MAX_ANNOUNCEMENT_BYTES {
            return Err(ProtoError::FieldTooLong {
                field: "announcement",
                actual: self.announcement.len(),
                max: MAX_ANNOUNCEMENT_BYTES,
            });
        }
        if let Some(bytes) = &self.avatar_bytes
            && bytes.len() > MAX_GROUP_AVATAR_BYTES
        {
            return Err(ProtoError::FieldTooLong {
                field: "avatar_bytes",
                actual: bytes.len(),
                max: MAX_GROUP_AVATAR_BYTES,
            });
        }
        self.signer_cert.validate()?;
        Ok(())
    }

    pub fn signing_bytes(&self) -> Result<Vec<u8>, ProtoError> {
        let payload = GroupMetaV2SigningPayload {
            group_id: &self.group_id,
            group_name: &self.group_name,
            description: &self.description,
            avatar_hash: &self.avatar_hash,
            owner_uid: &self.owner_uid,
            member_version: self.member_version,
            members: &self.members,
            announcement: &self.announcement,
            announcement_at_ms: self.announcement_at_ms,
            updated_at_ms: self.updated_at_ms,
            signer_dev_pk: &self.signer_cert.dev_pk,
        };
        let encoded = postcard::to_allocvec(&payload)?;
        let mut out = Vec::with_capacity(DOMAIN_GROUP_META_V2.len() + encoded.len());
        out.extend_from_slice(DOMAIN_GROUP_META_V2);
        out.extend_from_slice(&encoded);
        Ok(out)
    }

    /// Returns a clone without `avatar_bytes` for lightweight in-memory caching and metadata sync.
    pub fn without_avatar_bytes(&self) -> Self {
        let mut cloned = self.clone();
        cloned.avatar_bytes = None;
        cloned
    }
}

/// On-demand pull request for a group's avatar CAS blob (gated by `CAP_GROUP_PROFILE`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupAvatarRequest {
    pub group_id: String,
    pub expected_hash: HashBytes,
}

impl GroupAvatarRequest {
    pub fn validate(&self) -> Result<(), ProtoError> {
        validate_group_id(&self.group_id)
    }
}

fn validate_group_id(group_id: &str) -> Result<(), ProtoError> {
    if group_id.is_empty()
        || group_id.len() > 128
        || group_id.trim() != group_id
        || group_id.contains('\0')
    {
        return Err(ProtoError::InvalidField {
            field: "group_id",
            reason: "must be trimmed, contain no NUL, and be 1..=128 bytes",
        });
    }
    Ok(())
}

/// Scope for clock-skew-tolerant incremental message catch-up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncScope {
    SelfAccount,
    Group { group_id: String },
}

/// Request incremental history starting at `since_ts_ms` (typically `last_msg_ts - 600_000ms`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncRequest {
    pub scope: SyncScope,
    pub since_ts_ms: u64,
    pub limit: u32,
}

/// Telegram-style emoji reaction toggle on a message (with tombstone support for multi-device sync).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageReaction {
    pub msg_id: String,
    pub conv_id: String,
    pub user_id: UserId,
    pub emoji: String,
    pub removed: bool,
    pub updated_at_ms: u64,
}

impl MessageReaction {
    pub fn validate(&self) -> Result<(), ProtoError> {
        if self.msg_id.is_empty() {
            return Err(ProtoError::InvalidField {
                field: "msg_id",
                reason: "must not be empty",
            });
        }
        if self.emoji.trim().is_empty() {
            return Err(ProtoError::InvalidField {
                field: "emoji",
                reason: "must not be empty",
            });
        }
        if self.emoji.len() > MAX_REACTION_EMOJI_BYTES {
            return Err(ProtoError::FieldTooLong {
                field: "emoji",
                actual: self.emoji.len(),
                max: MAX_REACTION_EMOJI_BYTES,
            });
        }
        Ok(())
    }
}

/// Interactive action applied to a collaborative card message (Strong Ack Notice, Poll, or Jielong).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CardActionKind {
    /// Recipient confirms "已收到" on a strong-ack notification card.
    AckConfirm,
    /// Participant sets their selected option IDs on a single- or multi-choice poll (empty clears vote).
    PollVote { option_ids: Vec<String> },
    /// Participant submits or updates their jielong entry (empty text withdraws entry).
    JielongSubmit { text: String },
    /// Card author closes the poll or jielong against further submissions.
    PollClose,
}

/// Wire frame synchronizing an interactive collaborative card action with LWW timestamp semantics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardAction {
    pub msg_id: String,
    pub conv_id: String,
    pub user_id: UserId,
    pub action: CardActionKind,
    pub updated_at_ms: u64,
}

impl CardAction {
    pub fn validate(&self) -> Result<(), ProtoError> {
        if self.msg_id.is_empty() {
            return Err(ProtoError::InvalidField {
                field: "msg_id",
                reason: "must not be empty",
            });
        }
        match &self.action {
            CardActionKind::AckConfirm | CardActionKind::PollClose => Ok(()),
            CardActionKind::PollVote { option_ids } => {
                if option_ids.len() > MAX_POLL_OPTIONS {
                    return Err(ProtoError::FieldTooLong {
                        field: "option_ids",
                        actual: option_ids.len(),
                        max: MAX_POLL_OPTIONS,
                    });
                }
                for opt in option_ids {
                    if opt.is_empty() || opt.len() > 64 {
                        return Err(ProtoError::InvalidField {
                            field: "option_ids",
                            reason: "option id must be 1..=64 bytes",
                        });
                    }
                }
                Ok(())
            }
            CardActionKind::JielongSubmit { text } => {
                let count = text.chars().count();
                if count > MAX_CARD_TEXT_CHARS {
                    return Err(ProtoError::FieldTooLong {
                        field: "text",
                        actual: count,
                        max: MAX_CARD_TEXT_CHARS,
                    });
                }
                Ok(())
            }
        }
    }
}

/// Interactive action applied to a live group raffle / draw card (Fix-5B).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RaffleActionKind {
    /// Mode 1 (Signup Joint Draw): Member joins and contributes a 32-byte random nonce.
    SignupJoin { nonce: HashBytes },
    /// Mode 1 (Signup Joint Draw): Host freezes the participating `(user_id, nonce)` set and triggers draw.
    SignupFinalize {
        participants: Vec<(UserId, HashBytes)>,
    },
    /// Mode 2 (Blind Box): Member requests an unclaimed lot slot from the host.
    BlindBoxDrawRequest { draw_nonce: HashBytes },
    /// Mode 2 (Blind Box): Host assigns an unclaimed slot index to `drawer_uid` (without replacement).
    /// `lot_text` is `Some(...)` for Immediate reveal mode, or `None` for AfterAllDrawn until reveal.
    BlindBoxDrawAssign {
        drawer_uid: UserId,
        slot_index: u16,
        lot_text: Option<String>,
        drawn_at_ms: u64,
    },
    /// Mode 2 (Blind Box): Host publishes `host_seed` so every member can verify `BLAKE3(host_seed) == seed_commit`.
    BlindBoxReveal { host_seed: HashBytes },
}

/// Wire frame synchronizing an interactive group raffle action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RaffleAction {
    pub msg_id: String,
    pub conv_id: String,
    pub user_id: UserId,
    pub action: RaffleActionKind,
    pub updated_at_ms: u64,
}

impl RaffleAction {
    pub fn validate(&self) -> Result<(), ProtoError> {
        if self.msg_id.is_empty() {
            return Err(ProtoError::InvalidField {
                field: "msg_id",
                reason: "must not be empty",
            });
        }
        match &self.action {
            RaffleActionKind::SignupJoin { .. }
            | RaffleActionKind::BlindBoxDrawRequest { .. }
            | RaffleActionKind::BlindBoxReveal { .. } => Ok(()),
            RaffleActionKind::SignupFinalize { participants } => {
                if participants.is_empty() {
                    return Err(ProtoError::InvalidField {
                        field: "participants",
                        reason: "must include at least 1 participant",
                    });
                }
                if participants.len() > MAX_RAFFLE_PARTICIPANTS {
                    return Err(ProtoError::FieldTooLong {
                        field: "participants",
                        actual: participants.len(),
                        max: MAX_RAFFLE_PARTICIPANTS,
                    });
                }
                let mut seen = std::collections::HashSet::with_capacity(participants.len());
                for (uid, _) in participants {
                    if !seen.insert(*uid) {
                        return Err(ProtoError::InvalidField {
                            field: "participants",
                            reason: "duplicate participant user_id",
                        });
                    }
                }
                Ok(())
            }
            RaffleActionKind::BlindBoxDrawAssign {
                slot_index,
                lot_text,
                ..
            } => {
                if (*slot_index as usize) >= MAX_RAFFLE_POOL_ITEMS {
                    return Err(ProtoError::InvalidField {
                        field: "slot_index",
                        reason: "exceeds MAX_RAFFLE_POOL_ITEMS",
                    });
                }
                if let Some(text) = lot_text {
                    let count = text.chars().count();
                    if count > MAX_RAFFLE_ITEM_CHARS {
                        return Err(ProtoError::FieldTooLong {
                            field: "lot_text",
                            actual: count,
                            max: MAX_RAFFLE_ITEM_CHARS,
                        });
                    }
                }
                Ok(())
            }
        }
    }
}

/// Batch of messages, read receipts, recalls, reactions, card actions, and raffle actions returned for `SyncRequest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncBatch {
    pub scope: SyncScope,
    pub messages: Vec<ChatMessage>,
    pub read_receipts: Vec<ReadReceipt>,
    pub recalls: Vec<MessageRecall>,
    pub has_more: bool,
    pub next_since_ts_ms: u64,
    #[serde(default)]
    pub reactions: Vec<MessageReaction>,
    #[serde(default)]
    pub card_actions: Vec<CardAction>,
    #[serde(default)]
    pub raffle_actions: Vec<RaffleAction>,
}
