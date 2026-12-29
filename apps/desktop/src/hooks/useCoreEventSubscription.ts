import { useEffect, useRef, type Dispatch, type RefObject, type SetStateAction } from "react";
import type { OcrTargetRequest } from "../components/OcrResultModal";
import { peerLabel } from "../lib/format";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import {
  cancelPendingTransferProgressFlush,
  clearTransferProgress,
  scheduleTransferProgressUpdate,
} from "../stores/liveTransferStore";
import {
  clearAllTypingEntries,
  clearTypingEntry,
  recordTypingEntry,
} from "../stores/typingStore";
import type {
  AppSettingsDto,
  DraftDto,
  MessageDto,
  NavTab,
  PeerDto,
  UiCoreEvent,
  UpdateStatusDto,
  WorkbenchSnapshotDto,
} from "../types/limes";
import type { ToastNotice } from "./useToasts";

export interface CoreEventHandlers {
  loadConversationMessages: (
    convId: string,
    markRead?: boolean,
    opts?: { allowDuringHistoryWindow?: boolean; specificUnreadIds?: string[] },
  ) => Promise<void>;
  notify: (
    message: string,
    tone?: "info" | "error",
    action?: { label: string; onClick: () => void },
    transferId?: string,
  ) => void;
  refreshClipboardHistory: (
    query?: string,
    kind?: "all" | "text" | "image",
  ) => Promise<void>;
  refreshSnapshot: () => Promise<void>;
  scheduleSnapshotRefresh: () => void;
  refreshUpdateStatus: () => Promise<void>;
}

export function useCoreEventSubscription({
  coreHandlersRef,
  activeConvIdRef,
  activeTabRef,
  isLockedRef,
  historyWindowConvIdRef,
  selfUidRef,
  peersByIdRef,
  messagesByConvRef,
  appSettingsRef,
  markedReadIdsRef,
  draftLocalEditAtRef,
  updateProgressBufferRef,
  updateProgressFlushTimerRef,
  setMessagesByConv,
  setDraftsByConv,
  setHasMoreOlderByConv,
  setLoadingOlderByConv,
  setOfflineNoticesByUser,
  setPromptedTransferIds,
  setDismissedTransferIds,
  setToasts,
  setMultiDeviceEventTick,
  setWorkbenchOcrTarget,
  setSnapshot,
  setDismissedUpdateVersion,
  setUpdateStatus,
  onOpenAboutSettings,
  setShareRefreshSignal,
  setSelectedContactId,
  setHistoryWindowConvId,
  setJumpTargetMsgId,
  setActiveConvId,
  setCompactView,
}: {
  coreHandlersRef: RefObject<CoreEventHandlers>;
  activeConvIdRef: RefObject<string | null>;
  activeTabRef: RefObject<NavTab>;
  isLockedRef: RefObject<boolean>;
  historyWindowConvIdRef: RefObject<string | null>;
  selfUidRef: RefObject<string>;
  peersByIdRef: RefObject<Map<string, PeerDto>>;
  messagesByConvRef: RefObject<Record<string, MessageDto[]>>;
  appSettingsRef: RefObject<AppSettingsDto>;
  markedReadIdsRef: { current: Map<string, Set<string>> };
  draftLocalEditAtRef: { current: Map<string, number> };
  updateProgressBufferRef: {
    current: { downloaded_bytes: number; total_bytes: number } | null;
  };
  updateProgressFlushTimerRef: { current: number | null };
  setMessagesByConv: Dispatch<SetStateAction<Record<string, MessageDto[]>>>;
  setDraftsByConv: Dispatch<SetStateAction<Record<string, DraftDto>>>;
  setHasMoreOlderByConv: Dispatch<SetStateAction<Record<string, boolean>>>;
  setLoadingOlderByConv: Dispatch<SetStateAction<Record<string, boolean>>>;
  setOfflineNoticesByUser: Dispatch<SetStateAction<Record<string, string>>>;
  setPromptedTransferIds: Dispatch<SetStateAction<Set<string>>>;
  setDismissedTransferIds: Dispatch<SetStateAction<Set<string>>>;
  setToasts: Dispatch<SetStateAction<ToastNotice[]>>;
  setMultiDeviceEventTick: Dispatch<SetStateAction<number>>;
  setWorkbenchOcrTarget: Dispatch<SetStateAction<OcrTargetRequest | null>>;
  setSnapshot: Dispatch<SetStateAction<WorkbenchSnapshotDto | null>>;
  setDismissedUpdateVersion: Dispatch<SetStateAction<string | null>>;
  setUpdateStatus: Dispatch<SetStateAction<UpdateStatusDto | null>>;
  onOpenAboutSettings: () => void;
  setShareRefreshSignal: Dispatch<SetStateAction<number>>;
  setSelectedContactId: Dispatch<SetStateAction<string | null>>;
  setHistoryWindowConvId: Dispatch<SetStateAction<string | null>>;
  setJumpTargetMsgId: Dispatch<SetStateAction<string | null>>;
  setActiveConvId: Dispatch<SetStateAction<string | null>>;
  setCompactView: Dispatch<SetStateAction<"list" | "detail">>;
}) {
  const refsRef = useRef({
    coreHandlersRef,
    activeConvIdRef,
    activeTabRef,
    isLockedRef,
    historyWindowConvIdRef,
    selfUidRef,
    peersByIdRef,
    messagesByConvRef,
    appSettingsRef,
    markedReadIdsRef,
    draftLocalEditAtRef,
    updateProgressBufferRef,
    updateProgressFlushTimerRef,
    setMessagesByConv,
    setDraftsByConv,
    setHasMoreOlderByConv,
    setLoadingOlderByConv,
    setOfflineNoticesByUser,
    setPromptedTransferIds,
    setDismissedTransferIds,
    setToasts,
    setMultiDeviceEventTick,
    setWorkbenchOcrTarget,
    setSnapshot,
    setDismissedUpdateVersion,
    setUpdateStatus,
    onOpenAboutSettings,
    setShareRefreshSignal,
    setSelectedContactId,
    setHistoryWindowConvId,
    setJumpTargetMsgId,
    setActiveConvId,
    setCompactView,
  });
  refsRef.current = {
    coreHandlersRef,
    activeConvIdRef,
    activeTabRef,
    isLockedRef,
    historyWindowConvIdRef,
    selfUidRef,
    peersByIdRef,
    messagesByConvRef,
    appSettingsRef,
    markedReadIdsRef,
    draftLocalEditAtRef,
    updateProgressBufferRef,
    updateProgressFlushTimerRef,
    setMessagesByConv,
    setDraftsByConv,
    setHasMoreOlderByConv,
    setLoadingOlderByConv,
    setOfflineNoticesByUser,
    setPromptedTransferIds,
    setDismissedTransferIds,
    setToasts,
    setMultiDeviceEventTick,
    setWorkbenchOcrTarget,
    setSnapshot,
    setDismissedUpdateVersion,
    setUpdateStatus,
    onOpenAboutSettings,
    setShareRefreshSignal,
    setSelectedContactId,
    setHistoryWindowConvId,
    setJumpTargetMsgId,
    setActiveConvId,
    setCompactView,
  };

  useEffect(() => {
    if (!isTauriRuntime()) return;
    let active = true;
    let unlisten: (() => void) | null = null;
    let retryTimer: number | null = null;

    const scheduleUpdateProgressFlush = () => {
      if (refsRef.current.updateProgressFlushTimerRef.current !== null) return;
      refsRef.current.updateProgressFlushTimerRef.current = window.setTimeout(() => {
        refsRef.current.updateProgressFlushTimerRef.current = null;
        if (!active || !refsRef.current.updateProgressBufferRef.current) return;
        const latest = refsRef.current.updateProgressBufferRef.current;
        refsRef.current.updateProgressBufferRef.current = null;
        refsRef.current.setUpdateStatus((prev) =>
          prev
            ? {
                ...prev,
                download_phase: "downloading",
                downloaded_bytes: latest.downloaded_bytes,
                total_bytes: latest.total_bytes,
              }
            : prev,
        );
      }, 150);
    };

    const handleEvent = (ev: UiCoreEvent) => {
      if (!active) return;
      const ctx = refsRef.current;
      const h = ctx.coreHandlersRef.current;
      const isWindowActivelyFocused = () =>
        document.hasFocus() &&
        !document.hidden &&
        !ctx.isLockedRef.current &&
        ctx.activeTabRef.current === "messages";

      switch (ev.type) {
        case "file_transfer_progress": {
          scheduleTransferProgressUpdate({
            transfer_id: ev.transfer_id,
            transferred_bytes: ev.transferred_bytes,
            total_bytes: ev.total_bytes,
            speed_bytes_per_sec: 0,
            updated_at: Date.now(),
          });
          break;
        }
        case "message_received": {
          clearTypingEntry(ev.message.conv_id, ev.message.sender_uid);
          h.scheduleSnapshotRefresh();
          if (ev.message.conv_id === ctx.activeConvIdRef.current) {
            const isIncoming =
              ev.message.sender_uid !== ctx.selfUidRef.current &&
              ev.message.status !== "recalled" &&
              ev.message.msg_type !== "system";
            const markRead = isIncoming && isWindowActivelyFocused();
            void h.loadConversationMessages(ev.message.conv_id, markRead, {
              specificUnreadIds: markRead ? [ev.message.msg_id] : undefined,
            });
          }
          break;
        }
        case "typing_received": {
          if (ev.sender_uid === ctx.selfUidRef.current) break;
          if (ev.is_typing) {
            const matchedPeer = ctx.peersByIdRef.current.get(ev.sender_uid);
            const resolvedName = matchedPeer ? peerLabel(matchedPeer) : "对方";
            recordTypingEntry(ev.conv_id, ev.sender_uid, resolvedName);
          } else {
            clearTypingEntry(ev.conv_id, ev.sender_uid);
          }
          break;
        }
        case "message_status_updated": {
          h.scheduleSnapshotRefresh();
          const curList = ctx.messagesByConvRef.current[ev.conv_id];
          const hit = curList?.some((m) => m.msg_id === ev.msg_id) ?? false;
          if (hit) {
            ctx.setMessagesByConv((prev) => {
              const list = prev[ev.conv_id];
              if (!list) return prev;
              let changed = false;
              const next = list.map((m) => {
                if (m.msg_id !== ev.msg_id) return m;
                if (m.status === ev.status) return m;
                changed = true;
                return { ...m, status: ev.status };
              });
              return changed ? { ...prev, [ev.conv_id]: next } : prev;
            });
          } else if (ev.conv_id === ctx.activeConvIdRef.current) {
            void h.loadConversationMessages(ev.conv_id, false);
          }
          break;
        }
        case "message_recalled": {
          h.scheduleSnapshotRefresh();
          const curList = ctx.messagesByConvRef.current[ev.conv_id];
          const hit = curList?.some((m) => m.msg_id === ev.msg_id) ?? false;
          if (hit) {
            ctx.setMessagesByConv((prev) => {
              const list = prev[ev.conv_id];
              if (!list) return prev;
              let changed = false;
              const next = list.map((m) => {
                if (m.msg_id === ev.msg_id) {
                  if (
                    m.status === "recalled" &&
                    m.content === "" &&
                    m.burn_card === null
                  ) {
                    return m;
                  }
                  changed = true;
                  return {
                    ...m,
                    status: "recalled" as const,
                    content: "",
                    burn_card: null,
                  };
                }
                if (m.reply_to_id === ev.msg_id && m.reply_preview && !m.reply_preview.is_recalled) {
                  changed = true;
                  return {
                    ...m,
                    reply_preview: {
                      ...m.reply_preview,
                      summary: "原消息已撤回",
                      image_path: null,
                      file_name: null,
                      is_recalled: true,
                    },
                  };
                }
                return m;
              });
              return changed ? { ...prev, [ev.conv_id]: next } : prev;
            });
          } else if (ev.conv_id === ctx.activeConvIdRef.current) {
            void h.loadConversationMessages(ev.conv_id, false);
          }
          break;
        }
        case "read_receipt_received": {
          h.scheduleSnapshotRefresh();
          const curList = ctx.messagesByConvRef.current[ev.conv_id];
          const isGroupConv = ev.conv_id.startsWith("grp:");
          const idSet = new Set(ev.msg_ids);
          const allHit =
            Boolean(curList) &&
            ev.msg_ids.length > 0 &&
            ev.msg_ids.every((id) => curList!.some((m) => m.msg_id === id));
          if (!isGroupConv && allHit) {
            ctx.setMessagesByConv((prev) => {
              const list = prev[ev.conv_id];
              if (!list) return prev;
              let changed = false;
              const next = list.map((m) => {
                if (!idSet.has(m.msg_id) || m.sender_uid === ev.reader_uid) {
                  return m;
                }
                const nextStatus =
                  m.status === "recalled" ? m.status : ("read" as const);
                const nextReadCount = Math.max(m.read_count, 1);
                if (
                  m.status === nextStatus &&
                  m.read_count === nextReadCount
                ) {
                  return m;
                }
                changed = true;
                return { ...m, status: nextStatus, read_count: nextReadCount };
              });
              return changed ? { ...prev, [ev.conv_id]: next } : prev;
            });
          } else if (isGroupConv && ev.reader_uid === ctx.selfUidRef.current) {
            // Own read receipts do not alter peers' read counts in group conversations.
            break;
          } else if (ev.conv_id === ctx.activeConvIdRef.current) {
            void h.loadConversationMessages(ev.conv_id, false);
          }
          break;
        }
        case "offline_notice_shown": {
          ctx.setOfflineNoticesByUser((prev) => ({
            ...prev,
            [ev.user_id]: ev.notice,
          }));
          break;
        }
        case "file_offer_pending": {
          if (ev.should_prompt) {
            ctx.setPromptedTransferIds((prev) => {
              const next = new Set(prev);
              next.add(ev.transfer_id);
              return next;
            });
            ctx.setDismissedTransferIds((prev) => {
              if (!prev.has(ev.transfer_id)) return prev;
              const next = new Set(prev);
              next.delete(ev.transfer_id);
              return next;
            });
            const thresholdBytes =
              Math.max(1, ctx.appSettingsRef.current.desktop_auto_accept_max_mb) *
              1024 *
              1024;
            const kindLabel =
              ev.total_size > thresholdBytes ? "收到大文件" : "收到文件";
            h.notify(
              `${kindLabel}「${ev.file_name}」，请确认接收或另存为`,
              "info",
              undefined,
              ev.transfer_id,
            );
          }
          h.scheduleSnapshotRefresh();
          const activeCid = ctx.activeConvIdRef.current;
          if (activeCid) {
            const isIncoming =
              Boolean(ev.peer_user_id) &&
              ev.peer_user_id !== ctx.selfUidRef.current;
            const markRead =
              isIncoming &&
              isWindowActivelyFocused() &&
              (activeCid === `dm:${ev.peer_user_id}` ||
                activeCid.startsWith("grp:"));
            void h.loadConversationMessages(activeCid, markRead, {
              specificUnreadIds:
                markRead && activeCid === `dm:${ev.peer_user_id}`
                  ? [ev.msg_id]
                  : undefined,
            });
          }
          break;
        }
        case "file_offer_dismissed": {
          ctx.setPromptedTransferIds((prev) => {
            if (!prev.has(ev.transfer_id)) return prev;
            const next = new Set(prev);
            next.delete(ev.transfer_id);
            return next;
          });
          ctx.setDismissedTransferIds((prev) => {
            if (prev.has(ev.transfer_id)) return prev;
            const next = new Set(prev);
            next.add(ev.transfer_id);
            return next;
          });
          ctx.setToasts((prev) =>
            prev.filter((t) => t.transferId !== ev.transfer_id),
          );
          h.scheduleSnapshotRefresh();
          if (ctx.activeConvIdRef.current) {
            void h.loadConversationMessages(ctx.activeConvIdRef.current, false);
          }
          break;
        }
        case "multi_device_file_policy_updated": {
          ctx.setMultiDeviceEventTick((t) => t + 1);
          h.scheduleSnapshotRefresh();
          break;
        }
        case "file_transfer_completed": {
          clearTransferProgress(ev.transfer_id);
          ctx.setPromptedTransferIds((prev) => {
            if (!prev.has(ev.transfer_id)) return prev;
            const next = new Set(prev);
            next.delete(ev.transfer_id);
            return next;
          });
          ctx.setDismissedTransferIds((prev) => {
            if (!prev.has(ev.transfer_id)) return prev;
            const next = new Set(prev);
            next.delete(ev.transfer_id);
            return next;
          });
          ctx.setToasts((prev) =>
            prev.filter((t) => t.transferId !== ev.transfer_id),
          );
          h.notify(
            `${ev.direction === "send" ? "发送完成" : "接收完成"}：${ev.file_name}`,
          );
          h.scheduleSnapshotRefresh();
          const activeCid = ctx.activeConvIdRef.current;
          if (activeCid && (!ev.conv_id || ev.conv_id === activeCid)) {
            const markRead =
              ev.direction === "recv" &&
              ev.conv_id === activeCid &&
              activeCid !== "self" &&
              isWindowActivelyFocused();
            void h.loadConversationMessages(activeCid, markRead, {
              specificUnreadIds:
                markRead && ev.msg_id ? [ev.msg_id] : undefined,
            });
          }
          break;
        }
        case "file_transfer_rejected": {
          if (ev.transfer_id) {
            const tid = ev.transfer_id;
            clearTransferProgress(tid);
            ctx.setPromptedTransferIds((prev) => {
              if (!prev.has(tid)) return prev;
              const next = new Set(prev);
              next.delete(tid);
              return next;
            });
            ctx.setToasts((prev) => prev.filter((t) => t.transferId !== tid));
          }
          h.notify(`文件「${ev.file_name}」已被拒收：${ev.detail}`, "error");
          h.scheduleSnapshotRefresh();
          break;
        }
        case "file_transfer_failed": {
          if (ev.transfer_id) {
            const tid = ev.transfer_id;
            clearTransferProgress(tid);
            ctx.setPromptedTransferIds((prev) => {
              if (!prev.has(tid)) return prev;
              const next = new Set(prev);
              next.delete(tid);
              return next;
            });
            ctx.setToasts((prev) => prev.filter((t) => t.transferId !== tid));
          }
          h.notify(`文件传输失败：${ev.reason}`, "error");
          h.scheduleSnapshotRefresh();
          break;
        }
        case "nudge_received": {
          if (ev.silenced) {
            h.notify(`收到静默提醒（当前忙碌/勿扰）：${ev.message || "对方提醒您查看消息"}`);
          }
          break;
        }
        case "device_paired": {
          h.notify(`新设备「${ev.device_name}」已成功配对，正在自动同步记录`);
          ctx.setMultiDeviceEventTick((t) => t + 1);
          void h.refreshSnapshot();
          break;
        }
        case "device_revoked": {
          h.notify("已移除指定设备授权");
          ctx.setMultiDeviceEventTick((t) => t + 1);
          void h.refreshSnapshot();
          break;
        }
        case "system_notice": {
          h.notify(ev.message, ev.tone);
          break;
        }
        case "open_ocr_result": {
          ctx.setWorkbenchOcrTarget({
            fileName: ev.file_name,
            localPath: ev.local_path,
          });
          // Consume the Rust pending handoff slot so closing & reopening the main window
          // never revives this OCR modal again.
          void limesApi.takePendingOcrTarget().catch(() => {});
          break;
        }
        case "message_reaction_updated": {
          const curList = ctx.messagesByConvRef.current[ev.conv_id];
          const hit = curList?.some((m) => m.msg_id === ev.msg_id) ?? false;
          if (hit) {
            const selfUid = ctx.selfUidRef.current;
            const isMe = ev.user_id === selfUid;
            const matchedPeer = isMe
              ? null
              : ctx.peersByIdRef.current.get(ev.user_id);
            const reactorName = isMe
              ? "我"
              : matchedPeer
                ? peerLabel(matchedPeer)
                : ev.user_id.slice(0, 10);
            ctx.setMessagesByConv((prev) => {
              const list = prev[ev.conv_id];
              if (!list) return prev;
              let changed = false;
              const next = list.map((m) => {
                if (m.msg_id !== ev.msg_id) return m;
                const existingIdx = m.reactions.findIndex(
                  (r) => r.emoji === ev.emoji,
                );
                if (ev.removed) {
                  if (existingIdx < 0) return m;
                  const existing = m.reactions[existingIdx];
                  const uidIdx = existing.reactor_uids.indexOf(ev.user_id);
                  if (uidIdx < 0) return m;
                  changed = true;
                  const nextUids = existing.reactor_uids.filter(
                    (_, i) => i !== uidIdx,
                  );
                  const nextNames = existing.reactor_names.filter(
                    (_, i) => i !== uidIdx,
                  );
                  if (nextUids.length === 0) {
                    return {
                      ...m,
                      reactions: m.reactions.filter((_, i) => i !== existingIdx),
                    };
                  }
                  const updated = {
                    ...existing,
                    count: nextUids.length,
                    reacted_by_me: nextUids.includes(selfUid),
                    reactor_uids: nextUids,
                    reactor_names: nextNames,
                  };
                  return {
                    ...m,
                    reactions: m.reactions.map((r, i) =>
                      i === existingIdx ? updated : r,
                    ),
                  };
                }
                if (existingIdx < 0) {
                  changed = true;
                  return {
                    ...m,
                    reactions: [
                      ...m.reactions,
                      {
                        emoji: ev.emoji,
                        count: 1,
                        reacted_by_me: isMe,
                        reactor_names: [reactorName],
                        reactor_uids: [ev.user_id],
                      },
                    ],
                  };
                }
                const existing = m.reactions[existingIdx];
                if (existing.reactor_uids.includes(ev.user_id)) return m;
                changed = true;
                const nextUids = [...existing.reactor_uids, ev.user_id];
                const nextNames = [...existing.reactor_names, reactorName];
                const updated = {
                  ...existing,
                  count: nextUids.length,
                  reacted_by_me: nextUids.includes(selfUid),
                  reactor_uids: nextUids,
                  reactor_names: nextNames,
                };
                return {
                  ...m,
                  reactions: m.reactions.map((r, i) =>
                    i === existingIdx ? updated : r,
                  ),
                };
              });
              return changed ? { ...prev, [ev.conv_id]: next } : prev;
            });
          } else if (ctx.activeConvIdRef.current === ev.conv_id) {
            void h.loadConversationMessages(ev.conv_id, false);
          }
          break;
        }
        case "card_updated": {
          if (ctx.activeConvIdRef.current === ev.conv_id) {
            void h.loadConversationMessages(ev.conv_id, false);
          }
          break;
        }
        case "burn_state_updated": {
          const curList = ctx.messagesByConvRef.current[ev.conv_id];
          const existingMsg = curList?.find((m) => m.msg_id === ev.msg_id);
          let parsedOk = false;
          let needsReload = !existingMsg;
          try {
            const parsed = JSON.parse(ev.extra_json) as {
              limes_burn?: {
                ttl_secs?: number;
                revealed_at_ms?: number | null;
                expires_at_ms?: number | null;
                burned?: boolean;
                media_mime?: string | null;
                media_size?: number | null;
              };
            };
            const b = parsed?.limes_burn;
            if (b && typeof b.ttl_secs === "number") {
              parsedOk = true;
              const nowMs = Date.now();
              const expired =
                !b.burned &&
                typeof b.expires_at_ms === "number" &&
                nowMs >= b.expires_at_ms;
              if (existingMsg) {
                const nextBurned = Boolean(
                  existingMsg.burn_card?.burned || b.burned || expired,
                );
                const isImage =
                  existingMsg.burn_card?.is_image ??
                  existingMsg.msg_type === "image";
                const revealedNow =
                  (b.revealed_at_ms ??
                    existingMsg.burn_card?.revealed_at_ms ??
                    null) !== null;
                needsReload =
                  !nextBurned &&
                  !isImage &&
                  revealedNow &&
                  existingMsg.content.length === 0;
              }
              ctx.setMessagesByConv((prev) => {
                const list = prev[ev.conv_id];
                if (!list) return prev;
                let changed = false;
                const next = list.map((m) => {
                  if (m.msg_id !== ev.msg_id) return m;
                  changed = true;
                  const nextBurned = Boolean(
                    m.burn_card?.burned || b.burned || expired,
                  );
                  return {
                    ...m,
                    content: nextBurned ? "" : m.content,
                    extra_json: ev.extra_json,
                    burn_card: {
                      ttl_secs: b.ttl_secs!,
                      revealed_at_ms:
                        b.revealed_at_ms ?? m.burn_card?.revealed_at_ms ?? null,
                      expires_at_ms:
                        b.expires_at_ms ?? m.burn_card?.expires_at_ms ?? null,
                      burned: nextBurned,
                      is_image: m.burn_card?.is_image ?? m.msg_type === "image",
                      media_mime: nextBurned
                        ? null
                        : (b.media_mime ?? m.burn_card?.media_mime ?? null),
                      media_size: nextBurned
                        ? null
                        : (b.media_size ?? m.burn_card?.media_size ?? null),
                    },
                  };
                });
                return changed ? { ...prev, [ev.conv_id]: next } : prev;
              });
            }
          } catch {
            // Ignore malformed burn metadata and rely on DB refresh below.
          }
          if (!parsedOk) {
            needsReload = true;
          }
          h.scheduleSnapshotRefresh();
          if (needsReload && ctx.activeConvIdRef.current === ev.conv_id) {
            void h.loadConversationMessages(ev.conv_id, false);
          }
          break;
        }
        case "message_burned": {
          const curList = ctx.messagesByConvRef.current[ev.conv_id];
          const hit = curList?.some((m) => m.msg_id === ev.msg_id) ?? false;
          // Immediately scrub plaintext & mark burned in memory without redundant DB reload when present.
          ctx.setMessagesByConv((prev) => {
            const list = prev[ev.conv_id];
            if (!list) return prev;
            let changed = false;
            const next = list.map((m) => {
              if (m.msg_id !== ev.msg_id) return m;
              changed = true;
              return {
                ...m,
                content: "",
                extra_json: ev.extra_json,
                burn_card: m.burn_card
                  ? { ...m.burn_card, burned: true }
                  : null,
              };
            });
            return changed ? { ...prev, [ev.conv_id]: next } : prev;
          });
          h.scheduleSnapshotRefresh();
          if (!hit && ctx.activeConvIdRef.current === ev.conv_id) {
            void h.loadConversationMessages(ev.conv_id, false);
          }
          break;
        }
        case "clipboard_history_updated": {
          void h.refreshClipboardHistory();
          break;
        }
        case "self_profile_updated": {
          ctx.setSnapshot((prev) =>
            prev
              ? {
                  ...prev,
                  self_profile: {
                    ...prev.self_profile,
                    display_name: ev.display_name,
                    department: ev.department,
                    avatar_hash: ev.avatar_hash,
                    status_text: ev.status_text,
                    offline_notice: ev.offline_notice,
                  },
                }
              : prev,
          );
          void h.refreshSnapshot();
          break;
        }
        case "update_available": {
          ctx.setDismissedUpdateVersion((prev) =>
            prev === ev.version ? prev : null,
          );
          void h.refreshUpdateStatus();
          break;
        }
        case "update_download_progress": {
          ctx.updateProgressBufferRef.current = {
            downloaded_bytes: ev.downloaded_bytes,
            total_bytes: ev.total_bytes,
          };
          scheduleUpdateProgressFlush();
          break;
        }
        case "update_ready_to_install": {
          ctx.setDismissedUpdateVersion(null);
          h.notify(`新版本 v${ev.version} 已下载并通过安全校验`, "info", {
            label: "立即重启更新",
            onClick: () => {
              ctx.onOpenAboutSettings();
            },
          });
          void h.refreshUpdateStatus();
          break;
        }
        case "update_download_failed": {
          h.notify(`获取新版本 v${ev.version} 失败：${ev.reason}`, "error");
          void h.refreshUpdateStatus();
          break;
        }
        case "update_status_changed": {
          void h.refreshUpdateStatus();
          break;
        }
        case "share_cabinets_changed":
        case "remote_share_cabinets_updated": {
          ctx.setShareRefreshSignal((n) => n + 1);
          break;
        }
        case "peer_discovered":
        case "peer_updated":
        case "peer_profile_updated": {
          ctx.setOfflineNoticesByUser((prev) => {
            if (!("user_id" in ev) || !(ev.user_id in prev)) return prev;
            const copy = { ...prev };
            delete copy[ev.user_id];
            return copy;
          });
          h.scheduleSnapshotRefresh();
          break;
        }
        case "group_updated":
        case "group_announcement_updated":
        case "sync_completed": {
          h.scheduleSnapshotRefresh();
          if (ctx.activeConvIdRef.current) {
            void h.loadConversationMessages(ctx.activeConvIdRef.current, false);
          }
          break;
        }
        case "contact_removed": {
          ctx.setOfflineNoticesByUser((prev) => {
            if (!(ev.user_id in prev)) return prev;
            const copy = { ...prev };
            delete copy[ev.user_id];
            return copy;
          });
          ctx.setSelectedContactId((prev) =>
            prev === ev.user_id ? null : prev,
          );
          if (ev.deleted_chat_history) {
            const dmCid = `dm:${ev.user_id}`;
            ctx.setMessagesByConv((prev) => {
              if (!(dmCid in prev)) return prev;
              const copy = { ...prev };
              delete copy[dmCid];
              return copy;
            });
            ctx.setDraftsByConv((prev) => {
              if (!(dmCid in prev)) return prev;
              const copy = { ...prev };
              delete copy[dmCid];
              return copy;
            });
            ctx.setHasMoreOlderByConv((prev) => {
              if (!(dmCid in prev)) return prev;
              const copy = { ...prev };
              delete copy[dmCid];
              return copy;
            });
            ctx.setLoadingOlderByConv((prev) => {
              if (!(dmCid in prev)) return prev;
              const copy = { ...prev };
              delete copy[dmCid];
              return copy;
            });
            ctx.markedReadIdsRef.current.delete(dmCid);
            ctx.draftLocalEditAtRef.current.delete(dmCid);
            if (ctx.historyWindowConvIdRef.current === dmCid) {
              ctx.setHistoryWindowConvId(null);
              ctx.setJumpTargetMsgId(null);
            }
            if (ctx.activeConvIdRef.current === dmCid) {
              ctx.setActiveConvId(null);
              ctx.setCompactView("list");
            }
          }
          void h.refreshSnapshot();
          break;
        }
        case "peer_offline": {
          clearTypingEntry(null, ev.user_id);
          h.scheduleSnapshotRefresh();
          break;
        }
        case "presence_changed":
        case "network_healed": {
          h.scheduleSnapshotRefresh();
          break;
        }
        case "relay_toggled":
        case "app_lock_changed": {
          void h.refreshSnapshot();
          break;
        }
        default:
          break;
      }
    };

    const subscribe = (attempt = 0) => {
      void limesApi
        .subscribeCoreEvents(handleEvent)
        .then((fn) => {
          if (!active) {
            fn();
            return;
          }
          unlisten = fn;
        })
        .catch((err) => {
          if (!active) return;
          console.error("Failed to subscribe core events:", err);
          if (attempt === 0) {
            refsRef.current.coreHandlersRef.current.notify(
              "实时消息通道连接异常，正在自动重连",
              "error",
            );
          }
          if (attempt < 5) {
            retryTimer = window.setTimeout(() => subscribe(attempt + 1), 1500);
          }
        });
    };
    subscribe();

    return () => {
      active = false;
      if (retryTimer !== null) window.clearTimeout(retryTimer);
      cancelPendingTransferProgressFlush();
      clearAllTypingEntries();
      if (refsRef.current.updateProgressFlushTimerRef.current !== null) {
        window.clearTimeout(refsRef.current.updateProgressFlushTimerRef.current);
        refsRef.current.updateProgressFlushTimerRef.current = null;
      }
      unlisten?.();
    };
  }, []);
}
