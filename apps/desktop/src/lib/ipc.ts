import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open, save } from "@tauri-apps/plugin-dialog";
import type {
  ActiveNudgeDto,
  AppLockResetDto,
  AppLockStatusDto,
  AppSettingsDto,
  BackupExportDto,
  BackupMergeDto,
  BlindBoxRevealMode,
  BroadcastResultDto,
  CleanupResultDto,
  ClipboardEntryDto,
  ClipboardMonitorStatusDto,
  ClockProbeResponseDto,
  ConversationDto,
  ConversationMediaItemDto,
  CustomStickerDto,
  DataDirMigrationDto,
  DateJumpResultDto,
  DesktopNotificationDto,
  DiagnosticExportDto,
  DroppedItemInfoDto,
  ElevatedActionResultDto,
  GlobalSearchResultDto,
  GroupDto,
  GroupReadStatusDto,
  LocalShareCabinetDto,
  LocalClockAuthorityDto,
  MediaKindFilter,
  MediaWallResultDto,
  MessageDto,
  MultiDeviceFilePolicyDto,
  MyDeviceDto,
  NetworkDiagnosticReportDto,
  NetworkStatusDto,
  OcrRecognizeResponseDto,
  OcrStatusDto,
  PairingJoinResultDto,
  PairingPayloadPreviewDto,
  PairingQrDto,
  PendingOcrTargetDto,
  PollMode,
  QuickPhraseDto,
  RaffleSubMode,
  RecvDirMigrationDto,
  RemoteShareCabinetDto,
  RevealFileResultDto,
  SendMessageReport,
  ShareBatchPullItemResultDto,
  ShareListResponseDto,
  SharePullStartResultDto,
  ShareSearchResponseDto,
  ShortcutStatusDto,
  StorageMigrationProgressDto,
  StorageStatsDto,
  TransferCleanupScope,
  TransferDto,
  UiCoreEvent,
  UiPresence,
  UpdateAppSettingsPatch,
  UpdateMultiDeviceFilePolicyRequest,
  UpdateStatusDto,
  UpsertLocalShareCabinetPayload,
  WebShareStatusDto,
  WorkbenchSnapshotDto,
} from "../types/limes";

export function isTauriRuntime(): boolean {
  return (
    typeof window !== "undefined" &&
    ("__TAURI_INTERNALS__" in window || "__TAURI__" in window)
  );
}

export const limesApi = {
  getWorkbenchSnapshot(): Promise<WorkbenchSnapshotDto> {
    return invoke<WorkbenchSnapshotDto>("get_workbench_snapshot");
  },

  getNetworkStatus(): Promise<NetworkStatusDto> {
    return invoke<NetworkStatusDto>("get_network_status");
  },

  listMessages(
    convId: string,
    beforeTs?: number | null,
    limit = 200,
  ): Promise<MessageDto[]> {
    return invoke<MessageDto[]>("list_messages", {
      convId,
      beforeTs: beforeTs ?? null,
      limit,
    });
  },

  openDmConversation(userId: string): Promise<string> {
    return invoke<string>("open_dm_conversation", { userId });
  },

  openGroupConversation(groupId: string): Promise<ConversationDto> {
    return invoke<ConversationDto>("open_group_conversation", { groupId });
  },

  sendDmMessage(
    targetUserId: string,
    text: string,
    replyToId: string | null,
  ): Promise<SendMessageReport> {
    return invoke<SendMessageReport>("send_dm_message", {
      targetUserId,
      text,
      replyToId,
    });
  },

  sendSelfNote(
    text: string,
    replyToId: string | null = null,
  ): Promise<SendMessageReport> {
    return invoke<SendMessageReport>("send_self_note", { text, replyToId });
  },

  sendGroupMessage(
    groupId: string,
    text: string,
    replyToId: string | null,
    mentions: string[] = [],
    mentionAll = false,
  ): Promise<SendMessageReport> {
    return invoke<SendMessageReport>("send_group_message", {
      groupId,
      text,
      replyToId,
      mentions,
      mentionAll,
    });
  },

  retryMessage(msgId: string): Promise<SendMessageReport> {
    return invoke<SendMessageReport>("retry_message", { msgId });
  },

  recallMessage(msgId: string): Promise<boolean> {
    return invoke<boolean>("recall_message", { msgId });
  },

  deleteMessage(msgId: string): Promise<boolean> {
    return invoke<boolean>("delete_message", { msgId });
  },

  forwardMessage(msgId: string, targetConvIds: string[]): Promise<number> {
    return invoke<number>("forward_message", { msgId, targetConvIds });
  },

  markConversationRead(convId: string, msgIds: string[]): Promise<number> {
    return invoke<number>("mark_conversation_read", { convId, msgIds });
  },

  getGroupMessageReadStatus(
    groupId: string,
    msgId: string,
  ): Promise<GroupReadStatusDto> {
    return invoke<GroupReadStatusDto>("get_group_message_read_status", {
      groupId,
      msgId,
    });
  },

  setConversationPinned(convId: string, pinned: boolean): Promise<boolean> {
    return invoke<boolean>("set_conversation_pinned", { convId, pinned });
  },

  setConversationMuted(convId: string, muted: boolean): Promise<boolean> {
    return invoke<boolean>("set_conversation_muted", { convId, muted });
  },

  hideConversation(convId: string): Promise<boolean> {
    return invoke<boolean>("hide_conversation", { convId });
  },

  clearConversationMessages(convId: string): Promise<number> {
    return invoke<number>("clear_conversation_messages", { convId });
  },

  deleteConversation(convId: string): Promise<boolean> {
    return invoke<boolean>("delete_conversation", { convId });
  },

  saveDraft(
    convId: string,
    content: string,
    replyToId: string | null,
  ): Promise<void> {
    return invoke<void>("save_draft", { convId, content, replyToId });
  },

  deleteDraft(convId: string): Promise<boolean> {
    return invoke<boolean>("delete_draft", { convId });
  },

  sendTyping(convId: string, isTyping: boolean): Promise<void> {
    return invoke<void>("send_typing", { convId, isTyping });
  },

  inspectDroppedPaths(paths: string[]): Promise<DroppedItemInfoDto[]> {
    return invoke<DroppedItemInfoDto[]>("inspect_dropped_paths", { paths });
  },

  sendFilesToConversation(convId: string, paths: string[]): Promise<number> {
    return invoke<number>("send_files_to_conversation", { convId, paths });
  },

  sendPastedImage(
    convId: string,
    fileName: string,
    bytes: number[],
  ): Promise<string> {
    return invoke<string>("send_pasted_image", { convId, fileName, bytes });
  },

  acceptPendingTransfer(
    transferId: string,
    customSavePath?: string | null,
  ): Promise<void> {
    return invoke<void>("accept_pending_transfer", {
      transferId,
      customSavePath: customSavePath ?? null,
    });
  },

  rejectPendingTransfer(transferId: string): Promise<void> {
    return invoke<void>("reject_pending_transfer", { transferId });
  },

  cancelTransfer(transferId: string): Promise<boolean> {
    return invoke<boolean>("cancel_transfer", { transferId });
  },

  listAllTransfers(): Promise<TransferDto[]> {
    return invoke<TransferDto[]>("list_all_transfers");
  },

  deleteTransferRecord(transferId: string): Promise<boolean> {
    return invoke<boolean>("delete_transfer_record", { transferId });
  },

  clearTransferRecords(scope: TransferCleanupScope): Promise<number> {
    return invoke<number>("clear_transfer_records", { scope });
  },

  revealInExplorer(
    path: string,
    openParentIfMissing = false,
  ): Promise<RevealFileResultDto> {
    return invoke<RevealFileResultDto>("reveal_in_explorer", {
      path,
      openParentIfMissing,
    });
  },

  openLocalFile(path: string): Promise<void> {
    return invoke<void>("open_local_file", { path });
  },

  readImagePreview(path: string): Promise<string> {
    return invoke<string>("read_image_preview", { path });
  },

  readImageThumbnail(path: string, maxDim = 360): Promise<string> {
    return invoke<string>("read_image_thumbnail", { path, maxDim });
  },

  readAvatarByHash(hash: string): Promise<string | null> {
    return invoke<string | null>("read_avatar_by_hash", { hash });
  },

  saveImageCopy(sourcePath: string, destPath: string): Promise<void> {
    return invoke<void>("save_image_copy", { sourcePath, destPath });
  },

  setPresence(presence: UiPresence): Promise<void> {
    return invoke<void>("set_presence", { presence });
  },

  updateProfile(payload: {
    displayName?: string | null;
    department?: string | null;
    statusText?: string | null;
    offlineNotice?: string | null;
    avatarBytes?: number[] | null;
    clearAvatar?: boolean | null;
  }): Promise<void> {
    return invoke<void>("update_profile", payload);
  },

  setPeerRemark(userId: string, remark: string): Promise<boolean> {
    return invoke<boolean>("set_peer_remark", { userId, remark });
  },

  setPeerBlocked(userId: string, blocked: boolean): Promise<void> {
    return invoke<void>("set_peer_blocked", { userId, blocked });
  },

  removeContact(userId: string, deleteChatHistory: boolean): Promise<boolean> {
    return invoke<boolean>("remove_contact", { userId, deleteChatHistory });
  },

  createGroup(name: string, memberUserIds: string[]): Promise<GroupDto> {
    return invoke<GroupDto>("create_group", { name, memberUserIds });
  },

  updateGroupMembers(
    groupId: string,
    memberUserIds: string[],
  ): Promise<GroupDto> {
    return invoke<GroupDto>("update_group_members", { groupId, memberUserIds });
  },

  updateGroupProfile(payload: {
    groupId: string;
    name?: string | null;
    description?: string | null;
    avatarBytes?: number[] | null;
    clearAvatar?: boolean | null;
  }): Promise<GroupDto> {
    return invoke<GroupDto>("update_group_profile", {
      groupId: payload.groupId,
      name: payload.name ?? null,
      description: payload.description ?? null,
      avatarBytes: payload.avatarBytes ?? null,
      clearAvatar: payload.clearAvatar ?? null,
    });
  },

  publishGroupAnnouncement(
    groupId: string,
    announcement: string,
  ): Promise<string> {
    return invoke<string>("publish_group_announcement", {
      groupId,
      announcement,
    });
  },

  syncGroup(groupId: string): Promise<number> {
    return invoke<number>("sync_group", { groupId });
  },

  broadcastText(
    targetUserIds: string[],
    text: string,
  ): Promise<BroadcastResultDto> {
    return invoke<BroadcastResultDto>("broadcast_text", {
      targetUserIds,
      text,
    });
  },

  broadcastFile(
    targetUserIds: string[],
    filePath: string,
  ): Promise<BroadcastResultDto> {
    return invoke<BroadcastResultDto>("broadcast_file", {
      targetUserIds,
      filePath,
    });
  },

  sendManualIpMessage(addr: string, text: string): Promise<string> {
    return invoke<string>("send_manual_ip_message", { addr, text });
  },

  sendManualIpFile(addr: string, filePath: string): Promise<string> {
    return invoke<string>("send_manual_ip_file", { addr, filePath });
  },

  setRelayEnabled(enabled: boolean): Promise<NetworkStatusDto> {
    return invoke<NetworkStatusDto>("set_relay_enabled", { enabled });
  },

  triggerDiscoveryBurst(): Promise<void> {
    return invoke<void>("trigger_discovery_burst");
  },

  notifyNetworkChange(): Promise<void> {
    return invoke<void>("notify_network_change");
  },

  sendNudge(
    targetUserId: string,
    convId: string | null,
    message: string,
  ): Promise<string> {
    return invoke<string>("send_nudge", { targetUserId, convId, message });
  },

  sendBurnTextMessage(
    targetUserId: string,
    text: string,
    ttlSecs: number,
    replyToId: string | null = null,
  ): Promise<SendMessageReport> {
    return invoke<SendMessageReport>("send_burn_text_message", {
      targetUserId,
      text,
      ttlSecs,
      replyToId,
    });
  },

  sendBurnImageMessage(
    targetUserId: string,
    filePath: string,
    ttlSecs: number,
    replyToId: string | null = null,
  ): Promise<SendMessageReport> {
    return invoke<SendMessageReport>("send_burn_image_message", {
      targetUserId,
      filePath,
      ttlSecs,
      replyToId,
    });
  },

  sendBurnPastedImage(
    targetUserId: string,
    fileName: string,
    bytes: number[],
    ttlSecs: number,
  ): Promise<SendMessageReport> {
    return invoke<SendMessageReport>("send_burn_pasted_image", {
      targetUserId,
      fileName,
      bytes,
      ttlSecs,
    });
  },

  revealBurnMessage(msgId: string): Promise<string> {
    return invoke<string>("reveal_burn_message", { msgId });
  },

  readBurnImage(msgId: string): Promise<string> {
    return invoke<string>("read_burn_image", { msgId });
  },

  setActiveBurnMode(
    convId: string | null,
    ttlSecs: number | null,
  ): Promise<void> {
    return invoke<void>("set_active_burn_mode", {
      convId,
      ttlSecs,
    });
  },

  // --- Fix-4: Telegram-Style Reactions & Offline Custom Sticker Library ---

  toggleMessageReaction(msgId: string, emoji: string): Promise<boolean> {
    return invoke<boolean>("toggle_message_reaction", { msgId, emoji });
  },

  listCustomStickers(): Promise<CustomStickerDto[]> {
    return invoke<CustomStickerDto[]>("list_custom_stickers");
  },

  uploadCustomSticker(payload: {
    path?: string | null;
    bytes?: number[] | null;
    name?: string | null;
  }): Promise<CustomStickerDto> {
    return invoke<CustomStickerDto>("upload_custom_sticker", {
      path: payload.path ?? null,
      bytes: payload.bytes ?? null,
      name: payload.name ?? null,
    });
  },

  saveMessageImageAsSticker(payload: {
    casHash?: string | null;
    localPath?: string | null;
    name?: string | null;
  }): Promise<CustomStickerDto> {
    return invoke<CustomStickerDto>("save_message_image_as_sticker", {
      casHash: payload.casHash ?? null,
      localPath: payload.localPath ?? null,
      name: payload.name ?? null,
    });
  },

  deleteCustomSticker(stickerId: string): Promise<boolean> {
    return invoke<boolean>("delete_custom_sticker", { stickerId });
  },

  reorderCustomStickers(orderedIds: string[]): Promise<void> {
    return invoke<void>("reorder_custom_stickers", { orderedIds });
  },

  sendCustomSticker(
    convId: string,
    stickerId: string,
    replyToId: string | null = null,
  ): Promise<SendMessageReport> {
    return invoke<SendMessageReport>("send_custom_sticker", {
      convId,
      stickerId,
      replyToId,
    });
  },

  readCasMediaByHash(hash: string): Promise<string | null> {
    return invoke<string | null>("read_cas_media_by_hash", { hash });
  },

  // --- Fix-5: Workbench Clipboard History, Quick Phrases & Collaborative Cards ---

  getClipboardMonitorStatus(): Promise<ClipboardMonitorStatusDto> {
    return invoke<ClipboardMonitorStatusDto>("get_clipboard_monitor_status");
  },

  setClipboardMonitorConfig(payload: {
    paused?: boolean;
    ignoreSensitive?: boolean;
  }): Promise<ClipboardMonitorStatusDto> {
    return invoke<ClipboardMonitorStatusDto>("set_clipboard_monitor_config", {
      paused: payload.paused ?? null,
      ignoreSensitive: payload.ignoreSensitive ?? null,
    });
  },

  listClipboardHistory(params?: {
    query?: string | null;
    kind?: "all" | "text" | "image" | null;
    limit?: number;
  }): Promise<ClipboardEntryDto[]> {
    return invoke<ClipboardEntryDto[]>("list_clipboard_history", {
      query: params?.query ?? null,
      kind: params?.kind && params.kind !== "all" ? params.kind : null,
      limit: params?.limit ?? 100,
    });
  },

  setClipboardEntryPinned(entryId: string, pinned: boolean): Promise<boolean> {
    return invoke<boolean>("set_clipboard_entry_pinned", { entryId, pinned });
  },

  deleteClipboardEntry(entryId: string): Promise<boolean> {
    return invoke<boolean>("delete_clipboard_entry", { entryId });
  },

  clearClipboardHistory(keepPinned: boolean): Promise<number> {
    return invoke<number>("clear_clipboard_history", { keepPinned });
  },

  copyClipboardEntry(entryId: string): Promise<void> {
    return invoke<void>("copy_clipboard_entry", { entryId });
  },

  copyPlainText(text: string): Promise<void> {
    return invoke<void>("copy_plain_text", { text });
  },

  readClipboardPlainText(): Promise<string | null> {
    return invoke<string | null>("read_clipboard_plain_text");
  },

  readClipboardFilePaths(): Promise<string[]> {
    return invoke<string[]>("read_clipboard_file_paths");
  },

  saveClipboardImageTemp(payload?: {
    bytes?: number[] | null;
    fileName?: string | null;
  }): Promise<string> {
    return invoke<string>("save_clipboard_image_temp", {
      bytes: payload?.bytes ?? null,
      fileName: payload?.fileName ?? null,
    });
  },

  sendClipboardImageToConversation(
    convId: string,
    entryId: string,
  ): Promise<void> {
    return invoke<void>("send_clipboard_image_to_conversation", {
      convId,
      entryId,
    });
  },

  listQuickPhrases(params?: {
    category?: string | null;
    query?: string | null;
  }): Promise<QuickPhraseDto[]> {
    return invoke<QuickPhraseDto[]>("list_quick_phrases", {
      category: params?.category ?? null,
      query: params?.query ?? null,
    });
  },

  listQuickPhraseCategories(): Promise<string[]> {
    return invoke<string[]>("list_quick_phrase_categories");
  },

  upsertQuickPhrase(payload: {
    phraseId?: string | null;
    category: string;
    title: string;
    content: string;
  }): Promise<QuickPhraseDto> {
    return invoke<QuickPhraseDto>("upsert_quick_phrase", {
      phraseId: payload.phraseId ?? null,
      category: payload.category,
      title: payload.title,
      content: payload.content,
    });
  },

  useQuickPhrase(phraseId: string): Promise<boolean> {
    return invoke<boolean>("use_quick_phrase", { phraseId });
  },

  deleteQuickPhrase(phraseId: string): Promise<boolean> {
    return invoke<boolean>("delete_quick_phrase", { phraseId });
  },

  seedDefaultQuickPhrases(): Promise<QuickPhraseDto[]> {
    return invoke<QuickPhraseDto[]>("seed_default_quick_phrases");
  },

  sendAckNotice(
    convId: string,
    title: string,
    body: string,
    replyToId: string | null = null,
  ): Promise<SendMessageReport> {
    return invoke<SendMessageReport>("send_ack_notice", {
      convId,
      title,
      body,
      replyToId,
    });
  },

  sendPollCard(payload: {
    convId: string;
    mode: PollMode;
    title: string;
    description: string;
    options: string[];
    replyToId?: string | null;
  }): Promise<SendMessageReport> {
    return invoke<SendMessageReport>("send_poll_card", {
      convId: payload.convId,
      mode: payload.mode,
      title: payload.title,
      description: payload.description,
      options: payload.options,
      replyToId: payload.replyToId ?? null,
    });
  },

  confirmAckNotice(msgId: string): Promise<string> {
    return invoke<string>("confirm_ack_notice", { msgId });
  },

  votePollCard(msgId: string, optionIds: string[]): Promise<string> {
    return invoke<string>("vote_poll_card", { msgId, optionIds });
  },

  submitJielongEntry(msgId: string, text: string): Promise<string> {
    return invoke<string>("submit_jielong_entry", { msgId, text });
  },

  closePollCard(msgId: string): Promise<string> {
    return invoke<string>("close_poll_card", { msgId });
  },

  // --- Fix-5B: Live Interactive Group Raffle Cards ---

  sendSignupRaffleCard(payload: {
    convId: string;
    title: string;
    description: string;
    subMode: RaffleSubMode;
    drawCount: number;
    groupCount: number;
    maxParticipants?: number | null;
    replyToId?: string | null;
  }): Promise<SendMessageReport> {
    return invoke<SendMessageReport>("send_signup_raffle_card", {
      convId: payload.convId,
      title: payload.title,
      description: payload.description,
      subMode: payload.subMode,
      drawCount: payload.drawCount,
      groupCount: payload.groupCount,
      maxParticipants: payload.maxParticipants ?? null,
      replyToId: payload.replyToId ?? null,
    });
  },

  sendBlindBoxRaffleCard(payload: {
    convId: string;
    title: string;
    description: string;
    pool: string[];
    revealMode: BlindBoxRevealMode;
    replyToId?: string | null;
  }): Promise<SendMessageReport> {
    return invoke<SendMessageReport>("send_blind_box_raffle_card", {
      convId: payload.convId,
      title: payload.title,
      description: payload.description,
      pool: payload.pool,
      revealMode: payload.revealMode,
      replyToId: payload.replyToId ?? null,
    });
  },

  joinSignupRaffle(msgId: string): Promise<string> {
    return invoke<string>("join_signup_raffle", { msgId });
  },

  finalizeSignupRaffle(msgId: string): Promise<string> {
    return invoke<string>("finalize_signup_raffle", { msgId });
  },

  drawBlindBoxLot(msgId: string): Promise<string> {
    return invoke<string>("draw_blind_box_lot", { msgId });
  },

  revealBlindBoxRaffle(msgId: string): Promise<string> {
    return invoke<string>("reveal_blind_box_raffle", { msgId });
  },

  // --- Session 7A: Offline PP-OCRv4 & On-Demand LAN Web Share ---

  getOcrStatus(): Promise<OcrStatusDto> {
    return invoke<OcrStatusDto>("get_ocr_status");
  },

  recognizeImageOcr(payload: {
    path?: string | null;
    casHash?: string | null;
  }): Promise<OcrRecognizeResponseDto> {
    return invoke<OcrRecognizeResponseDto>("recognize_image_ocr", {
      path: payload.path ?? null,
      casHash: payload.casHash ?? null,
    });
  },

  unloadOcrNow(): Promise<boolean> {
    return invoke<boolean>("unload_ocr_now");
  },

  openOcrModelDir(): Promise<string> {
    return invoke<string>("open_ocr_model_dir");
  },

  getWebShareStatus(): Promise<WebShareStatusDto> {
    return invoke<WebShareStatusDto>("get_web_share_status");
  },

  startWebShare(params?: {
    ttlMinutes?: number | null;
    maxUploadMb?: number | null;
    preferredIp?: string | null;
  }): Promise<WebShareStatusDto> {
    return invoke<WebShareStatusDto>("start_web_share", {
      ttlMinutes: params?.ttlMinutes ?? null,
      maxUploadMb: params?.maxUploadMb ?? null,
      preferredIp: params?.preferredIp ?? null,
    });
  },

  stopWebShare(): Promise<WebShareStatusDto> {
    return invoke<WebShareStatusDto>("stop_web_share");
  },

  webShareSelectIp(ip: string): Promise<WebShareStatusDto> {
    return invoke<WebShareStatusDto>("web_share_select_ip", { ip });
  },

  webShareAddFiles(paths: string[]): Promise<WebShareStatusDto> {
    return invoke<WebShareStatusDto>("web_share_add_files", { paths });
  },

  webShareRemoveFile(fileId: string): Promise<WebShareStatusDto> {
    return invoke<WebShareStatusDto>("web_share_remove_file", { fileId });
  },

  webShareAddText(content: string): Promise<WebShareStatusDto> {
    return invoke<WebShareStatusDto>("web_share_add_text", { content });
  },

  webShareRemoveText(textId: string): Promise<WebShareStatusDto> {
    return invoke<WebShareStatusDto>("web_share_remove_text", { textId });
  },

  // --- Session 7B: Native Win32 Screenshot, Pin-to-Screen & Dual-Format Copy ---

  startScreenshot(hideMain = false): Promise<void> {
    return invoke<void>("start_screenshot", { hideMain });
  },

  pinImageToScreen(payload: {
    path?: string | null;
    casHash?: string | null;
  }): Promise<void> {
    return invoke<void>("pin_image_to_screen", {
      path: payload.path ?? null,
      casHash: payload.casHash ?? null,
    });
  },

  copyImageToClipboard(payload: {
    path?: string | null;
    casHash?: string | null;
  }): Promise<void> {
    return invoke<void>("copy_image_to_clipboard", {
      path: payload.path ?? null,
      casHash: payload.casHash ?? null,
    });
  },

  takePendingOcrTarget(): Promise<PendingOcrTargetDto | null> {
    return invoke<PendingOcrTargetDto | null>("take_pending_ocr_target");
  },

  getActivePinCount(): Promise<number> {
    return invoke<number>("get_active_pin_count");
  },

  // --- Session 6B: Global Search, Media & Calendar Jump ---

  globalSearch(
    query: string,
    convId?: string | null,
    limit = 50,
    options?: {
      senderUid?: string | null;
      startTsMs?: number | null;
      endTsMsExclusive?: number | null;
    },
  ): Promise<GlobalSearchResultDto> {
    return invoke<GlobalSearchResultDto>("global_search", {
      query,
      convId: convId ?? null,
      senderUid: options?.senderUid ?? null,
      startTsMs: options?.startTsMs ?? null,
      endTsMsExclusive: options?.endTsMsExclusive ?? null,
      limit,
    });
  },

  queryMediaWall(params: {
    convId?: string | null;
    mediaKind?: MediaKindFilter;
    query?: string | null;
    senderUid?: string | null;
    startTsMs?: number | null;
    endTsMsExclusive?: number | null;
    limit?: number;
    offset?: number;
  }): Promise<MediaWallResultDto> {
    return invoke<MediaWallResultDto>("query_media_wall", {
      convId: params.convId ?? null,
      mediaKind: params.mediaKind ?? "all",
      query: params.query ?? null,
      senderUid: params.senderUid ?? null,
      startTsMs: params.startTsMs ?? null,
      endTsMsExclusive: params.endTsMsExclusive ?? null,
      limit: params.limit ?? 80,
      offset: params.offset ?? 0,
    });
  },

  listConversationMedia(
    convId: string,
    limit = 200,
  ): Promise<ConversationMediaItemDto[]> {
    return invoke<ConversationMediaItemDto[]>("list_conversation_media", {
      convId,
      limit,
    });
  },

  listActiveDatesInMonth(
    convId: string | null,
    year: number,
    month: number,
  ): Promise<number[]> {
    return invoke<number[]>("list_active_dates_in_month", {
      convId: convId ?? null,
      year,
      month,
    });
  },

  jumpToDate(
    convId: string,
    year: number,
    month: number,
    day: number,
  ): Promise<DateJumpResultDto> {
    return invoke<DateJumpResultDto>("jump_to_date", {
      convId,
      year,
      month,
      day,
    });
  },

  listMessagesAround(
    convId: string,
    msgId: string,
  ): Promise<DateJumpResultDto> {
    return invoke<DateJumpResultDto>("list_messages_around", { convId, msgId });
  },

  // --- Session 6B: Nudge Popup & Navigation ---

  getActiveNudge(): Promise<ActiveNudgeDto | null> {
    return invoke<ActiveNudgeDto | null>("get_active_nudge");
  },

  nudgeOpenConversation(convId: string): Promise<void> {
    return invoke<void>("nudge_open_conversation", { convId });
  },

  dismissNudgePopup(): Promise<void> {
    return invoke<void>("dismiss_nudge_popup");
  },

  takePendingNavigation(): Promise<string | null> {
    return invoke<string | null>("take_pending_navigation");
  },

  setActiveConversation(convId: string | null): Promise<void> {
    return invoke<void>("set_active_conversation", { convId });
  },

  getActiveNotification(): Promise<DesktopNotificationDto | null> {
    return invoke<DesktopNotificationDto | null>("get_active_notification");
  },

  notifyOpenConversation(convId: string): Promise<void> {
    return invoke<void>("notify_open_conversation", { convId });
  },

  dismissNotifyPopup(expectedId?: string | null): Promise<void> {
    return invoke<void>("dismiss_notify_popup", {
      expectedId: expectedId ?? null,
    });
  },

  showNotifyPopupIfReady(): Promise<boolean> {
    return invoke<boolean>("show_notify_popup_if_ready");
  },

  setNotifyHover(hovered: boolean): Promise<void> {
    return invoke<void>("set_notify_hover", { hovered });
  },

  previewDesktopNotification(styleOverride?: string | null): Promise<void> {
    return invoke<void>("preview_desktop_notification", {
      styleOverride: styleOverride ?? null,
    });
  },

  previewNudgePopup(message?: string | null): Promise<void> {
    return invoke<void>("preview_nudge_popup", { message: message ?? null });
  },

  // --- Session 6B: App Lock & Recovery Code ---

  getAppLockStatus(): Promise<AppLockStatusDto> {
    return invoke<AppLockStatusDto>("get_app_lock_status");
  },

  setupAppLock(password: string): Promise<string> {
    return invoke<string>("setup_app_lock", { password });
  },

  changeAppLockPassword(
    currentPassword: string,
    newPassword: string,
  ): Promise<string> {
    return invoke<string>("change_app_lock_password", {
      currentPassword,
      newPassword,
    });
  },

  disableAppLock(currentPassword: string): Promise<boolean> {
    return invoke<boolean>("disable_app_lock", { currentPassword });
  },

  lockApp(): Promise<void> {
    return invoke<void>("lock_app");
  },

  unlockApp(password: string): Promise<boolean> {
    return invoke<boolean>("unlock_app", { password });
  },

  resetAppLockWithRecoveryCode(
    recoveryCode: string,
    newPassword?: string | null,
  ): Promise<AppLockResetDto> {
    return invoke<AppLockResetDto>("reset_app_lock_with_recovery_code", {
      recoveryCode,
      newPassword: newPassword ?? null,
    });
  },

  // --- Session 6B: QR Pairing & Devices ---

  createPairingQr(): Promise<PairingQrDto> {
    return invoke<PairingQrDto>("create_pairing_qr");
  },

  cancelPairingQr(): Promise<void> {
    return invoke<void>("cancel_pairing_qr");
  },

  parsePairingPayload(payload: string): Promise<PairingPayloadPreviewDto> {
    return invoke<PairingPayloadPreviewDto>("parse_pairing_payload", {
      payload,
    });
  },

  pairWithPayload(payload: string): Promise<PairingJoinResultDto> {
    return invoke<PairingJoinResultDto>("pair_with_payload", { payload });
  },

  listMyDevices(): Promise<MyDeviceDto[]> {
    return invoke<MyDeviceDto[]>("list_my_devices");
  },

  revokeDevice(deviceId: string): Promise<void> {
    return invoke<void>("revoke_device", { deviceId });
  },

  getMultiDeviceFilePolicy(): Promise<MultiDeviceFilePolicyDto> {
    return invoke<MultiDeviceFilePolicyDto>("get_multi_device_file_policy");
  },

  updateMultiDeviceFilePolicy(
    request: UpdateMultiDeviceFilePolicyRequest,
  ): Promise<MultiDeviceFilePolicyDto> {
    return invoke<MultiDeviceFilePolicyDto>("update_multi_device_file_policy", {
      request,
    });
  },

  // --- Session 6B: Real Settings Persistence & Storage/Backup/Diagnostics ---

  getAppSettings(): Promise<AppSettingsDto> {
    return invoke<AppSettingsDto>("get_app_settings");
  },

  updateAppSettings(patch: UpdateAppSettingsPatch): Promise<AppSettingsDto> {
    return invoke<AppSettingsDto>("update_app_settings", { patch });
  },

  importChatWallpaper(sourcePath: string): Promise<string> {
    return invoke<string>("import_chat_wallpaper", { sourcePath });
  },

  readChatWallpaper(wallpaperRef: string): Promise<string> {
    return invoke<string>("read_chat_wallpaper", { wallpaperRef });
  },

  getShortcutStatus(): Promise<ShortcutStatusDto[]> {
    return invoke<ShortcutStatusDto[]>("get_shortcut_status");
  },

  setHotkeysSuspended(suspended: boolean): Promise<void> {
    return invoke<void>("set_hotkeys_suspended", { suspended });
  },

  getStorageStats(): Promise<StorageStatsDto> {
    return invoke<StorageStatsDto>("get_storage_stats");
  },

  cleanupStorage(
    clearCas: boolean,
    clearLogs: boolean,
    vacuumDb: boolean,
  ): Promise<CleanupResultDto> {
    return invoke<CleanupResultDto>("cleanup_storage", {
      clearCas,
      clearLogs,
      vacuumDb,
    });
  },

  changeRecvDir(
    newRecvDir: string,
    moveExistingFiles: boolean,
    deleteSourceFiles = false,
  ): Promise<RecvDirMigrationDto> {
    return invoke<RecvDirMigrationDto>("change_recv_dir", {
      newRecvDir,
      moveExistingFiles,
      deleteSourceFiles,
    });
  },

  migrateDataDir(
    targetDir: string,
    deleteSourceAfterRestart = false,
  ): Promise<DataDirMigrationDto> {
    return invoke<DataDirMigrationDto>("migrate_data_dir", {
      targetDir,
      deleteSourceAfterRestart,
    });
  },

  onStorageMigrationProgress(
    handler: (progress: StorageMigrationProgressDto) => void,
  ): Promise<UnlistenFn> {
    return listen<StorageMigrationProgressDto>(
      "limes://storage-migration-progress",
      (event) => {
        handler(event.payload);
      },
    );
  },

  exportEncryptedBackup(
    outputPath: string,
    includeIdentityKey: boolean,
    passphrase?: string | null,
  ): Promise<BackupExportDto> {
    return invoke<BackupExportDto>("export_encrypted_backup", {
      outputPath,
      includeIdentityKey,
      passphrase: passphrase ?? null,
    });
  },

  importBackupMerge(
    backupPath: string,
    passphrase?: string | null,
  ): Promise<BackupMergeDto> {
    return invoke<BackupMergeDto>("import_backup_merge", {
      backupPath,
      passphrase: passphrase ?? null,
    });
  },

  restoreBackupFull(
    backupPath: string,
    targetDir: string,
    passphrase?: string | null,
  ): Promise<DataDirMigrationDto> {
    return invoke<DataDirMigrationDto>("restore_backup_full", {
      backupPath,
      targetDir,
      passphrase: passphrase ?? null,
    });
  },

  exportConversationReadable(
    convId: string,
    format: "markdown" | "txt",
    outputPath: string,
    startMs?: number | null,
    endMs?: number | null,
  ): Promise<number> {
    return invoke<number>("export_conversation_readable", {
      convId,
      format,
      startMs: startMs ?? null,
      endMs: endMs ?? null,
      outputPath,
    });
  },

  restartApp(): Promise<void> {
    return invoke<void>("restart_app");
  },

  // --- V1.1-A: LAN P2P Signed Auto-Update ---

  getUpdateStatus(): Promise<UpdateStatusDto> {
    return invoke<UpdateStatusDto>("get_update_status");
  },

  checkLanUpdates(): Promise<UpdateStatusDto> {
    return invoke<UpdateStatusDto>("check_lan_updates");
  },

  importSignedRelease(
    packagePath: string,
    manifestPath: string,
  ): Promise<UpdateStatusDto> {
    return invoke<UpdateStatusDto>("import_signed_release", {
      packagePath,
      manifestPath,
    });
  },

  clearSharedRelease(): Promise<UpdateStatusDto> {
    return invoke<UpdateStatusDto>("clear_shared_release");
  },

  downloadAvailableUpdate(): Promise<UpdateStatusDto> {
    return invoke<UpdateStatusDto>("download_available_update");
  },

  cancelUpdateDownload(): Promise<UpdateStatusDto> {
    return invoke<UpdateStatusDto>("cancel_update_download");
  },

  applyVerifiedUpdate(): Promise<void> {
    return invoke<void>("apply_verified_update");
  },

  async pickUpdateInstallerFile(): Promise<string | null> {
    const selected = await open({
      multiple: false,
      directory: false,
      title: "选择新版本安装包 (.exe / .msi)",
      filters: [{ name: "Windows 安装包", extensions: ["exe", "msi"] }],
    });
    if (!selected || Array.isArray(selected)) return null;
    return selected;
  },

  async pickUpdateManifestFile(): Promise<string | null> {
    const selected = await open({
      multiple: false,
      directory: false,
      title: "选择签名更新清单 (.rete-release.json)",
      filters: [{ name: "更新清单", extensions: ["json"] }],
    });
    if (!selected || Array.isArray(selected)) return null;
    return selected;
  },

  diagnoseWindowsNetwork(): Promise<NetworkDiagnosticReportDto> {
    return invoke<NetworkDiagnosticReportDto>("diagnose_windows_network_cmd");
  },

  configureWindowsFirewall(
    includePublic: boolean,
  ): Promise<ElevatedActionResultDto> {
    return invoke<ElevatedActionResultDto>("configure_windows_firewall_cmd", {
      includePublic,
    });
  },

  setWindowsNetworkProfileCategory(
    interfaceIndex: number,
    category: "Private" | "Public",
  ): Promise<ElevatedActionResultDto> {
    return invoke<ElevatedActionResultDto>(
      "set_windows_network_profile_category_cmd",
      { interfaceIndex, category },
    );
  },

  exportDiagnosticLogs(outputPath: string): Promise<DiagnosticExportDto> {
    return invoke<DiagnosticExportDto>("export_diagnostic_logs", {
      outputPath,
    });
  },

  subscribeCoreEvents(
    handler: (ev: UiCoreEvent) => void,
  ): Promise<UnlistenFn> {
    return listen<UiCoreEvent>("limes://core-event", (event) => {
      handler(event.payload);
    });
  },

  subscribeNavigateConv(
    handler: (convId: string) => void,
  ): Promise<UnlistenFn> {
    return listen<string>("limes://navigate-conv", (event) => {
      handler(event.payload);
    });
  },

  subscribeNudgeUpdated(
    handler: (nudge: ActiveNudgeDto) => void,
  ): Promise<UnlistenFn> {
    return listen<ActiveNudgeDto>("limes://nudge-updated", (event) => {
      handler(event.payload);
    });
  },

  subscribeNotifyUpdated(
    handler: (item: DesktopNotificationDto) => void,
  ): Promise<UnlistenFn> {
    return listen<DesktopNotificationDto>("limes://notify-updated", (event) => {
      handler(event.payload);
    });
  },

  subscribeSettingsUpdated(
    handler: (settings: AppSettingsDto) => void,
  ): Promise<UnlistenFn> {
    return listen<AppSettingsDto>("limes://settings-updated", (event) => {
      handler(event.payload);
    });
  },

  async pickDirectory(title = "选择目录"): Promise<string | null> {
    const selected = await open({
      multiple: false,
      directory: true,
      title,
    });
    if (!selected || Array.isArray(selected)) return null;
    return selected;
  },

  async pickBackupFile(): Promise<string | null> {
    const selected = await open({
      multiple: false,
      directory: false,
      title: "选择 Rete 备份文件 (.limes-backup)",
      filters: [{ name: "Rete 加密备份", extensions: ["limes-backup"] }],
    });
    if (!selected || Array.isArray(selected)) return null;
    return selected;
  },

  async pickSaveWithFilter(
    defaultName: string,
    title: string,
    filterName: string,
    extensions: string[],
  ): Promise<string | null> {
    const selected = await save({
      defaultPath: defaultName,
      title,
      filters: [{ name: filterName, extensions }],
    });
    return selected ?? null;
  },

  async pickFiles(multiple = true): Promise<string[]> {
    const selected = await open({
      multiple,
      directory: false,
      title: multiple ? "选择要发送的文件" : "选择文件",
    });
    if (!selected) return [];
    return Array.isArray(selected) ? selected : [selected];
  },

  async pickFolder(): Promise<string | null> {
    const selected = await open({
      multiple: false,
      directory: true,
      title: "选择要发送的文件夹",
    });
    if (!selected || Array.isArray(selected)) return null;
    return selected;
  },

  async pickImageFile(title = "选择聊天背景图片"): Promise<string | null> {
    const selected = await open({
      multiple: false,
      directory: false,
      title,
      filters: [
        {
          name: "图片文件",
          extensions: ["png", "jpg", "jpeg", "webp", "gif", "bmp"],
        },
      ],
    });
    if (!selected || Array.isArray(selected)) return null;
    return selected;
  },

  async pickSavePath(defaultName: string): Promise<string | null> {
    const selected = await save({
      defaultPath: defaultName,
      title: "另存为...",
    });
    return selected ?? null;
  },

  // -------------------------------------------------------------------------
  // V1.1-B: LAN Read-Only Shared Cabinet
  // -------------------------------------------------------------------------

  listLocalShareCabinets(): Promise<LocalShareCabinetDto[]> {
    return invoke<LocalShareCabinetDto[]>("list_local_share_cabinets");
  },

  upsertLocalShareCabinet(
    payload: UpsertLocalShareCabinetPayload,
  ): Promise<LocalShareCabinetDto> {
    return invoke<LocalShareCabinetDto>("upsert_local_share_cabinet", {
      payload,
    });
  },

  setLocalShareCabinetEnabled(
    shareId: string,
    enabled: boolean,
  ): Promise<LocalShareCabinetDto> {
    return invoke<LocalShareCabinetDto>("set_local_share_cabinet_enabled", {
      shareId,
      enabled,
    });
  },

  removeLocalShareCabinet(shareId: string): Promise<boolean> {
    return invoke<boolean>("remove_local_share_cabinet", { shareId });
  },

  refreshLocalShareCabinetStats(
    shareId: string,
  ): Promise<LocalShareCabinetDto> {
    return invoke<LocalShareCabinetDto>("refresh_local_share_cabinet_stats", {
      shareId,
    });
  },

  listRemoteShareCabinets(): Promise<RemoteShareCabinetDto[]> {
    return invoke<RemoteShareCabinetDto[]>("list_remote_share_cabinets");
  },

  discoverRemoteShareCabinets(): Promise<RemoteShareCabinetDto[]> {
    return invoke<RemoteShareCabinetDto[]>("discover_remote_share_cabinets");
  },

  browseRemoteShareDir(payload: {
    peerDeviceId: string;
    shareId: string;
    relPath: string;
    passcode?: string | null;
  }): Promise<ShareListResponseDto> {
    return invoke<ShareListResponseDto>("browse_remote_share_dir", {
      peerDeviceId: payload.peerDeviceId,
      shareId: payload.shareId,
      relPath: payload.relPath,
      passcode: payload.passcode ?? null,
    });
  },

  searchRemoteShareFiles(payload: {
    peerDeviceId: string;
    shareId: string;
    query: string;
    baseRelPath?: string;
    passcode?: string | null;
    limit?: number;
  }): Promise<ShareSearchResponseDto> {
    return invoke<ShareSearchResponseDto>("search_remote_share_files", {
      peerDeviceId: payload.peerDeviceId,
      shareId: payload.shareId,
      query: payload.query,
      baseRelPath: payload.baseRelPath ?? "",
      passcode: payload.passcode ?? null,
      limit: payload.limit ?? 100,
    });
  },

  pullRemoteShareFile(payload: {
    peerDeviceId: string;
    shareId: string;
    relPath: string;
    passcode?: string | null;
  }): Promise<SharePullStartResultDto> {
    return invoke<SharePullStartResultDto>("pull_remote_share_file", {
      peerDeviceId: payload.peerDeviceId,
      shareId: payload.shareId,
      relPath: payload.relPath,
      passcode: payload.passcode ?? null,
    });
  },

  pullRemoteShareFilesBatch(payload: {
    peerDeviceId: string;
    shareId: string;
    relPaths: string[];
    passcode?: string | null;
  }): Promise<ShareBatchPullItemResultDto[]> {
    return invoke<ShareBatchPullItemResultDto[]>(
      "pull_remote_share_files_batch",
      {
        peerDeviceId: payload.peerDeviceId,
        shareId: payload.shareId,
        relPaths: payload.relPaths,
        passcode: payload.passcode ?? null,
      },
    );
  },

  // -------------------------------------------------------------------------
  // LAN Clock Drift Monitoring & Controlled OS Time Calibration
  // -------------------------------------------------------------------------

  probeLanClocks(trustedDeviceIds: string[]): Promise<ClockProbeResponseDto> {
    return invoke<ClockProbeResponseDto>("probe_lan_clocks_cmd", {
      trustedDeviceIds,
    });
  },

  setClockManualReference(enabled: boolean): Promise<LocalClockAuthorityDto> {
    return invoke<LocalClockAuthorityDto>("set_clock_manual_reference_cmd", {
      enabled,
    });
  },

  applyWindowsClockOffset(offsetMs: number): Promise<ElevatedActionResultDto> {
    return invoke<ElevatedActionResultDto>("apply_windows_clock_offset_cmd", {
      offsetMs,
    });
  },
};
