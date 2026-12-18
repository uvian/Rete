use lm_core::id_to_hex;
use lm_net::{NicSnapshot, PeerRoute, RelayStats, Route};
use lm_proto::{DeviceType, PresenceStatus};
use lm_storage::{
    ConversationRecord, ConversationType, FileTransferRecord, GroupMemberRecord, GroupReadStatus,
    GroupRecord, GroupRole, MessageRecord, MessageStatus, MessageType, PeerRecord,
    TransferDirection, TransferState,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiPresence {
    Online,
    Busy,
    Away,
    DoNotDisturb,
}

impl From<PresenceStatus> for UiPresence {
    fn from(value: PresenceStatus) -> Self {
        match value {
            PresenceStatus::Online => Self::Online,
            PresenceStatus::Busy => Self::Busy,
            PresenceStatus::Away => Self::Away,
            PresenceStatus::DoNotDisturb => Self::DoNotDisturb,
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

        let is_online = !online_devices.is_empty();
        let best = online_devices.first();
        let connection_kind = best
            .map(|d| d.connection_kind.clone())
            .unwrap_or(UiConnectionKind::Offline);
        let presence = best
            .map(|d| d.presence.clone())
            .unwrap_or(UiPresence::Online);
        let primary_address = best.map(|d| d.address.clone());
        let bridge_summary = best.and_then(|d| {
            d.bridge_addr.as_ref().map(|addr| {
                let rtt = d.rtt_ms.unwrap_or(0);
                let load = d.bridge_load.unwrap_or(0);
                format!("{addr} · {rtt}ms · 负载 {load}%")
            })
        });

        Self {
            user_id: record.user_id.clone(),
            display_name: record.display_name.clone(),
            remark: record.remark.clone(),
            department: record.department.clone(),
            status_text: record.status_text.clone(),
            offline_notice: record.offline_notice.clone(),
            is_blocked: record.is_blocked,
            is_self: record.is_self,
            is_online,
            presence,
            connection_kind,
            primary_address,
            bridge_summary,
            online_devices,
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
    pub is_pinned: bool,
    pub is_muted: bool,
    pub unread_count: i64,
    pub last_msg_id: Option<String>,
    pub last_msg_preview: String,
    pub last_msg_at: i64,
    pub draft_content: Option<String>,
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
            is_pinned: rec.is_pinned,
            is_muted: rec.is_muted,
            unread_count: rec.unread_count,
            last_msg_id: rec.last_msg_id,
            last_msg_preview,
            last_msg_at: rec.last_msg_at,
            draft_content,
        }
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
    pub direction: TransferDirection,
    pub peer_did: String,
    pub peer_name: String,
    pub file_name: String,
    pub rel_path: String,
    pub total_size: u64,
    pub chunk_size: u32,
    pub blake3_hash: Option<String>,
    pub local_path: String,
    pub transferred: u64,
    pub state: TransferState,
    pub connection_kind: UiConnectionKind,
    pub is_image: bool,
    pub updated_at: i64,
}

impl TransferDto {
    pub fn from_record(
        rec: FileTransferRecord,
        peer_name: String,
        connection_kind: UiConnectionKind,
    ) -> Self {
        let is_image = is_image_file_name(&rec.file_name);
        Self {
            transfer_id: rec.transfer_id,
            msg_id: rec.msg_id,
            direction: rec.direction,
            peer_did: rec.peer_did,
            peer_name,
            file_name: rec.file_name,
            rel_path: rec.rel_path,
            total_size: rec.total_size,
            chunk_size: rec.chunk_size,
            blake3_hash: rec.blake3_hash,
            local_path: rec.local_path,
            transferred: rec.transferred,
            state: rec.state,
            connection_kind,
            is_image,
            updated_at: rec.updated_at,
        }
    }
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
    pub reply_to_id: Option<String>,
    pub status: MessageStatus,
    pub created_at: i64,
    pub read_count: usize,
    pub transfers: Vec<TransferDto>,
}

impl MessageDto {
    pub fn from_record(
        rec: MessageRecord,
        sender_name: String,
        read_count: usize,
        transfers: Vec<TransferDto>,
    ) -> Self {
        Self {
            msg_id: rec.msg_id,
            conv_id: rec.conv_id,
            sender_uid: rec.sender_uid,
            sender_did: rec.sender_did,
            sender_name,
            msg_type: rec.msg_type,
            content: rec.content,
            reply_to_id: rec.reply_to_id,
            status: rec.status,
            created_at: rec.created_at,
            read_count,
            transfers,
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
