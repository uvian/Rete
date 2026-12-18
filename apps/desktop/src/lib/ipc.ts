import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open, save } from "@tauri-apps/plugin-dialog";
import type {
  BroadcastResultDto,
  DroppedItemInfoDto,
  GroupDto,
  GroupReadStatusDto,
  MessageDto,
  NetworkStatusDto,
  SendMessageReport,
  TransferDto,
  UiCoreEvent,
  UiPresence,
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

  sendSelfNote(text: string): Promise<SendMessageReport> {
    return invoke<SendMessageReport>("send_self_note", { text });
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

  revealInExplorer(path: string): Promise<void> {
    return invoke<void>("reveal_in_explorer", { path });
  },

  openLocalFile(path: string): Promise<void> {
    return invoke<void>("open_local_file", { path });
  },

  readImagePreview(path: string): Promise<string> {
    return invoke<string>("read_image_preview", { path });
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
  }): Promise<void> {
    return invoke<void>("update_profile", payload);
  },

  setPeerRemark(userId: string, remark: string): Promise<boolean> {
    return invoke<boolean>("set_peer_remark", { userId, remark });
  },

  setPeerBlocked(userId: string, blocked: boolean): Promise<void> {
    return invoke<void>("set_peer_blocked", { userId, blocked });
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

  subscribeCoreEvents(
    handler: (ev: UiCoreEvent) => void,
  ): Promise<UnlistenFn> {
    return listen<UiCoreEvent>("limes://core-event", (event) => {
      handler(event.payload);
    });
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
      title: "选择要流式发送的文件夹",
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
};
