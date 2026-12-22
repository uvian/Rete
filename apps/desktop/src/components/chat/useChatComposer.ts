import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type ClipboardEvent,
  type KeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  type RefObject,
} from "react";
import { isTauriRuntime, limesApi } from "../../lib/ipc";
import type {
  ConversationDto,
  CustomStickerDto,
  DroppedItemInfoDto,
  MessageDto,
} from "../../types/limes";
import {
  COMPOSER_HEIGHT_STORAGE_KEY,
  getInitialComposerHeight,
  type PendingPasteImage,
} from "./chatHelpers";

export function useChatComposer({
  conversation,
  activeConvIdRef,
  pendingInsertText,
  onConsumePendingInsert,
  onSendText,
  onSendAckNotice,
  onSendSticker,
  onSaveDraftLocal,
  onNotify,
  sendMode,
}: {
  conversation: ConversationDto | null;
  activeConvIdRef: RefObject<string | null>;
  pendingInsertText: { id: number; text: string } | null;
  onConsumePendingInsert: () => void;
  onSendText: (
    convId: string,
    text: string,
    replyToId: string | null,
  ) => Promise<boolean>;
  onSendAckNotice: (
    convId: string,
    title: string,
    body: string,
    replyToId: string | null,
  ) => Promise<void>;
  onSendSticker: (
    convId: string,
    sticker: CustomStickerDto,
    replyToId: string | null,
  ) => Promise<boolean>;
  onSaveDraftLocal: (
    convId: string,
    content: string,
    replyToId: string | null,
  ) => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
  sendMode: "enter" | "ctrl_enter";
}) {
  const [inputText, setInputText] = useState("");
  const [replyTo, setReplyTo] = useState<MessageDto | null>(null);
  const [sending, setSending] = useState(false);
  const [composerHeight, setComposerHeight] = useState<number>(
    getInitialComposerHeight,
  );
  const [resizingComposer, setResizingComposer] = useState(false);
  const [ackMode, setAckMode] = useState(false);
  const [ackTitle, setAckTitle] = useState("");
  const [pendingDropItems, setPendingDropItems] = useState<
    DroppedItemInfoDto[] | null
  >(null);
  const [pendingPaste, setPendingPaste] = useState<PendingPasteImage | null>(
    null,
  );

  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const inputTextRef = useRef(inputText);
  inputTextRef.current = inputText;
  const draftTimerRef = useRef<number | null>(null);
  const pendingDraftRef = useRef<{
    convId: string;
    content: string;
    replyId: string | null;
  } | null>(null);
  const pendingReplyDraftIdRef = useRef<string | null>(null);
  const typingActiveConvRef = useRef<string | null>(null);
  const lastTypingSentAtRef = useRef<number>(0);
  const typingStopTimerRef = useRef<number | null>(null);
  const pickingRef = useRef(false);
  const sendingStickerRef = useRef(false);
  const resizeCleanupRef = useRef<(() => void) | null>(null);

  const flushPendingDraft = useCallback(() => {
    if (draftTimerRef.current !== null) {
      window.clearTimeout(draftTimerRef.current);
      draftTimerRef.current = null;
    }
    const pending = pendingDraftRef.current;
    pendingDraftRef.current = null;
    if (pending && isTauriRuntime()) {
      void limesApi
        .saveDraft(pending.convId, pending.content, pending.replyId)
        .catch((err) => {
          console.warn("Failed to save draft:", err);
        });
    }
  }, []);

  const sendTypingSignal = useCallback((convId: string, isTyping: boolean) => {
    if (!isTauriRuntime()) return;
    if (!convId.startsWith("dm:") && !convId.startsWith("grp:")) return;
    void limesApi.sendTyping(convId, isTyping).catch(() => {
      // Ephemeral typing indicator failures are intentionally silent.
    });
  }, []);

  const stopTypingNow = useCallback(() => {
    if (typingStopTimerRef.current !== null) {
      window.clearTimeout(typingStopTimerRef.current);
      typingStopTimerRef.current = null;
    }
    const activeTypingConv = typingActiveConvRef.current;
    if (activeTypingConv) {
      typingActiveConvRef.current = null;
      lastTypingSentAtRef.current = 0;
      sendTypingSignal(activeTypingConv, false);
    }
  }, [sendTypingSignal]);

  const notifyTypingActivity = useCallback(
    (convId: string, nextText: string) => {
      if (!convId.startsWith("dm:") && !convId.startsWith("grp:")) return;
      if (!nextText.trim()) {
        stopTypingNow();
        return;
      }
      const now = Date.now();
      if (typingActiveConvRef.current !== convId) {
        if (typingActiveConvRef.current) {
          sendTypingSignal(typingActiveConvRef.current, false);
        }
        typingActiveConvRef.current = convId;
        lastTypingSentAtRef.current = now;
        sendTypingSignal(convId, true);
      } else if (now - lastTypingSentAtRef.current >= 2500) {
        lastTypingSentAtRef.current = now;
        sendTypingSignal(convId, true);
      }
      if (typingStopTimerRef.current !== null) {
        window.clearTimeout(typingStopTimerRef.current);
      }
      typingStopTimerRef.current = window.setTimeout(() => {
        typingStopTimerRef.current = null;
        stopTypingNow();
      }, 3000);
    },
    [sendTypingSignal, stopTypingNow],
  );

  useEffect(() => {
    const onBlur = () => stopTypingNow();
    window.addEventListener("blur", onBlur);
    return () => window.removeEventListener("blur", onBlur);
  }, [stopTypingNow]);

  useEffect(() => {
    return () => {
      flushPendingDraft();
      stopTypingNow();
      resizeCleanupRef.current?.();
      resizeCleanupRef.current = null;
    };
  }, [flushPendingDraft, stopTypingNow]);

  useEffect(() => {
    return () => {
      if (pendingPaste?.previewUrl) {
        URL.revokeObjectURL(pendingPaste.previewUrl);
      }
    };
  }, [pendingPaste]);

  const persistDraftDebounced = useCallback(
    (convId: string, content: string, replyId: string | null) => {
      pendingDraftRef.current = { convId, content, replyId };
      onSaveDraftLocal(convId, content, replyId);
      if (draftTimerRef.current !== null) {
        window.clearTimeout(draftTimerRef.current);
      }
      draftTimerRef.current = window.setTimeout(() => {
        draftTimerRef.current = null;
        const pending = pendingDraftRef.current;
        if (!pending || pending.convId !== convId) return;
        pendingDraftRef.current = null;
        if (isTauriRuntime()) {
          void limesApi.saveDraft(convId, content, replyId).catch((err) => {
            console.warn("Failed to save draft:", err);
          });
        }
      }, 300);
    },
    [onSaveDraftLocal],
  );

  // Insert text pushed from Workbench (Clipboard History / Quick Phrases) into the composer
  useEffect(() => {
    if (!pendingInsertText || !conversation) return;
    const textToInsert = pendingInsertText.text;
    onConsumePendingInsert();
    const ta = textareaRef.current;
    const cur = inputTextRef.current;
    const start = ta?.selectionStart ?? cur.length;
    const end = ta?.selectionEnd ?? cur.length;
    const next = `${cur.slice(0, start)}${textToInsert}${cur.slice(end)}`;
    setInputText(next);
    persistDraftDebounced(conversation.conv_id, next, replyTo?.msg_id ?? null);
    requestAnimationFrame(() => {
      if (textareaRef.current) {
        const pos = start + textToInsert.length;
        textareaRef.current.focus();
        textareaRef.current.setSelectionRange(pos, pos);
      }
    });
  }, [
    pendingInsertText,
    conversation,
    replyTo,
    onConsumePendingInsert,
    persistDraftDebounced,
  ]);

  const handleSubmit = async () => {
    if (!conversation) return;
    const targetConvId = conversation.conv_id;
    const trimmed = inputText.trim();
    if (!trimmed || sending) return;
    setSending(true);
    let ok = false;
    try {
      if (ackMode) {
        await onSendAckNotice(
          targetConvId,
          ackTitle.trim(),
          trimmed,
          replyTo?.msg_id ?? null,
        );
        ok = true;
        if (activeConvIdRef.current === targetConvId) {
          setAckMode(false);
          setAckTitle("");
        }
      } else {
        ok = await onSendText(targetConvId, trimmed, replyTo?.msg_id ?? null);
      }
      if (ok && activeConvIdRef.current === targetConvId) {
        if (draftTimerRef.current !== null) {
          window.clearTimeout(draftTimerRef.current);
          draftTimerRef.current = null;
        }
        pendingDraftRef.current = null;
        pendingReplyDraftIdRef.current = null;
        stopTypingNow();
        setInputText("");
        setReplyTo(null);
        onSaveDraftLocal(targetConvId, "", null);
        requestAnimationFrame(() => textareaRef.current?.focus());
      }
    } catch {
      // Caller already notified the user; keep draft & reply intact.
    } finally {
      setSending(false);
    }
  };

  const handleInputKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.nativeEvent.isComposing || e.keyCode === 229) return;
    if (e.key === "Escape") {
      if (replyTo) {
        e.preventDefault();
        setReplyTo(null);
        pendingReplyDraftIdRef.current = null;
        if (conversation) {
          persistDraftDebounced(conversation.conv_id, inputText, null);
        }
        return;
      }
      if (ackMode) {
        e.preventDefault();
        setAckMode(false);
        setAckTitle("");
        return;
      }
    }
    if (e.key === "Enter") {
      if (sendMode === "enter" && !e.shiftKey && !e.ctrlKey && !e.metaKey) {
        e.preventDefault();
        void handleSubmit();
      } else if (sendMode === "ctrl_enter" && (e.ctrlKey || e.metaKey)) {
        e.preventDefault();
        void handleSubmit();
      }
    }
  };

  const handlePaste = async (e: ClipboardEvent<HTMLTextAreaElement>) => {
    if (!conversation) return;
    const targetConvId = conversation.conv_id;
    const items = e.clipboardData?.items;
    if (!items) return;

    for (let i = 0; i < items.length; i += 1) {
      const item = items[i];
      if (item.kind === "file" && item.type.startsWith("image/")) {
        e.preventDefault();
        const blob = item.getAsFile();
        if (!blob) return;
        if (blob.size > 25 * 1024 * 1024) {
          onNotify("剪贴板图片超过 25 MB，请保存后通过发送文件传输", "error");
          return;
        }
        const rawSub = item.type.split("/")[1]?.toLowerCase() ?? "png";
        const ext =
          rawSub === "jpeg"
            ? "jpg"
            : rawSub.includes("svg")
              ? "svg"
              : rawSub.replace(/[^a-z0-9]/g, "") || "png";
        const fileName = `screenshot_${new Date()
          .toISOString()
          .replace(/[:.]/g, "-")
          .slice(0, 19)}.${ext}`;
        try {
          const buf = await blob.arrayBuffer();
          if (activeConvIdRef.current !== targetConvId) return;
          const bytes = Array.from(new Uint8Array(buf));
          const previewUrl = URL.createObjectURL(blob);
          setPendingPaste({
            fileName,
            previewUrl,
            bytes,
            sizeBytes: blob.size,
          });
        } catch (err) {
          onNotify(`读取剪贴板图片失败：${String(err)}`, "error");
        }
        return;
      }
    }
  };

  const handlePickFiles = useCallback(async () => {
    if (!conversation || pickingRef.current) return;
    const targetConvId = conversation.conv_id;
    if (!isTauriRuntime()) {
      onNotify("本地文件选择对话框需在桌面客户端中运行");
      return;
    }
    pickingRef.current = true;
    try {
      const paths = await limesApi.pickFiles(true);
      if (paths.length === 0 || activeConvIdRef.current !== targetConvId) return;
      const inspected = await limesApi.inspectDroppedPaths(paths);
      if (inspected.length > 0 && activeConvIdRef.current === targetConvId) {
        setPendingDropItems(inspected);
      }
    } catch (err) {
      onNotify(`选择文件失败：${String(err)}`, "error");
    } finally {
      pickingRef.current = false;
    }
  }, [activeConvIdRef, conversation, onNotify]);

  const handlePickFolder = useCallback(async () => {
    if (!conversation || pickingRef.current) return;
    const targetConvId = conversation.conv_id;
    if (!isTauriRuntime()) {
      onNotify("文件夹发送需在桌面客户端中运行");
      return;
    }
    pickingRef.current = true;
    try {
      const dir = await limesApi.pickFolder();
      if (!dir || activeConvIdRef.current !== targetConvId) return;
      const inspected = await limesApi.inspectDroppedPaths([dir]);
      if (inspected.length > 0 && activeConvIdRef.current === targetConvId) {
        setPendingDropItems(inspected);
      }
    } catch (err) {
      onNotify(`选择文件夹失败：${String(err)}`, "error");
    } finally {
      pickingRef.current = false;
    }
  }, [activeConvIdRef, conversation, onNotify]);

  const handleComposerResizeStart = (
    e: ReactPointerEvent<HTMLDivElement>,
  ) => {
    e.preventDefault();
    resizeCleanupRef.current?.();
    const startY = e.clientY;
    const startHeight = composerHeight;
    let latestHeight = startHeight;
    setResizingComposer(true);

    const onMove = (ev: PointerEvent) => {
      latestHeight = Math.round(
        Math.min(300, Math.max(56, startHeight + (startY - ev.clientY))),
      );
      setComposerHeight(latestHeight);
    };

    const cleanup = () => {
      setResizingComposer(false);
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onUp);
      window.removeEventListener("blur", onUp);
      resizeCleanupRef.current = null;
    };

    const onUp = () => {
      cleanup();
      try {
        localStorage.setItem(
          COMPOSER_HEIGHT_STORAGE_KEY,
          String(latestHeight),
        );
      } catch {
        // Ignore storage error
      }
    };

    resizeCleanupRef.current = cleanup;
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onUp);
    window.addEventListener("blur", onUp);
  };

  // Fixed: proper dependency array for global Ctrl+O keydown listener
  useEffect(() => {
    if (!conversation) return;
    const onGlobalKey = (e: globalThis.KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "o") {
        e.preventDefault();
        void handlePickFiles();
      }
    };
    window.addEventListener("keydown", onGlobalKey);
    return () => window.removeEventListener("keydown", onGlobalKey);
  }, [conversation, handlePickFiles]);

  const handleInsertEmojiAtCursor = useCallback(
    (emoji: string) => {
      if (!conversation) return;
      const el = textareaRef.current;
      if (el) {
        const start = el.selectionStart ?? inputText.length;
        const end = el.selectionEnd ?? inputText.length;
        const next = `${inputText.slice(0, start)}${emoji}${inputText.slice(end)}`;
        setInputText(next);
        persistDraftDebounced(
          conversation.conv_id,
          next,
          replyTo?.msg_id ?? null,
        );
        requestAnimationFrame(() => {
          el.focus();
          const caret = start + emoji.length;
          el.setSelectionRange(caret, caret);
        });
      } else {
        const next = `${inputText}${emoji}`;
        setInputText(next);
        persistDraftDebounced(
          conversation.conv_id,
          next,
          replyTo?.msg_id ?? null,
        );
      }
    },
    [conversation, inputText, persistDraftDebounced, replyTo?.msg_id],
  );

  const handleSendStickerClick = useCallback(
    async (sticker: CustomStickerDto) => {
      if (!conversation || sendingStickerRef.current) return;
      const targetConvId = conversation.conv_id;
      sendingStickerRef.current = true;
      try {
        const ok = await onSendSticker(
          targetConvId,
          sticker,
          replyTo?.msg_id ?? null,
        );
        if (ok && activeConvIdRef.current === targetConvId) {
          setReplyTo(null);
          pendingReplyDraftIdRef.current = null;
          onSaveDraftLocal(targetConvId, inputTextRef.current, null);
        }
      } finally {
        sendingStickerRef.current = false;
      }
    },
    [activeConvIdRef, conversation, onSaveDraftLocal, onSendSticker, replyTo?.msg_id],
  );

  return {
    inputText,
    setInputText,
    inputTextRef,
    replyTo,
    setReplyTo,
    sending,
    composerHeight,
    resizingComposer,
    ackMode,
    setAckMode,
    ackTitle,
    setAckTitle,
    pendingDropItems,
    setPendingDropItems,
    pendingPaste,
    setPendingPaste,
    textareaRef,
    pendingReplyDraftIdRef,
    flushPendingDraft,
    persistDraftDebounced,
    stopTypingNow,
    notifyTypingActivity,
    handleSubmit,
    handleInputKeyDown,
    handlePaste,
    handlePickFiles,
    handlePickFolder,
    handleComposerResizeStart,
    handleInsertEmojiAtCursor,
    handleSendStickerClick,
  };
}
