export type UiPresence = "online" | "busy" | "away" | "do_not_disturb";

export type UiDeviceType = "desktop" | "android";

export type UiConnectionKind = "direct" | "relayed" | "offline";

export type ConversationType = "self_chat" | "dm" | "group";

export type GroupRole = "owner" | "member";

export type MessageType = "text" | "image" | "file" | "folder" | "system";

export type MessageStatus =
  | "sending"
  | "sent"
  | "delivered"
  | "read"
  | "recalled"
  | "failed";

export type TransferDirection = "send" | "recv";

export type TransferState =
  | "pending_manual"
  | "queued"
  | "transferring"
  | "paused"
  | "done"
  | "failed"
  | "canceled";

export type NavTab = "messages" | "contacts" | "transfers" | "tools" | "settings";

export type ThemeMode = "light" | "dark" | "system";

export interface OnlineDeviceDto {
  device_id: string;
  device_name: string;
  device_type: UiDeviceType;
  presence: UiPresence;
  connection_kind: UiConnectionKind;
  address: string;
  bridge_id: string | null;
  bridge_addr: string | null;
  bridge_load: number | null;
  rtt_ms: number | null;
}

export interface SelfProfileDto {
  user_id: string;
  device_id: string;
  device_name: string;
  display_name: string;
  department: string;
  status_text: string;
  offline_notice: string;
  presence: UiPresence;
  has_master_user_key: boolean;
  data_dir: string;
}

export interface PeerDto {
  user_id: string;
  display_name: string;
  remark: string;
  department: string;
  status_text: string;
  offline_notice: string;
  is_blocked: boolean;
  is_self: boolean;
  is_online: boolean;
  presence: UiPresence;
  connection_kind: UiConnectionKind;
  primary_address: string | null;
  bridge_summary: string | null;
  online_devices: OnlineDeviceDto[];
  updated_at: number;
}

export interface DraftDto {
  conv_id: string;
  content: string;
  reply_to_id: string | null;
  updated_at: number;
}

export interface ConversationDto {
  conv_id: string;
  conv_type: ConversationType;
  title: string;
  peer_user_id: string | null;
  group_id: string | null;
  is_pinned: boolean;
  is_muted: boolean;
  unread_count: number;
  last_msg_id: string | null;
  last_msg_preview: string;
  last_msg_at: number;
  draft_content: string | null;
}

export interface GroupMemberDto {
  user_id: string;
  display_name: string;
  role: GroupRole;
  joined_at: number;
}

export interface GroupDto {
  group_id: string;
  conv_id: string;
  name: string;
  owner_uid: string;
  member_version: number;
  announcement: string;
  announcement_at: number;
  members: GroupMemberDto[];
  updated_at: number;
}

export interface TransferDto {
  transfer_id: string;
  msg_id: string;
  direction: TransferDirection;
  peer_did: string;
  peer_name: string;
  file_name: string;
  rel_path: string;
  total_size: number;
  chunk_size: number;
  blake3_hash: string | null;
  local_path: string;
  transferred: number;
  state: TransferState;
  connection_kind: UiConnectionKind;
  is_image: boolean;
  updated_at: number;
}

export interface MessageDto {
  msg_id: string;
  conv_id: string;
  sender_uid: string;
  sender_did: string;
  sender_name: string;
  msg_type: MessageType;
  content: string;
  reply_to_id: string | null;
  status: MessageStatus;
  created_at: number;
  read_count: number;
  transfers: TransferDto[];
}

export interface GroupReadMemberDto {
  user_id: string;
  display_name: string;
  read_at: number | null;
}

export interface GroupReadStatusDto {
  group_id: string;
  msg_id: string;
  read_members: GroupReadMemberDto[];
  unread_members: GroupReadMemberDto[];
  read_count: number;
  unread_count: number;
  total_target_count: number;
}

export interface NicDto {
  name: string;
  ip: string;
  netmask: string;
  subnet: string;
  prefix_len: number;
}

export interface NetworkStatusDto {
  online_peer_count: number;
  online_device_count: number;
  is_bridge: boolean;
  relay_enabled: boolean;
  relay_bytes_per_sec: number;
  relay_active_streams: number;
  relay_max_streams: number;
  relay_total_bytes: number;
  relay_bridge_load: number;
  quic_addr: string;
  discovery_addr: string;
  nics: NicDto[];
}

export interface AppLockStatusDto {
  enabled: boolean;
  locked: boolean;
}

export interface WorkbenchSnapshotDto {
  self_profile: SelfProfileDto;
  conversations: ConversationDto[];
  peers: PeerDto[];
  groups: GroupDto[];
  drafts: DraftDto[];
  transfers: TransferDto[];
  network_status: NetworkStatusDto;
  app_lock: AppLockStatusDto;
}

export interface DroppedItemInfoDto {
  path: string;
  name: string;
  is_dir: boolean;
  file_count: number;
  total_bytes: number;
  is_image: boolean;
}

export interface SendMessageReport {
  msg_id: string;
  conv_id: string;
  delivered_devices: number;
  queued_offline: boolean;
  offline_notice: string | null;
}

export interface BroadcastOutcomeDto {
  user_id: string;
  display_name: string;
  msg_id: string | null;
  status: string;
  detail: string | null;
}

export interface BroadcastResultDto {
  outcomes: BroadcastOutcomeDto[];
}

export interface LiveTransferProgress {
  transfer_id: string;
  transferred_bytes: number;
  total_bytes: number;
  speed_bytes_per_sec: number;
  updated_at: number;
}

export type UiCoreEvent =
  | {
      type: "peer_discovered";
      user_id: string;
      device_id: string;
      display_name: string;
      device_name: string;
      device_type: UiDeviceType;
      presence: UiPresence;
      connection_kind: UiConnectionKind;
      address: string;
    }
  | {
      type: "peer_updated";
      user_id: string;
      device_id: string;
      display_name: string;
      presence: UiPresence;
      status_text: string;
      connection_kind: UiConnectionKind;
      address: string;
    }
  | {
      type: "peer_offline";
      user_id: string;
      device_id: string;
      display_name: string;
    }
  | {
      type: "peer_profile_updated";
      user_id: string;
      display_name: string;
      department: string;
      status_text: string;
      offline_notice: string;
      profile_version: number;
    }
  | {
      type: "presence_changed";
      presence: UiPresence;
    }
  | {
      type: "message_received";
      message: {
        msg_id: string;
        conv_id: string;
        sender_uid: string;
        sender_did: string;
        msg_type: MessageType;
        content: string;
        reply_to_id: string | null;
        status: MessageStatus;
        created_at: number;
      };
      is_auto_reply: boolean;
    }
  | {
      type: "message_status_updated";
      msg_id: string;
      conv_id: string;
      status: MessageStatus;
    }
  | {
      type: "message_recalled";
      msg_id: string;
      conv_id: string;
      sender_uid: string;
    }
  | {
      type: "offline_notice_shown";
      user_id: string;
      notice: string;
    }
  | {
      type: "read_receipt_received";
      conv_id: string;
      msg_ids: string[];
      reader_uid: string;
      read_at_ms: number;
    }
  | {
      type: "nudge_received";
      nudge_id: string;
      conv_id: string;
      sender_uid: string;
      sender_did: string;
      message: string;
      silenced: boolean;
      sent_at_ms: number;
    }
  | {
      type: "group_updated";
      group_id: string;
      conv_id: string;
    }
  | {
      type: "group_announcement_updated";
      group_id: string;
      msg_id: string;
      publisher_uid: string;
      announcement: string;
      announcement_at_ms: number;
    }
  | {
      type: "sync_completed";
      messages_inserted: number;
      receipts_recorded: number;
      recalls_applied: number;
    }
  | {
      type: "typing_received";
      conv_id: string;
      sender_uid: string;
      is_typing: boolean;
    }
  | {
      type: "file_offer_pending";
      transfer_id: string;
      msg_id: string;
      peer_user_id: string | null;
      peer_device_id: string;
      file_name: string;
      rel_path: string;
      total_size: number;
      blake3_hash: string;
    }
  | {
      type: "file_transfer_progress";
      transfer_id: string;
      file_id: string;
      file_name: string;
      transferred_bytes: number;
      total_bytes: number;
      resumed_bytes: number;
      chunk_index: number;
      total_chunks: number;
    }
  | {
      type: "file_transfer_completed";
      transfer_id: string;
      direction: TransferDirection;
      file_name: string;
      rel_path: string;
      total_size: number;
      local_path: string;
      instant_matched: boolean;
    }
  | {
      type: "file_transfer_rejected";
      transfer_id: string | null;
      peer_device_id: string;
      file_name: string;
      reason: string;
      detail: string;
    }
  | {
      type: "file_transfer_failed";
      transfer_id: string | null;
      peer_device_id: string;
      reason: string;
    }
  | {
      type: "app_lock_changed";
      enabled: boolean;
      locked: boolean;
    }
  | {
      type: "network_healed";
      is_bridge: boolean;
      nic_count: number;
    }
  | {
      type: "relay_toggled";
      enabled: boolean;
    };
