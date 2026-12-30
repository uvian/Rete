import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ClipboardEvent,
  type KeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  type RefObject,
} from "react";
import { useDropZoneSuspended } from "../../contexts/DropZoneContext";
import {
  extractClipboardImage,
  MAX_PASTE_IMAGE_BYTES,
  useClipboardPasteFiles,
} from "../../hooks/useClipboardPasteFiles";
import { isTauriRuntime, limesApi } from "../../lib/ipc";
import type {
  ConversationDto,
  CustomStickerDto,
  DroppedItemInfoDto,
  GroupDto,
  MessageDto,
  PeerDto,
} from "../../types/limes";
import {
  COMPOSER_HEIGHT_STORAGE_KEY,
  getInitialComposerHeight,
  type PendingPasteImage,
} from "./chatHelpers";
import {
  buildMentionCandidates,
  detectMentionTrigger,
  extractActiveMentions,
  findDeletableMentionTagStart,
  type MentionCandidate,
  type MentionTrigger,
  type TrackedMention,
} from "./mentionHelpers";

export function useChatComposer({
  conversation,
  group,
  peersById,
  selfUserId,
  activeConvIdRef,
  pendingInsertText,
  onConsumePendingInsert,
  pendingMention,
  onConsumePendingMention,
  onSendText,
  onSendBurnText,
  onSendAckNotice,
  onSendSticker,
  onSaveDraftLocal,
  onNotify,
  sendMode,
}: {
  conversation: ConversationDto | null;
  group: GroupDto | null;
  peersById: Map<string, PeerDto>;
  selfUserId: string;
  activeConvIdRef: RefObject<string | null>;
  pendingInsertText: { id: number; text: string } | null;
  onConsumePendingInsert: () => void;
  pendingMention?: { id: number; userId: string; displayName: string } | null;
  onConsumePendingMention?: () => void;
  onSendText: (
    convId: string,
    text: string,
    replyToId: string | null,
    mentions?: string[],
    mentionAll?: boolean,
  ) => Promise<boolean>;
  onSendBurnText: (
    convId: string,
    text: string,
    ttlSecs: number,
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
  const [normalInputText, setNormalInputTextState] = useState("");
  const [burnInputText, setBurnInputText] = useState("");
  const [replyTo, setReplyTo] = useState<MessageDto | null>(null);
  const [sending, setSending] = useState(false);
  const [composerHeight, setComposerHeight] = useState<number>(
    getInitialComposerHeight,
  );
  const [resizingComposer, setResizingComposer] = useState(false);
  const [ackMode, setAckMode] = useState(false);
  const [ackTitle, setAckTitle] = useState("");
  const [burnMode, setBurnModeState] = useState(false);
  const [burnTtlSecs, setBurnTtlSecs] = useState(30);
  const [pendingDropItems, setPendingDropItems] = useState<
    DroppedItemInfoDto[] | null
  >(null);
  const [pendingPaste, setPendingPaste] = useState<PendingPasteImage | null>(
    null,
  );
  const [mentionTrigger, setMentionTrigger] = useState<MentionTrigger | null>(
    null,
  );
  const [mentionActiveIndex, setMentionActiveIndex] = useState(0);

  const dropZoneSuspended = useDropZoneSuspended();
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const burnModeRef = useRef(burnMode);
  burnModeRef.current = burnMode;
  const normalInputTextRef = useRef(normalInputText);
  normalInputTextRef.current = normalInputText;
  const burnInputTextRef = useRef(burnInputText);
  burnInputTextRef.current = burnInputText;
  const inputText = burnMode ? burnInputText : normalInputText;
  const inputTextRef = useRef(inputText);
  inputTextRef.current = inputText;

  const setNormalInputText = useCallback((next: string) => {
    normalInputTextRef.current = next;
    setNormalInputTextState(next);
  }, []);

  const setInputText = useCallback((next: string) => {
    if (burnModeRef.current) {
      burnInputTextRef.current = next;
      setBurnInputText(next);
    } else {
      normalInputTextRef.current = next;
      setNormalInputTextState(next);
    }
  }, []);
  const trackedMentionsRef = useRef<TrackedMention[]>([]);
  const dismissedMentionStartRef = useRef<number | null>(null);
  const justSelectedMentionOnEnterRef = useRef<{
    baseText: string;
    caret: number;
  } | null>(null);
  const draftTimerRef = useRef<number | null>(null);
  const draftSeqByConvRef = useRef<Map<string, number>>(new Map());
  const pendingDraftRef = useRef<{
    convId: string;
    content: string;
    replyId: string | null;
    seq: number;
  } | null>(null);
  const pendingReplyDraftIdRef = useRef<string | null>(null);
  const typingActiveConvRef = useRef<string | null>(null);
  const lastTypingSentAtRef = useRef<number>(0);
  const typingStopTimerRef = useRef<number | null>(null);
  const pickingRef = useRef(false);
  const sendingStickerRef = useRef(false);
  const resizeCleanupRef = useRef<(() => void) | null>(null);

  const bumpDraftSeq = useCallback((convId: string): number => {
    const next = (draftSeqByConvRef.current.get(convId) ?? 0) + 1;
    draftSeqByConvRef.current.set(convId, next);
    return next;
  }, []);

  const flushPendingDraft = useCallback(() => {
    if (draftTimerRef.current !== null) {
      window.clearTimeout(draftTimerRef.current);
      draftTimerRef.current = null;
    }
    const pending = pendingDraftRef.current;
    pendingDraftRef.current = null;
    if (burnModeRef.current || !pending) {
      return;
    }
    if (draftSeqByConvRef.current.get(pending.convId) !== pending.seq) {
      return;
    }
    if (isTauriRuntime()) {
      void limesApi
        .saveDraft(pending.convId, pending.content, pending.replyId)
        .catch((err) => {
          console.warn("Failed to save draft:", err);
        });
    }
  }, []);

  const setBurnMode = useCallback(
    (nextOrUpdater: boolean | ((prev: boolean) => boolean)) => {
      const prev = burnModeRef.current;
      const next =
        typeof nextOrUpdater === "function"
          ? nextOrUpdater(prev)
          : nextOrUpdater;
      if (next === prev) return;
      if (next) {
        // Persist any pending normal draft BEFORE entering burn mode so it is never lost or overwritten.
        flushPendingDraft();
      }
      burnModeRef.current = next;
      burnInputTextRef.current = "";
      setBurnInputText("");
      setBurnModeState(next);
    },
    [flushPendingDraft],
  );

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
      if (burnModeRef.current) return;
      const seq = bumpDraftSeq(convId);
      pendingDraftRef.current = { convId, content, replyId, seq };
      onSaveDraftLocal(convId, content, replyId);
      if (draftTimerRef.current !== null) {
        window.clearTimeout(draftTimerRef.current);
      }
      draftTimerRef.current = window.setTimeout(() => {
        draftTimerRef.current = null;
        if (burnModeRef.current) {
          pendingDraftRef.current = null;
          return;
        }
        const pending = pendingDraftRef.current;
        if (!pending || pending.convId !== convId || pending.seq !== seq) {
          return;
        }
        if (draftSeqByConvRef.current.get(convId) !== seq) {
          pendingDraftRef.current = null;
          return;
        }
        pendingDraftRef.current = null;
        if (isTauriRuntime()) {
          void limesApi.saveDraft(convId, content, replyId).catch((err) => {
            console.warn("Failed to save draft:", err);
          });
        }
      }, 300);
    },
    [bumpDraftSeq, onSaveDraftLocal],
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
    if (!burnModeRef.current) {
      persistDraftDebounced(conversation.conv_id, next, replyTo?.msg_id ?? null);
    }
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
    setInputText,
  ]);

  const isGroupChat = conversation?.conv_type === "group" && group !== null;
  const mentionCandidates = useMemo(
    () =>
      isGroupChat && mentionTrigger
        ? buildMentionCandidates(
            group,
            peersById,
            selfUserId,
            mentionTrigger.query,
          )
        : [],
    [isGroupChat, group, peersById, selfUserId, mentionTrigger],
  );
  const mentionOpen = isGroupChat && mentionTrigger !== null;

  useEffect(() => {
    setMentionActiveIndex((cur) => {
      if (mentionCandidates.length === 0) return 0;
      return Math.min(cur, mentionCandidates.length - 1);
    });
  }, [mentionCandidates.length]);

  const resetMentionState = useCallback(() => {
    trackedMentionsRef.current = [];
    dismissedMentionStartRef.current = null;
    setMentionTrigger(null);
    setMentionActiveIndex(0);
  }, []);

  const dismissMentionPopover = useCallback(() => {
    if (mentionTrigger) {
      dismissedMentionStartRef.current = mentionTrigger.start;
    }
    setMentionTrigger(null);
    setMentionActiveIndex(0);
  }, [mentionTrigger]);

  const updateMentionFromCaret = useCallback(
    (text: string, caret: number | null | undefined) => {
      if (!isGroupChat) {
        if (mentionTrigger) setMentionTrigger(null);
        return;
      }
      const resolvedCaret = caret ?? text.length;
      const next = detectMentionTrigger(text, resolvedCaret);
      if (!next) {
        dismissedMentionStartRef.current = null;
        setMentionTrigger(null);
        setMentionActiveIndex(0);
        return;
      }
      if (dismissedMentionStartRef.current === next.start) {
        setMentionTrigger(null);
        return;
      }
      dismissedMentionStartRef.current = null;
      setMentionTrigger((prev) => {
        if (!prev || prev.start !== next.start || prev.query !== next.query) {
          setMentionActiveIndex(0);
        }
        return next;
      });
    },
    [isGroupChat, mentionTrigger],
  );

  const trackMentionEntry = useCallback(
    (userId: string, displayName: string) => {
      const cleanName = displayName.trim();
      if (!userId || !cleanName || userId === selfUserId) return;
      const existing = trackedMentionsRef.current;
      if (
        !existing.some(
          (e) => e.userId === userId && e.displayName === cleanName,
        )
      ) {
        trackedMentionsRef.current = [
          ...existing,
          { userId, displayName: cleanName },
        ];
      }
    },
    [selfUserId],
  );

  const selectMentionCandidate = useCallback(
    (candidate: MentionCandidate, viaEnter = false) => {
      if (!conversation || !mentionTrigger) return;
      const cur = inputTextRef.current;
      const tag =
        candidate.kind === "all"
          ? "@所有人 "
          : `@${candidate.displayName} `;
      if (candidate.kind === "member") {
        trackMentionEntry(candidate.userId, candidate.displayName);
      }
      const afterRaw = cur.slice(mentionTrigger.end);
      const after = afterRaw.startsWith(" ") ? afterRaw.slice(1) : afterRaw;
      const next = `${cur.slice(0, mentionTrigger.start)}${tag}${after}`;
      const nextCaret = mentionTrigger.start + tag.length;
      justSelectedMentionOnEnterRef.current = viaEnter
        ? { baseText: next, caret: nextCaret }
        : null;
      dismissedMentionStartRef.current = null;
      setMentionTrigger(null);
      setMentionActiveIndex(0);
      setInputText(next);
      persistDraftDebounced(conversation.conv_id, next, replyTo?.msg_id ?? null);
      notifyTypingActivity(conversation.conv_id, next);
      requestAnimationFrame(() => {
        const el = textareaRef.current;
        if (el) {
          el.focus();
          el.setSelectionRange(nextCaret, nextCaret);
        }
      });
    },
    [
      conversation,
      mentionTrigger,
      notifyTypingActivity,
      persistDraftDebounced,
      replyTo?.msg_id,
      trackMentionEntry,
    ],
  );

  const insertMentionMember = useCallback(
    (userId: string, displayName: string) => {
      if (!conversation || conversation.conv_type !== "group") return;
      const cleanName = displayName.trim();
      if (!cleanName || userId === selfUserId) return;
      trackMentionEntry(userId, cleanName);
      const el = textareaRef.current;
      const cur = inputTextRef.current;
      const start = el?.selectionStart ?? cur.length;
      const end = el?.selectionEnd ?? cur.length;
      const prevChar = start > 0 ? cur[start - 1] : "";
      const needsLeadingSpace =
        Boolean(prevChar) &&
        prevChar !== "_" &&
        !/[\s\p{P}]/u.test(prevChar);
      const afterRaw = cur.slice(end);
      const after = afterRaw.startsWith(" ") ? afterRaw.slice(1) : afterRaw;
      const insert = `${needsLeadingSpace ? " " : ""}@${cleanName} `;
      const next = `${cur.slice(0, start)}${insert}${after}`;
      const nextCaret = start + insert.length;
      dismissedMentionStartRef.current = null;
      setMentionTrigger(null);
      setMentionActiveIndex(0);
      setInputText(next);
      persistDraftDebounced(conversation.conv_id, next, replyTo?.msg_id ?? null);
      notifyTypingActivity(conversation.conv_id, next);
      requestAnimationFrame(() => {
        const target = textareaRef.current;
        if (target) {
          target.focus();
          target.setSelectionRange(nextCaret, nextCaret);
        }
      });
    },
    [
      conversation,
      notifyTypingActivity,
      persistDraftDebounced,
      replyTo?.msg_id,
      selfUserId,
      trackMentionEntry,
    ],
  );

  // Insert `@成员 ` pushed from external group surfaces (e.g. GroupManageModal member list)
  useEffect(() => {
    if (!pendingMention || !conversation) return;
    if (conversation.conv_type !== "group") {
      onConsumePendingMention?.();
      return;
    }
    const { userId, displayName } = pendingMention;
    onConsumePendingMention?.();
    insertMentionMember(userId, displayName);
  }, [
    pendingMention,
    conversation,
    onConsumePendingMention,
    insertMentionMember,
  ]);

  const handleSubmit = async () => {
    if (!conversation) return;
    const targetConvId = conversation.conv_id;
    const isBurnSubmit = burnModeRef.current && conversation.conv_type === "dm";
    const rawDraft = isBurnSubmit
      ? burnInputTextRef.current
      : normalInputTextRef.current;
    const trimmed = rawDraft.trim();
    if (!trimmed || sending) return;
    setSending(true);

    if (isBurnSubmit) {
      let ok = false;
      try {
        ok = await onSendBurnText(targetConvId, trimmed, burnTtlSecs, null);
        if (ok && activeConvIdRef.current === targetConvId) {
          stopTypingNow();
          // Keep the conversation's normal draft and reply target completely intact.
          burnInputTextRef.current = "";
          setBurnInputText("");
          requestAnimationFrame(() => textareaRef.current?.focus());
        }
      } catch {
        // Caller already notified the user; keep burn draft intact.
      } finally {
        setSending(false);
      }
      return;
    }

    // Normal text / ack notice submission:
    // 1. Cancel any pending 300ms draft debounce timer so it cannot persist mid-send.
    if (draftTimerRef.current !== null) {
      window.clearTimeout(draftTimerRef.current);
      draftTimerRef.current = null;
    }
    pendingDraftRef.current = null;

    // 2. Bump per-conversation draft version so late results detect newer user input.
    const submitSeq = bumpDraftSeq(targetConvId);

    // 3. Snapshot draft, reply, mentions, and ack state before optimistic clear.
    const replySnapshot = replyTo;
    const replyIdSnapshot = replySnapshot?.msg_id ?? null;
    const trackedMentionsSnapshot = trackedMentionsRef.current;
    const ackModeSnapshot = ackMode;
    const ackTitleSnapshot = ackTitle;
    const { mentions, mentionAll } =
      !ackModeSnapshot && conversation.conv_type === "group"
        ? extractActiveMentions(trimmed, trackedMentionsSnapshot, selfUserId)
        : { mentions: [], mentionAll: false };

    // 4. Optimistically clear composer, reply, mentions, ack state, local draft, and typing indicator.
    pendingReplyDraftIdRef.current = null;
    resetMentionState();
    setNormalInputText("");
    setReplyTo(null);
    if (ackModeSnapshot) {
      setAckMode(false);
      setAckTitle("");
    }
    onSaveDraftLocal(targetConvId, "", null);
    stopTypingNow();

    const restoreSubmittedDraft = () => {
      if (draftSeqByConvRef.current.get(targetConvId) !== submitSeq) return;
      onSaveDraftLocal(targetConvId, rawDraft, replyIdSnapshot);
      if (isTauriRuntime()) {
        void limesApi
          .saveDraft(targetConvId, rawDraft, replyIdSnapshot)
          .catch((err) => {
            console.warn("Failed to restore draft after send failure:", err);
          });
      }
      if (activeConvIdRef.current === targetConvId) {
        trackedMentionsRef.current = trackedMentionsSnapshot;
        setNormalInputText(rawDraft);
        setReplyTo(replySnapshot);
        if (ackModeSnapshot) {
          setAckMode(true);
          setAckTitle(ackTitleSnapshot);
        }
        requestAnimationFrame(() => textareaRef.current?.focus());
      }
    };

    try {
      let ok = false;
      if (ackModeSnapshot) {
        await onSendAckNotice(
          targetConvId,
          ackTitleSnapshot.trim(),
          trimmed,
          replyIdSnapshot,
        );
        ok = true;
      } else {
        ok = await onSendText(
          targetConvId,
          trimmed,
          replyIdSnapshot,
          mentions,
          mentionAll,
        );
      }

      if (ok) {
        if (draftSeqByConvRef.current.get(targetConvId) === submitSeq) {
          // Ensure local draft stays cleared even after switching conversations, and
          // issue deleteDraft to overwrite any pre-submit saveDraft IPC still in flight.
          onSaveDraftLocal(targetConvId, "", null);
          if (isTauriRuntime()) {
            void limesApi.deleteDraft(targetConvId).catch(() => {
              // Best-effort cleanup; backend send command already clears the draft.
            });
          }
        }
        if (activeConvIdRef.current === targetConvId) {
          requestAnimationFrame(() => textareaRef.current?.focus());
        }
      } else {
        restoreSubmittedDraft();
      }
    } catch {
      // Caller already notified the user; restore draft & reply only if untouched since submit.
      restoreSubmittedDraft();
    } finally {
      setSending(false);
    }
  };

  const sanitizeLeakedEnterNewline = useCallback(
    (next: string, caret: number | null | undefined): { text: string; caret: number | null | undefined } => {
      const guard = justSelectedMentionOnEnterRef.current;
      if (!guard) return { text: next, caret };
      justSelectedMentionOnEnterRef.current = null;
      const expectedWithNewline = `${guard.baseText.slice(0, guard.caret)}\n${guard.baseText.slice(guard.caret)}`;
      const expectedWithTrailingNewline = `${guard.baseText}\n`;
      if (next === expectedWithNewline || next === expectedWithTrailingNewline) {
        requestAnimationFrame(() => {
          textareaRef.current?.setSelectionRange(guard.caret, guard.caret);
        });
        return { text: guard.baseText, caret: guard.caret };
      }
      return { text: next, caret };
    },
    [],
  );

  const handleInputKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.nativeEvent.isComposing || e.keyCode === 229) return;
    // Any fresh keydown means a subsequent newline is genuine user input (e.g. Shift+Enter).
    justSelectedMentionOnEnterRef.current = null;
    if (mentionOpen) {
      if (e.key === "Escape") {
        e.preventDefault();
        dismissMentionPopover();
        return;
      }
      if (mentionCandidates.length > 0) {
        if (e.key === "ArrowDown") {
          e.preventDefault();
          setMentionActiveIndex((i) => (i + 1) % mentionCandidates.length);
          return;
        }
        if (e.key === "ArrowUp") {
          e.preventDefault();
          setMentionActiveIndex(
            (i) => (i - 1 + mentionCandidates.length) % mentionCandidates.length,
          );
          return;
        }
        if (e.key === "Enter" || e.key === "Tab") {
          e.preventDefault();
          e.stopPropagation();
          const chosen =
            mentionCandidates[mentionActiveIndex] ?? mentionCandidates[0];
          if (chosen) selectMentionCandidate(chosen, e.key === "Enter");
          return;
        }
      }
    }
    if (e.key === "Backspace" && isGroupChat && conversation) {
      const el = e.currentTarget;
      const selStart = el.selectionStart ?? 0;
      const selEnd = el.selectionEnd ?? 0;
      if (selStart === selEnd && selStart > 0) {
        const tagStart = findDeletableMentionTagStart(
          inputText,
          selStart,
          trackedMentionsRef.current,
        );
        if (tagStart !== null) {
          e.preventDefault();
          const next = `${inputText.slice(0, tagStart)}${inputText.slice(selStart)}`;
          setInputText(next);
          setMentionTrigger(null);
          persistDraftDebounced(
            conversation.conv_id,
            next,
            replyTo?.msg_id ?? null,
          );
          notifyTypingActivity(conversation.conv_id, next);
          requestAnimationFrame(() => {
            const target = textareaRef.current;
            if (target) {
              target.setSelectionRange(tagStart, tagStart);
            }
          });
          return;
        }
      }
    }
    if (e.key === "Escape") {
      if (burnMode) {
        e.preventDefault();
        setBurnMode(false);
        return;
      }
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

  const openPasteImagePreview = useCallback(
    async (blob: File, fileName: string, targetConvId: string) => {
      if (blob.size > MAX_PASTE_IMAGE_BYTES) {
        onNotify("剪贴板图片超过 20 MB，请保存后通过发送文件传输", "error");
        return;
      }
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
    },
    [activeConvIdRef, onNotify],
  );

  const inspectAndOpenDropPaths = useCallback(
    async (paths: string[], targetConvId: string) => {
      if (paths.length === 0) return;
      try {
        const inspected = await limesApi.inspectDroppedPaths(paths);
        if (inspected.length > 0 && activeConvIdRef.current === targetConvId) {
          setPendingDropItems(inspected);
        }
      } catch (err) {
        if (activeConvIdRef.current === targetConvId) {
          onNotify(`读取剪贴板文件信息失败：${String(err)}`, "error");
        }
      }
    },
    [activeConvIdRef, onNotify],
  );

  const handlePaste = async (e: ClipboardEvent<HTMLTextAreaElement>) => {
    if (!conversation) return;
    const targetConvId = conversation.conv_id;
    const image = extractClipboardImage(e.clipboardData);
    const plainText = e.clipboardData?.getData("text/plain") ?? "";

    // Keep native plain-text paste untouched, and prefer text when clipboard contains both
    // text and image (e.g. Excel / Word / web rich text copies).
    if (plainText.length > 0) return;

    // Synchronously prevent default when clipboard carries image data without text.
    if (image) {
      e.preventDefault();
    }

    if (isTauriRuntime()) {
      try {
        const paths = await limesApi.readClipboardFilePaths();
        if (activeConvIdRef.current !== targetConvId) return;
        if (paths.length > 0) {
          await inspectAndOpenDropPaths(paths, targetConvId);
          return;
        }
      } catch (err) {
        if (!image && activeConvIdRef.current === targetConvId) {
          onNotify(`读取剪贴板文件失败：${String(err)}`, "error");
          return;
        }
      }
    }

    if (image && activeConvIdRef.current === targetConvId) {
      await openPasteImagePreview(image.blob, image.fileName, targetConvId);
    }
  };

  useClipboardPasteFiles({
    enabled:
      Boolean(conversation) &&
      !dropZoneSuspended &&
      !pendingPaste &&
      !pendingDropItems,
    ignoreOpenModals: true,
    preferFilePathsFirst: true,
    allowedEditableElement: textareaRef,
    onPasteImage: async (image) => {
      if (!conversation) return;
      await openPasteImagePreview(
        image.blob,
        image.fileName,
        conversation.conv_id,
      );
    },
    onPastePaths: async (paths) => {
      if (!conversation) return;
      await inspectAndOpenDropPaths(paths, conversation.conv_id);
    },
  });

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
        if (!burnModeRef.current) {
          persistDraftDebounced(
            conversation.conv_id,
            next,
            replyTo?.msg_id ?? null,
          );
        }
        requestAnimationFrame(() => {
          el.focus();
          const caret = start + emoji.length;
          el.setSelectionRange(caret, caret);
        });
      } else {
        const next = `${inputText}${emoji}`;
        setInputText(next);
        if (!burnModeRef.current) {
          persistDraftDebounced(
            conversation.conv_id,
            next,
            replyTo?.msg_id ?? null,
          );
        }
      }
    },
    [conversation, inputText, persistDraftDebounced, replyTo?.msg_id, setInputText],
  );

  const handleSendStickerClick = useCallback(
    async (sticker: CustomStickerDto) => {
      if (!conversation || sendingStickerRef.current) return;
      if (burnModeRef.current) {
        onNotify("阅后即焚模式仅支持文字和图片，请关闭后再发送", "error");
        return;
      }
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
          onSaveDraftLocal(targetConvId, normalInputTextRef.current, null);
        }
      } finally {
        sendingStickerRef.current = false;
      }
    },
    [
      activeConvIdRef,
      conversation,
      onNotify,
      onSaveDraftLocal,
      onSendSticker,
      replyTo?.msg_id,
    ],
  );

  return {
    inputText,
    setInputText,
    setNormalInputText,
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
    burnMode,
    setBurnMode,
    burnTtlSecs,
    setBurnTtlSecs,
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
    mentionOpen,
    mentionCandidates,
    mentionActiveIndex,
    setMentionActiveIndex,
    updateMentionFromCaret,
    selectMentionCandidate,
    insertMentionMember,
    resetMentionState,
    sanitizeLeakedEnterNewline,
  };
}
