export type UiPresence = "online" | "busy" | "away" | "do_not_disturb" | "invisible";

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

export type MultiDeviceFileMode = "primary_device" | "ask_all";

export interface MultiDeviceFilePolicyDto {
  mode: MultiDeviceFileMode;
  primary_device_id: string | null;
  effective_primary_device_id: string | null;
  per_device_auto_receive: Record<string, boolean>;
  updated_at_ms: number;
}

export interface UpdateMultiDeviceFilePolicyRequest {
  mode: MultiDeviceFileMode;
  primary_device_id: string | null;
  per_device_auto_receive: Record<string, boolean>;
}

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

export type FontSizePreset = "compact" | "standard" | "comfortable" | "large";

export type NotifyStyle = "popup" | "taskbar_only" | "tray_only" | "silent";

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
  avatar_hash: string | null;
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
  avatar_hash: string | null;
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
  avatar_hash: string | null;
  is_pinned: boolean;
  is_muted: boolean;
  unread_count: number;
  last_msg_id: string | null;
  last_msg_preview: string;
  last_msg_at: number;
  draft_content: string | null;
  has_unread_mention: boolean;
  unread_mention_type: "me" | "all" | null;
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
  description: string;
  avatar_hash: string | null;
  owner_uid: string;
  member_version: number;
  announcement: string;
  announcement_at: number;
  members: GroupMemberDto[];
  updated_at: number;
}

export type TransferCleanupScope = "done" | "failed_and_canceled" | "all_ended";

export interface RevealFileResultDto {
  status: "revealed" | "parent_opened" | "missing_with_parent" | "not_found";
  message: string | null;
  parent_path: string | null;
}

export interface TransferDto {
  transfer_id: string;
  msg_id: string;
  conv_id: string | null;
  direction: TransferDirection;
  peer_did: string;
  peer_name: string;
  file_name: string;
  rel_path: string;
  total_size: number;
  chunk_size: number;
  blake3_hash: string | null;
  local_path: string;
  local_exists: boolean;
  transferred: number;
  state: TransferState;
  connection_kind: UiConnectionKind;
  is_image: boolean;
  has_remote_copy: boolean;
  updated_at: number;
}

export interface ReplyPreviewDto {
  msg_id: string;
  sender_uid: string;
  sender_name: string;
  msg_type: MessageType;
  summary: string;
  image_path: string | null;
  file_name: string | null;
  is_recalled: boolean;
  is_deleted: boolean;
}

export interface MessageReactionDto {
  emoji: string;
  count: number;
  reacted_by_me: boolean;
  reactor_names: string[];
  reactor_uids: string[];
}

export interface StickerMetaDto {
  cas_hash: string;
  mime_type: string;
  width: number;
  height: number;
  name: string;
  local_path: string | null;
}

export interface CustomStickerDto {
  sticker_id: string;
  cas_hash: string;
  name: string;
  mime_type: string;
  width: number;
  height: number;
  sort_order: number;
  created_at: number;
}

export type PollMode = "single" | "multi" | "jielong";

export interface AckMemberDto {
  user_id: string;
  display_name: string;
  acked_at: number | null;
}

export interface AckNoticeCardDto {
  title: string;
  my_acked: boolean;
  confirmed_count: number;
  total_target_count: number;
  confirmed_members: AckMemberDto[];
  unconfirmed_members: AckMemberDto[];
}

export interface PollOptionDto {
  id: string;
  label: string;
  vote_count: number;
  voted_by_me: boolean;
  voter_names: string[];
}

export interface PollJielongEntryDto {
  user_id: string;
  display_name: string;
  text: string;
  updated_at: number;
  is_mine: boolean;
}

export interface PollCardDto {
  mode: PollMode;
  title: string;
  description: string;
  closed: boolean;
  can_close: boolean;
  total_participants: number;
  options: PollOptionDto[];
  my_vote_option_ids: string[];
  jielong_entries: PollJielongEntryDto[];
  my_jielong_text: string;
}

export type RaffleCardMode = "signup" | "blind_box";
export type RaffleSubMode = "draw" | "order" | "group";
export type BlindBoxRevealMode = "immediate" | "after_all_drawn";

export interface RaffleParticipantDto {
  user_id: string;
  display_name: string;
  nonce_short: string;
  joined_at: number;
  is_mine: boolean;
}

export interface RaffleGroupTeamDto {
  index: number;
  members: string[];
}

export interface RaffleBlindBoxDrawDto {
  drawer_uid: string;
  display_name: string;
  slot_index: number;
  lot_text: string | null;
  drawn_at: number;
  is_mine: boolean;
}

export interface RaffleUnclaimedLotDto {
  slot_index: number;
  lot_text: string;
}

export interface RaffleCardDto {
  mode: RaffleCardMode;
  title: string;
  description: string;
  finalized: boolean;
  finalized_at: number;
  is_host: boolean;
  can_finalize: boolean;

  sub_mode: RaffleSubMode | null;
  draw_count: number;
  group_count: number;
  max_participants: number | null;
  joined_by_me: boolean;
  participants: RaffleParticipantDto[];
  winners: string[];
  ordered_names: string[];
  teams: RaffleGroupTeamDto[];
  combined_seed_short: string | null;
  signup_verified: boolean;

  reveal_mode: BlindBoxRevealMode | null;
  pool_total: number;
  remaining_count: number;
  drawn_by_me: boolean;
  my_lot_text: string | null;
  my_slot_index: number | null;
  seed_commit_short: string | null;
  revealed_seed_short: string | null;
  blind_box_verified: boolean;
  can_reveal_early: boolean;
  draws: RaffleBlindBoxDrawDto[];
  unclaimed_lots: RaffleUnclaimedLotDto[];
}

export interface ClipboardEntryDto {
  entry_id: string;
  content_kind: "text" | "image";
  text_content: string;
  cas_hash: string | null;
  byte_size: number;
  is_pinned: boolean;
  created_at: number;
  updated_at: number;
}

export interface ClipboardMonitorStatusDto {
  paused: boolean;
  ignore_sensitive: boolean;
  total_count: number;
}

export interface QuickPhraseDto {
  phrase_id: string;
  category: string;
  title: string;
  content: string;
  sort_order: number;
  use_count: number;
  created_at: number;
  updated_at: number;
}

export interface BurnCardDto {
  ttl_secs: number;
  revealed_at_ms: number | null;
  expires_at_ms: number | null;
  burned: boolean;
  is_image: boolean;
  media_mime: string | null;
  media_size: number | null;
}

export interface MessageDto {
  msg_id: string;
  conv_id: string;
  sender_uid: string;
  sender_did: string;
  sender_name: string;
  msg_type: MessageType;
  content: string;
  extra_json: string | null;
  sticker: StickerMetaDto | null;
  ack_card: AckNoticeCardDto | null;
  poll_card: PollCardDto | null;
  raffle_card: RaffleCardDto | null;
  burn_card: BurnCardDto | null;
  reply_to_id: string | null;
  reply_preview: ReplyPreviewDto | null;
  mentions: string[];
  mention_all: boolean;
  status: MessageStatus;
  created_at: number;
  origin_created_at?: number;
  read_count: number;
  transfers: TransferDto[];
  reactions: MessageReactionDto[];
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
      type: "contact_removed";
      user_id: string;
      deleted_chat_history: boolean;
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
      type: "self_profile_updated";
      display_name: string;
      department: string;
      avatar_hash: string | null;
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
      type: "message_reaction_updated";
      msg_id: string;
      conv_id: string;
      user_id: string;
      emoji: string;
      removed: boolean;
      updated_at_ms: number;
    }
  | {
      type: "card_updated";
      msg_id: string;
      conv_id: string;
      extra_json: string;
    }
  | {
      type: "burn_state_updated";
      conv_id: string;
      msg_id: string;
      extra_json: string;
    }
  | {
      type: "message_burned";
      conv_id: string;
      msg_id: string;
      extra_json: string;
    }
  | {
      type: "clipboard_history_updated";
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
      should_prompt: boolean;
    }
  | {
      type: "file_offer_dismissed";
      transfer_id: string;
      claimed_by_device_id: string;
    }
  | {
      type: "multi_device_file_policy_updated";
      mode: MultiDeviceFileMode;
      primary_device_id: string | null;
      effective_primary_device_id: string | null;
      per_device_auto_receive: Record<string, boolean>;
      updated_at_ms: number;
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
      conv_id: string | null;
      msg_id: string | null;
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
    }
  | {
      type: "device_paired";
      user_id: string;
      device_id: string;
      device_name: string;
      device_type: UiDeviceType;
    }
  | {
      type: "device_revoked";
      user_id: string;
      device_id: string;
    }
  | {
      type: "system_notice";
      message: string;
      tone: "info" | "error";
    }
  | {
      type: "open_ocr_result";
      file_name: string;
      local_path: string;
    }
  | {
      type: "update_available";
      version: string;
      file_name: string;
      file_size: number;
      changelog: string;
      published_at_ms: number;
      seeder_count: number;
    }
  | {
      type: "update_download_progress";
      version: string;
      downloaded_bytes: number;
      total_bytes: number;
      resumed_bytes: number;
    }
  | {
      type: "update_ready_to_install";
      version: string;
      file_name: string;
      file_size: number;
      changelog: string;
      package_path: string;
    }
  | {
      type: "update_download_failed";
      version: string;
      reason: string;
    }
  | {
      type: "update_status_changed";
    }
  | {
      type: "share_cabinets_changed";
    }
  | {
      type: "remote_share_cabinets_updated";
    };

export type UpdateDownloadPhase =
  | "idle"
  | "downloading"
  | "verifying"
  | "ready_to_install"
  | "failed";

export interface ReleaseManifestDto {
  version: string;
  min_compatible_version: string;
  target_platform: string;
  file_name: string;
  file_size: number;
  blake3_hash: string;
  changelog: string;
  published_at_ms: number;
  publisher_pk: string;
  signature: string;
}

export interface UpdateStatusDto {
  current_version: string;
  target_platform: string;
  shared_release: ReleaseManifestDto | null;
  available_update: ReleaseManifestDto | null;
  available_seeder_count: number;
  download_phase: UpdateDownloadPhase;
  downloaded_bytes: number;
  total_bytes: number;
  ready_package_path: string | null;
  last_error: string | null;
}

// ---------------------------------------------------------------------------
// Session 6B DTOs
// ---------------------------------------------------------------------------

export interface SearchPeerHitDto {
  user_id: string;
  conv_id: string;
  display_name: string;
  remark: string;
  department: string;
  avatar_hash: string | null;
  is_online: boolean;
  presence: UiPresence;
}

export interface SearchGroupHitDto {
  group_id: string;
  conv_id: string;
  title: string;
  description: string;
  avatar_hash: string | null;
  announcement: string;
}

export interface SearchMessageHitDto {
  msg_id: string;
  conv_id: string;
  conv_title: string;
  sender_uid: string;
  sender_name: string;
  msg_type: MessageType;
  content: string;
  created_at: number;
}

export interface SearchFileHitDto {
  transfer_id: string;
  msg_id: string;
  conv_id: string;
  conv_title: string;
  sender_uid: string;
  sender_name: string;
  direction: TransferDirection;
  state: TransferState;
  file_name: string;
  rel_path: string;
  total_size: number;
  local_path: string;
  is_image: boolean;
  created_at: number;
}

export interface GlobalSearchResultDto {
  query: string;
  peers: SearchPeerHitDto[];
  groups: SearchGroupHitDto[];
  messages: SearchMessageHitDto[];
  files: SearchFileHitDto[];
}

export type MediaKindFilter = "all" | "images" | "files";

export interface MediaWallItemDto {
  transfer_id: string;
  msg_id: string;
  conv_id: string;
  conv_title: string;
  direction: TransferDirection;
  sender_uid: string;
  sender_name: string;
  file_name: string;
  rel_path: string;
  total_size: number;
  local_path: string;
  state: TransferState;
  is_image: boolean;
  created_at: number;
}

export interface MediaSenderOptionDto {
  user_id: string;
  display_name: string;
}

export interface MediaWallResultDto {
  items: MediaWallItemDto[];
  senders: MediaSenderOptionDto[];
  has_more: boolean;
}

export interface ConversationMediaItemDto {
  transfer_id: string;
  msg_id: string;
  direction: TransferDirection;
  sender_name: string;
  file_name: string;
  rel_path: string;
  total_size: number;
  local_path: string;
  state: TransferState;
  is_image: boolean;
  created_at: number;
}

export interface DateJumpResultDto {
  target_msg_id: string | null;
  messages: MessageDto[];
}

export interface ActiveNudgeDto {
  nudge_id: string;
  conv_id: string;
  sender_uid: string;
  sender_name: string;
  message: string;
  masked: boolean;
  sent_at_ms: number;
  shake: boolean;
  sound: boolean;
}

export interface DesktopNotificationDto {
  id: string;
  conv_id: string;
  conv_type: string;
  title: string;
  sender_name: string;
  avatar_hash: string | null;
  preview: string;
  masked: boolean;
  is_file_offer: boolean;
  merged_count: number;
  timestamp_ms: number;
  auto_dismiss_ms: number;
  thumb_data_url?: string | null;
}

export interface AppLockResetDto {
  valid: boolean;
  new_recovery_code: string | null;
}

export interface PairingQrDto {
  payload_json: string;
  qr_svg: string;
  expires_at_ms: number;
  ttl_secs: number;
  direct_addrs: string[];
  bridge_addrs: string[];
}

export interface PairingPayloadPreviewDto {
  proto_version: number;
  user_id: string;
  device_id: string;
  direct_addrs: string[];
  bridge_addrs: string[];
  expires_at_ms: number;
  is_expired: boolean;
  is_self_device: boolean;
  is_same_account: boolean;
  has_other_bound_devices: boolean;
}

export interface PairingJoinResultDto {
  user_id: string;
  display_name: string;
  department: string;
  device_name: string;
}

export interface MyDeviceDto {
  device_id: string;
  device_name: string;
  device_type: UiDeviceType;
  is_current: boolean;
  is_online: boolean;
  is_revoked: boolean;
  connection_kind: UiConnectionKind;
  address: string | null;
  issued_at: number;
  last_seen_at: number;
}

export interface AppSettingsDto {
  data_dir: string;
  effective_recv_dir: string;
  custom_recv_dir: string | null;
  desktop_auto_accept_max_mb: number;
  desktop_auto_accept_all: boolean;
  disk_free_reserve_mb: number;
  theme_mode: ThemeMode;
  send_mode: "enter" | "ctrl_enter";
  auto_start: boolean;
  silent_start_to_tray: boolean;
  auto_away_minutes: number;
  tz_offset_minutes: number;
  desktop_notify: boolean;
  notify_style: NotifyStyle;
  notify_sound: boolean;
  hide_preview: boolean;
  allow_nudge: boolean;
  nudge_sound: boolean;
  nudge_shake: boolean;
  nudge_silence_when_busy: boolean;
  auto_reply_enabled: boolean;
  auto_reply_message: string;
  auto_reply_trigger_away: boolean;
  auto_reply_trigger_busy: boolean;
  auto_reply_trigger_dnd: boolean;
  auto_reply_cooldown_secs: number;
  auto_lock_minutes: number;
  lock_on_startup: boolean;
  send_read_receipts: boolean;
  network_id: string;
  relay_enabled: boolean;
  shortcut_quick_lock: string;
  shortcut_show_main: string;
  shortcut_screenshot: string;
  shortcut_hide_screenshot: string;
  accent_color: string;
  font_family: string;
  font_size: FontSizePreset;
  chat_wallpaper: string;
  conv_wallpapers: Record<string, string>;
  wallpaper_opacity: number;
  wallpaper_blur: number;
  wallpaper_dark_dim: boolean;
  empty_state_quote: string;
}

export type UpdateAppSettingsPatch = Partial<
  Omit<AppSettingsDto, "data_dir" | "effective_recv_dir" | "custom_recv_dir" | "disk_free_reserve_mb">
>;

export interface ShortcutStatusDto {
  id: string;
  label: string;
  shortcut: string;
  registered: boolean;
  conflict_reason: string | null;
  upcoming: boolean;
}

export interface StorageStatsDto {
  data_dir: string;
  recv_dir: string;
  db_bytes: number;
  cas_bytes: number;
  cas_pinned_bytes: number;
  cas_unpinned_bytes: number;
  logs_bytes: number;
  recv_files_bytes: number;
  total_bytes: number;
  data_disk_free_bytes: number;
  recv_disk_free_bytes: number;
}

export interface CleanupResultDto {
  cas_removed_objects: number;
  cas_freed_bytes: number;
  logs_removed_files: number;
  logs_freed_bytes: number;
  vacuumed: boolean;
}

export interface StorageMigrationProgressDto {
  kind: "recv_dir" | "data_dir";
  stage: "preparing" | "copying" | "verifying" | "cleaning" | "done";
  files_copied: number;
  total_files: number;
  bytes_copied: number;
  total_bytes: number;
}

export interface RecvDirMigrationDto {
  new_recv_dir: string;
  files_migrated: number;
  bytes_migrated: number;
  db_rows_updated: number;
  source_files_deleted: number;
  source_delete_failed: number;
}

export interface DataDirMigrationDto {
  source_dir: string;
  target_dir: string;
  files_copied: number;
  bytes_copied: number;
  verified_schema_version: number;
  bootstrap_path: string;
  requires_restart: boolean;
  db_rows_updated: number;
  cleanup_scheduled: boolean;
}

export interface BackupExportDto {
  output_path: string;
  db_bytes: number;
  cas_file_count: number;
  included_identity_key: boolean;
  encrypted: boolean;
  total_backup_bytes: number;
}

export interface BackupMergeDto {
  merged_peers: number;
  merged_devices: number;
  merged_conversations: number;
  merged_groups: number;
  merged_messages: number;
  merged_file_transfers: number;
  merged_cas_objects: number;
  merged_read_receipts: number;
  rebuilt_fts_entries: number;
  restored_identity_key: boolean;
}

export interface NetworkCheckItemDto {
  title: string;
  status: "ok" | "warn" | "error";
  detail: string;
  suggestion: string | null;
}

export type NetworkProfileCategory =
  | "Public"
  | "Private"
  | "DomainAuthenticated";

export interface NetworkProfileDto {
  interface_index: number;
  interface_alias: string;
  profile_name: string;
  category: NetworkProfileCategory;
}

export interface NetworkDiagnosticReportDto {
  checked_at_ms: number;
  overall_status: "ok" | "warn" | "error";
  quic_port: number;
  discovery_port: number;
  nic_count: number;
  is_bridge: boolean;
  network_profiles: NetworkProfileDto[];
  items: NetworkCheckItemDto[];
}

export interface ElevatedActionResultDto {
  ok: boolean;
  code:
    | "ok"
    | "cancelled"
    | "gpo_blocked"
    | "domain_readonly"
    | "unsupported"
    | "error";
  message: string;
  method: string | null;
}

export interface DiagnosticExportDto {
  output_path: string;
  files_included: number;
  total_bytes: number;
}

// ---------------------------------------------------------------------------
// Session 7A DTOs: Offline OCR & On-Demand LAN Web Share
// ---------------------------------------------------------------------------

export interface OcrStatusDto {
  enabled: boolean;
  available: boolean;
  loaded: boolean;
  model_dir: string;
  missing_files: string[];
  has_cls_model: boolean;
  intra_threads: number;
  idle_unload_secs: number;
}

export interface PendingOcrTargetDto {
  file_name: string;
  local_path: string;
}

export interface OcrTextLineDto {
  text: string;
  confidence: number;
  box_points: [[number, number], [number, number], [number, number], [number, number]];
}

export interface OcrRecognizeResponseDto {
  status: "ok" | "missing_models" | "disabled" | "error";
  full_text: string;
  lines: OcrTextLineDto[];
  elapsed_ms: number;
  image_width: number;
  image_height: number;
  model_dir: string;
  missing_files: string[];
  message: string | null;
}

export interface WebShareLanIpDto {
  nic_name: string;
  ip: string;
  subnet: string;
}

export interface SharedDownloadFileDto {
  file_id: string;
  file_name: string;
  size_bytes: number;
  added_at_ms: number;
}

export interface ReceivedWebFileDto {
  file_id: string;
  file_name: string;
  size_bytes: number;
  blake3_hex: string;
  saved_path: string;
  received_at_ms: number;
}

export type WebShareTextDirection = "desktop_to_phone" | "phone_to_desktop";

export interface SharedWebTextDto {
  text_id: string;
  content: string;
  direction: WebShareTextDirection;
  created_at_ms: number;
}

export interface WebShareStatusDto {
  active: boolean;
  url: string | null;
  qr_svg: string | null;
  selected_ip: string | null;
  available_ips: WebShareLanIpDto[];
  port: number | null;
  expires_at_ms: number | null;
  remaining_secs: number;
  ttl_secs: number;
  max_upload_bytes: number;
  recv_dir: string;
  shared_files: SharedDownloadFileDto[];
  received_files: ReceivedWebFileDto[];
  shared_texts: SharedWebTextDto[];
}

// ---------------------------------------------------------------------------
// V1.1-B DTOs: LAN Read-Only Shared Cabinet
// ---------------------------------------------------------------------------

export type ShareVisibility = "all_peers" | "selected_targets";

export interface LocalShareCabinetDto {
  share_id: string;
  name: string;
  root_path: string;
  enabled: boolean;
  root_available: boolean;
  visibility: ShareVisibility;
  allowed_user_ids: string[];
  allowed_group_ids: string[];
  has_passcode: boolean;
  file_count: number;
  total_bytes: number;
  created_at_ms: number;
  updated_at_ms: number;
}

export interface UpsertLocalShareCabinetPayload {
  share_id?: string | null;
  name: string;
  root_path: string;
  enabled: boolean;
  visibility: ShareVisibility;
  allowed_user_ids: string[];
  allowed_group_ids: string[];
  passcode_mode: "keep" | "clear" | "set";
  passcode_value?: string | null;
}

export interface RemoteShareCabinetDto {
  peer_user_id: string;
  peer_device_id: string;
  peer_display_name: string;
  peer_device_name: string;
  connection_kind: UiConnectionKind;
  share_id: string;
  name: string;
  requires_passcode: boolean;
  file_count: number;
  total_bytes: number;
  updated_at_ms: number;
}

export interface ShareEntryDto {
  name: string;
  rel_path: string;
  is_dir: boolean;
  size: number;
  modified_at_ms: number;
}

export interface ShareListResponseDto {
  share_id: string;
  rel_path: string;
  entries: ShareEntryDto[];
  truncated: boolean;
  error_code: string | null;
  error_message: string | null;
  retry_after_secs: number | null;
}

export interface ShareSearchResponseDto {
  share_id: string;
  query: string;
  entries: ShareEntryDto[];
  truncated: boolean;
  error_code: string | null;
  error_message: string | null;
  retry_after_secs: number | null;
}

export interface SharePullStartResultDto {
  transfer_id: string;
  file_name: string;
  file_size: number;
}

export interface ShareBatchPullItemResultDto {
  rel_path: string;
  transfer_id: string | null;
  file_name: string | null;
  file_size: number;
  error: string | null;
}

// ---------------------------------------------------------------------------
// LAN Clock Drift Monitoring & Controlled Calibration DTOs
// ---------------------------------------------------------------------------

export type ClockSourceKind =
  | "ManualReference"
  | "MobileNetwork"
  | "ExternalNtp"
  | "LanCalibrated"
  | "LocalCmos";

export type ClockConsensusStatus =
  | "synced"
  | "drift_detected"
  | "conflict"
  | "no_higher_trusted_source";

export interface LocalClockAuthorityDto {
  stratum: number;
  source_kind: ClockSourceKind;
  manual_reference: boolean;
  os_source_kind: ClockSourceKind;
  is_domain_joined: boolean;
  last_calibrated_at_ms: number | null;
}

export interface ClockConsensusReportDto {
  status: ClockConsensusStatus;
  recommended_offset_ms: number | null;
  measured_offset_ms: number | null;
  reference_stratum: number | null;
  reference_device_ids: string[];
  source_count: number;
  spread_ms: number | null;
  requires_extra_confirm: boolean;
  in_cooldown: boolean;
}

export interface PeerClockMeasurementDto {
  user_id: string;
  device_id: string;
  display_name: string;
  device_name: string;
  device_type: UiDeviceType;
  is_own_device: boolean;
  is_trusted: boolean;
  supported: boolean;
  stratum: number | null;
  source_kind: ClockSourceKind | null;
  offset_ms: number | null;
  rtt_ms: number | null;
  sample_count: number;
  rejected_sample_count: number;
  eligible_as_reference: boolean;
}

export interface WindowsClockStatusDto {
  os_source_kind: ClockSourceKind;
  is_domain_joined: boolean;
  source_label: string;
  raw_summary: string;
  checked_at_ms: number;
}

export interface ClockProbeResponseDto {
  checked_at_ms: number;
  local_authority: LocalClockAuthorityDto;
  consensus: ClockConsensusReportDto;
  peers: PeerClockMeasurementDto[];
  os_status: WindowsClockStatusDto;
}
