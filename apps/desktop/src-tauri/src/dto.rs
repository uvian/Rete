use std::collections::BTreeMap;

use lm_core::id_to_hex;
use lm_net::{NicSnapshot, PeerRoute, RelayStats, Route};
use lm_proto::{DeviceType, MultiDeviceFileMode, PresenceStatus};
use lm_storage::{
    ConversationRecord, ConversationType, FileTransferRecord, GroupMemberRecord, GroupReadStatus,
    GroupRecord, GroupRole, MessageRecord, MessageStatus, MessageType, PeerRecord,
    TransferDirection, TransferState,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiPresence {
    Online,
    Busy,
    Away,
    DoNotDisturb,
    Invisible,
}

impl From<PresenceStatus> for UiPresence {
    fn from(value: PresenceStatus) -> Self {
        match value {
            PresenceStatus::Online => Self::Online,
            PresenceStatus::Busy => Self::Busy,
            PresenceStatus::Away => Self::Away,
            PresenceStatus::DoNotDisturb => Self::DoNotDisturb,
            PresenceStatus::Invisible => Self::Invisible,
        }
    }
}

impl From<UiPresence> for PresenceStatus {
    fn from(value: UiPresence) -> Self {
        match value {
            UiPresence::Online => Self::Online,
            UiPresence::Busy => Self::Busy,
            UiPresence::Away => Self::Away,
            UiPresence::DoNotDisturb => Self::DoNotDisturb,
            UiPresence::Invisible => Self::Invisible,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiDeviceType {
    Desktop,
    Android,
}

impl From<DeviceType> for UiDeviceType {
    fn from(value: DeviceType) -> Self {
        match value {
            DeviceType::Desktop => Self::Desktop,
            DeviceType::Android => Self::Android,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiConnectionKind {
    Direct,
    Relayed,
    Offline,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OnlineDeviceDto {
    pub device_id: String,
    pub device_name: String,
    pub device_type: UiDeviceType,
    pub presence: UiPresence,
    pub connection_kind: UiConnectionKind,
    pub address: String,
    pub bridge_id: Option<String>,
    pub bridge_addr: Option<String>,
    pub bridge_load: Option<u8>,
    pub rtt_ms: Option<u16>,
}

impl OnlineDeviceDto {
    pub fn from_route(route: &PeerRoute) -> Self {
        match &route.route {
            Route::Direct(addr) => Self {
                device_id: id_to_hex(&route.device_id),
                device_name: route.device_name.clone(),
                device_type: route.device_type.into(),
                presence: route.presence.into(),
                connection_kind: UiConnectionKind::Direct,
                address: addr.to_string(),
                bridge_id: None,
                bridge_addr: None,
                bridge_load: None,
                rtt_ms: None,
            },
            Route::Relayed {
                bridge_id,
                bridge_addr,
                bridge_load,
                rtt_ms,
                ..
            } => Self {
                device_id: id_to_hex(&route.device_id),
                device_name: route.device_name.clone(),
                device_type: route.device_type.into(),
                presence: route.presence.into(),
                connection_kind: UiConnectionKind::Relayed,
                address: bridge_addr.to_string(),
                bridge_id: Some(id_to_hex(bridge_id)),
                bridge_addr: Some(bridge_addr.to_string()),
                bridge_load: Some(*bridge_load),
                rtt_ms: Some(*rtt_ms),
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelfProfileDto {
    pub user_id: String,
    pub device_id: String,
    pub device_name: String,
    pub display_name: String,
    pub department: String,
    pub avatar_hash: Option<String>,
    pub status_text: String,
    pub offline_notice: String,
    pub presence: UiPresence,
    pub has_master_user_key: bool,
    pub data_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerDto {
    pub user_id: String,
    pub display_name: String,
    pub remark: String,
    pub department: String,
    pub avatar_hash: Option<String>,
    pub status_text: String,
    pub offline_notice: String,
    pub is_blocked: bool,
    pub is_self: bool,
    pub is_online: bool,
    pub presence: UiPresence,
    pub connection_kind: UiConnectionKind,
    pub primary_address: Option<String>,
    pub bridge_summary: Option<String>,
    pub online_devices: Vec<OnlineDeviceDto>,
    pub updated_at: i64,
}

impl PeerDto {
    pub fn from_record_and_routes(record: &PeerRecord, routes: &[PeerRoute]) -> Self {
        let mut online_devices: Vec<OnlineDeviceDto> =
            routes.iter().map(OnlineDeviceDto::from_route).collect();
        online_devices.sort_by_key(|d| match d.connection_kind {
            UiConnectionKind::Direct => 0u8,
            UiConnectionKind::Relayed => 1u8,
            UiConnectionKind::Offline => 2u8,
        });

        let visible_devices: Vec<OnlineDeviceDto> = online_devices
            .iter()
            .filter(|d| !matches!(d.presence, UiPresence::Invisible))
            .cloned()
            .collect();
        let all_invisible = !online_devices.is_empty() && visible_devices.is_empty();
        let is_online = !visible_devices.is_empty();
        let best = visible_devices.first();
        let connection_kind = best
            .map(|d| d.connection_kind.clone())
            .unwrap_or(UiConnectionKind::Offline);
        let presence = if all_invisible {
            UiPresence::Invisible
        } else {
            best.map(|d| d.presence.clone())
                .unwrap_or(UiPresence::Online)
        };
        let primary_address = best.map(|d| d.address.clone());
        let bridge_summary = best.and_then(|d| {
            d.bridge_addr.as_ref().map(|addr| {
                let rtt = d.rtt_ms.unwrap_or(0);
                let load = d.bridge_load.unwrap_or(0);
                format!("{addr} · {rtt}ms · 负载 {load}%")
            })
        });
        let exposed_devices = if all_invisible {
            Vec::new()
        } else {
            visible_devices
        };

        Self {
            user_id: record.user_id.clone(),
            display_name: record.display_name.clone(),
            remark: record.remark.clone(),
            department: record.department.clone(),
            avatar_hash: record.avatar_hash.clone(),
            status_text: record.status_text.clone(),
            offline_notice: record.offline_notice.clone(),
            is_blocked: record.is_blocked,
            is_self: record.is_self,
            is_online,
            presence,
            connection_kind,
            primary_address,
            bridge_summary,
            online_devices: exposed_devices,
            updated_at: record.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DraftDto {
    pub conv_id: String,
    pub content: String,
    pub reply_to_id: Option<String>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationDto {
    pub conv_id: String,
    pub conv_type: ConversationType,
    pub title: String,
    pub peer_user_id: Option<String>,
    pub group_id: Option<String>,
    pub avatar_hash: Option<String>,
    pub is_pinned: bool,
    pub is_muted: bool,
    pub unread_count: i64,
    pub last_msg_id: Option<String>,
    pub last_msg_preview: String,
    pub last_msg_at: i64,
    pub draft_content: Option<String>,
    pub has_unread_mention: bool,
    pub unread_mention_type: Option<String>,
}

impl ConversationDto {
    pub fn from_record(
        rec: ConversationRecord,
        last_msg_preview: String,
        draft_content: Option<String>,
    ) -> Self {
        let peer_user_id = rec.conv_id.strip_prefix("dm:").map(ToString::to_string);
        let group_id = rec.conv_id.strip_prefix("grp:").map(ToString::to_string);
        Self {
            conv_id: rec.conv_id,
            conv_type: rec.conv_type,
            title: rec.title,
            peer_user_id,
            group_id,
            avatar_hash: None,
            is_pinned: rec.is_pinned,
            is_muted: rec.is_muted,
            unread_count: rec.unread_count,
            last_msg_id: rec.last_msg_id,
            last_msg_preview,
            last_msg_at: rec.last_msg_at,
            draft_content,
            has_unread_mention: false,
            unread_mention_type: None,
        }
    }

    pub fn with_avatar_hash(mut self, avatar_hash: Option<String>) -> Self {
        self.avatar_hash = avatar_hash;
        self
    }

    pub fn with_unread_mention(mut self, mention_type: Option<String>) -> Self {
        if self.unread_count > 0
            && let Some(kind) = mention_type
        {
            self.has_unread_mention = true;
            self.unread_mention_type = Some(kind);
        } else {
            self.has_unread_mention = false;
            self.unread_mention_type = None;
        }
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupMemberDto {
    pub user_id: String,
    pub display_name: String,
    pub role: GroupRole,
    pub joined_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupDto {
    pub group_id: String,
    pub conv_id: String,
    pub name: String,
    pub description: String,
    pub avatar_hash: Option<String>,
    pub owner_uid: String,
    pub member_version: i64,
    pub announcement: String,
    pub announcement_at: i64,
    pub members: Vec<GroupMemberDto>,
    pub updated_at: i64,
}

impl GroupDto {
    pub fn from_records(
        group: GroupRecord,
        name: String,
        members: Vec<(GroupMemberRecord, String)>,
    ) -> Self {
        Self {
            group_id: group.group_id,
            conv_id: group.conv_id,
            name,
            description: group.description,
            avatar_hash: group.avatar_hash,
            owner_uid: group.owner_uid,
            member_version: group.member_version,
            announcement: group.announcement,
            announcement_at: group.announcement_at,
            members: members
                .into_iter()
                .map(|(m, display_name)| GroupMemberDto {
                    user_id: m.user_id,
                    display_name,
                    role: m.role,
                    joined_at: m.joined_at,
                })
                .collect(),
            updated_at: group.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferDto {
    pub transfer_id: String,
    pub msg_id: String,
    pub conv_id: Option<String>,
    pub direction: TransferDirection,
    pub peer_did: String,
    pub peer_name: String,
    pub file_name: String,
    pub rel_path: String,
    pub total_size: u64,
    pub chunk_size: u32,
    pub blake3_hash: Option<String>,
    pub local_path: String,
    pub local_exists: bool,
    pub transferred: u64,
    pub state: TransferState,
    pub connection_kind: UiConnectionKind,
    pub is_image: bool,
    pub has_remote_copy: bool,
    pub updated_at: i64,
}

impl TransferDto {
    pub fn from_record(
        rec: FileTransferRecord,
        conv_id: Option<String>,
        peer_name: String,
        connection_kind: UiConnectionKind,
        local_exists: bool,
    ) -> Self {
        let is_image = is_image_file_name(&rec.file_name);
        Self {
            transfer_id: rec.transfer_id,
            msg_id: rec.msg_id,
            conv_id,
            direction: rec.direction,
            peer_did: rec.peer_did,
            peer_name,
            file_name: rec.file_name,
            rel_path: rec.rel_path,
            total_size: rec.total_size,
            chunk_size: rec.chunk_size,
            blake3_hash: rec.blake3_hash,
            local_path: rec.local_path,
            local_exists,
            transferred: rec.transferred,
            state: rec.state,
            connection_kind,
            is_image,
            has_remote_copy: rec.has_remote_copy,
            updated_at: rec.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MultiDeviceFilePolicyDto {
    pub mode: MultiDeviceFileMode,
    pub primary_device_id: Option<String>,
    pub effective_primary_device_id: Option<String>,
    pub per_device_auto_receive: BTreeMap<String, bool>,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateMultiDeviceFilePolicyRequest {
    pub mode: MultiDeviceFileMode,
    #[serde(default)]
    pub primary_device_id: Option<String>,
    #[serde(default)]
    pub per_device_auto_receive: BTreeMap<String, bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RevealFileResultDto {
    /// `"revealed"` | `"parent_opened"` | `"missing_with_parent"` | `"not_found"`
    pub status: String,
    pub message: Option<String>,
    pub parent_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplyPreviewDto {
    pub msg_id: String,
    pub sender_uid: String,
    pub sender_name: String,
    pub msg_type: MessageType,
    pub summary: String,
    pub image_path: Option<String>,
    pub file_name: Option<String>,
    pub is_recalled: bool,
    pub is_deleted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageReactionDto {
    pub emoji: String,
    pub count: usize,
    pub reacted_by_me: bool,
    pub reactor_names: Vec<String>,
    pub reactor_uids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StickerMetaDto {
    pub cas_hash: String,
    pub mime_type: String,
    pub width: u32,
    pub height: u32,
    pub name: String,
    pub local_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomStickerDto {
    pub sticker_id: String,
    pub cas_hash: String,
    pub name: String,
    pub mime_type: String,
    pub width: u32,
    pub height: u32,
    pub sort_order: i64,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AckMemberDto {
    pub user_id: String,
    pub display_name: String,
    pub acked_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AckNoticeCardDto {
    pub title: String,
    pub my_acked: bool,
    pub confirmed_count: usize,
    pub total_target_count: usize,
    pub confirmed_members: Vec<AckMemberDto>,
    pub unconfirmed_members: Vec<AckMemberDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PollOptionDto {
    pub id: String,
    pub label: String,
    pub vote_count: usize,
    pub voted_by_me: bool,
    pub voter_names: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PollJielongEntryDto {
    pub user_id: String,
    pub display_name: String,
    pub text: String,
    pub updated_at: i64,
    pub is_mine: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PollCardDto {
    pub mode: lm_core::PollMode,
    pub title: String,
    pub description: String,
    pub closed: bool,
    pub can_close: bool,
    pub total_participants: usize,
    pub options: Vec<PollOptionDto>,
    pub my_vote_option_ids: Vec<String>,
    pub jielong_entries: Vec<PollJielongEntryDto>,
    pub my_jielong_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RaffleParticipantDto {
    pub user_id: String,
    pub display_name: String,
    pub nonce_short: String,
    pub joined_at: i64,
    pub is_mine: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RaffleGroupTeamDto {
    pub index: usize,
    pub members: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RaffleBlindBoxDrawDto {
    pub drawer_uid: String,
    pub display_name: String,
    pub slot_index: u16,
    pub lot_text: Option<String>,
    pub drawn_at: i64,
    pub is_mine: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RaffleUnclaimedLotDto {
    pub slot_index: u16,
    pub lot_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RaffleCardDto {
    pub mode: lm_core::RaffleCardMode,
    pub title: String,
    pub description: String,
    pub finalized: bool,
    pub finalized_at: i64,
    pub is_host: bool,
    pub can_finalize: bool,

    // Mode 1: Signup Joint Draw
    pub sub_mode: Option<lm_core::RaffleSubMode>,
    pub draw_count: u16,
    pub group_count: u16,
    pub max_participants: Option<u16>,
    pub joined_by_me: bool,
    pub participants: Vec<RaffleParticipantDto>,
    pub winners: Vec<String>,
    pub ordered_names: Vec<String>,
    pub teams: Vec<RaffleGroupTeamDto>,
    pub combined_seed_short: Option<String>,
    pub signup_verified: bool,

    // Mode 2: Blind Box
    pub reveal_mode: Option<lm_core::BlindBoxRevealMode>,
    pub pool_total: usize,
    pub remaining_count: usize,
    pub drawn_by_me: bool,
    pub my_lot_text: Option<String>,
    pub my_slot_index: Option<u16>,
    pub seed_commit_short: Option<String>,
    pub revealed_seed_short: Option<String>,
    pub blind_box_verified: bool,
    pub can_reveal_early: bool,
    pub draws: Vec<RaffleBlindBoxDrawDto>,
    pub unclaimed_lots: Vec<RaffleUnclaimedLotDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardEntryDto {
    pub entry_id: String,
    pub content_kind: String,
    pub text_content: String,
    pub cas_hash: Option<String>,
    pub byte_size: u64,
    pub is_pinned: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardMonitorStatusDto {
    pub paused: bool,
    pub ignore_sensitive: bool,
    pub total_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuickPhraseDto {
    pub phrase_id: String,
    pub category: String,
    pub title: String,
    pub content: String,
    pub sort_order: i64,
    pub use_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BurnCardDto {
    pub ttl_secs: u32,
    pub revealed_at_ms: Option<i64>,
    pub expires_at_ms: Option<i64>,
    pub burned: bool,
    pub is_image: bool,
    pub media_mime: Option<String>,
    pub media_size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageDto {
    pub msg_id: String,
    pub conv_id: String,
    pub sender_uid: String,
    pub sender_did: String,
    pub sender_name: String,
    pub msg_type: MessageType,
    pub content: String,
    pub extra_json: Option<String>,
    pub sticker: Option<StickerMetaDto>,
    pub ack_card: Option<AckNoticeCardDto>,
    pub poll_card: Option<PollCardDto>,
    pub raffle_card: Option<RaffleCardDto>,
    pub burn_card: Option<BurnCardDto>,
    pub reply_to_id: Option<String>,
    pub reply_preview: Option<ReplyPreviewDto>,
    pub mentions: Vec<String>,
    pub mention_all: bool,
    pub status: MessageStatus,
    /// Display & monotonic local sorting timestamp (UTC ms on this device).
    pub created_at: i64,
    /// Original sender timestamp carried on the wire (preserved for diagnostics/sync).
    pub origin_created_at: i64,
    pub read_count: usize,
    pub transfers: Vec<TransferDto>,
    pub reactions: Vec<MessageReactionDto>,
}

impl MessageDto {
    #[allow(clippy::too_many_arguments)]
    pub fn from_record(
        rec: MessageRecord,
        sender_name: String,
        self_uid_hex: &str,
        read_count: usize,
        transfers: Vec<TransferDto>,
        reply_preview: Option<ReplyPreviewDto>,
        reactions: Vec<MessageReactionDto>,
        ack_card: Option<AckNoticeCardDto>,
        poll_card: Option<PollCardDto>,
        raffle_card: Option<RaffleCardDto>,
        cas_dir: &std::path::Path,
    ) -> Self {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        Self::from_record_at(
            rec,
            sender_name,
            self_uid_hex,
            read_count,
            transfers,
            reply_preview,
            reactions,
            ack_card,
            poll_card,
            raffle_card,
            cas_dir,
            now_ms,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn from_record_at(
        mut rec: MessageRecord,
        sender_name: String,
        self_uid_hex: &str,
        read_count: usize,
        transfers: Vec<TransferDto>,
        reply_preview: Option<ReplyPreviewDto>,
        reactions: Vec<MessageReactionDto>,
        ack_card: Option<AckNoticeCardDto>,
        poll_card: Option<PollCardDto>,
        raffle_card: Option<RaffleCardDto>,
        cas_dir: &std::path::Path,
        now_ms: i64,
    ) -> Self {
        let mut sanitized_extra_json = rec.extra_json.take();
        let burn_card = sanitized_extra_json
            .as_deref()
            .and_then(lm_core::BurnExtra::parse)
            .map(|mut b| {
                let is_burned_or_expired = b.burned || b.is_expired_at(now_ms);
                if is_burned_or_expired {
                    b.burned = true;
                    b.media_mime = None;
                    b.media_size = None;
                }
                // Never leak internal `burn_media/` filenames over IPC.
                b.media_file = None;
                if let Ok(stripped) = b.to_extra_json() {
                    sanitized_extra_json = Some(stripped);
                }
                BurnCardDto {
                    ttl_secs: b.ttl_secs,
                    revealed_at_ms: b.revealed_at_ms,
                    expires_at_ms: b.expires_at_ms,
                    burned: is_burned_or_expired,
                    is_image: rec.msg_type == MessageType::Image,
                    media_mime: b.media_mime,
                    media_size: b.media_size,
                }
            });
        // Defense-in-depth: never send burned, expired, or unrevealed receiver plaintext over IPC.
        if let Some(ref burn) = burn_card {
            let is_self = rec.sender_uid.eq_ignore_ascii_case(self_uid_hex);
            if burn.burned || (!is_self && burn.revealed_at_ms.is_none()) {
                rec.content.clear();
            }
        }
        let sticker = sanitized_extra_json
            .as_deref()
            .and_then(lm_core::StickerExtra::parse)
            .map(|s| {
                let local_path = lm_storage::cas_object_path(cas_dir, &s.cas_hash)
                    .ok()
                    .map(|p| p.to_string_lossy().into_owned());
                StickerMetaDto {
                    cas_hash: s.cas_hash,
                    mime_type: s.mime_type,
                    width: s.width,
                    height: s.height,
                    name: s.name,
                    local_path,
                }
            });
        let (mentions, mention_all) = sanitized_extra_json
            .as_deref()
            .and_then(lm_core::MentionsExtra::parse)
            .map(|m| (m.user_ids, m.all))
            .unwrap_or_default();
        let created_at = rec.effective_sort_ts();
        let origin_created_at = rec.created_at;
        Self {
            msg_id: rec.msg_id,
            conv_id: rec.conv_id,
            sender_uid: rec.sender_uid,
            sender_did: rec.sender_did,
            sender_name,
            msg_type: rec.msg_type,
            content: rec.content,
            extra_json: sanitized_extra_json,
            sticker,
            ack_card,
            poll_card,
            raffle_card,
            burn_card,
            reply_to_id: rec.reply_to_id,
            reply_preview,
            mentions,
            mention_all,
            status: rec.status,
            created_at,
            origin_created_at,
            read_count,
            transfers,
            reactions,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupReadMemberDto {
    pub user_id: String,
    pub display_name: String,
    pub read_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupReadStatusDto {
    pub group_id: String,
    pub msg_id: String,
    pub read_members: Vec<GroupReadMemberDto>,
    pub unread_members: Vec<GroupReadMemberDto>,
    pub read_count: usize,
    pub unread_count: usize,
    pub total_target_count: usize,
}

impl GroupReadStatusDto {
    pub fn from_status(status: GroupReadStatus, resolve_name: impl Fn(&str) -> String) -> Self {
        let read_members = status
            .read_members
            .into_iter()
            .map(|m| GroupReadMemberDto {
                display_name: resolve_name(&m.user_id),
                user_id: m.user_id,
                read_at: Some(m.read_at),
            })
            .collect();
        let unread_members = status
            .unread_members
            .into_iter()
            .map(|uid| GroupReadMemberDto {
                display_name: resolve_name(&uid),
                user_id: uid,
                read_at: None,
            })
            .collect();

        Self {
            group_id: status.group_id,
            msg_id: status.msg_id,
            read_members,
            unread_members,
            read_count: status.read_count,
            unread_count: status.unread_count,
            total_target_count: status.total_target_count,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NicDto {
    pub name: String,
    pub ip: String,
    pub netmask: String,
    pub subnet: String,
    pub prefix_len: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkStatusDto {
    pub online_peer_count: usize,
    pub online_device_count: usize,
    pub is_bridge: bool,
    pub relay_enabled: bool,
    pub relay_bytes_per_sec: u64,
    pub relay_active_streams: usize,
    pub relay_max_streams: usize,
    pub relay_total_bytes: u64,
    pub relay_bridge_load: u8,
    pub quic_addr: String,
    pub discovery_addr: String,
    pub nics: Vec<NicDto>,
}

impl NetworkStatusDto {
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        online_peer_count: usize,
        online_device_count: usize,
        nic_snapshot: NicSnapshot,
        relay_enabled: bool,
        relay_bytes_per_sec: u64,
        relay_stats: RelayStats,
        quic_addr: String,
        discovery_addr: String,
    ) -> Self {
        let nics = nic_snapshot
            .nics
            .into_iter()
            .map(|n| NicDto {
                name: n.name,
                ip: n.ip.to_string(),
                netmask: n.netmask.to_string(),
                subnet: format!("{}/{}", n.network, n.prefix_len),
                prefix_len: n.prefix_len,
            })
            .collect();

        Self {
            online_peer_count,
            online_device_count,
            is_bridge: nic_snapshot.is_bridge,
            relay_enabled,
            relay_bytes_per_sec,
            relay_active_streams: relay_stats.active_streams,
            relay_max_streams: relay_stats.max_relay_streams,
            relay_total_bytes: relay_stats.total_bytes_relayed,
            relay_bridge_load: relay_stats.bridge_load,
            quic_addr,
            discovery_addr,
            nics,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppLockStatusDto {
    pub enabled: bool,
    pub locked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkbenchSnapshotDto {
    pub self_profile: SelfProfileDto,
    pub conversations: Vec<ConversationDto>,
    pub peers: Vec<PeerDto>,
    pub groups: Vec<GroupDto>,
    pub drafts: Vec<DraftDto>,
    pub transfers: Vec<TransferDto>,
    pub network_status: NetworkStatusDto,
    pub app_lock: AppLockStatusDto,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DroppedItemInfoDto {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub file_count: usize,
    pub total_bytes: u64,
    pub is_image: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BroadcastOutcomeDto {
    pub user_id: String,
    pub display_name: String,
    pub msg_id: Option<String>,
    pub status: String,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BroadcastResultDto {
    pub outcomes: Vec<BroadcastOutcomeDto>,
}

pub fn is_image_file_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".webp")
        || lower.ends_with(".gif")
        || lower.ends_with(".bmp")
}

pub fn mime_for_image_name(name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else if lower.ends_with(".gif") {
        "image/gif"
    } else if lower.ends_with(".bmp") {
        "image/bmp"
    } else {
        "application/octet-stream"
    }
}

// ---------------------------------------------------------------------------
// Session 6B DTOs: Global Search, Calendar Jump, App Lock, Pairing, Settings
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchPeerHitDto {
    pub user_id: String,
    pub conv_id: String,
    pub display_name: String,
    pub remark: String,
    pub department: String,
    pub avatar_hash: Option<String>,
    pub is_online: bool,
    pub presence: UiPresence,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchGroupHitDto {
    pub group_id: String,
    pub conv_id: String,
    pub title: String,
    pub description: String,
    pub avatar_hash: Option<String>,
    pub announcement: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchMessageHitDto {
    pub msg_id: String,
    pub conv_id: String,
    pub conv_title: String,
    pub sender_uid: String,
    pub sender_name: String,
    pub msg_type: MessageType,
    pub content: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchFileHitDto {
    pub transfer_id: String,
    pub msg_id: String,
    pub conv_id: String,
    pub conv_title: String,
    pub sender_uid: String,
    pub sender_name: String,
    pub direction: TransferDirection,
    pub state: TransferState,
    pub file_name: String,
    pub rel_path: String,
    pub total_size: u64,
    pub local_path: String,
    pub is_image: bool,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlobalSearchResultDto {
    pub query: String,
    pub peers: Vec<SearchPeerHitDto>,
    pub groups: Vec<SearchGroupHitDto>,
    pub messages: Vec<SearchMessageHitDto>,
    pub files: Vec<SearchFileHitDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaWallItemDto {
    pub transfer_id: String,
    pub msg_id: String,
    pub conv_id: String,
    pub conv_title: String,
    pub direction: TransferDirection,
    pub sender_uid: String,
    pub sender_name: String,
    pub file_name: String,
    pub rel_path: String,
    pub total_size: u64,
    pub local_path: String,
    pub state: TransferState,
    pub is_image: bool,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaSenderOptionDto {
    pub user_id: String,
    pub display_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaWallResultDto {
    pub items: Vec<MediaWallItemDto>,
    pub senders: Vec<MediaSenderOptionDto>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationMediaItemDto {
    pub transfer_id: String,
    pub msg_id: String,
    pub direction: TransferDirection,
    pub sender_name: String,
    pub file_name: String,
    pub rel_path: String,
    pub total_size: u64,
    pub local_path: String,
    pub state: TransferState,
    pub is_image: bool,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DateJumpResultDto {
    pub target_msg_id: Option<String>,
    pub messages: Vec<MessageDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppLockResetDto {
    pub valid: bool,
    pub new_recovery_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingQrDto {
    pub payload_json: String,
    pub qr_svg: String,
    pub expires_at_ms: u64,
    pub ttl_secs: u64,
    pub direct_addrs: Vec<String>,
    pub bridge_addrs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingPayloadPreviewDto {
    pub proto_version: u16,
    pub user_id: String,
    pub device_id: String,
    pub direct_addrs: Vec<String>,
    pub bridge_addrs: Vec<String>,
    pub expires_at_ms: u64,
    pub is_expired: bool,
    pub is_self_device: bool,
    pub is_same_account: bool,
    pub has_other_bound_devices: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingJoinResultDto {
    pub user_id: String,
    pub display_name: String,
    pub department: String,
    pub device_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MyDeviceDto {
    pub device_id: String,
    pub device_name: String,
    pub device_type: UiDeviceType,
    pub is_current: bool,
    pub is_online: bool,
    pub is_revoked: bool,
    pub connection_kind: UiConnectionKind,
    pub address: Option<String>,
    pub issued_at: i64,
    pub last_seen_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettingsDto {
    pub data_dir: String,
    pub effective_recv_dir: String,
    pub custom_recv_dir: Option<String>,
    pub desktop_auto_accept_max_mb: u64,
    pub desktop_auto_accept_all: bool,
    pub disk_free_reserve_mb: u64,
    pub theme_mode: String,
    pub send_mode: String,
    pub auto_start: bool,
    pub silent_start_to_tray: bool,
    pub auto_away_minutes: u32,
    pub tz_offset_minutes: i32,
    pub desktop_notify: bool,
    pub notify_style: String,
    pub notify_sound: bool,
    pub hide_preview: bool,
    pub allow_nudge: bool,
    pub nudge_sound: bool,
    pub nudge_shake: bool,
    pub nudge_silence_when_busy: bool,
    pub auto_reply_enabled: bool,
    pub auto_reply_message: String,
    pub auto_reply_trigger_away: bool,
    pub auto_reply_trigger_busy: bool,
    pub auto_reply_trigger_dnd: bool,
    pub auto_reply_cooldown_secs: u64,
    pub auto_lock_minutes: u32,
    pub lock_on_startup: bool,
    pub send_read_receipts: bool,
    pub network_id: String,
    pub relay_enabled: bool,
    pub shortcut_quick_lock: String,
    pub shortcut_show_main: String,
    pub shortcut_screenshot: String,
    pub shortcut_hide_screenshot: String,
    // Appearance customization (`[appearance]`)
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageStatsDto {
    pub data_dir: String,
    pub recv_dir: String,
    pub db_bytes: u64,
    pub cas_bytes: u64,
    pub cas_pinned_bytes: u64,
    pub cas_unpinned_bytes: u64,
    pub logs_bytes: u64,
    pub recv_files_bytes: u64,
    pub total_bytes: u64,
    pub data_disk_free_bytes: u64,
    pub recv_disk_free_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupResultDto {
    pub cas_removed_objects: usize,
    pub cas_freed_bytes: u64,
    pub logs_removed_files: usize,
    pub logs_freed_bytes: u64,
    pub vacuumed: bool,
}

pub const STORAGE_MIGRATION_PROGRESS_EVENT: &str = "limes://storage-migration-progress";

#[derive(Debug, Clone, Serialize)]
pub struct StorageMigrationProgressDto {
    pub kind: String,  // "recv_dir" | "data_dir"
    pub stage: String, // "preparing" | "copying" | "verifying" | "cleaning" | "done"
    pub files_copied: usize,
    pub total_files: usize,
    pub bytes_copied: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecvDirMigrationDto {
    pub new_recv_dir: String,
    pub files_migrated: usize,
    pub bytes_migrated: u64,
    pub db_rows_updated: usize,
    pub source_files_deleted: usize,
    pub source_delete_failed: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DataDirMigrationDto {
    pub source_dir: String,
    pub target_dir: String,
    pub files_copied: usize,
    pub bytes_copied: u64,
    pub verified_schema_version: i64,
    pub bootstrap_path: String,
    pub requires_restart: bool,
    pub db_rows_updated: usize,
    pub cleanup_scheduled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupExportDto {
    pub output_path: String,
    pub db_bytes: usize,
    pub cas_file_count: usize,
    pub included_identity_key: bool,
    pub encrypted: bool,
    pub total_backup_bytes: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackupMergeDto {
    pub merged_peers: usize,
    pub merged_devices: usize,
    pub merged_conversations: usize,
    pub merged_groups: usize,
    pub merged_messages: usize,
    pub merged_file_transfers: usize,
    pub merged_cas_objects: usize,
    pub merged_read_receipts: usize,
    pub rebuilt_fts_entries: usize,
    pub restored_identity_key: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiagnosticExportDto {
    pub output_path: String,
    pub files_included: usize,
    pub total_bytes: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversation_dto_unread_mention_clears_when_unread_is_zero() {
        let rec_unread = ConversationRecord {
            conv_id: "grp:team".to_string(),
            conv_type: ConversationType::Group,
            title: "项目群".to_string(),
            is_pinned: false,
            is_muted: true,
            unread_count: 3,
            last_msg_id: None,
            last_msg_at: 1000,
            is_hidden: false,
        };
        let dto_me = ConversationDto::from_record(rec_unread.clone(), "hi".into(), None)
            .with_unread_mention(Some("me".to_string()));
        assert!(dto_me.has_unread_mention);
        assert_eq!(dto_me.unread_mention_type.as_deref(), Some("me"));

        let dto_all = ConversationDto::from_record(rec_unread, "hi".into(), None)
            .with_unread_mention(Some("all".to_string()));
        assert!(dto_all.has_unread_mention);
        assert_eq!(dto_all.unread_mention_type.as_deref(), Some("all"));

        let rec_read = ConversationRecord {
            conv_id: "grp:team".to_string(),
            conv_type: ConversationType::Group,
            title: "项目群".to_string(),
            is_pinned: false,
            is_muted: true,
            unread_count: 0,
            last_msg_id: None,
            last_msg_at: 1000,
            is_hidden: false,
        };
        let dto_cleared = ConversationDto::from_record(rec_read, "hi".into(), None)
            .with_unread_mention(Some("me".to_string()));
        assert!(!dto_cleared.has_unread_mention);
        assert_eq!(dto_cleared.unread_mention_type, None);
    }

    #[test]
    fn message_dto_shields_expired_burn_plaintext_and_strips_media_file() {
        let burn_extra = lm_core::BurnExtra {
            ttl_secs: 30,
            revealed_at_ms: Some(1_000),
            expires_at_ms: Some(31_000),
            burned: false,
            media_file: Some("msg_secret.png".to_string()),
            media_mime: Some("image/png".to_string()),
            media_size: Some(2048),
        };
        let rec = MessageRecord {
            msg_id: "m_burn".to_string(),
            conv_id: "dm:peer".to_string(),
            sender_uid: "self".to_string(),
            sender_did: "dev".to_string(),
            msg_type: MessageType::Text,
            content: "机密文本".to_string(),
            reply_to_id: None,
            status: MessageStatus::Delivered,
            created_at: 1_000,
            sort_ts: 1_000,
            extra_json: Some(burn_extra.to_extra_json().expect("serialize burn")),
        };

        // Before expiry: sender keeps plaintext, yet `media_file` is always stripped.
        let active = MessageDto::from_record_at(
            rec.clone(),
            "我".to_string(),
            "self",
            0,
            vec![],
            None,
            vec![],
            None,
            None,
            None,
            std::path::Path::new("."),
            30_999,
        );
        assert_eq!(active.content, "机密文本");
        assert!(!active.burn_card.as_ref().expect("burn").burned);
        assert!(
            active
                .extra_json
                .as_deref()
                .is_some_and(|s| !s.contains("media_file") && !s.contains("msg_secret.png"))
        );

        // At/after expiry (during 500ms background reaper window): plaintext & media metadata scrubbed immediately.
        let expired = MessageDto::from_record_at(
            rec,
            "我".to_string(),
            "self",
            0,
            vec![],
            None,
            vec![],
            None,
            None,
            None,
            std::path::Path::new("."),
            31_000,
        );
        assert!(expired.content.is_empty());
        let card = expired.burn_card.expect("burn card");
        assert!(card.burned);
        assert!(card.media_mime.is_none());
        assert!(card.media_size.is_none());
        assert!(
            expired
                .extra_json
                .as_deref()
                .is_some_and(|s| !s.contains("media_file"))
        );
    }
}
