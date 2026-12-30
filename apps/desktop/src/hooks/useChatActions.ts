import type { Dispatch, RefObject, SetStateAction } from "react";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import {
  clearTransferProgress,
} from "../stores/liveTransferStore";
import type {
  ConversationDto,
  DraftDto,
  GroupReadStatusDto,
  MessageDto,
  TransferCleanupScope,
  WorkbenchSnapshotDto,
} from "../types/limes";
import { buildPreviewGroupReadStatus } from "./useBrowserPreviewData";

export function useChatActions({
  snapshot,
  setSnapshot,
  activeConvId,
  activeConvIdRef,
  historyWindowConvIdRef,
  messagesByConv,
  setMessagesByConv,
  setDraftsByConv,
  setHasMoreOlderByConv,
  setLoadingOlderByConv,
  setHistoryWindowConvId,
  setJumpTargetMsgId,
  setActiveConvId,
  setCompactView,
  setOfflineNoticesByUser,
  setGroupReadModal,
  markedReadIdsRef,
  draftLocalEditAtRef,
  groupReadSeqRef,
  runWithGuard,
  refreshSnapshot,
  loadConversationMessages,
  notify,
}: {
  snapshot: WorkbenchSnapshotDto | null;
  setSnapshot: Dispatch<SetStateAction<WorkbenchSnapshotDto | null>>;
  activeConvId: string | null;
  activeConvIdRef: RefObject<string | null>;
  historyWindowConvIdRef: RefObject<string | null>;
  messagesByConv: Record<string, MessageDto[]>;
  setMessagesByConv: Dispatch<SetStateAction<Record<string, MessageDto[]>>>;
  setDraftsByConv: Dispatch<SetStateAction<Record<string, DraftDto>>>;
  setHasMoreOlderByConv: Dispatch<SetStateAction<Record<string, boolean>>>;
  setLoadingOlderByConv: Dispatch<SetStateAction<Record<string, boolean>>>;
  setHistoryWindowConvId: Dispatch<SetStateAction<string | null>>;
  setJumpTargetMsgId: Dispatch<SetStateAction<string | null>>;
  setActiveConvId: Dispatch<SetStateAction<string | null>>;
  setCompactView: Dispatch<SetStateAction<"list" | "detail">>;
  setOfflineNoticesByUser: Dispatch<SetStateAction<Record<string, string>>>;
  setGroupReadModal: Dispatch<
    SetStateAction<{
      loading: boolean;
      status: GroupReadStatusDto | null;
    } | null>
  >;
  markedReadIdsRef: { current: Map<string, Set<string>> };
  draftLocalEditAtRef: { current: Map<string, number> };
  groupReadSeqRef: { current: number };
  runWithGuard: <T>(
    key: string,
    task: () => Promise<T>,
  ) => Promise<T | undefined>;
  refreshSnapshot: () => Promise<void>;
  loadConversationMessages: (
    convId: string,
    markRead?: boolean,
  ) => Promise<void>;
  notify: (message: string, tone?: "info" | "error") => void;
}) {
  const handleSendText = async (
    convId: string,
    text: string,
    replyToId: string | null,
    mentions: string[] = [],
    mentionAll = false,
  ): Promise<boolean> => {
    if (!isTauriRuntime()) {
      const quotedTarget = replyToId
        ? (messagesByConv[convId] ?? []).find((m) => m.msg_id === replyToId)
        : undefined;
      const msg: MessageDto = {
        msg_id: `preview-${Date.now()}`,
        conv_id: convId,
        sender_uid: snapshot?.self_profile.user_id ?? "self",
        sender_did: "dev-self",
        sender_name: snapshot?.self_profile.display_name ?? "我",
        msg_type: "text",
        content: text,
        extra_json: null,
        sticker: null,
        ack_card: null,
        poll_card: null,
        raffle_card: null,
        burn_card: null,
        reply_to_id: replyToId,
        reply_preview: quotedTarget
          ? {
              msg_id: quotedTarget.msg_id,
              sender_uid: quotedTarget.sender_uid,
              sender_name: quotedTarget.sender_name,
              msg_type: quotedTarget.msg_type,
              summary:
                quotedTarget.status === "recalled"
                  ? "原消息已撤回"
                  : quotedTarget.msg_type === "file"
                    ? `[文件] ${quotedTarget.content}`
                    : quotedTarget.content,
              image_path: null,
              file_name: null,
              is_recalled: quotedTarget.status === "recalled",
              is_deleted: false,
            }
          : null,
        mentions,
        mention_all: mentionAll,
        status: "delivered",
        created_at: Date.now(),
        read_count: 0,
        transfers: [],
        reactions: [],
      };
      setMessagesByConv((prev) => ({
        ...prev,
        [convId]: [...(prev[convId] ?? []), msg],
      }));
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              conversations: prev.conversations.map((c) =>
                c.conv_id === convId
                  ? { ...c, last_msg_preview: text, last_msg_at: msg.created_at }
                  : c,
              ),
            }
          : prev,
      );
      return true;
    }
    try {
      if (convId === "self") {
        await limesApi.sendSelfNote(text, replyToId);
      } else if (convId.startsWith("dm:")) {
        const uid = convId.slice(3);
        const rep = await limesApi.sendDmMessage(uid, text, replyToId);
        if (rep.offline_notice) {
          setOfflineNoticesByUser((prev) => ({
            ...prev,
            [uid]: rep.offline_notice!,
          }));
        }
      } else if (convId.startsWith("grp:")) {
        const gid = convId.slice(4);
        await limesApi.sendGroupMessage(gid, text, replyToId, mentions, mentionAll);
      }
    } catch (err) {
      notify(`发送消息失败：${String(err)}`, "error");
      return false;
    }

    // Isolate post-send snapshot/message refreshes so a refresh error never rolls back
    // an already-delivered message into the composer as a draft.
    try {
      await refreshSnapshot();
    } catch (err) {
      console.warn("Failed refreshing snapshot after send:", err);
      notify("消息已发送，但刷新会话列表失败", "error");
    }
    try {
      await loadConversationMessages(convId, false);
    } catch (err) {
      console.warn("Failed reloading messages after send:", err);
    }
    return true;
  };

  const handleSendBurnText = async (
    convId: string,
    text: string,
    ttlSecs: number,
    replyToId: string | null,
  ): Promise<boolean> => {
    if (!convId.startsWith("dm:")) {
      notify("阅后即焚仅支持单聊会话", "error");
      return false;
    }
    if (!isTauriRuntime()) {
      const msg: MessageDto = {
        msg_id: `preview-burn-${Date.now()}`,
        conv_id: convId,
        sender_uid: snapshot?.self_profile.user_id ?? "self",
        sender_did: "dev-self",
        sender_name: snapshot?.self_profile.display_name ?? "我",
        msg_type: "text",
        content: text,
        extra_json: JSON.stringify({
          limes_burn: {
            ttl_secs: ttlSecs,
            revealed_at_ms: null,
            expires_at_ms: null,
            burned: false,
          },
        }),
        sticker: null,
        ack_card: null,
        poll_card: null,
        raffle_card: null,
        burn_card: {
          ttl_secs: ttlSecs,
          revealed_at_ms: null,
          expires_at_ms: null,
          burned: false,
          is_image: false,
          media_mime: null,
          media_size: null,
        },
        reply_to_id: replyToId,
        reply_preview: null,
        mentions: [],
        mention_all: false,
        status: "delivered",
        created_at: Date.now(),
        read_count: 0,
        transfers: [],
        reactions: [],
      };
      setMessagesByConv((prev) => ({
        ...prev,
        [convId]: [...(prev[convId] ?? []), msg],
      }));
      return true;
    }
    try {
      const uid = convId.slice(3);
      const rep = await limesApi.sendBurnTextMessage(uid, text, ttlSecs, replyToId);
      if (rep.offline_notice) {
        setOfflineNoticesByUser((prev) => ({
          ...prev,
          [uid]: rep.offline_notice!,
        }));
      }
      await refreshSnapshot();
      await loadConversationMessages(convId, false);
      return true;
    } catch (err) {
      notify(`发送阅后即焚消息失败：${String(err)}`, "error");
      return false;
    }
  };

  const handleSendBurnImages = async (
    convId: string,
    paths: string[],
    ttlSecs: number,
  ) => {
    if (!convId.startsWith("dm:")) {
      notify("阅后即焚仅支持单聊会话", "error");
      return;
    }
    await runWithGuard(`send-burn-images:${convId}`, async () => {
      try {
        const uid = convId.slice(3);
        for (const p of paths) {
          await limesApi.sendBurnImageMessage(uid, p, ttlSecs, null);
        }
        await refreshSnapshot();
        await loadConversationMessages(convId, false);
      } catch (err) {
        notify(`发送阅后即焚图片失败：${String(err)}`, "error");
      }
    });
  };

  const handleSendBurnPastedImage = async (
    convId: string,
    fileName: string,
    bytes: number[],
    ttlSecs: number,
  ) => {
    if (!convId.startsWith("dm:")) {
      notify("阅后即焚仅支持单聊会话", "error");
      return;
    }
    await runWithGuard(`send-burn-image:${convId}`, async () => {
      try {
        const uid = convId.slice(3);
        await limesApi.sendBurnPastedImage(uid, fileName, bytes, ttlSecs);
        await refreshSnapshot();
        await loadConversationMessages(convId, false);
      } catch (err) {
        notify(`发送阅后即焚图片失败：${String(err)}`, "error");
      }
    });
  };

  const handleRevealBurn = async (msgId: string) => {
    if (!isTauriRuntime()) {
      if (!activeConvId) return;
      const now = Date.now();
      setMessagesByConv((prev) => ({
        ...prev,
        [activeConvId]: (prev[activeConvId] ?? []).map((m) =>
          m.msg_id === msgId && m.burn_card
            ? {
                ...m,
                burn_card: {
                  ...m.burn_card,
                  revealed_at_ms: now,
                  expires_at_ms: now + m.burn_card.ttl_secs * 1000,
                },
              }
            : m,
        ),
      }));
      return;
    }
    try {
      await limesApi.revealBurnMessage(msgId);
      await refreshSnapshot();
      if (activeConvIdRef.current) {
        await loadConversationMessages(activeConvIdRef.current, false);
      }
    } catch (err) {
      notify(`查看阅后即焚消息失败：${String(err)}`, "error");
    }
  };

  const handleSendFiles = async (convId: string, paths: string[]) => {
    await runWithGuard(`send-files:${convId}`, async () => {
      try {
        const count = await limesApi.sendFilesToConversation(convId, paths);
        notify(`已将 ${count} 项加入发送队列`);
        await refreshSnapshot();
        await loadConversationMessages(convId, false);
      } catch (err) {
        notify(`发送文件失败：${String(err)}`, "error");
      }
    });
  };

  const handleSendPastedImage = async (
    convId: string,
    fileName: string,
    bytes: number[],
  ) => {
    await runWithGuard(`send-image:${convId}`, async () => {
      try {
        await limesApi.sendPastedImage(convId, fileName, bytes);
        await refreshSnapshot();
        await loadConversationMessages(convId, false);
      } catch (err) {
        notify(`发送图片失败：${String(err)}`, "error");
      }
    });
  };

  const handleToggleReaction = async (msgId: string, emoji: string) => {
    const selfUid = snapshot?.self_profile.user_id ?? "self";
    if (!isTauriRuntime()) {
      setMessagesByConv((prev) => {
        const next: Record<string, MessageDto[]> = {};
        for (const [cid, list] of Object.entries(prev)) {
          next[cid] = list.map((m) => {
            if (m.msg_id !== msgId) return m;
            const existing = m.reactions.find((r) => r.emoji === emoji);
            if (existing) {
              if (existing.reacted_by_me) {
                const remainingCount = existing.count - 1;
                return {
                  ...m,
                  reactions:
                    remainingCount <= 0
                      ? m.reactions.filter((r) => r.emoji !== emoji)
                      : m.reactions.map((r) =>
                          r.emoji === emoji
                            ? {
                                ...r,
                                count: remainingCount,
                                reacted_by_me: false,
                                reactor_names: r.reactor_names.filter(
                                  (n) => n !== "我",
                                ),
                                reactor_uids: r.reactor_uids.filter(
                                  (u) => u !== selfUid,
                                ),
                              }
                            : r,
                        ),
                };
              }
              return {
                ...m,
                reactions: m.reactions.map((r) =>
                  r.emoji === emoji
                    ? {
                        ...r,
                        count: r.count + 1,
                        reacted_by_me: true,
                        reactor_names: ["我", ...r.reactor_names],
                        reactor_uids: [selfUid, ...r.reactor_uids],
                      }
                    : r,
                ),
              };
            }
            return {
              ...m,
              reactions: [
                ...m.reactions,
                {
                  emoji,
                  count: 1,
                  reacted_by_me: true,
                  reactor_names: ["我"],
                  reactor_uids: [selfUid],
                },
              ],
            };
          });
        }
        return next;
      });
      return;
    }

    try {
      await limesApi.toggleMessageReaction(msgId, emoji);
      if (activeConvIdRef.current) {
        await loadConversationMessages(activeConvIdRef.current, false);
      }
    } catch (err) {
      notify(`表情评论失败：${String(err)}`, "error");
    }
  };

  const handleOpenGroupReadStatus = async (groupId: string, msgId: string) => {
    const reqId = ++groupReadSeqRef.current;
    if (!isTauriRuntime()) {
      setGroupReadModal({
        loading: false,
        status: buildPreviewGroupReadStatus(groupId, msgId),
      });
      return;
    }
    setGroupReadModal({ loading: true, status: null });
    try {
      const status = await limesApi.getGroupMessageReadStatus(groupId, msgId);
      if (reqId !== groupReadSeqRef.current) return;
      setGroupReadModal({ loading: false, status });
    } catch (err) {
      if (reqId !== groupReadSeqRef.current) return;
      setGroupReadModal(null);
      notify(`获取群已读名单失败：${String(err)}`, "error");
    }
  };

  const handleRetryMessage = async (msgId: string) => {
    try {
      await limesApi.retryMessage(msgId);
      notify("已重新尝试发送");
      await refreshSnapshot();
      if (activeConvId) {
        await loadConversationMessages(activeConvId, false);
      }
    } catch (err) {
      notify(`重发失败：${String(err)}`, "error");
    }
  };

  const handleRecallMessage = async (msgId: string) => {
    if (!isTauriRuntime() && activeConvId) {
      setMessagesByConv((prev) => ({
        ...prev,
        [activeConvId]: (prev[activeConvId] ?? []).map((m) =>
          m.msg_id === msgId ? { ...m, status: "recalled" } : m,
        ),
      }));
      return;
    }
    try {
      await limesApi.recallMessage(msgId);
      await refreshSnapshot();
      if (activeConvId) {
        await loadConversationMessages(activeConvId, false);
      }
    } catch (err) {
      notify(`撤回失败：${String(err)}`, "error");
    }
  };

  const handleDeleteMessage = async (msgId: string) => {
    if (!isTauriRuntime() && activeConvId) {
      setMessagesByConv((prev) => ({
        ...prev,
        [activeConvId]: (prev[activeConvId] ?? []).filter(
          (m) => m.msg_id !== msgId,
        ),
      }));
      return;
    }
    try {
      await limesApi.deleteMessage(msgId);
      if (activeConvId) {
        await loadConversationMessages(activeConvId, false);
      }
    } catch (err) {
      notify(`删除失败：${String(err)}`, "error");
    }
  };

  const handleAcceptTransfer = async (
    tid: string,
    customPath?: string | null,
  ) => {
    try {
      await limesApi.acceptPendingTransfer(tid, customPath);
      notify("已开始下载文件");
      await refreshSnapshot();
    } catch (err) {
      notify(`接收失败：${String(err)}`, "error");
    }
  };

  const handleRejectTransfer = async (tid: string, reloadActive: boolean) => {
    try {
      await limesApi.rejectPendingTransfer(tid);
      notify("已拒收文件");
      await refreshSnapshot();
      if (reloadActive && activeConvId) {
        await loadConversationMessages(activeConvId, false);
      }
    } catch (err) {
      notify(`拒收失败：${String(err)}`, "error");
    }
  };

  const handleCancelTransfer = async (tid: string) => {
    await runWithGuard(`cancel-transfer:${tid}`, async () => {
      try {
        await limesApi.cancelTransfer(tid);
        clearTransferProgress(tid);
        notify("已取消传输");
        await refreshSnapshot();
      } catch (err) {
        notify(`取消失败：${String(err)}`, "error");
      }
    });
  };

  const handleDeleteTransfer = async (tid: string) => {
    if (!isTauriRuntime()) {
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              transfers: prev.transfers.filter((tr) => tr.transfer_id !== tid),
            }
          : prev,
      );
      notify("已删除传输记录");
      return;
    }
    try {
      await limesApi.deleteTransferRecord(tid);
      notify("已删除传输记录");
      await refreshSnapshot();
    } catch (err) {
      notify(`删除记录失败：${String(err)}`, "error");
    }
  };

  const handleClearTransfers = async (scope: TransferCleanupScope) => {
    if (!isTauriRuntime()) {
      setSnapshot((prev) => {
        if (!prev) return prev;
        const keep = prev.transfers.filter((tr) => {
          if (scope === "done") return tr.state !== "done";
          if (scope === "failed_and_canceled") {
            return tr.state !== "failed" && tr.state !== "canceled";
          }
          return (
            tr.state !== "done" &&
            tr.state !== "failed" &&
            tr.state !== "canceled"
          );
        });
        return { ...prev, transfers: keep };
      });
      notify("已清理传输记录");
      return;
    }
    try {
      const removed = await limesApi.clearTransferRecords(scope);
      notify(
        removed > 0
          ? `已清理 ${removed} 条传输记录（本地文件未受影响）`
          : "没有可清理的已结束记录",
      );
      await refreshSnapshot();
    } catch (err) {
      notify(`清理记录失败：${String(err)}`, "error");
    }
  };

  const handleTogglePin = (cid: string, pinned: boolean) => {
    if (!isTauriRuntime()) {
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              conversations: prev.conversations.map((c) =>
                c.conv_id === cid ? { ...c, is_pinned: pinned } : c,
              ),
            }
          : prev,
      );
      return;
    }
    void limesApi
      .setConversationPinned(cid, pinned)
      .then(() => refreshSnapshot())
      .catch((err) => notify(String(err), "error"));
  };

  const handleToggleMute = (cid: string, muted: boolean) => {
    if (!isTauriRuntime()) {
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              conversations: prev.conversations.map((c) =>
                c.conv_id === cid ? { ...c, is_muted: muted } : c,
              ),
            }
          : prev,
      );
      return;
    }
    void limesApi
      .setConversationMuted(cid, muted)
      .then(() => refreshSnapshot())
      .catch((err) => notify(String(err), "error"));
  };

  const handleMarkAsRead = (cid: string) => {
    if (!isTauriRuntime()) {
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              conversations: prev.conversations.map((c) =>
                c.conv_id === cid
                  ? {
                      ...c,
                      unread_count: 0,
                      has_unread_mention: false,
                      unread_mention_type: null,
                    }
                  : c,
              ),
            }
          : prev,
      );
      return;
    }
    if (!snapshot) return;
    void (async () => {
      try {
        const selfUid = snapshot.self_profile.user_id;
        const recent = await limesApi.listMessages(cid, null, 50);
        const unreadIncoming = recent
          .filter(
            (m) =>
              m.sender_uid !== selfUid &&
              m.status !== "recalled" &&
              m.msg_type !== "system",
          )
          .map((m) => m.msg_id);
        await limesApi.markConversationRead(cid, unreadIncoming);
        await refreshSnapshot();
      } catch (err) {
        notify(`标为已读失败：${String(err)}`, "error");
      }
    })();
  };

  const purgeConvCache = (cid: string) => {
    setMessagesByConv((prev) => {
      if (!(cid in prev)) return prev;
      const copy = { ...prev };
      delete copy[cid];
      return copy;
    });
    setDraftsByConv((prev) => {
      if (!(cid in prev)) return prev;
      const copy = { ...prev };
      delete copy[cid];
      return copy;
    });
    setHasMoreOlderByConv((prev) => {
      if (!(cid in prev)) return prev;
      const copy = { ...prev };
      delete copy[cid];
      return copy;
    });
    setLoadingOlderByConv((prev) => {
      if (!(cid in prev)) return prev;
      const copy = { ...prev };
      delete copy[cid];
      return copy;
    });
    markedReadIdsRef.current.delete(cid);
    draftLocalEditAtRef.current.delete(cid);
    if (historyWindowConvIdRef.current === cid) {
      setHistoryWindowConvId(null);
      setJumpTargetMsgId(null);
    }
  };

  const handleHideConversation = (cid: string) => {
    const closeIfActive = () => {
      if (historyWindowConvIdRef.current === cid) {
        setHistoryWindowConvId(null);
        setJumpTargetMsgId(null);
      }
      if (activeConvIdRef.current === cid) {
        setActiveConvId(null);
        setCompactView("list");
      }
    };
    if (!isTauriRuntime()) {
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              conversations: prev.conversations.filter((c) => c.conv_id !== cid),
            }
          : prev,
      );
      closeIfActive();
      notify("已从列表收起该会话（聊天记录与群聊信息已保留）");
      return;
    }
    void limesApi
      .hideConversation(cid)
      .then(() => {
        closeIfActive();
        notify("已从列表收起该会话（聊天记录与群聊信息已保留）");
        return refreshSnapshot();
      })
      .catch((err) => notify(`收起会话失败：${String(err)}`, "error"));
  };

  const handleClearConversationConfirm = async (conv: ConversationDto) => {
    const cid = conv.conv_id;
    if (!isTauriRuntime()) {
      purgeConvCache(cid);
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              conversations: prev.conversations.map((c) =>
                c.conv_id === cid
                  ? {
                      ...c,
                      last_msg_id: null,
                      last_msg_preview: "",
                      last_msg_at: 0,
                      unread_count: 0,
                      draft_content: null,
                      has_unread_mention: false,
                      unread_mention_type: null,
                    }
                  : c,
              ),
            }
          : prev,
      );
      notify("已清空聊天记录（硬盘文件与群聊信息未受影响）");
      return;
    }
    try {
      const deleted = await limesApi.clearConversationMessages(cid);
      purgeConvCache(cid);
      await refreshSnapshot();
      if (activeConvIdRef.current === cid) {
        await loadConversationMessages(cid, false);
      }
      notify(
        deleted > 0
          ? `已清空 ${deleted} 条聊天记录（硬盘文件与群聊信息未受影响）`
          : "已清空聊天记录（硬盘文件与群聊信息未受影响）",
      );
    } catch (err) {
      notify(`清空聊天记录失败：${String(err)}`, "error");
      throw err;
    }
  };

  const handleSaveDraftLocal = (
    convId: string,
    content: string,
    replyId: string | null,
  ) => {
    draftLocalEditAtRef.current.set(convId, Date.now());
    setDraftsByConv((prev) => {
      const next = { ...prev };
      if (!content.trim() && !replyId) {
        delete next[convId];
      } else {
        next[convId] = {
          conv_id: convId,
          content,
          reply_to_id: replyId,
          updated_at: Date.now(),
        };
      }
      return next;
    });
    setSnapshot((prev) => {
      if (!prev) return prev;
      return {
        ...prev,
        conversations: prev.conversations.map((c) =>
          c.conv_id === convId
            ? {
                ...c,
                draft_content: content.trim() ? content : null,
              }
            : c,
        ),
      };
    });
  };

  return {
    handleSendText,
    handleSendBurnText,
    handleSendBurnImages,
    handleSendBurnPastedImage,
    handleRevealBurn,
    handleSendFiles,
    handleSendPastedImage,
    handleToggleReaction,
    handleOpenGroupReadStatus,
    handleRetryMessage,
    handleRecallMessage,
    handleDeleteMessage,
    handleAcceptTransfer,
    handleRejectTransfer,
    handleCancelTransfer,
    handleDeleteTransfer,
    handleClearTransfers,
    handleTogglePin,
    handleToggleMute,
    handleMarkAsRead,
    handleHideConversation,
    handleClearConversationConfirm,
    handleSaveDraftLocal,
  };
}
