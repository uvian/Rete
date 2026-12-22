import { useCallback, type Dispatch, type RefObject, type SetStateAction } from "react";
import type { OcrTargetRequest } from "../components/OcrResultModal";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import type {
  DraftDto,
  MessageDto,
  WorkbenchSnapshotDto,
} from "../types/limes";

export function useContactAndToolActions({
  isCompact,
  activeConvId,
  activeConvIdRef,
  historyWindowConvIdRef,
  snapshot,
  setSnapshot,
  setCompactView,
  setSelectedContactId,
  setOfflineNoticesByUser,
  setMessagesByConv,
  setDraftsByConv,
  setHasMoreOlderByConv,
  setLoadingOlderByConv,
  setHistoryWindowConvId,
  setJumpTargetMsgId,
  setActiveConvId,
  setWorkbenchOcrTarget,
  markedReadIdsRef,
  draftLocalEditAtRef,
  selectConversation,
  refreshSnapshot,
  loadConversationMessages,
  runWithGuard,
  notify,
}: {
  isCompact: boolean;
  activeConvId: string | null;
  activeConvIdRef: RefObject<string | null>;
  historyWindowConvIdRef: RefObject<string | null>;
  snapshot: WorkbenchSnapshotDto | null;
  setSnapshot: Dispatch<SetStateAction<WorkbenchSnapshotDto | null>>;
  setCompactView: Dispatch<SetStateAction<"list" | "detail">>;
  setSelectedContactId: Dispatch<SetStateAction<string | null>>;
  setOfflineNoticesByUser: Dispatch<SetStateAction<Record<string, string>>>;
  setMessagesByConv: Dispatch<SetStateAction<Record<string, MessageDto[]>>>;
  setDraftsByConv: Dispatch<SetStateAction<Record<string, DraftDto>>>;
  setHasMoreOlderByConv: Dispatch<SetStateAction<Record<string, boolean>>>;
  setLoadingOlderByConv: Dispatch<SetStateAction<Record<string, boolean>>>;
  setHistoryWindowConvId: Dispatch<SetStateAction<string | null>>;
  setJumpTargetMsgId: Dispatch<SetStateAction<string | null>>;
  setActiveConvId: Dispatch<SetStateAction<string | null>>;
  setWorkbenchOcrTarget: Dispatch<SetStateAction<OcrTargetRequest | null>>;
  markedReadIdsRef: { current: Map<string, Set<string>> };
  draftLocalEditAtRef: { current: Map<string, number> };
  selectConversation: (
    convId: string | null,
    opts?: { switchToMessages?: boolean },
  ) => void;
  refreshSnapshot: () => Promise<void>;
  loadConversationMessages: (
    convId: string,
    markRead?: boolean,
  ) => Promise<void>;
  runWithGuard: <T>(
    key: string,
    task: () => Promise<T>,
  ) => Promise<T | undefined>;
  notify: (message: string, tone?: "info" | "error") => void;
}) {
  const handleStartScreenshot = useCallback(
    (hideMain: boolean) => {
      if (!isTauriRuntime()) {
        notify("屏幕截图需在 Windows 桌面客户端中使用");
        return;
      }
      void limesApi.startScreenshot(hideMain).catch((err) => {
        notify(`启动截图失败：${String(err)}`, "error");
      });
    },
    [notify],
  );

  const handleStartChatWithPeer = useCallback(
    async (uid: string) => {
      if (!isTauriRuntime()) {
        selectConversation(`dm:${uid}`, { switchToMessages: true });
        return;
      }
      try {
        const convId = await limesApi.openDmConversation(uid);
        await refreshSnapshot();
        selectConversation(convId, { switchToMessages: true });
      } catch (err) {
        notify(`打开会话失败：${String(err)}`, "error");
      }
    },
    [notify, refreshSnapshot, selectConversation],
  );

  const handleOpenGroupConversation = useCallback(
    async (groupId: string) => {
      if (!isTauriRuntime()) {
        selectConversation(`grp:${groupId}`, { switchToMessages: true });
        return;
      }
      try {
        const conv = await limesApi.openGroupConversation(groupId);
        await refreshSnapshot();
        selectConversation(conv.conv_id, { switchToMessages: true });
      } catch (err) {
        notify(`打开群聊失败：${String(err)}`, "error");
      }
    },
    [notify, refreshSnapshot, selectConversation],
  );

  const handleSavePeerRemark = useCallback(
    async (uid: string, remark: string) => {
      if (!isTauriRuntime()) {
        notify("备注名已更新");
        return;
      }
      try {
        await limesApi.setPeerRemark(uid, remark);
        await refreshSnapshot();
        notify("备注名已更新");
      } catch (err) {
        notify(`保存备注失败：${String(err)}`, "error");
      }
    },
    [notify, refreshSnapshot],
  );

  const handleTogglePeerBlocked = useCallback(
    async (uid: string, blocked: boolean) => {
      if (!isTauriRuntime()) {
        notify(blocked ? "已本地屏蔽该联系人" : "已解除屏蔽");
        return;
      }
      try {
        await limesApi.setPeerBlocked(uid, blocked);
        await refreshSnapshot();
        notify(blocked ? "已本地屏蔽该联系人" : "已解除屏蔽");
      } catch (err) {
        notify(`操作失败：${String(err)}`, "error");
      }
    },
    [notify, refreshSnapshot],
  );

  const handleRemoveContactConfirm = async (
    uid: string,
    deleteChatHistory: boolean,
  ) => {
    const dmCid = `dm:${uid}`;
    const clearLocalContactState = () => {
      setSelectedContactId((prev) => (prev === uid ? null : prev));
      if (isCompact) setCompactView("list");
      setOfflineNoticesByUser((prev) => {
        if (!(uid in prev)) return prev;
        const copy = { ...prev };
        delete copy[uid];
        return copy;
      });
      if (deleteChatHistory) {
        setMessagesByConv((prev) => {
          if (!(dmCid in prev)) return prev;
          const copy = { ...prev };
          delete copy[dmCid];
          return copy;
        });
        setDraftsByConv((prev) => {
          if (!(dmCid in prev)) return prev;
          const copy = { ...prev };
          delete copy[dmCid];
          return copy;
        });
        setHasMoreOlderByConv((prev) => {
          if (!(dmCid in prev)) return prev;
          const copy = { ...prev };
          delete copy[dmCid];
          return copy;
        });
        setLoadingOlderByConv((prev) => {
          if (!(dmCid in prev)) return prev;
          const copy = { ...prev };
          delete copy[dmCid];
          return copy;
        });
        markedReadIdsRef.current.delete(dmCid);
        draftLocalEditAtRef.current.delete(dmCid);
        if (historyWindowConvIdRef.current === dmCid) {
          setHistoryWindowConvId(null);
          setJumpTargetMsgId(null);
        }
        if (activeConvIdRef.current === dmCid) {
          setActiveConvId(null);
        }
      }
    };

    if (!isTauriRuntime()) {
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              peers: prev.peers.filter((p) => p.user_id !== uid),
              conversations: deleteChatHistory
                ? prev.conversations.filter((c) => c.conv_id !== dmCid)
                : prev.conversations,
            }
          : prev,
      );
      clearLocalContactState();
      notify(
        deleteChatHistory ? "已移除联系人并删除聊天记录" : "已移除联系人",
      );
      return;
    }

    try {
      await limesApi.removeContact(uid, deleteChatHistory);
      clearLocalContactState();
      await refreshSnapshot();
      notify(
        deleteChatHistory ? "已移除联系人并删除聊天记录" : "已移除联系人",
      );
    } catch (err) {
      notify(`移除联系人失败：${String(err)}`, "error");
      throw err;
    }
  };

  const handleSendClipboardImageToChat = async (entryId: string) => {
    if (!snapshot) return;
    const targetConv = activeConvId ?? snapshot.conversations[0]?.conv_id;
    if (!targetConv) {
      notify("请先选择一个会话", "error");
      return;
    }
    await runWithGuard(`send-clip-img:${entryId}`, async () => {
      try {
        await limesApi.sendClipboardImageToConversation(targetConv, entryId);
        selectConversation(targetConv, { switchToMessages: true });
        await refreshSnapshot();
        await loadConversationMessages(targetConv, false);
        notify("已发送剪贴板图片");
      } catch (err) {
        notify(`发送图片失败：${String(err)}`, "error");
      }
    });
  };

  const handleOpenImageOcr = () => {
    if (!isTauriRuntime()) {
      setWorkbenchOcrTarget({
        fileName: "示例文档截图.png",
        localPath: null,
      });
      return;
    }
    void limesApi
      .pickImageFile("选择需要识别文字的图片")
      .then((picked) => {
        if (!picked) return;
        const fileName = picked.split(/[\\/]/).pop() || "本地图片";
        setWorkbenchOcrTarget({
          fileName,
          localPath: picked,
        });
      })
      .catch((err) => {
        notify(`选择图片失败：${String(err)}`, "error");
      });
  };

  const handlePinLocalImage = () => {
    if (!isTauriRuntime()) {
      notify("桌面贴图需在 Windows 桌面客户端中使用");
      return;
    }
    void limesApi
      .pickImageFile("选择需要置顶贴图的图片")
      .then((picked) => {
        if (!picked) return;
        return limesApi.pinImageToScreen({ path: picked }).then(() => {
          notify(
            "已将图片贴图到桌面（支持拖拽、滚轮缩放、Ctrl+滚轮调透明度）",
          );
        });
      })
      .catch((err) => {
        notify(`创建贴图失败：${String(err)}`, "error");
      });
  };

  return {
    handleStartScreenshot,
    handleStartChatWithPeer,
    handleOpenGroupConversation,
    handleSavePeerRemark,
    handleTogglePeerBlocked,
    handleRemoveContactConfirm,
    handleSendClipboardImageToChat,
    handleOpenImageOcr,
    handlePinLocalImage,
  };
}
