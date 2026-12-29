import {
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
  type RefObject,
} from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { ArrowDown, AtSign, UploadCloud } from "lucide-react";
import { getWallpaperPresetStyle } from "../lib/appearance";
import {
  formatDateDivider,
  isImageName,
  localDayKey,
  peerLabel,
} from "../lib/format";
import { getCachedThumbnail } from "../lib/imageThumbCache";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import type {
  MessageDto,
  ReplyPreviewDto,
  TransferDto,
} from "../types/limes";
import type { LightboxImageItem } from "./ImageLightbox";
import type { OcrTargetRequest } from "./OcrResultModal";
import {
  buildMessageContextMenuGroups,
  type MessageContextMenuState,
} from "./chat/buildMessageContextMenu";
import { ChatComposer } from "./chat/ChatComposer";
import { ChatHeader } from "./chat/ChatHeader";
import {
  buildReplyPreviewFromMessage,
  estimateStreamItemSize,
  GROUP_MERGE_WINDOW_MS,
  hasUsableLocalTransferPath,
  type StreamItem,
} from "./chat/chatHelpers";
import { ChatMessageRow } from "./chat/ChatMessageRow";
import { ChatMainModals, ChatSidePopovers } from "./chat/ChatOverlays";
import type { ChatPaneProps } from "./chat/chatTypes";
import {
  ChatActiveWallpaperLayer,
  ChatIdleView,
} from "./chat/ChatWallpaperLayer";
import {
  USER_PROFILE_POPOVER_CLASS,
  UserProfilePopoverCard,
} from "./chat/UserProfilePopoverCard";
import { AnchoredPopover } from "./ui/AnchoredPopover";
import { ContextMenu } from "./ui/ContextMenu";
import { useChatComposer } from "./chat/useChatComposer";
import { useChatDragDrop } from "./chat/useChatDragDrop";
import { useChatWallpaper } from "./chat/useChatWallpaper";

export type { ChatPaneProps };

export const ChatPane = memo(function ChatPane({
  conversation,
  peer,
  peersById,
  group,
  selfProfile = null,
  selfUserId,
  selfDisplayName = "",
  selfDepartment = "",
  selfAvatarHash,
  onPreviewAvatar,
  messages,
  draft,
  liveProgress,
  offlineNoticeOverride,
  typingUsers = [],
  sendMode,
  isDark,
  fontSize,
  fontFamily,
  globalWallpaper,
  convWallpaperOverride,
  wallpaperOpacity,
  wallpaperBlur,
  wallpaperDarkDim,
  emptyStateQuote = "",
  onUpdateConvWallpaper,
  hasMoreOlder,
  loadingOlder,
  onLoadOlderMessages,
  showBackButton = false,
  onBack,
  onSendText,
  onSendBurnText,
  onSendBurnImages,
  onSendBurnPastedImage,
  onRevealBurn,
  onSendAckNotice,
  onSendPollCard,
  onConfirmAck,
  onVotePoll,
  onSubmitJielong,
  onClosePoll,
  onSendRaffleCard,
  onJoinSignupRaffle,
  onFinalizeSignupRaffle,
  onDrawBlindBoxLot,
  onRevealBlindBoxRaffle,
  quickPhrases,
  onUseQuickPhrase,
  onOpenManagePhrases,
  pendingInsertText,
  onConsumePendingInsert,
  pendingMention,
  onConsumePendingMention,
  onSendFiles,
  onSendPastedImage,
  customStickers,
  uploadingSticker = false,
  onSendSticker,
  onUploadSticker,
  onDeleteSticker,
  onReorderStickers,
  onSaveMessageAsSticker,
  onToggleReaction,
  onRetryMessage,
  onRecallMessage,
  onDeleteMessage,
  onOpenForward,
  onOpenGroupReadStatus,
  onOpenGroupManage,
  onOpenChatSearch,
  jumpTargetMsgId = null,
  isHistoryWindow = false,
  onConsumeJumpTarget,
  onJumpToMessageAround,
  onReturnToLatest,
  onAcceptTransfer,
  onRejectTransfer,
  onCancelTransfer,
  promptedTransferIds,
  dismissedTransferIds,
  onRevealFile,
  onOpenFile,
  onSaveDraftLocal,
  onStartScreenshot,
  onNotify,
}: ChatPaneProps) {
  const [highlightedMsgId, setHighlightedMsgId] = useState<string | null>(null);
  const [announcementExpanded, setAnnouncementExpanded] = useState(false);
  const [nudgePopoverOpen, setNudgePopoverOpen] = useState(false);
  const [nudgeText, setNudgeText] = useState("");
  const [nudgeBusy, setNudgeBusy] = useState(false);
  const [peerPopoverOpen, setPeerPopoverOpen] = useState(false);
  const [wallpaperPopoverOpen, setWallpaperPopoverOpen] = useState(false);
  const [unreadBelowCount, setUnreadBelowCount] = useState(0);
  const [showScrollBottomBtn, setShowScrollBottomBtn] = useState(false);
  const [msgContextMenu, setMsgContextMenu] =
    useState<MessageContextMenuState | null>(null);
  const [avatarContextMenu, setAvatarContextMenu] = useState<{
    userId: string;
    displayName: string;
    x: number;
    y: number;
  } | null>(null);
  const [msgAvatarPopover, setMsgAvatarPopover] = useState<{
    anchorEl: HTMLElement;
    senderUid: string;
    senderName: string;
    isSelf: boolean;
  } | null>(null);
  const msgAvatarAnchorRef = useMemo<RefObject<HTMLElement | null>>(
    () => ({ current: msgAvatarPopover?.anchorEl ?? null }),
    [msgAvatarPopover?.anchorEl],
  );
  const [contextReactionExpanded, setContextReactionExpanded] = useState(false);
  const [emojiPickerOpen, setEmojiPickerOpen] = useState(false);
  const [phrasePopoverOpen, setPhrasePopoverOpen] = useState(false);
  const [createPollOpen, setCreatePollOpen] = useState(false);
  const [createRaffleOpen, setCreateRaffleOpen] = useState(false);
  const [floatingReaction, setFloatingReaction] = useState<{
    msgId: string;
    rect: { left: number; top: number; right: number; bottom: number };
  } | null>(null);
  const [ocrTarget, setOcrTarget] = useState<OcrTargetRequest | null>(null);
  const [lightboxIndex, setLightboxIndex] = useState<number | null>(null);
  const [lightboxBurnMsgId, setLightboxBurnMsgId] = useState<string | null>(null);
  const [busyTransferIds, setBusyTransferIds] = useState<Set<string>>(
    () => new Set(),
  );

  const scrollParentRef = useRef<HTMLDivElement>(null);
  const messagesRef = useRef(messages);
  messagesRef.current = messages;
  const peerAvatarBtnRef = useRef<HTMLButtonElement>(null);
  const wallpaperBtnRef = useRef<HTMLButtonElement>(null);
  const nudgeBtnRef = useRef<HTMLButtonElement>(null);
  const emojiBtnRef = useRef<HTMLButtonElement>(null);
  const phraseBtnRef = useRef<HTMLButtonElement>(null);
  const activeConvIdRef = useRef<string | null>(null);
  const isNearBottomRef = useRef(true);
  const highlightTimerRef = useRef<number | null>(null);
  const innerMeasureRafRef = useRef<number | null>(null);
  const scrollBottomRafRef = useRef<number | null>(null);
  const scrollBottomRaf2Ref = useRef<number | null>(null);
  const jumpRafRef = useRef<number | null>(null);
  const inFlightReactionsRef = useRef<Set<string>>(new Set());
  const inFlightRetriesRef = useRef<Set<string>>(new Set());
  const prependAnchorRef = useRef<{
    scrollHeight: number;
    scrollTop: number;
    firstMsgId: string | null;
  } | null>(null);

  const composer = useChatComposer({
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
  });

  const {
    inputText,
    setInputText,
    setNormalInputText,
    inputTextRef,
    replyTo,
    setReplyTo,
    setAckMode,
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
    handlePickFiles,
    handlePickFolder,
    handleInsertEmojiAtCursor,
    handleSendStickerClick,
    insertMentionMember,
    resetMentionState,
    updateMentionFromCaret,
  } = composer;

  const {
    effectiveWallpaper,
    wallpaperBusy,
    wallpaperDataCache,
    failedWallpapers,
    handlePickConvWallpaperImage,
  } = useChatWallpaper({
    conversation,
    globalWallpaper,
    convWallpaperOverride,
    onUpdateConvWallpaper,
    onNotify,
  });

  const { isDragging, setIsDragging } = useChatDragDrop({
    convId: conversation?.conv_id ?? null,
    disabled: Boolean(pendingDropItems || pendingPaste),
    onDropItems: setPendingDropItems,
    onNotify,
  });

  // Keep native screenshot "Send to current chat" aware of active single-chat burn mode.
  useEffect(() => {
    if (!isTauriRuntime()) return;
    const convId = conversation?.conv_id ?? null;
    if (burnMode && convId?.startsWith("dm:")) {
      void limesApi.setActiveBurnMode(convId, burnTtlSecs).catch(() => {});
    } else {
      void limesApi.setActiveBurnMode(null, null).catch(() => {});
    }
    return () => {
      void limesApi.setActiveBurnMode(null, null).catch(() => {});
    };
  }, [burnMode, burnTtlSecs, conversation?.conv_id]);

  useEffect(() => {
    return () => {
      if (highlightTimerRef.current !== null) {
        window.clearTimeout(highlightTimerRef.current);
      }
      if (innerMeasureRafRef.current !== null) {
        cancelAnimationFrame(innerMeasureRafRef.current);
      }
      if (scrollBottomRafRef.current !== null) {
        cancelAnimationFrame(scrollBottomRafRef.current);
      }
      if (scrollBottomRaf2Ref.current !== null) {
        cancelAnimationFrame(scrollBottomRaf2Ref.current);
      }
      if (jumpRafRef.current !== null) {
        cancelAnimationFrame(jumpRafRef.current);
      }
    };
  }, []);

  const messagesById = useMemo(() => {
    const map = new Map<string, MessageDto>();
    for (const m of messages) map.set(m.msg_id, m);
    return map;
  }, [messages]);

  // Flatten messages into date dividers + 2-minute grouped consecutive message rows
  const streamItems = useMemo<StreamItem[]>(() => {
    const items: StreamItem[] = [];
    let lastDayKey: string | null = null;
    let prevMsg: MessageDto | null = null;

    for (let i = 0; i < messages.length; i += 1) {
      const m = messages[i];
      const nextMsg = i + 1 < messages.length ? messages[i + 1] : null;
      const dayKey = localDayKey(m.created_at);
      if (dayKey !== lastDayKey) {
        items.push({
          kind: "date",
          key: `date:${conversation?.conv_id ?? "none"}:${dayKey}`,
          label: formatDateDivider(m.created_at),
        });
      }

      const isSpecial = m.status === "recalled" || m.msg_type === "system";
      const prevWasSpecial =
        prevMsg !== null &&
        (prevMsg.status === "recalled" || prevMsg.msg_type === "system");
      const delta = prevMsg ? m.created_at - prevMsg.created_at : Infinity;
      const groupedWithPrev =
        !isSpecial &&
        !prevWasSpecial &&
        prevMsg !== null &&
        dayKey === lastDayKey &&
        prevMsg.sender_uid === m.sender_uid &&
        delta >= 0 &&
        delta <= GROUP_MERGE_WINDOW_MS;

      const nextIsSpecial =
        nextMsg !== null &&
        (nextMsg.status === "recalled" || nextMsg.msg_type === "system");
      const nextDayKey = nextMsg ? localDayKey(nextMsg.created_at) : null;
      const nextDelta = nextMsg ? nextMsg.created_at - m.created_at : Infinity;
      const groupedWithNext =
        !isSpecial &&
        !nextIsSpecial &&
        nextMsg !== null &&
        nextDayKey === dayKey &&
        nextMsg.sender_uid === m.sender_uid &&
        nextDelta >= 0 &&
        nextDelta <= GROUP_MERGE_WINDOW_MS;

      items.push({
        kind: "message",
        key: m.msg_id,
        msg: m,
        groupedWithPrev,
        groupedWithNext,
      });

      lastDayKey = dayKey;
      prevMsg = m;
    }

    return items;
  }, [messages, conversation?.conv_id]);

  const latestAnnouncementMsg = useMemo(() => {
    if (!group || !group.announcement) return null;
    for (let i = messages.length - 1; i >= 0; i -= 1) {
      if (
        messages[i].msg_type === "system" &&
        messages[i].content.startsWith("[群公告]")
      ) {
        return messages[i];
      }
    }
    return null;
  }, [group, messages]);

  useEffect(() => {
    const convId = conversation?.conv_id ?? null;
    if (activeConvIdRef.current !== convId) {
      flushPendingDraft();
      stopTypingNow();
      resetMentionState();
      activeConvIdRef.current = convId;
      setBurnMode(false);
      setNormalInputText(draft?.content ?? "");
      if (draft?.reply_to_id) {
        const hit = messagesById.get(draft.reply_to_id) ?? null;
        setReplyTo(hit);
        pendingReplyDraftIdRef.current = hit ? null : draft.reply_to_id;
      } else {
        setReplyTo(null);
        pendingReplyDraftIdRef.current = null;
      }
      setAnnouncementExpanded(false);
      setHighlightedMsgId(null);
      setNudgePopoverOpen(false);
      setNudgeText("");
      setPeerPopoverOpen(false);
      setWallpaperPopoverOpen(false);
      setMsgContextMenu(null);
      setAvatarContextMenu(null);
      setMsgAvatarPopover(null);
      setContextReactionExpanded(false);
      setEmojiPickerOpen(false);
      setPhrasePopoverOpen(false);
      setAckMode(false);
      setAckTitle("");
      setBurnMode(false);
      setCreatePollOpen(false);
      setCreateRaffleOpen(false);
      setIsDragging(false);
      setPendingDropItems(null);
      setPendingPaste(null);
      setOcrTarget(null);
      setLightboxIndex(null);
      setLightboxBurnMsgId(null);
      setFloatingReaction(null);
      setUnreadBelowCount(0);
      setShowScrollBottomBtn(false);
      isNearBottomRef.current = true;
      prependAnchorRef.current = null;
    } else if (pendingReplyDraftIdRef.current) {
      const hit = messagesById.get(pendingReplyDraftIdRef.current);
      if (hit) {
        pendingReplyDraftIdRef.current = null;
        setReplyTo(hit);
      }
    }
  }, [
    conversation?.conv_id,
    draft?.content,
    draft?.reply_to_id,
    messagesById,
    flushPendingDraft,
    stopTypingNow,
    resetMentionState,
    setInputText,
    setNormalInputText,
    setReplyTo,
    pendingReplyDraftIdRef,
    setAckMode,
    setAckTitle,
    setBurnMode,
    setIsDragging,
    setPendingDropItems,
    setPendingPaste,
  ]);

  const conversationImages = useMemo<LightboxImageItem[]>(() => {
    const list: LightboxImageItem[] = [];
    for (const m of messages) {
      if (m.status === "recalled" || m.burn_card) continue;
      if (m.sticker) {
        list.push({
          id: `sticker:${m.msg_id}`,
          fileName: m.sticker.name || "图片表情",
          localPath: m.sticker.local_path ?? "",
          casHash: m.sticker.cas_hash,
        });
      }
      for (const ft of m.transfers) {
        if (
          hasUsableLocalTransferPath(ft) &&
          (ft.is_image || m.msg_type === "image" || isImageName(ft.file_name))
        ) {
          list.push({
            id: ft.transfer_id,
            fileName: ft.file_name,
            localPath: ft.local_path,
            src: getCachedThumbnail(ft.local_path, 480) ?? undefined,
          });
        }
      }
    }
    return list;
  }, [messages]);

  const activeBurnLightboxItem = useMemo<LightboxImageItem | null>(() => {
    if (!lightboxBurnMsgId) return null;
    const msg = messagesById.get(lightboxBurnMsgId);
    const burn = msg?.burn_card;
    if (!msg || !burn || msg.status === "recalled" || !burn.is_image || burn.burned) {
      return null;
    }
    const isSelfMsg = msg.sender_uid === selfUserId;
    if (!isSelfMsg && burn.revealed_at_ms === null) {
      return null;
    }
    if (burn.expires_at_ms !== null && burn.expires_at_ms <= Date.now()) {
      return null;
    }
    return {
      id: `burn:${msg.msg_id}`,
      fileName: "阅后即焚图片",
      localPath: "",
      burnMsgId: msg.msg_id,
      expiresAtMs: burn.expires_at_ms,
    };
  }, [lightboxBurnMsgId, messagesById, selfUserId]);

  // Force-close isolated burn lightbox the instant the image expires, is recalled, or is destroyed.
  useEffect(() => {
    if (!lightboxBurnMsgId) return;
    if (!activeBurnLightboxItem) {
      setLightboxBurnMsgId(null);
      return;
    }
    const exp = activeBurnLightboxItem.expiresAtMs;
    if (exp !== null && exp !== undefined) {
      const rem = exp - Date.now();
      if (rem <= 0) {
        setLightboxBurnMsgId(null);
        return;
      }
      const timer = window.setTimeout(() => {
        setLightboxBurnMsgId(null);
      }, rem);
      return () => window.clearTimeout(timer);
    }
  }, [lightboxBurnMsgId, activeBurnLightboxItem]);

  const virtualizer = useVirtualizer({
    count: streamItems.length,
    getScrollElement: () => scrollParentRef.current,
    estimateSize: (index) => estimateStreamItemSize(streamItems[index]),
    measureElement: (el, entry) => {
      if (entry?.borderBoxSize?.[0]) {
        return Math.ceil(entry.borderBoxSize[0].blockSize);
      }
      return Math.ceil(el.getBoundingClientRect().height);
    },
    overscan: 10,
    getItemKey: (index) => streamItems[index]?.key ?? index,
  });

  virtualizer.shouldAdjustScrollPositionOnItemSizeChange = (
    item,
    delta,
    instance,
  ) => {
    if (delta === 0) return false;
    if (isNearBottomRef.current && !prependAnchorRef.current) return false;
    const scrollOffset = instance.scrollOffset ?? 0;
    return item.start < scrollOffset;
  };

  const handleMediaLoaded = useCallback(
    (msgId: string) => {
      const targetConvId = activeConvIdRef.current;
      requestAnimationFrame(() => {
        if (activeConvIdRef.current !== targetConvId) return;
        const container = scrollParentRef.current;
        if (!container) return;
        const node = Array.from(
          container.querySelectorAll<HTMLElement>("[data-msg-id]"),
        ).find((el) => el.getAttribute("data-msg-id") === msgId);
        if (node) {
          const idx = Number(node.getAttribute("data-index"));
          const h = Math.ceil(node.getBoundingClientRect().height);
          if (Number.isInteger(idx) && idx >= 0 && h > 0) {
            virtualizer.resizeItem(idx, h);
          }
        }
        requestAnimationFrame(() => {
          if (activeConvIdRef.current !== targetConvId) return;
          const el = scrollParentRef.current;
          if (
            el &&
            isNearBottomRef.current &&
            !prependAnchorRef.current &&
            !isHistoryWindow
          ) {
            el.scrollTop = el.scrollHeight;
          }
        });
      });
    },
    [virtualizer, isHistoryWindow],
  );

  const remeasureVisibleRows = useCallback(() => {
    const syncMounted = () => {
      const container = scrollParentRef.current;
      if (!container) return;
      const nodes = container.querySelectorAll<HTMLElement>("[data-index]");
      nodes.forEach((node) => {
        const idx = Number(node.getAttribute("data-index"));
        if (!Number.isInteger(idx) || idx < 0) return;
        const h = Math.ceil(node.getBoundingClientRect().height);
        if (h > 0) {
          virtualizer.resizeItem(idx, h);
        }
      });
    };
    syncMounted();
    if (innerMeasureRafRef.current !== null) {
      cancelAnimationFrame(innerMeasureRafRef.current);
    }
    innerMeasureRafRef.current = requestAnimationFrame(() => {
      innerMeasureRafRef.current = null;
      syncMounted();
    });
  }, [virtualizer]);

  // Automatically re-measure virtualized row heights when the container's outer layout width
  // changes (using border-box/offsetWidth so vertical scrollbar appearance never triggers a
  // width-change oscillation loop).
  useEffect(() => {
    const el = scrollParentRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    let lastWidth = Math.round(el.offsetWidth);
    let rafId: number | null = null;

    const observer = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (!entry) return;
      const nextWidth = Math.round(
        entry.borderBoxSize?.[0]?.inlineSize ?? el.offsetWidth,
      );
      if (nextWidth > 0 && nextWidth !== lastWidth) {
        lastWidth = nextWidth;
        if (rafId !== null) cancelAnimationFrame(rafId);
        rafId = requestAnimationFrame(() => {
          remeasureVisibleRows();
        });
      }
    });

    observer.observe(el);
    return () => {
      observer.disconnect();
      if (rafId !== null) cancelAnimationFrame(rafId);
    };
  }, [remeasureVisibleRows, conversation?.conv_id]);

  // Re-measure virtualized rows whenever font size or font family changes
  const prevTypographyRef = useRef({ fontSize, fontFamily });
  useEffect(() => {
    if (
      prevTypographyRef.current.fontSize === fontSize &&
      prevTypographyRef.current.fontFamily === fontFamily
    ) {
      return;
    }
    prevTypographyRef.current = { fontSize, fontFamily };
    const rafId = requestAnimationFrame(() => {
      remeasureVisibleRows();
    });
    return () => cancelAnimationFrame(rafId);
  }, [fontSize, fontFamily, remeasureVisibleRows]);

  // Re-measure virtualized rows whenever reaction badges or interactive card states change height
  const reactionsSignature = useMemo(
    () =>
      messages
        .map((m) => {
          const rxnPart =
            m.reactions.length > 0
              ? m.reactions.map((r) => `${r.emoji}${r.count}`).join(",")
              : "";
          const cardPart = m.burn_card
            ? `burn:${m.burn_card.burned ? 1 : 0}:${m.burn_card.revealed_at_ms ?? 0}`
            : m.ack_card
              ? `ack:${m.ack_card.confirmed_count}`
            : m.poll_card
              ? `poll:${m.poll_card.total_participants}:${m.poll_card.closed ? 1 : 0}:${m.poll_card.jielong_entries.length}`
              : m.raffle_card
                ? `raffle:${m.raffle_card.participants.length}:${m.raffle_card.draws.length}:${m.raffle_card.finalized ? 1 : 0}`
                : "";
          return rxnPart || cardPart ? `${m.msg_id}:${rxnPart}:${cardPart}` : "";
        })
        .filter(Boolean)
        .join("|"),
    [messages],
  );
  const prevReactionsSigRef = useRef(reactionsSignature);
  useEffect(() => {
    if (prevReactionsSigRef.current === reactionsSignature) return;
    prevReactionsSigRef.current = reactionsSignature;
    const rafId = requestAnimationFrame(() => {
      remeasureVisibleRows();
    });
    return () => cancelAnimationFrame(rafId);
  }, [reactionsSignature, remeasureVisibleRows]);

  // Preserve scroll viewport position when older messages are prepended
  useLayoutEffect(() => {
    const anchor = prependAnchorRef.current;
    const el = scrollParentRef.current;
    if (!anchor || !el) return;
    const currentFirstId = messages[0]?.msg_id ?? null;
    if (currentFirstId && currentFirstId !== anchor.firstMsgId) {
      const delta = el.scrollHeight - anchor.scrollHeight;
      if (delta > 0) {
        el.scrollTop = anchor.scrollTop + delta;
      }
      prependAnchorRef.current = null;
    }
  }, [messages, streamItems.length]);

  const prevLoadingOlderRef = useRef(loadingOlder);
  useEffect(() => {
    const wasLoadingOlder = prevLoadingOlderRef.current;
    prevLoadingOlderRef.current = loadingOlder;
    if (wasLoadingOlder && !loadingOlder && prependAnchorRef.current) {
      prependAnchorRef.current = null;
    }
  }, [loadingOlder]);

  const scrollToBottom = useCallback(() => {
    if (streamItems.length === 0) return;
    isNearBottomRef.current = true;
    setUnreadBelowCount(0);
    setShowScrollBottomBtn(false);
    setMsgAvatarPopover((cur) => (cur ? null : cur));
    if (scrollBottomRafRef.current !== null) {
      cancelAnimationFrame(scrollBottomRafRef.current);
    }
    if (scrollBottomRaf2Ref.current !== null) {
      cancelAnimationFrame(scrollBottomRaf2Ref.current);
    }
    const targetConvId = activeConvIdRef.current;
    scrollBottomRafRef.current = requestAnimationFrame(() => {
      scrollBottomRafRef.current = null;
      if (activeConvIdRef.current !== targetConvId) return;
      virtualizer.scrollToIndex(streamItems.length - 1, { align: "end" });
      scrollBottomRaf2Ref.current = requestAnimationFrame(() => {
        scrollBottomRaf2Ref.current = null;
        if (activeConvIdRef.current !== targetConvId) return;
        const el = scrollParentRef.current;
        if (el) el.scrollTop = el.scrollHeight;
      });
    });
  }, [streamItems.length, virtualizer]);

  const prevConvForScrollRef = useRef<string | null>(null);
  const prevLastMsgIdRef = useRef<string | null>(null);
  const prevMsgCountRef = useRef(0);

  useEffect(() => {
    const convId = conversation?.conv_id ?? null;

    if (jumpTargetMsgId) {
      const idx = streamItems.findIndex(
        (item) =>
          item.kind === "message" && item.msg.msg_id === jumpTargetMsgId,
      );
      if (idx >= 0) {
        prevConvForScrollRef.current = convId;
        prevLastMsgIdRef.current = messages[messages.length - 1]?.msg_id ?? null;
        prevMsgCountRef.current = messages.length;
        if (jumpRafRef.current !== null) cancelAnimationFrame(jumpRafRef.current);
        jumpRafRef.current = requestAnimationFrame(() => {
          jumpRafRef.current = null;
          virtualizer.scrollToIndex(idx, { align: "center" });
        });
        setHighlightedMsgId(jumpTargetMsgId);
        onConsumeJumpTarget?.();
        const target = jumpTargetMsgId;
        if (highlightTimerRef.current !== null) {
          window.clearTimeout(highlightTimerRef.current);
        }
        highlightTimerRef.current = window.setTimeout(() => {
          highlightTimerRef.current = null;
          setHighlightedMsgId((cur) => (cur === target ? null : cur));
        }, 2200);
        return;
      }
    }

    const lastMsg = messages[messages.length - 1] ?? null;
    const lastMsgId = lastMsg?.msg_id ?? null;
    const switchedConv = prevConvForScrollRef.current !== convId;
    const appendedAtEnd =
      !switchedConv &&
      lastMsgId !== null &&
      lastMsgId !== prevLastMsgIdRef.current &&
      messages.length > prevMsgCountRef.current;

    if (!isHistoryWindow && streamItems.length > 0) {
      if (switchedConv) {
        scrollToBottom();
      } else if (appendedAtEnd) {
        const deltaCount = Math.max(1, messages.length - prevMsgCountRef.current);
        const isOwnNewMsg = lastMsg?.sender_uid === selfUserId;
        if (isOwnNewMsg || isNearBottomRef.current) {
          scrollToBottom();
        } else {
          setUnreadBelowCount((c) => c + deltaCount);
          setShowScrollBottomBtn(true);
        }
      }
    }

    prevConvForScrollRef.current = convId;
    prevLastMsgIdRef.current = lastMsgId;
    prevMsgCountRef.current = messages.length;
  }, [
    conversation?.conv_id,
    messages,
    streamItems,
    selfUserId,
    virtualizer,
    jumpTargetMsgId,
    isHistoryWindow,
    onConsumeJumpTarget,
    scrollToBottom,
  ]);

  const handleStreamScroll = useCallback(() => {
    setMsgAvatarPopover((cur) => (cur ? null : cur));
    const el = scrollParentRef.current;
    if (!el || !conversation) return;

    const distanceFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
    const nearBottom = distanceFromBottom <= 120;
    isNearBottomRef.current = nearBottom;

    if (nearBottom) {
      setUnreadBelowCount(0);
      setShowScrollBottomBtn(false);
    } else if (distanceFromBottom > 360) {
      setShowScrollBottomBtn(true);
    }

    if (
      el.scrollTop <= 80 &&
      hasMoreOlder &&
      !loadingOlder &&
      !isHistoryWindow &&
      !prependAnchorRef.current &&
      messagesRef.current.length > 0
    ) {
      const anchorFirstMsgId = messagesRef.current[0]?.msg_id ?? null;
      prependAnchorRef.current = {
        scrollHeight: el.scrollHeight,
        scrollTop: el.scrollTop,
        firstMsgId: anchorFirstMsgId,
      };
      void onLoadOlderMessages(conversation.conv_id);
    }
  }, [
    conversation,
    hasMoreOlder,
    loadingOlder,
    isHistoryWindow,
    onLoadOlderMessages,
  ]);

  const jumpToMessage = (msgId: string) => {
    const idx = streamItems.findIndex(
      (item) => item.kind === "message" && item.msg.msg_id === msgId,
    );
    if (idx < 0) {
      if (conversation && onJumpToMessageAround) {
        void onJumpToMessageAround(conversation.conv_id, msgId);
        return;
      }
      onNotify("原消息不在当前已加载列表中");
      return;
    }
    virtualizer.scrollToIndex(idx, { align: "center" });
    setHighlightedMsgId(msgId);
    if (highlightTimerRef.current !== null) {
      window.clearTimeout(highlightTimerRef.current);
    }
    highlightTimerRef.current = window.setTimeout(() => {
      highlightTimerRef.current = null;
      setHighlightedMsgId((cur) => (cur === msgId ? null : cur));
    }, 2200);
  };

  const handleSendNudge = async () => {
    if (!conversation || !peer || nudgeBusy) return;
    if (!isTauriRuntime()) {
      setNudgePopoverOpen(false);
      setNudgeText("");
      onNotify(`已向「${conversation.title}」发送震动提醒`);
      return;
    }
    setNudgeBusy(true);
    try {
      const status = await limesApi.sendNudge(
        peer.user_id,
        conversation.conv_id,
        nudgeText.trim(),
      );
      setNudgePopoverOpen(false);
      setNudgeText("");
      if (status.includes("Silenced")) {
        onNotify(
          `已发送给「${conversation.title}」（对方处于忙碌/勿扰，已转为静默提醒）`,
        );
      } else {
        onNotify(`已向「${conversation.title}」弹出震动提醒`);
      }
    } catch (err) {
      onNotify(`发送震动提醒失败：${String(err)}`, "error");
    } finally {
      setNudgeBusy(false);
    }
  };

  const handleSaveAsPending = async (transfer: TransferDto) => {
    if (!isTauriRuntime() || busyTransferIds.has(transfer.transfer_id)) return;
    setBusyTransferIds((prev) => new Set(prev).add(transfer.transfer_id));
    try {
      const dest = await limesApi.pickSavePath(transfer.file_name);
      if (dest) await onAcceptTransfer(transfer.transfer_id, dest);
    } catch (err) {
      onNotify(`选择保存路径失败：${String(err)}`, "error");
    } finally {
      setBusyTransferIds((prev) => {
        const next = new Set(prev);
        next.delete(transfer.transfer_id);
        return next;
      });
    }
  };

  const runTransferAction = async (
    transferId: string,
    action: () => Promise<void>,
  ) => {
    if (busyTransferIds.has(transferId)) return;
    setBusyTransferIds((prev) => new Set(prev).add(transferId));
    try {
      await action();
    } finally {
      setBusyTransferIds((prev) => {
        const next = new Set(prev);
        next.delete(transferId);
        return next;
      });
    }
  };

  const handleToggleReactionGuarded = async (msgId: string, emoji: string) => {
    const key = `${msgId}:${emoji}`;
    if (inFlightReactionsRef.current.has(key)) return;
    inFlightReactionsRef.current.add(key);
    try {
      await onToggleReaction(msgId, emoji);
    } finally {
      inFlightReactionsRef.current.delete(key);
    }
  };

  const handleRetryMessageGuarded = async (msgId: string) => {
    if (inFlightRetriesRef.current.has(msgId)) return;
    inFlightRetriesRef.current.add(msgId);
    try {
      await onRetryMessage(msgId);
    } finally {
      inFlightRetriesRef.current.delete(msgId);
    }
  };

  useEffect(() => {
    if (msgAvatarPopover && !msgAvatarPopover.anchorEl.isConnected) {
      setMsgAvatarPopover(null);
    }
  }, [msgAvatarPopover, messages]);

  const handleOpenMessageContextMenu = useCallback(
    (
      e: ReactMouseEvent<HTMLElement>,
      msg: MessageDto,
      transferId: string | null = null,
    ) => {
      e.preventDefault();
      e.stopPropagation();
      const selectedText = window.getSelection()?.toString().trim() ?? "";
      setContextReactionExpanded(false);
      setFloatingReaction(null);
      setAvatarContextMenu(null);
      setMsgAvatarPopover(null);
      setMsgContextMenu({
        msgId: msg.msg_id,
        transferId,
        x: e.clientX,
        y: e.clientY,
        selectedText,
      });
    },
    [],
  );

  const handleOpenAvatarProfile = useCallback(
    (
      anchorEl: HTMLElement,
      senderUid: string,
      senderName: string,
      isSelf: boolean,
    ) => {
      setMsgContextMenu(null);
      setAvatarContextMenu(null);
      setFloatingReaction(null);
      setPeerPopoverOpen(false);
      setWallpaperPopoverOpen(false);
      setEmojiPickerOpen(false);
      setPhrasePopoverOpen(false);
      setNudgePopoverOpen(false);
      setMsgAvatarPopover((cur) =>
        cur && cur.anchorEl === anchorEl
          ? null
          : { anchorEl, senderUid, senderName, isSelf },
      );
    },
    [],
  );

  const handleOpenAvatarContextMenu = useCallback(
    (
      e: ReactMouseEvent<HTMLElement>,
      userId: string,
      displayName: string,
    ) => {
      setMsgContextMenu(null);
      setFloatingReaction(null);
      setMsgAvatarPopover(null);
      setAvatarContextMenu({
        userId,
        displayName,
        x: e.clientX,
        y: e.clientY,
      });
    },
    [],
  );

  const contextMenuMsg = useMemo(
    () =>
      msgContextMenu ? (messagesById.get(msgContextMenu.msgId) ?? null) : null,
    [msgContextMenu, messagesById],
  );

  const msgContextMenuGroups = useMemo(
    () =>
      buildMessageContextMenuGroups({
        conversation,
        contextMenuMsg,
        msgContextMenu,
        selfUserId,
        conversationImages,
        onReply: (convId, msg) => {
          setReplyTo(msg);
          pendingReplyDraftIdRef.current = null;
          persistDraftDebounced(convId, inputTextRef.current, msg.msg_id);
          requestAnimationFrame(() => textareaRef.current?.focus());
        },
        onMentionMember: insertMentionMember,
        onNotify,
        onOpenForward,
        onSetOcrTarget: setOcrTarget,
        onSaveMessageAsSticker,
        onOpenLightbox: setLightboxIndex,
        onOpenFile,
        onRevealFile,
        onRetryMessage: (msgId) => handleRetryMessageGuarded(msgId),
        onRecallMessage,
        onDeleteMessage,
      }),
    [
      conversation,
      conversationImages,
      contextMenuMsg,
      msgContextMenu,
      selfUserId,
      persistDraftDebounced,
      insertMentionMember,
      onNotify,
      onOpenForward,
      onSaveMessageAsSticker,
      onOpenFile,
      onRevealFile,
      onRetryMessage,
      onRecallMessage,
      onDeleteMessage,
      setReplyTo,
      pendingReplyDraftIdRef,
      inputTextRef,
      textareaRef,
    ],
  );

  if (!conversation) {
    return (
      <ChatIdleView
        globalWallpaper={globalWallpaper}
        wallpaperDataCache={wallpaperDataCache}
        failedWallpapers={failedWallpapers}
        isDark={isDark}
        wallpaperOpacity={wallpaperOpacity}
        wallpaperBlur={wallpaperBlur}
        wallpaperDarkDim={wallpaperDarkDim}
        emptyStateQuote={emptyStateQuote}
      />
    );
  }

  const offlineBannerText =
    conversation.conv_type === "dm" && peer && !peer.is_online
      ? offlineNoticeOverride || peer.offline_notice
      : null;

  const groupTargetCount = group ? Math.max(0, group.members.length - 1) : 0;
  const wallpaperPresetStyle = getWallpaperPresetStyle(
    effectiveWallpaper,
    isDark,
  );
  const wallpaperImageUrl = effectiveWallpaper.startsWith("image:")
    ? (wallpaperDataCache[effectiveWallpaper] ?? null)
    : null;
  const hasActiveWallpaper =
    effectiveWallpaper !== "none" &&
    (wallpaperPresetStyle !== null || wallpaperImageUrl !== null);
  const msgPopoverPeer =
    msgAvatarPopover && !msgAvatarPopover.isSelf
      ? (peersById.get(msgAvatarPopover.senderUid) ??
        (peer?.user_id === msgAvatarPopover.senderUid ? peer : null))
      : null;

  return (
    <div className="relative flex min-w-0 flex-1 overflow-hidden bg-[var(--lm-canvas-bg)]">
      <main className="relative flex min-w-0 flex-1 flex-col overflow-hidden bg-[var(--lm-canvas-bg)]">
        <ChatHeader
          conversation={conversation}
          peer={peer}
          group={group}
          typingUsers={typingUsers}
          offlineBannerText={offlineBannerText}
          latestAnnouncementMsg={latestAnnouncementMsg}
          announcementExpanded={announcementExpanded}
          onToggleAnnouncementExpanded={() =>
            setAnnouncementExpanded((v) => !v)
          }
          isDark={isDark}
          effectiveWallpaper={effectiveWallpaper}
          convWallpaperOverride={convWallpaperOverride}
          wallpaperBusy={wallpaperBusy}
          isHistoryWindow={isHistoryWindow}
          showBackButton={showBackButton}
          onBack={onBack}
          peerPopoverOpen={peerPopoverOpen}
          onTogglePeerPopover={() => {
            setWallpaperPopoverOpen(false);
            setMsgAvatarPopover(null);
            setPeerPopoverOpen((v) => !v);
          }}
          onClosePeerPopover={() => setPeerPopoverOpen(false)}
          peerAvatarBtnRef={peerAvatarBtnRef}
          wallpaperPopoverOpen={wallpaperPopoverOpen}
          onToggleWallpaperPopover={() => {
            setEmojiPickerOpen(false);
            setPhrasePopoverOpen(false);
            setNudgePopoverOpen(false);
            setPeerPopoverOpen(false);
            setMsgAvatarPopover(null);
            setWallpaperPopoverOpen((v) => !v);
          }}
          onCloseWallpaperPopover={() => setWallpaperPopoverOpen(false)}
          wallpaperBtnRef={wallpaperBtnRef}
          onUpdateConvWallpaper={onUpdateConvWallpaper}
          onPickConvWallpaperImage={handlePickConvWallpaperImage}
          onOpenGroupManage={onOpenGroupManage}
          onOpenGroupReadStatus={onOpenGroupReadStatus}
          onOpenChatSearch={onOpenChatSearch}
          onPreviewAvatar={onPreviewAvatar}
          onReturnToLatest={onReturnToLatest}
        />

        {/* Message Stream Area + Fixed Wallpaper Backdrop */}
        <div className="relative flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
          <ChatActiveWallpaperLayer
            hasActiveWallpaper={hasActiveWallpaper}
            wallpaperImageUrl={wallpaperImageUrl}
            wallpaperPresetStyle={wallpaperPresetStyle}
            wallpaperOpacity={wallpaperOpacity}
            wallpaperBlur={wallpaperBlur}
            wallpaperDarkDim={wallpaperDarkDim}
            isDark={isDark}
          />

          {/* Virtualized Message Stream */}
          <div
            ref={scrollParentRef}
            onScroll={handleStreamScroll}
            className="relative z-10 min-w-0 flex-1 overflow-x-hidden overflow-y-auto [scrollbar-gutter:stable] px-3 py-4 sm:px-5"
          >
            {messages.length === 0 ? (
              <div className="flex h-full flex-col items-center justify-center text-center">
                <p className="rounded-full bg-[var(--lm-surface)]/80 px-3.5 py-1.5 text-xs text-[var(--lm-text-muted)] backdrop-blur-xs">
                  暂无消息记录，可直接输入文字、Ctrl+V 粘贴图片或拖入文件
                </p>
              </div>
            ) : (
              <>
                {!isHistoryWindow ? (
                  <div className="mb-2 flex justify-center">
                    {loadingOlder ? (
                      <span className="rounded-full bg-[var(--lm-surface)]/85 px-3 py-0.5 text-[11px] text-[var(--lm-text-muted)]">
                        正在加载更早的消息...
                      </span>
                    ) : hasMoreOlder ? (
                      <button
                        type="button"
                        onClick={() => {
                          const el = scrollParentRef.current;
                          if (el) {
                            prependAnchorRef.current = {
                              scrollHeight: el.scrollHeight,
                              scrollTop: el.scrollTop,
                              firstMsgId: messages[0]?.msg_id ?? null,
                            };
                          }
                          void onLoadOlderMessages(conversation.conv_id);
                        }}
                        className="rounded-full bg-[var(--lm-surface)]/85 px-3 py-0.5 text-[11px] text-[var(--lm-brand-text)] transition hover:bg-[var(--lm-hover)]"
                      >
                        加载更早的历史消息
                      </button>
                    ) : (
                      <span className="text-[11px] text-[var(--lm-text-muted)]/75">
                        已显示全部历史消息
                      </span>
                    )}
                  </div>
                ) : null}

                <div
                  style={{
                    height: `${virtualizer.getTotalSize()}px`,
                    width: "100%",
                    position: "relative",
                  }}
                >
                  {virtualizer.getVirtualItems().map((vRow) => {
                    const item = streamItems[vRow.index];
                    if (!item) return null;

                    if (item.kind === "date") {
                      return (
                        <div
                          key={item.key}
                          data-index={vRow.index}
                          ref={virtualizer.measureElement}
                          style={{
                            position: "absolute",
                            top: 0,
                            left: 0,
                            width: "100%",
                            transform: `translateY(${vRow.start}px)`,
                          }}
                          className="flex justify-center py-2.5"
                        >
                          <span
                            className={`rounded-full bg-[var(--lm-surface)]/90 px-3 py-0.5 text-[11px] font-medium text-[var(--lm-text-muted)] shadow-2xs backdrop-blur-xs ${
                              hasActiveWallpaper
                                ? "border border-black/[0.06] dark:border-white/[0.08]"
                                : ""
                            }`}
                          >
                            {item.label}
                          </span>
                        </div>
                      );
                    }

                    const { msg, groupedWithPrev, groupedWithNext } = item;
                    const quotedMsg = msg.reply_to_id
                      ? messagesById.get(msg.reply_to_id)
                      : undefined;
                    const replyPreview: ReplyPreviewDto | null = msg.reply_to_id
                      ? (msg.reply_preview ??
                        (quotedMsg
                          ? buildReplyPreviewFromMessage(quotedMsg)
                          : null))
                      : null;

                    return (
                      <div
                        key={item.key}
                        data-index={vRow.index}
                        data-msg-id={item.msg.msg_id}
                        ref={virtualizer.measureElement}
                        style={{
                          position: "absolute",
                          top: 0,
                          left: 0,
                          width: "100%",
                          transform: `translateY(${vRow.start}px)`,
                        }}
                        className={
                          groupedWithPrev
                            ? groupedWithNext
                              ? "pb-1"
                              : "pb-1.5"
                            : groupedWithNext
                              ? "pt-2 pb-1"
                              : "pt-2 pb-1.5"
                        }
                      >
                        <ChatMessageRow
                          msg={msg}
                          groupedWithPrev={groupedWithPrev}
                          groupedWithNext={groupedWithNext}
                          conversation={conversation}
                          group={group}
                          groupTargetCount={groupTargetCount}
                          selfUserId={selfUserId}
                          selfDisplayName={selfDisplayName}
                          selfAvatarHash={selfAvatarHash}
                          peersById={peersById}
                          replyPreview={replyPreview}
                          isHighlighted={highlightedMsgId === msg.msg_id}
                          isContextSelected={
                            msgContextMenu?.msgId === msg.msg_id
                          }
                          hasActiveWallpaper={hasActiveWallpaper}
                          isDark={isDark}
                          liveProgress={liveProgress}
                          promptedTransferIds={promptedTransferIds}
                          dismissedTransferIds={dismissedTransferIds}
                          busyTransferIds={busyTransferIds}
                          floatingReactionMsgId={floatingReaction?.msgId ?? null}
                          avatarPopoverOpen={msgAvatarPopover !== null}
                          conversationImages={conversationImages}
                          onOpenMessageContextMenu={handleOpenMessageContextMenu}
                          onOpenAvatarProfile={handleOpenAvatarProfile}
                          onOpenAvatarContextMenu={handleOpenAvatarContextMenu}
                          onOpenGroupReadStatus={onOpenGroupReadStatus}
                          onNotify={onNotify}
                          onJumpToMessage={jumpToMessage}
                          onConfirmAck={onConfirmAck}
                          onVotePoll={onVotePoll}
                          onSubmitJielong={onSubmitJielong}
                          onClosePoll={onClosePoll}
                          onJoinSignupRaffle={onJoinSignupRaffle}
                          onFinalizeSignupRaffle={onFinalizeSignupRaffle}
                          onDrawBlindBoxLot={onDrawBlindBoxLot}
                          onRevealBlindBoxRaffle={onRevealBlindBoxRaffle}
                          onMediaLoaded={handleMediaLoaded}
                          onOpenLightbox={(idx) => {
                            setLightboxBurnMsgId(null);
                            setLightboxIndex(idx);
                          }}
                          onRevealBurn={onRevealBurn}
                          onOpenBurnLightbox={(burnMsgId) => {
                            setLightboxIndex(null);
                            setLightboxBurnMsgId(burnMsgId);
                          }}
                          onOpenFile={onOpenFile}
                          onRevealFile={onRevealFile}
                          onRunTransferAction={runTransferAction}
                          onAcceptTransfer={onAcceptTransfer}
                          onSaveAsPending={handleSaveAsPending}
                          onRejectTransfer={onRejectTransfer}
                          onCancelTransfer={onCancelTransfer}
                          onToggleFloatingReaction={(msgId, rect) => {
                            setMsgAvatarPopover(null);
                            setFloatingReaction((cur) =>
                              cur?.msgId === msgId ? null : { msgId, rect },
                            );
                          }}
                          onToggleReaction={handleToggleReactionGuarded}
                          onRetryMessage={handleRetryMessageGuarded}
                        />
                      </div>
                    );
                  })}
                </div>
              </>
            )}
          </div>

          {unreadBelowCount > 0 || showScrollBottomBtn ? (
            <button
              type="button"
              onClick={scrollToBottom}
              className={`absolute right-4 bottom-3 z-20 inline-flex h-8 items-center gap-1.5 rounded-full border px-3 text-xs font-medium shadow-md transition ${
                unreadBelowCount > 0
                  ? "border-[var(--lm-brand)] bg-[var(--lm-brand)] text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)]"
                  : "border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              }`}
            >
              <ArrowDown size={13} strokeWidth={2} />
              <span>
                {unreadBelowCount > 0
                  ? `${unreadBelowCount} 条新消息`
                  : "回到底部"}
              </span>
            </button>
          ) : null}
        </div>

        {isDragging ? (
          <div className="pointer-events-none absolute inset-3 z-40 flex flex-col items-center justify-center rounded-xl border-2 border-dashed border-[var(--lm-brand)] bg-[var(--lm-brand-soft)] backdrop-blur-xs">
            <UploadCloud
              size={32}
              strokeWidth={1.75}
              className="mb-2 text-[var(--lm-brand-text)]"
            />
            <p className="max-w-full px-4 text-center text-sm font-medium [overflow-wrap:anywhere] text-[var(--lm-text-primary)]">
              松开发送给「{conversation.title}」
            </p>
            <p className="mt-1 text-xs text-[var(--lm-text-secondary)]">
              松开后可确认文件数量与总大小
            </p>
          </div>
        ) : null}

        <ChatComposer
          conversation={conversation}
          peer={peer}
          inputText={inputText}
          replyTo={replyTo}
          ackMode={composer.ackMode}
          ackTitle={composer.ackTitle}
          burnMode={burnMode}
          burnTtlSecs={burnTtlSecs}
          sending={composer.sending}
          composerHeight={composer.composerHeight}
          resizingComposer={composer.resizingComposer}
          textareaRef={textareaRef}
          emojiBtnRef={emojiBtnRef}
          phraseBtnRef={phraseBtnRef}
          nudgeBtnRef={nudgeBtnRef}
          emojiPickerOpen={emojiPickerOpen}
          phrasePopoverOpen={phrasePopoverOpen}
          nudgePopoverOpen={nudgePopoverOpen}
          nudgeText={nudgeText}
          nudgeBusy={nudgeBusy}
          pendingPaste={pendingPaste}
          mentionOpen={composer.mentionOpen}
          mentionCandidates={composer.mentionCandidates}
          mentionActiveIndex={composer.mentionActiveIndex}
          onMentionHoverIndex={composer.setMentionActiveIndex}
          onSelectMention={composer.selectMentionCandidate}
          onUpdateMentionFromCaret={updateMentionFromCaret}
          onCancelPaste={() => setPendingPaste(null)}
          onConfirmPaste={async (payload) => {
            setPendingPaste(null);
            if (burnMode && conversation.conv_type === "dm") {
              await onSendBurnPastedImage(
                conversation.conv_id,
                payload.fileName,
                payload.bytes,
                burnTtlSecs,
              );
              return;
            }
            await onSendPastedImage(
              conversation.conv_id,
              payload.fileName,
              payload.bytes,
            );
          }}
          onComposerResizeStart={composer.handleComposerResizeStart}
          onInputChange={(rawNext, rawCaret) => {
            const { text: next, caret } = composer.sanitizeLeakedEnterNewline(
              rawNext,
              rawCaret,
            );
            setInputText(next);
            updateMentionFromCaret(next, caret);
            if (!burnMode) {
              persistDraftDebounced(
                conversation.conv_id,
                next,
                replyTo?.msg_id ?? null,
              );
            }
            notifyTypingActivity(conversation.conv_id, next);
          }}
          onInputKeyDown={composer.handleInputKeyDown}
          onPaste={composer.handlePaste}
          onSubmit={composer.handleSubmit}
          onCancelReply={() => {
            setReplyTo(null);
            pendingReplyDraftIdRef.current = null;
            if (!burnMode) {
              persistDraftDebounced(conversation.conv_id, inputText, null);
            }
            requestAnimationFrame(() => textareaRef.current?.focus());
          }}
          onToggleEmojiPicker={() => {
            setPhrasePopoverOpen(false);
            setNudgePopoverOpen(false);
            setWallpaperPopoverOpen(false);
            setMsgAvatarPopover(null);
            setEmojiPickerOpen((v) => !v);
          }}
          onTogglePhrasePopover={() => {
            setEmojiPickerOpen(false);
            setNudgePopoverOpen(false);
            setWallpaperPopoverOpen(false);
            setMsgAvatarPopover(null);
            setPhrasePopoverOpen((v) => !v);
          }}
          onPickFiles={handlePickFiles}
          onPickFolder={handlePickFolder}
          onToggleNudgePopover={() => {
            if (conversation.conv_type !== "dm" || !peer) {
              onNotify("请在同事单聊窗口中使用震动提醒");
              return;
            }
            setEmojiPickerOpen(false);
            setPhrasePopoverOpen(false);
            setWallpaperPopoverOpen(false);
            setMsgAvatarPopover(null);
            setNudgePopoverOpen((v) => !v);
          }}
          onCloseNudgePopover={() => setNudgePopoverOpen(false)}
          onNudgeTextChange={setNudgeText}
          onSendNudge={handleSendNudge}
          onOpenCreatePoll={() => {
            if (burnMode) {
              onNotify("阅后即焚模式仅支持文字和图片，请关闭后再发送", "error");
              return;
            }
            setCreatePollOpen(true);
          }}
          onOpenCreateRaffle={() => {
            if (burnMode) {
              onNotify("阅后即焚模式仅支持文字和图片，请关闭后再发送", "error");
              return;
            }
            setCreateRaffleOpen(true);
          }}
          onToggleAckMode={() =>
            setAckMode((v) => {
              const next = !v;
              if (next) setBurnMode(false);
              return next;
            })
          }
          onAckTitleChange={setAckTitle}
          onExitAckMode={() => {
            setAckMode(false);
            setAckTitle("");
          }}
          onToggleBurnMode={() => {
            if (conversation.conv_type !== "dm") return;
            setBurnMode((v) => {
              const next = !v;
              if (next) {
                setAckMode(false);
                setAckTitle("");
              }
              return next;
            });
          }}
          onBurnTtlChange={setBurnTtlSecs}
          onExitBurnMode={() => setBurnMode(false)}
          onStartScreenshot={onStartScreenshot}
          onNotify={onNotify}
        />

        <ChatMainModals
          conversation={conversation}
          pendingDropItems={pendingDropItems}
          onCancelDrop={() => setPendingDropItems(null)}
          onConfirmDrop={async (paths) => {
            const items = pendingDropItems ?? [];
            setPendingDropItems(null);
            if (burnMode && conversation.conv_type === "dm") {
              const hasNonImage = items.some((it) => it.is_dir || !it.is_image);
              if (hasNonImage) {
                onNotify(
                  "阅后即焚目前仅支持文字和图片，请关闭阅后即焚后再发送普通文件或文件夹",
                  "error",
                );
                return;
              }
              await onSendBurnImages(conversation.conv_id, paths, burnTtlSecs);
              return;
            }
            await onSendFiles(conversation.conv_id, paths);
          }}
          lightboxIndex={lightboxIndex}
          conversationImages={conversationImages}
          activeBurnLightboxItem={activeBurnLightboxItem}
          onCloseLightbox={() => {
            setLightboxIndex(null);
            setLightboxBurnMsgId(null);
          }}
          onRevealFile={onRevealFile}
          ocrTarget={ocrTarget}
          onSetOcrTarget={setOcrTarget}
          onInsertEmojiAtCursor={handleInsertEmojiAtCursor}
          onNotify={onNotify}
        />
      </main>

      <ChatSidePopovers
        conversation={conversation}
        emojiPickerOpen={emojiPickerOpen}
        emojiBtnRef={emojiBtnRef}
        customStickers={customStickers}
        uploadingSticker={uploadingSticker}
        onCloseEmojiPicker={() => setEmojiPickerOpen(false)}
        onInsertEmojiAtCursor={handleInsertEmojiAtCursor}
        onSendStickerClick={handleSendStickerClick}
        onUploadSticker={onUploadSticker}
        onDeleteSticker={onDeleteSticker}
        onReorderStickers={onReorderStickers}
        phrasePopoverOpen={phrasePopoverOpen}
        phraseBtnRef={phraseBtnRef}
        quickPhrases={quickPhrases}
        onClosePhrasePopover={() => setPhrasePopoverOpen(false)}
        onUseQuickPhrase={onUseQuickPhrase}
        onOpenManagePhrases={onOpenManagePhrases}
        createPollOpen={createPollOpen}
        onCloseCreatePoll={() => setCreatePollOpen(false)}
        onSendPollCard={onSendPollCard}
        createRaffleOpen={createRaffleOpen}
        onCloseCreateRaffle={() => setCreateRaffleOpen(false)}
        onSendRaffleCard={onSendRaffleCard}
        replyTo={replyTo}
        onClearReplyAfterCard={() => {
          setReplyTo(null);
          if (!burnMode) {
            onSaveDraftLocal(conversation.conv_id, inputText, null);
          }
        }}
        floatingReaction={floatingReaction}
        messagesById={messagesById}
        onToggleReaction={handleToggleReactionGuarded}
        onCloseFloatingReaction={() => setFloatingReaction(null)}
        msgContextMenu={msgContextMenu}
        contextMenuMsg={contextMenuMsg}
        msgContextMenuGroups={msgContextMenuGroups}
        contextReactionExpanded={contextReactionExpanded}
        onToggleContextReactionExpand={() =>
          setContextReactionExpanded((v) => !v)
        }
        onCloseContextMenu={() => {
          setMsgContextMenu(null);
          setContextReactionExpanded(false);
        }}
      />

      <AnchoredPopover
        open={msgAvatarPopover !== null}
        anchorRef={msgAvatarAnchorRef}
        onClose={() => setMsgAvatarPopover(null)}
        side={msgAvatarPopover?.isSelf ? "left" : "right"}
        align="start"
        ariaLabel={
          msgAvatarPopover?.isSelf ? "个人名片" : "联系人状态详情"
        }
        className={USER_PROFILE_POPOVER_CLASS}
      >
        {msgAvatarPopover ? (
          <UserProfilePopoverCard
            peer={msgPopoverPeer}
            selfProfile={msgAvatarPopover.isSelf ? (selfProfile ?? null) : null}
            isSelf={msgAvatarPopover.isSelf}
            displayTitle={
              msgAvatarPopover.isSelf
                ? undefined
                : msgPopoverPeer
                  ? peerLabel(msgPopoverPeer)
                  : msgAvatarPopover.senderName
            }
            fallbackUid={msgAvatarPopover.senderUid}
            fallbackName={
              msgAvatarPopover.isSelf
                ? selfDisplayName || msgAvatarPopover.senderName
                : msgAvatarPopover.senderName
            }
            fallbackDepartment={
              msgAvatarPopover.isSelf ? selfDepartment : undefined
            }
            fallbackAvatarHash={
              msgAvatarPopover.isSelf ? selfAvatarHash : null
            }
            fallbackStatusLabel={
              conversation.conv_type === "group" ? "群成员 · 离线" : "离线"
            }
            offlineNotice={
              msgPopoverPeer && !msgPopoverPeer.is_online
                ? (msgPopoverPeer.user_id === peer?.user_id
                    ? offlineNoticeOverride
                    : null) || msgPopoverPeer.offline_notice
                : null
            }
            onClose={() => setMsgAvatarPopover(null)}
            onPreviewAvatar={onPreviewAvatar}
            onMentionMember={
              conversation.conv_type === "group" && !msgAvatarPopover.isSelf
                ? insertMentionMember
                : undefined
            }
            mentionDisplayName={
              msgPopoverPeer
                ? peerLabel(msgPopoverPeer)
                : msgAvatarPopover.senderName
            }
          />
        ) : null}
      </AnchoredPopover>

      <ContextMenu
        open={avatarContextMenu !== null}
        x={avatarContextMenu?.x ?? 0}
        y={avatarContextMenu?.y ?? 0}
        groups={
          avatarContextMenu
            ? [
                {
                  id: "avatar-mention",
                  items: [
                    {
                      id: "mention-ta",
                      label: "提及 TA",
                      icon: AtSign,
                      onSelect: () => {
                        insertMentionMember(
                          avatarContextMenu.userId,
                          avatarContextMenu.displayName,
                        );
                      },
                    },
                  ],
                },
              ]
            : []
        }
        onClose={() => setAvatarContextMenu(null)}
      />
    </div>
  );
});
