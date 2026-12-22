import { useCallback, useEffect, useRef, useState } from "react";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import type {
  ClipboardEntryDto,
  ClipboardMonitorStatusDto,
  CustomStickerDto,
  QuickPhraseDto,
} from "../types/limes";
import {
  buildPreviewClipboardEntries,
  buildPreviewQuickPhrases,
  buildPreviewSeededQuickPhrases,
} from "./useBrowserPreviewData";

export function useWorkbenchData({
  notify,
  runWithGuard,
  inFlightActionsRef,
  refreshSnapshot,
  loadConversationMessages,
  setOfflineNoticesByUser,
}: {
  notify: (message: string, tone?: "info" | "error") => void;
  runWithGuard: <T>(
    key: string,
    task: () => Promise<T>,
  ) => Promise<T | undefined>;
  inFlightActionsRef: { current: Set<string> };
  refreshSnapshot: () => Promise<void>;
  loadConversationMessages: (
    convId: string,
    markRead?: boolean,
  ) => Promise<void>;
  setOfflineNoticesByUser: React.Dispatch<
    React.SetStateAction<Record<string, string>>
  >;
}) {
  const [customStickers, setCustomStickers] = useState<CustomStickerDto[]>([]);
  const [uploadingSticker, setUploadingSticker] = useState(false);
  const [clipboardEntries, setClipboardEntries] = useState<ClipboardEntryDto[]>(
    [],
  );
  const [clipboardStatus, setClipboardStatus] =
    useState<ClipboardMonitorStatusDto>({
      paused: false,
      ignore_sensitive: true,
      total_count: 0,
    });
  const [quickPhrases, setQuickPhrases] = useState<QuickPhraseDto[]>([]);
  const clipboardFilterRef = useRef<{
    query?: string;
    kind?: "all" | "text" | "image";
  }>({});

  const refreshCustomStickers = useCallback(async () => {
    if (!isTauriRuntime()) return;
    try {
      const list = await limesApi.listCustomStickers();
      setCustomStickers(list);
    } catch (err) {
      console.warn("Failed to load custom stickers:", err);
    }
  }, []);

  const refreshClipboardHistory = useCallback(
    async (query?: string, kind?: "all" | "text" | "image") => {
      const hasExplicitFilter = query !== undefined || kind !== undefined;
      if (hasExplicitFilter) {
        clipboardFilterRef.current = {
          query: query ?? clipboardFilterRef.current.query,
          kind: kind ?? clipboardFilterRef.current.kind,
        };
      }
      const effectiveQuery = clipboardFilterRef.current.query;
      const effectiveKind = clipboardFilterRef.current.kind ?? "all";
      if (!isTauriRuntime()) {
        setClipboardEntries((prev) => {
          if (prev.length > 0) return prev;
          const demo = buildPreviewClipboardEntries();
          setClipboardStatus((s) => ({ ...s, total_count: demo.length }));
          return demo;
        });
        return;
      }
      try {
        const [rows, status] = await Promise.all([
          limesApi.listClipboardHistory({
            query: effectiveQuery ?? null,
            kind: effectiveKind,
            limit: 100,
          }),
          limesApi.getClipboardMonitorStatus(),
        ]);
        setClipboardEntries(rows);
        setClipboardStatus(status);
      } catch (err) {
        console.warn("Failed to load clipboard history:", err);
      }
    },
    [],
  );

  const refreshQuickPhrases = useCallback(async () => {
    if (!isTauriRuntime()) {
      setQuickPhrases((prev) => {
        if (prev.length > 0) return prev;
        return buildPreviewQuickPhrases();
      });
      return;
    }
    try {
      const list = await limesApi.listQuickPhrases();
      setQuickPhrases(list);
    } catch (err) {
      console.warn("Failed to load quick phrases:", err);
    }
  }, []);

  useEffect(() => {
    void refreshCustomStickers();
  }, [refreshCustomStickers]);

  useEffect(() => {
    void refreshClipboardHistory();
    void refreshQuickPhrases();
  }, [refreshClipboardHistory, refreshQuickPhrases]);

  const handleUploadSticker = async () => {
    if (!isTauriRuntime()) {
      notify("添加自定义表情需在桌面客户端中运行");
      return;
    }
    if (inFlightActionsRef.current.has("upload-sticker")) return;
    inFlightActionsRef.current.add("upload-sticker");
    setUploadingSticker(true);
    try {
      const picked = await limesApi.pickImageFile("选择本地表情图片（PNG/JPG/WebP/GIF）");
      if (!picked) return;
      await limesApi.uploadCustomSticker({ path: picked });
      await refreshCustomStickers();
      notify("已添加到自定义表情库");
    } catch (err) {
      notify(`添加表情失败：${String(err)}`, "error");
    } finally {
      inFlightActionsRef.current.delete("upload-sticker");
      setUploadingSticker(false);
    }
  };

  const handleDeleteSticker = async (stickerId: string) => {
    if (!isTauriRuntime()) return;
    await runWithGuard(`del-sticker:${stickerId}`, async () => {
      try {
        await limesApi.deleteCustomSticker(stickerId);
        setCustomStickers((prev) => prev.filter((s) => s.sticker_id !== stickerId));
        notify("已删除自定义表情");
      } catch (err) {
        notify(`删除表情失败：${String(err)}`, "error");
      }
    });
  };

  const handleReorderStickers = async (orderedIds: string[]) => {
    setCustomStickers((prev) => {
      const byId = new Map(prev.map((s) => [s.sticker_id, s]));
      return orderedIds
        .map((id, idx) => {
          const item = byId.get(id);
          return item ? { ...item, sort_order: idx + 1 } : null;
        })
        .filter((x): x is CustomStickerDto => x !== null);
    });
    if (!isTauriRuntime()) return;
    try {
      await limesApi.reorderCustomStickers(orderedIds);
    } catch (err) {
      notify(`保存排序失败：${String(err)}`, "error");
      await refreshCustomStickers();
    }
  };

  const handleSendSticker = async (
    convId: string,
    sticker: CustomStickerDto,
    replyToId: string | null,
  ): Promise<boolean> => {
    if (!isTauriRuntime()) {
      notify("发送自定义表情需在桌面客户端中运行");
      return false;
    }
    const res = await runWithGuard(
      `send-sticker:${convId}:${sticker.sticker_id}`,
      async () => {
        try {
          const report = await limesApi.sendCustomSticker(
            convId,
            sticker.sticker_id,
            replyToId,
          );
          if (report.offline_notice && convId.startsWith("dm:")) {
            const uid = convId.slice(3);
            setOfflineNoticesByUser((prev) => ({
              ...prev,
              [uid]: report.offline_notice!,
            }));
          }
          await refreshSnapshot();
          await loadConversationMessages(convId, false);
          return true;
        } catch (err) {
          notify(`发送表情失败：${String(err)}`, "error");
          return false;
        }
      },
    );
    return res ?? false;
  };

  const handleSaveMessageAsSticker = async (payload: {
    casHash?: string | null;
    localPath?: string | null;
    name?: string | null;
  }) => {
    if (!isTauriRuntime()) {
      notify("保存到表情库需在桌面客户端中运行");
      return;
    }
    try {
      await limesApi.saveMessageImageAsSticker(payload);
      await refreshCustomStickers();
      notify("已保存到自定义表情库");
    } catch (err) {
      notify(`保存到表情库失败：${String(err)}`, "error");
    }
  };

  const handleUseQuickPhraseById = (phraseId: string) => {
    if (!isTauriRuntime()) {
      setQuickPhrases((prev) =>
        prev.map((p) =>
          p.phrase_id === phraseId ? { ...p, use_count: p.use_count + 1 } : p,
        ),
      );
      return;
    }
    void limesApi
      .useQuickPhrase(phraseId)
      .then(() => refreshQuickPhrases())
      .catch(() => {});
  };

  const handleUpdateClipboardStatus = async (patch: {
    paused?: boolean;
    ignoreSensitive?: boolean;
  }) => {
    if (!isTauriRuntime()) {
      setClipboardStatus((prev) => ({
        ...prev,
        paused: patch.paused ?? prev.paused,
        ignore_sensitive: patch.ignoreSensitive ?? prev.ignore_sensitive,
      }));
      return;
    }
    try {
      const updated = await limesApi.setClipboardMonitorConfig(patch);
      setClipboardStatus(updated);
    } catch (err) {
      notify(`更新剪贴板设置失败：${String(err)}`, "error");
    }
  };

  const handleCopyClipboardEntry = async (entry: ClipboardEntryDto) => {
    if (!isTauriRuntime()) {
      try {
        await navigator.clipboard.writeText(entry.text_content);
        notify("已复制到剪贴板");
      } catch (err) {
        notify(`复制失败：${String(err)}`, "error");
      }
      return;
    }
    try {
      await limesApi.copyClipboardEntry(entry.entry_id);
      notify("已复制到系统剪贴板");
    } catch (err) {
      notify(`复制失败：${String(err)}`, "error");
    }
  };

  const handleToggleClipboardPin = async (entryId: string, pinned: boolean) => {
    if (!isTauriRuntime()) {
      setClipboardEntries((prev) =>
        prev
          .map((e) => (e.entry_id === entryId ? { ...e, is_pinned: pinned } : e))
          .sort(
            (a, b) =>
              Number(b.is_pinned) - Number(a.is_pinned) ||
              b.updated_at - a.updated_at,
          ),
      );
      return;
    }
    try {
      await limesApi.setClipboardEntryPinned(entryId, pinned);
      await refreshClipboardHistory();
    } catch (err) {
      notify(`置顶操作失败：${String(err)}`, "error");
    }
  };

  const handleDeleteClipboardEntry = async (entryId: string) => {
    if (!isTauriRuntime()) {
      setClipboardEntries((prev) => {
        const next = prev.filter((e) => e.entry_id !== entryId);
        setClipboardStatus((s) => ({ ...s, total_count: next.length }));
        return next;
      });
      return;
    }
    try {
      await limesApi.deleteClipboardEntry(entryId);
      await refreshClipboardHistory();
    } catch (err) {
      notify(`删除失败：${String(err)}`, "error");
    }
  };

  const handleClearClipboardHistory = async (keepPinned: boolean) => {
    if (!isTauriRuntime()) {
      setClipboardEntries((prev) => {
        const next = keepPinned ? prev.filter((e) => e.is_pinned) : [];
        setClipboardStatus((s) => ({ ...s, total_count: next.length }));
        return next;
      });
      notify("已清空剪贴板历史");
      return;
    }
    try {
      const removed = await limesApi.clearClipboardHistory(keepPinned);
      await refreshClipboardHistory();
      notify(`已清理 ${removed} 条剪贴板记录`);
    } catch (err) {
      notify(`清空失败：${String(err)}`, "error");
    }
  };

  const handleSaveQuickPhrase = async (payload: {
    phraseId?: string | null;
    category: string;
    title: string;
    content: string;
  }) => {
    if (!isTauriRuntime()) {
      const now = Date.now();
      setQuickPhrases((prev) => {
        if (payload.phraseId) {
          return prev.map((p) =>
            p.phrase_id === payload.phraseId
              ? {
                  ...p,
                  category: payload.category,
                  title: payload.title,
                  content: payload.content,
                  updated_at: now,
                }
              : p,
          );
        }
        return [
          {
            phrase_id: `preview-qp-${now}`,
            category: payload.category,
            title: payload.title,
            content: payload.content,
            sort_order: 0,
            use_count: 0,
            created_at: now,
            updated_at: now,
          },
          ...prev,
        ];
      });
      notify("短语已保存");
      return;
    }
    try {
      await limesApi.upsertQuickPhrase(payload);
      await refreshQuickPhrases();
      notify("短语已保存");
    } catch (err) {
      notify(`保存短语失败：${String(err)}`, "error");
    }
  };

  const handleDeleteQuickPhrase = async (phraseId: string) => {
    if (!isTauriRuntime()) {
      setQuickPhrases((prev) => prev.filter((p) => p.phrase_id !== phraseId));
      return;
    }
    try {
      await limesApi.deleteQuickPhrase(phraseId);
      await refreshQuickPhrases();
    } catch (err) {
      notify(`删除短语失败：${String(err)}`, "error");
    }
  };

  const handleSeedDefaultPhrases = async () => {
    if (!isTauriRuntime()) {
      setQuickPhrases(buildPreviewSeededQuickPhrases());
      notify("已导入办公示例模板");
      return;
    }
    try {
      const rows = await limesApi.seedDefaultQuickPhrases();
      setQuickPhrases(rows);
      notify("已导入办公示例模板");
    } catch (err) {
      notify(`导入模板失败：${String(err)}`, "error");
    }
  };

  return {
    customStickers,
    uploadingSticker,
    clipboardEntries,
    clipboardStatus,
    quickPhrases,
    refreshClipboardHistory,
    handleUploadSticker,
    handleDeleteSticker,
    handleReorderStickers,
    handleSendSticker,
    handleSaveMessageAsSticker,
    handleUseQuickPhraseById,
    handleUpdateClipboardStatus,
    handleCopyClipboardEntry,
    handleToggleClipboardPin,
    handleDeleteClipboardEntry,
    handleClearClipboardHistory,
    handleSaveQuickPhrase,
    handleDeleteQuickPhrase,
    handleSeedDefaultPhrases,
  };
}
