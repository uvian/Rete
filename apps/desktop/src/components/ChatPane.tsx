import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ClipboardEvent,
  type KeyboardEvent,
} from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import {
  AlertCircle,
  Bell,
  CalendarSearch,
  Check,
  CheckCheck,
  ChevronLeft,
  Copy,
  CornerUpLeft,
  ExternalLink,
  FileText,
  Folder,
  FolderOpen,
  FolderSearch,
  FolderUp,
  Forward,
  MessageSquare,
  Monitor,
  Paperclip,
  Pin,
  RotateCw,
  Scissors,
  Search,
  Send,
  Smartphone,
  Trash2,
  Undo2,
  UploadCloud,
  Users,
  X,
} from "lucide-react";
import {
  CONNECTION_META,
  formatBytes,
  formatShortTime,
  formatSpeed,
  isImageName,
  PRESENCE_META,
  TRANSFER_STATE_META,
} from "../lib/format";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import type {
  ConversationDto,
  DraftDto,
  DroppedItemInfoDto,
  GroupDto,
  LiveTransferProgress,
  MessageDto,
  PeerDto,
  TransferDto,
} from "../types/limes";
import { ChatDrawer, type ChatDrawerTab } from "./ChatDrawer";
import { ImageLightbox, type LightboxImageItem } from "./ImageLightbox";
import { DropConfirmModal, PasteImageModal } from "./Modals";
import { Avatar } from "./ui/Avatar";
import { Tooltip } from "./ui/Tooltip";

interface ChatPaneProps {
  conversation: ConversationDto | null;
  peer: PeerDto | null;
  group: GroupDto | null;
  selfUserId: string;
  messages: MessageDto[];
  draft: DraftDto | undefined;
  liveProgress: Record<string, LiveTransferProgress>;
  offlineNoticeOverride: string | null;
  sendMode: "enter" | "ctrl_enter";
  onChangeSendMode: (mode: "enter" | "ctrl_enter") => void;
  showBackButton?: boolean;
  onBack?: () => void;
  onSendText: (
    convId: string,
    text: string,
    replyToId: string | null,
  ) => Promise<void>;
  onSendFiles: (convId: string, paths: string[]) => Promise<void>;
  onSendPastedImage: (
    convId: string,
    fileName: string,
    bytes: number[],
  ) => Promise<void>;
  onRetryMessage: (msgId: string) => Promise<void>;
  onRecallMessage: (msgId: string) => Promise<void>;
  onDeleteMessage: (msgId: string) => Promise<void>;
  onOpenForward: (msg: MessageDto) => void;
  onOpenGroupReadStatus: (groupId: string, msgId: string) => void;
  onOpenGroupManage: (tab: "announcement" | "members") => void;
  onOpenGlobalSearch: () => void;
  jumpTargetMsgId?: string | null;
  isHistoryWindow?: boolean;
  onConsumeJumpTarget?: () => void;
  onJumpToMessageAround?: (convId: string, msgId: string) => Promise<void>;
  onJumpToDate?: (
    convId: string,
    year: number,
    month: number,
    day: number,
  ) => Promise<void>;
  onReturnToLatest?: (convId: string) => Promise<void>;
  onAcceptTransfer: (
    transferId: string,
    customSavePath?: string | null,
  ) => Promise<void>;
  onRejectTransfer: (transferId: string) => Promise<void>;
  onCancelTransfer: (transferId: string) => Promise<void>;
  onRevealFile: (path: string) => Promise<void>;
  onOpenFile: (path: string) => Promise<void>;
  onSaveDraftLocal: (
    convId: string,
    content: string,
    replyToId: string | null,
  ) => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

interface PendingPasteImage {
  fileName: string;
  previewUrl: string;
  bytes: number[];
  sizeBytes: number;
}

function parseFolderSummary(content: string): {
  folderName: string;
  totalFiles?: number;
  totalBytes?: number;
} {
  try {
    const parsed = JSON.parse(content) as {
      folder_name?: string;
      total_files?: number;
      total_bytes?: number;
    };
    if (parsed && typeof parsed.folder_name === "string") {
      return {
        folderName: parsed.folder_name,
        totalFiles: parsed.total_files,
        totalBytes: parsed.total_bytes,
      };
    }
  } catch {
    // Plain folder name fallback
  }
  return { folderName: content };
}

export function ChatPane({
  conversation,
  peer,
  group,
  selfUserId,
  messages,
  draft,
  liveProgress,
  offlineNoticeOverride,
  sendMode,
  onChangeSendMode,
  showBackButton = false,
  onBack,
  onSendText,
  onSendFiles,
  onSendPastedImage,
  onRetryMessage,
  onRecallMessage,
  onDeleteMessage,
  onOpenForward,
  onOpenGroupReadStatus,
  onOpenGroupManage,
  onOpenGlobalSearch,
  jumpTargetMsgId = null,
  isHistoryWindow = false,
  onConsumeJumpTarget,
  onJumpToMessageAround,
  onJumpToDate,
  onReturnToLatest,
  onAcceptTransfer,
  onRejectTransfer,
  onCancelTransfer,
  onRevealFile,
  onOpenFile,
  onSaveDraftLocal,
  onNotify,
}: ChatPaneProps) {
  const [inputText, setInputText] = useState("");
  const [replyTo, setReplyTo] = useState<MessageDto | null>(null);
  const [sending, setSending] = useState(false);
  const [highlightedMsgId, setHighlightedMsgId] = useState<string | null>(null);
  const [announcementExpanded, setAnnouncementExpanded] = useState(false);
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [drawerTab, setDrawerTab] = useState<ChatDrawerTab>("calendar");
  const [nudgePopoverOpen, setNudgePopoverOpen] = useState(false);
  const [nudgeText, setNudgeText] = useState("");
  const [nudgeBusy, setNudgeBusy] = useState(false);

  const [isDragging, setIsDragging] = useState(false);
  const [pendingDropItems, setPendingDropItems] = useState<
    DroppedItemInfoDto[] | null
  >(null);
  const [pendingPaste, setPendingPaste] = useState<PendingPasteImage | null>(
    null,
  );

  const [imageCache, setImageCache] = useState<Record<string, string>>({});
  const requestedImagesRef = useRef<Set<string>>(new Set());
  const [lightboxIndex, setLightboxIndex] = useState<number | null>(null);

  const scrollParentRef = useRef<HTMLDivElement>(null);
  const draftTimerRef = useRef<number | null>(null);
  const activeConvIdRef = useRef<string | null>(null);

  const messagesById = useMemo(() => {
    const map = new Map<string, MessageDto>();
    for (const m of messages) map.set(m.msg_id, m);
    return map;
  }, [messages]);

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
      activeConvIdRef.current = convId;
      setInputText(draft?.content ?? "");
      if (draft?.reply_to_id) {
        setReplyTo(messagesById.get(draft.reply_to_id) ?? null);
      } else {
        setReplyTo(null);
      }
      setAnnouncementExpanded(false);
      setHighlightedMsgId(null);
      setNudgePopoverOpen(false);
    }
  }, [conversation?.conv_id, draft?.content, draft?.reply_to_id, messagesById]);

  useEffect(() => {
    return () => {
      if (pendingPaste?.previewUrl) {
        URL.revokeObjectURL(pendingPaste.previewUrl);
      }
    };
  }, [pendingPaste]);

  const persistDraftDebounced = useCallback(
    (convId: string, content: string, replyId: string | null) => {
      onSaveDraftLocal(convId, content, replyId);
      if (draftTimerRef.current !== null) {
        window.clearTimeout(draftTimerRef.current);
      }
      draftTimerRef.current = window.setTimeout(() => {
        if (isTauriRuntime()) {
          void limesApi.saveDraft(convId, content, replyId).catch(() => {});
        }
      }, 300);
    },
    [onSaveDraftLocal],
  );

  useEffect(() => {
    return () => {
      if (draftTimerRef.current !== null) {
        window.clearTimeout(draftTimerRef.current);
      }
    };
  }, []);

  const conversationImages = useMemo<LightboxImageItem[]>(() => {
    const list: LightboxImageItem[] = [];
    for (const m of messages) {
      if (m.status === "recalled") continue;
      for (const ft of m.transfers) {
        if (
          ft.local_path &&
          (ft.is_image || m.msg_type === "image" || isImageName(ft.file_name)) &&
          (ft.state === "done" || ft.direction === "send")
        ) {
          const src = imageCache[ft.local_path];
          if (src) {
            list.push({
              id: ft.transfer_id,
              fileName: ft.file_name,
              localPath: ft.local_path,
              src,
            });
          }
        }
      }
    }
    return list;
  }, [messages, imageCache]);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    for (const m of messages) {
      if (m.status === "recalled") continue;
      for (const ft of m.transfers) {
        if (
          ft.local_path &&
          (ft.is_image || m.msg_type === "image" || isImageName(ft.file_name)) &&
          (ft.state === "done" || ft.direction === "send") &&
          !requestedImagesRef.current.has(ft.local_path)
        ) {
          requestedImagesRef.current.add(ft.local_path);
          void limesApi
            .readImagePreview(ft.local_path)
            .then((dataUrl) => {
              setImageCache((prev) => ({ ...prev, [ft.local_path]: dataUrl }));
            })
            .catch(() => {});
        }
      }
    }
  }, [messages]);

  useEffect(() => {
    if (!isTauriRuntime() || !conversation) return;
    let active = true;
    let unlisten: (() => void) | null = null;

    void getCurrentWebview()
      .onDragDropEvent((event) => {
        if (!active) return;
        const payload = event.payload;
        if (payload.type === "enter" || payload.type === "over") {
          setIsDragging(true);
        } else if (payload.type === "leave") {
          setIsDragging(false);
        } else if (payload.type === "drop") {
          setIsDragging(false);
          if (payload.paths.length > 0) {
            void limesApi
              .inspectDroppedPaths(payload.paths)
              .then((items) => {
                if (items.length > 0) {
                  setPendingDropItems(items);
                }
              })
              .catch((err) => {
                onNotify(`读取拖放文件信息失败：${String(err)}`, "error");
              });
          }
        }
      })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});

    return () => {
      active = false;
      unlisten?.();
    };
  }, [conversation, onNotify]);

  const virtualizer = useVirtualizer({
    count: messages.length,
    getScrollElement: () => scrollParentRef.current,
    estimateSize: () => 80,
    overscan: 10,
    getItemKey: (index) => messages[index]?.msg_id ?? index,
  });

  const prevCountRef = useRef(0);
  const prevConvForScrollRef = useRef<string | null>(null);
  useEffect(() => {
    const convId = conversation?.conv_id ?? null;
    if (jumpTargetMsgId) {
      const idx = messages.findIndex((m) => m.msg_id === jumpTargetMsgId);
      if (idx >= 0) {
        prevConvForScrollRef.current = convId;
        prevCountRef.current = messages.length;
        requestAnimationFrame(() => {
          virtualizer.scrollToIndex(idx, { align: "center" });
        });
        setHighlightedMsgId(jumpTargetMsgId);
        onConsumeJumpTarget?.();
        const target = jumpTargetMsgId;
        window.setTimeout(() => {
          setHighlightedMsgId((cur) => (cur === target ? null : cur));
        }, 2200);
        return;
      }
    }
    if (
      !isHistoryWindow &&
      messages.length > 0 &&
      (prevConvForScrollRef.current !== convId ||
        messages.length > prevCountRef.current)
    ) {
      prevConvForScrollRef.current = convId;
      prevCountRef.current = messages.length;
      requestAnimationFrame(() => {
        virtualizer.scrollToIndex(messages.length - 1, { align: "end" });
      });
    } else {
      prevConvForScrollRef.current = convId;
      prevCountRef.current = messages.length;
    }
  }, [
    conversation?.conv_id,
    messages,
    messages.length,
    virtualizer,
    jumpTargetMsgId,
    isHistoryWindow,
    onConsumeJumpTarget,
  ]);

  const jumpToMessage = (msgId: string) => {
    const idx = messages.findIndex((m) => m.msg_id === msgId);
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
    window.setTimeout(() => {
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
        onNotify(`已发送给「${conversation.title}」（对方处于忙碌/勿扰，已静默降级提醒）`);
      } else {
        onNotify(`已向「${conversation.title}」弹出震动提醒`);
      }
    } catch (err) {
      onNotify(`发送震动提醒失败：${String(err)}`, "error");
    } finally {
      setNudgeBusy(false);
    }
  };

  const handleSubmit = async () => {
    if (!conversation) return;
    const trimmed = inputText.trim();
    if (!trimmed || sending) return;
    setSending(true);
    try {
      await onSendText(conversation.conv_id, trimmed, replyTo?.msg_id ?? null);
      setInputText("");
      setReplyTo(null);
      onSaveDraftLocal(conversation.conv_id, "", null);
    } finally {
      setSending(false);
    }
  };

  const handleInputKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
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
    const items = e.clipboardData?.items;
    if (!items) return;

    for (let i = 0; i < items.length; i += 1) {
      const item = items[i];
      if (item.kind === "file" && item.type.startsWith("image/")) {
        e.preventDefault();
        const blob = item.getAsFile();
        if (!blob) return;
        const ext = item.type.split("/")[1]?.replace("jpeg", "jpg") || "png";
        const fileName = `screenshot_${new Date()
          .toISOString()
          .replace(/[:.]/g, "-")
          .slice(0, 19)}.${ext}`;
        const buf = await blob.arrayBuffer();
        const bytes = Array.from(new Uint8Array(buf));
        const previewUrl = URL.createObjectURL(blob);
        setPendingPaste({
          fileName,
          previewUrl,
          bytes,
          sizeBytes: blob.size,
        });
        return;
      }
    }
  };

  const handlePickFiles = async () => {
    if (!conversation) return;
    if (!isTauriRuntime()) {
      onNotify("本地文件选择对话框需在 Tauri 桌面客户端中运行");
      return;
    }
    try {
      const paths = await limesApi.pickFiles(true);
      if (paths.length === 0) return;
      const inspected = await limesApi.inspectDroppedPaths(paths);
      if (inspected.length > 0) {
        setPendingDropItems(inspected);
      }
    } catch (err) {
      onNotify(`选择文件失败：${String(err)}`, "error");
    }
  };

  const handlePickFolder = async () => {
    if (!conversation) return;
    if (!isTauriRuntime()) {
      onNotify("文件夹流式发送需在 Tauri 桌面客户端中运行");
      return;
    }
    try {
      const dir = await limesApi.pickFolder();
      if (!dir) return;
      const inspected = await limesApi.inspectDroppedPaths([dir]);
      if (inspected.length > 0) {
        setPendingDropItems(inspected);
      }
    } catch (err) {
      onNotify(`选择文件夹失败：${String(err)}`, "error");
    }
  };

  const handleSaveAsPending = async (transfer: TransferDto) => {
    if (!isTauriRuntime()) return;
    const dest = await limesApi.pickSavePath(transfer.file_name);
    if (dest) {
      await onAcceptTransfer(transfer.transfer_id, dest);
    }
  };

  useEffect(() => {
    const onGlobalKey = (e: globalThis.KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "o" && conversation) {
        e.preventDefault();
        void handlePickFiles();
      }
    };
    window.addEventListener("keydown", onGlobalKey);
    return () => window.removeEventListener("keydown", onGlobalKey);
  });

  if (!conversation) {
    return (
      <main className="flex min-w-0 flex-1 flex-col items-center justify-center bg-[var(--lm-canvas-bg)] p-8 text-center">
        <MessageSquare
          size={32}
          strokeWidth={1.5}
          className="mb-3 text-[var(--lm-text-muted)] opacity-45"
        />
        <p className="text-sm font-medium text-[var(--lm-text-secondary)]">
          选择一个会话开始沟通
        </p>
        <p className="mt-1 text-xs text-[var(--lm-text-muted)]">
          局域网高速直连 · 端到端加密 · 支持拖入文件与文件夹
        </p>
      </main>
    );
  }

  const routeMeta =
    peer && peer.is_online ? CONNECTION_META[peer.connection_kind] : null;
  const hasDesktop =
    peer?.online_devices.some((d) => d.device_type === "desktop") ?? false;
  const hasAndroid =
    peer?.online_devices.some((d) => d.device_type === "android") ?? false;
  const offlineBannerText =
    conversation.conv_type === "dm" && peer && !peer.is_online
      ? offlineNoticeOverride || peer.offline_notice
      : null;

  const groupTargetCount = group ? Math.max(0, group.members.length - 1) : 0;

  return (
    <div className="relative flex min-w-0 flex-1 overflow-hidden bg-[var(--lm-canvas-bg)]">
    <main className="relative flex min-w-0 flex-1 flex-col overflow-hidden bg-[var(--lm-canvas-bg)]">
      {/* Crisp Chat Header with WeChat-style Back button in compact mode */}
      <header className="flex h-13 shrink-0 items-center justify-between gap-2 border-b border-[var(--lm-border)] px-3 sm:px-5">
        <div className="flex min-w-0 flex-1 items-center gap-2">
          {showBackButton && onBack ? (
            <Tooltip label="返回会话列表" side="bottom">
              <button
                type="button"
                onClick={onBack}
                className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                aria-label="返回会话列表"
              >
                <ChevronLeft size={18} strokeWidth={1.75} />
              </button>
            </Tooltip>
          ) : null}

          <Avatar
            name={conversation.title}
            size="sm"
            variant={
              conversation.conv_type === "self_chat"
                ? "self"
                : conversation.conv_type === "group"
                  ? "group"
                  : "user"
            }
            presence={peer?.presence ?? "online"}
            online={
              conversation.conv_type === "self_chat" ||
              (peer?.is_online ?? false)
            }
            showPresenceDot={conversation.conv_type === "dm"}
          />

          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-1.5">
              <h1 className="truncate text-[14px] font-semibold text-[var(--lm-text-primary)]">
                {conversation.title}
              </h1>

              {conversation.conv_type === "group" && group ? (
                <span className="shrink-0 text-xs text-[var(--lm-text-muted)] tabular-nums">
                  ({group.members.length})
                </span>
              ) : null}

              {conversation.conv_type === "dm" && peer ? (
                <>
                  <span
                    className={`shrink-0 rounded px-1.5 py-0.5 text-[10px] font-medium ${
                      peer.is_online
                        ? PRESENCE_META[peer.presence].badgeClass
                        : "bg-[var(--lm-surface)] text-[var(--lm-text-muted)]"
                    }`}
                  >
                    {peer.is_online ? PRESENCE_META[peer.presence].label : "离线"}
                  </span>
                  {routeMeta ? (
                    <span
                      className={`hidden shrink-0 rounded px-1.5 py-0.5 text-[10px] font-medium sm:inline-block ${routeMeta.pillClass}`}
                    >
                      {routeMeta.label}
                    </span>
                  ) : null}
                  {hasDesktop ? (
                    <Tooltip label="电脑端在线" side="bottom" className="hidden sm:inline-flex">
                      <Monitor
                        size={13}
                        strokeWidth={1.75}
                        className="shrink-0 text-[var(--lm-text-muted)]"
                      />
                    </Tooltip>
                  ) : null}
                  {hasAndroid ? (
                    <Tooltip label="手机端在线" side="bottom" className="hidden sm:inline-flex">
                      <Smartphone
                        size={13}
                        strokeWidth={1.75}
                        className="shrink-0 text-[var(--lm-text-muted)]"
                      />
                    </Tooltip>
                  ) : null}
                </>
              ) : null}
            </div>

            {peer?.status_text ? (
              <p className="truncate text-[11px] text-[var(--lm-text-muted)]">
                {peer.status_text}
              </p>
            ) : conversation.conv_type === "self_chat" ? (
              <p className="truncate text-[11px] text-[var(--lm-text-muted)]">
                本人多设备局域网加密互传
              </p>
            ) : null}
          </div>
        </div>

        {/* Borderless ghost toolbar buttons */}
        <div className="flex shrink-0 items-center gap-0.5">
          {conversation.conv_type === "group" && group ? (
            <>
              <Tooltip label="群公告" side="bottom">
                <button
                  type="button"
                  onClick={() => onOpenGroupManage("announcement")}
                  className="inline-flex h-8 w-8 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  aria-label="群公告"
                >
                  <Pin size={16} strokeWidth={1.75} />
                </button>
              </Tooltip>
              <Tooltip label="群成员" side="bottom">
                <button
                  type="button"
                  onClick={() => onOpenGroupManage("members")}
                  className="inline-flex h-8 w-8 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  aria-label="群成员"
                >
                  <Users size={16} strokeWidth={1.75} />
                </button>
              </Tooltip>
              <div className="mx-1 h-4 w-px bg-[var(--lm-border)]" />
            </>
          ) : null}

          <Tooltip label="全局搜索" shortcut="Ctrl+K" side="bottom">
            <button
              type="button"
              onClick={onOpenGlobalSearch}
              className="inline-flex h-8 w-8 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              aria-label="全局搜索"
            >
              <Search size={16} strokeWidth={1.75} />
            </button>
          </Tooltip>

          <Tooltip label="文件 / 图片 / 日历跳转" side="bottom">
            <button
              type="button"
              onClick={() => {
                if (drawerOpen) {
                  setDrawerOpen(false);
                } else {
                  setDrawerTab("calendar");
                  setDrawerOpen(true);
                }
              }}
              className={`inline-flex h-8 w-8 items-center justify-center rounded-md transition ${
                drawerOpen
                  ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand)]"
                  : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              }`}
              aria-label="文件、图片与日历日期跳转"
            >
              <CalendarSearch size={16} strokeWidth={1.75} />
            </button>
          </Tooltip>

          <Tooltip label="发送文件" shortcut="Ctrl+O" side="bottom">
            <button
              type="button"
              onClick={() => void handlePickFiles()}
              className="inline-flex h-8 w-8 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              aria-label="发送文件"
            >
              <Paperclip size={16} strokeWidth={1.75} />
            </button>
          </Tooltip>

          <Tooltip label="发送文件夹" side="bottom">
            <button
              type="button"
              onClick={() => void handlePickFolder()}
              className="inline-flex h-8 w-8 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              aria-label="发送文件夹"
            >
              <FolderUp size={16} strokeWidth={1.75} />
            </button>
          </Tooltip>
        </div>
      </header>

      {/* Pinned Group Announcement Strip */}
      {conversation.conv_type === "group" && group && group.announcement ? (
        <div className="shrink-0 border-b border-[var(--lm-border-subtle)] bg-[var(--lm-brand-soft)] px-5 py-2">
          <div className="flex items-start justify-between gap-3">
            <div
              className="flex min-w-0 flex-1 cursor-pointer items-start gap-2"
              onClick={() => setAnnouncementExpanded((v) => !v)}
            >
              <Pin
                size={13}
                strokeWidth={1.75}
                className="mt-0.5 shrink-0 text-[var(--lm-brand)]"
              />
              <div className="min-w-0 flex-1 text-xs text-[var(--lm-text-primary)]">
                <span className="mr-1.5 font-medium text-[var(--lm-brand)]">
                  群公告
                </span>
                <span
                  className={
                    announcementExpanded ? "whitespace-pre-wrap" : "line-clamp-1"
                  }
                >
                  {group.announcement}
                </span>
              </div>
            </div>
            <div className="flex shrink-0 items-center gap-3 text-[11px]">
              {latestAnnouncementMsg ? (
                <button
                  type="button"
                  onClick={() =>
                    onOpenGroupReadStatus(
                      group.group_id,
                      latestAnnouncementMsg.msg_id,
                    )
                  }
                  className="font-medium text-[var(--lm-brand)] hover:underline"
                >
                  已读名单
                </button>
              ) : null}
              <button
                type="button"
                onClick={() => onOpenGroupManage("announcement")}
                className="text-[var(--lm-text-secondary)] hover:text-[var(--lm-text-primary)]"
              >
                编辑
              </button>
            </div>
          </div>
        </div>
      ) : null}

      {/* Pre-synced Offline Notice Strip */}
      {offlineBannerText ? (
        <div className="shrink-0 border-b border-[var(--lm-border-subtle)] bg-[#FFF7EB] px-5 py-2 text-xs text-[#A85500] dark:bg-[#3A2B18] dark:text-[#FFBE73]">
          <span className="font-medium">对方离线留言：</span>
          {offlineBannerText}
        </div>
      ) : null}

      {/* History Date/Search Jump Strip */}
      {isHistoryWindow && onReturnToLatest ? (
        <div className="flex shrink-0 items-center justify-between gap-2 border-b border-[var(--lm-border-subtle)] bg-[var(--lm-brand-soft)] px-5 py-1.5 text-xs text-[var(--lm-text-primary)]">
          <span>正在查看定位的历史聊天记录片段</span>
          <button
            type="button"
            onClick={() => void onReturnToLatest(conversation.conv_id)}
            className="font-medium text-[var(--lm-brand)] hover:underline"
          >
            回到最新消息
          </button>
        </div>
      ) : null}

      {/* Virtualized Message Stream */}
      <div
        ref={scrollParentRef}
        className="relative flex-1 overflow-y-auto px-5 py-4"
      >
        {messages.length === 0 ? (
          <div className="flex h-full flex-col items-center justify-center text-center">
            <p className="text-xs text-[var(--lm-text-muted)]">
              暂无消息记录，可直接输入文字、Ctrl+V 粘贴图片或拖入文件/文件夹
            </p>
          </div>
        ) : (
          <div
            style={{
              height: `${virtualizer.getTotalSize()}px`,
              width: "100%",
              position: "relative",
            }}
          >
            {virtualizer.getVirtualItems().map((vRow) => {
              const msg = messages[vRow.index];
              if (!msg) return null;
              const isSelf = msg.sender_uid === selfUserId;
              const quoted = msg.reply_to_id
                ? messagesById.get(msg.reply_to_id)
                : undefined;
              const isHighlighted = highlightedMsgId === msg.msg_id;

              return (
                <div
                  key={msg.msg_id}
                  data-index={vRow.index}
                  ref={virtualizer.measureElement}
                  style={{
                    position: "absolute",
                    top: 0,
                    left: 0,
                    width: "100%",
                    transform: `translateY(${vRow.start}px)`,
                  }}
                  className="pb-4"
                >
                  {msg.status === "recalled" ? (
                    <div className="flex justify-center py-1">
                      <span className="text-[11px] text-[var(--lm-text-muted)]">
                        {isSelf ? "你撤回了一条消息" : `${msg.sender_name} 撤回了一条消息`}
                      </span>
                    </div>
                  ) : msg.msg_type === "system" ? (
                    <div className="flex justify-center py-1">
                      <div className="flex max-w-lg items-center gap-2 rounded-lg bg-[var(--lm-surface)] px-3.5 py-2 text-xs text-[var(--lm-text-secondary)]">
                        <Pin
                          size={13}
                          strokeWidth={1.75}
                          className="shrink-0 text-[var(--lm-brand)]"
                        />
                        <span className="whitespace-pre-wrap">{msg.content}</span>
                        {conversation.conv_type === "group" && group ? (
                          <button
                            type="button"
                            onClick={() =>
                              onOpenGroupReadStatus(group.group_id, msg.msg_id)
                            }
                            className="ml-1 shrink-0 font-medium text-[var(--lm-brand)] hover:underline"
                          >
                            已读明细
                          </button>
                        ) : null}
                      </div>
                    </div>
                  ) : (
                    <div
                      className={`group/msg flex items-start gap-2.5 rounded-lg px-1.5 py-1 transition-colors ${
                        isSelf ? "flex-row-reverse" : "flex-row"
                      } ${isHighlighted ? "bg-[var(--lm-brand-soft)]" : ""}`}
                    >
                      <Avatar
                        name={msg.sender_name}
                        size="sm"
                        variant={
                          conversation.conv_type === "self_chat" ? "self" : "user"
                        }
                      />

                      <div
                        className={`flex min-w-0 max-w-[82%] flex-col sm:max-w-[72%] ${
                          isSelf ? "items-end" : "items-start"
                        }`}
                      >
                        {/* Sender & time */}
                        <div
                          className={`mb-1 flex items-center gap-2 text-[11px] text-[var(--lm-text-muted)] ${
                            isSelf ? "flex-row-reverse" : "flex-row"
                          }`}
                        >
                          <span>{isSelf ? "我" : msg.sender_name}</span>
                          <span className="tabular-nums">
                            {formatShortTime(msg.created_at)}
                          </span>
                        </div>

                        {/* Bubble + Hover Toolbar */}
                        <div
                          className={`flex items-center gap-1.5 ${
                            isSelf ? "flex-row-reverse" : "flex-row"
                          }`}
                        >
                          <div className="min-w-0">
                            {msg.msg_type === "text" ? (
                              <div
                                className={`rounded-lg px-3.5 py-2 text-[13.5px] leading-[1.6] text-[var(--lm-text-primary)] ${
                                  isSelf
                                    ? "bg-[var(--lm-bubble-out)]"
                                    : "bg-[var(--lm-bubble-in)]"
                                }`}
                              >
                                {msg.reply_to_id ? (
                                  <button
                                    type="button"
                                    onClick={() =>
                                      jumpToMessage(msg.reply_to_id!)
                                    }
                                    className="mb-2 block w-full rounded border-l-2 border-[var(--lm-brand)] bg-black/[0.04] px-2.5 py-1 text-left text-[11px] text-[var(--lm-text-secondary)] transition hover:bg-black/[0.07] dark:bg-white/[0.06] dark:hover:bg-white/[0.1]"
                                  >
                                    <div className="font-medium text-[var(--lm-text-primary)]">
                                      {quoted?.sender_name ?? "历史消息"}
                                    </div>
                                    <div className="line-clamp-1">
                                      {quoted
                                        ? quoted.status === "recalled"
                                          ? "[消息已撤回]"
                                          : quoted.content
                                        : "点击定位原消息"}
                                    </div>
                                  </button>
                                ) : null}

                                <p className="break-words whitespace-pre-wrap">
                                  {msg.content}
                                </p>
                              </div>
                            ) : (
                              <div className="space-y-2">
                                {msg.msg_type === "folder" &&
                                msg.transfers.length === 0 ? (
                                  <FolderSummaryCard content={msg.content} />
                                ) : null}

                                {msg.transfers.length === 0 &&
                                msg.msg_type !== "folder" ? (
                                  <div className="flex items-center gap-2.5 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-3.5 py-2.5 text-xs text-[var(--lm-text-primary)]">
                                    <FileText
                                      size={18}
                                      strokeWidth={1.75}
                                      className="text-[var(--lm-brand)]"
                                    />
                                    <span className="truncate font-medium">
                                      {msg.content}
                                    </span>
                                  </div>
                                ) : null}

                                {msg.transfers.slice(0, 6).map((ft) => {
                                  const imgSrc = ft.local_path
                                    ? imageCache[ft.local_path]
                                    : undefined;
                                  const live = liveProgress[ft.transfer_id];
                                  const transferred =
                                    ft.state === "done"
                                      ? ft.total_size
                                      : (live?.transferred_bytes ?? ft.transferred);
                                  const total = live?.total_bytes ?? ft.total_size;
                                  const pct =
                                    total > 0
                                      ? Math.min(
                                          100,
                                          Math.round((transferred / total) * 100),
                                        )
                                      : ft.state === "done"
                                        ? 100
                                        : 0;
                                  const stateMeta = TRANSFER_STATE_META[ft.state];

                                  if (imgSrc && ft.state !== "pending_manual") {
                                    const lbIdx = conversationImages.findIndex(
                                      (it) => it.id === ft.transfer_id,
                                    );
                                    return (
                                      <div
                                        key={ft.transfer_id}
                                        className="overflow-hidden rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)]"
                                      >
                                        <button
                                          type="button"
                                          onClick={() => {
                                            if (lbIdx >= 0)
                                              setLightboxIndex(lbIdx);
                                          }}
                                          className="block max-w-xs overflow-hidden focus:outline-none"
                                        >
                                          <img
                                            src={imgSrc}
                                            alt={ft.file_name}
                                            className="max-h-60 w-auto object-cover transition hover:opacity-95"
                                          />
                                        </button>
                                        <div className="flex items-center justify-between gap-2 px-2.5 py-1.5 text-[11px] text-[var(--lm-text-muted)]">
                                          <span className="truncate">
                                            {ft.file_name}
                                          </span>
                                          <span className="shrink-0 tabular-nums">
                                            {formatBytes(ft.total_size)}
                                          </span>
                                        </div>
                                      </div>
                                    );
                                  }

                                  return (
                                    <div
                                      key={ft.transfer_id}
                                      className="w-full max-w-80 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-3"
                                    >
                                      <div className="flex items-start gap-2.5">
                                        <span className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-md bg-[var(--lm-brand-soft)] text-[var(--lm-brand)]">
                                          {ft.rel_path ? (
                                            <Folder size={18} strokeWidth={1.75} />
                                          ) : (
                                            <FileText size={18} strokeWidth={1.75} />
                                          )}
                                        </span>
                                        <div className="min-w-0 flex-1">
                                          <div className="truncate text-[13px] font-medium text-[var(--lm-text-primary)]">
                                            {ft.file_name}
                                          </div>
                                          <div className="mt-0.5 flex items-center gap-2 text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                                            <span>{formatBytes(total)}</span>
                                            <span
                                              className={`rounded px-1.5 py-0 text-[10px] leading-4 font-medium ${stateMeta.badgeClass}`}
                                            >
                                              {stateMeta.label}
                                            </span>
                                            {live?.speed_bytes_per_sec &&
                                            ft.state === "transferring" ? (
                                              <span className="text-[var(--lm-brand)]">
                                                {formatSpeed(
                                                  live.speed_bytes_per_sec,
                                                )}
                                              </span>
                                            ) : null}
                                          </div>
                                        </div>
                                      </div>

                                      {ft.state === "transferring" ||
                                      ft.state === "queued" ? (
                                        <div className="mt-2.5 flex items-center gap-2">
                                          <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-[var(--lm-surface)]">
                                            <div
                                              className="h-full rounded-full bg-[var(--lm-brand)] transition-all"
                                              style={{ width: `${pct}%` }}
                                            />
                                          </div>
                                          <span className="text-[10px] text-[var(--lm-text-muted)] tabular-nums">
                                            {pct}%
                                          </span>
                                        </div>
                                      ) : null}

                                      {ft.state === "pending_manual" ? (
                                        <div className="mt-2.5 flex items-center gap-1.5 border-t border-[var(--lm-border-subtle)] pt-2.5">
                                          <button
                                            type="button"
                                            onClick={() =>
                                              void onAcceptTransfer(
                                                ft.transfer_id,
                                              )
                                            }
                                            className="inline-flex h-7 flex-1 items-center justify-center gap-1 rounded-md bg-[var(--lm-brand)] px-2 text-[11px] font-medium text-white hover:bg-[var(--lm-brand-hover)]"
                                          >
                                            <Check size={12} strokeWidth={2} />
                                            接收
                                          </button>
                                          <button
                                            type="button"
                                            onClick={() =>
                                              void handleSaveAsPending(ft)
                                            }
                                            className="inline-flex h-7 flex-1 items-center justify-center gap-1 rounded-md border border-[var(--lm-border)] px-2 text-[11px] text-[var(--lm-text-primary)] hover:bg-[var(--lm-hover)]"
                                          >
                                            <FolderOpen
                                              size={12}
                                              strokeWidth={1.75}
                                            />
                                            另存为
                                          </button>
                                          <button
                                            type="button"
                                            onClick={() =>
                                              void onRejectTransfer(
                                                ft.transfer_id,
                                              )
                                            }
                                            className="inline-flex h-7 items-center justify-center rounded-md border border-[var(--lm-border)] px-2 text-[11px] text-[#D83931] hover:bg-[#FEECEB] dark:text-[#FF827D] dark:hover:bg-[#422325]"
                                          >
                                            拒收
                                          </button>
                                        </div>
                                      ) : null}

                                      {ft.state === "done" && ft.local_path ? (
                                        <div className="mt-2 flex items-center gap-1 border-t border-[var(--lm-border-subtle)] pt-2">
                                          <button
                                            type="button"
                                            onClick={() =>
                                              void onOpenFile(ft.local_path)
                                            }
                                            className="inline-flex h-6 items-center gap-1 rounded px-2 text-[11px] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                                          >
                                            <ExternalLink
                                              size={12}
                                              strokeWidth={1.75}
                                            />
                                            打开
                                          </button>
                                          <button
                                            type="button"
                                            onClick={() =>
                                              void onRevealFile(ft.local_path)
                                            }
                                            className="inline-flex h-6 items-center gap-1 rounded px-2 text-[11px] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                                          >
                                            <FolderSearch
                                              size={12}
                                              strokeWidth={1.75}
                                            />
                                            定位文件
                                          </button>
                                        </div>
                                      ) : null}

                                      {ft.state === "queued" ||
                                      ft.state === "transferring" ? (
                                        <div className="mt-2 flex justify-end">
                                          <button
                                            type="button"
                                            onClick={() =>
                                              void onCancelTransfer(
                                                ft.transfer_id,
                                              )
                                            }
                                            className="text-[11px] text-[var(--lm-text-muted)] hover:text-[#D83931]"
                                          >
                                            取消
                                          </button>
                                        </div>
                                      ) : null}
                                    </div>
                                  );
                                })}

                                {msg.transfers.length > 6 ? (
                                  <div className="text-[11px] text-[var(--lm-text-muted)]">
                                    另有 {msg.transfers.length - 6} 项，可在「传输」查看全部进度
                                  </div>
                                ) : null}
                              </div>
                            )}
                          </div>

                          {/* Feishu-style quiet hover actions */}
                          <div className="hidden shrink-0 items-center gap-0.5 rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-0.5 shadow-xs group-hover/msg:flex">
                            <Tooltip label="引用" side="top">
                              <button
                                type="button"
                                onClick={() => {
                                  setReplyTo(msg);
                                  persistDraftDebounced(
                                    conversation.conv_id,
                                    inputText,
                                    msg.msg_id,
                                  );
                                }}
                                className="inline-flex h-6 w-6 items-center justify-center rounded text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                                aria-label="引用"
                              >
                                <CornerUpLeft size={13} strokeWidth={1.75} />
                              </button>
                            </Tooltip>

                            {msg.msg_type === "text" ? (
                              <Tooltip label="复制" side="top">
                                <button
                                  type="button"
                                  onClick={() => {
                                    void navigator.clipboard.writeText(
                                      msg.content,
                                    );
                                    onNotify("已复制");
                                  }}
                                  className="inline-flex h-6 w-6 items-center justify-center rounded text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                                  aria-label="复制"
                                >
                                  <Copy size={13} strokeWidth={1.75} />
                                </button>
                              </Tooltip>
                            ) : null}

                            <Tooltip label="转发" side="top">
                              <button
                                type="button"
                                onClick={() => onOpenForward(msg)}
                                className="inline-flex h-6 w-6 items-center justify-center rounded text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                                aria-label="转发"
                              >
                                <Forward size={13} strokeWidth={1.75} />
                              </button>
                            </Tooltip>

                            {isSelf ? (
                              <Tooltip label="撤回" side="top">
                                <button
                                  type="button"
                                  onClick={() => void onRecallMessage(msg.msg_id)}
                                  className="inline-flex h-6 w-6 items-center justify-center rounded text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                                  aria-label="撤回"
                                >
                                  <Undo2 size={13} strokeWidth={1.75} />
                                </button>
                              </Tooltip>
                            ) : null}

                            {isSelf &&
                            (msg.status === "failed" ||
                              msg.status === "sent") ? (
                              <Tooltip label="重发" side="top">
                                <button
                                  type="button"
                                  onClick={() => void onRetryMessage(msg.msg_id)}
                                  className="inline-flex h-6 w-6 items-center justify-center rounded text-[#C86600] hover:bg-[#FFF3E5] dark:text-[#FFB156] dark:hover:bg-[#3F2E1A]"
                                  aria-label="重发"
                                >
                                  <RotateCw size={13} strokeWidth={1.75} />
                                </button>
                              </Tooltip>
                            ) : null}

                            <Tooltip label="删除" side="top">
                              <button
                                type="button"
                                onClick={() => void onDeleteMessage(msg.msg_id)}
                                className="inline-flex h-6 w-6 items-center justify-center rounded text-[var(--lm-text-secondary)] hover:bg-[#FEECEB] hover:text-[#D83931] dark:hover:bg-[#422325] dark:hover:text-[#FF827D]"
                                aria-label="删除"
                              >
                                <Trash2 size={13} strokeWidth={1.75} />
                              </button>
                            </Tooltip>
                          </div>
                        </div>

                        {/* Read / Unread Receipt Line (DingTalk / Feishu clean style) */}
                        {isSelf && conversation.conv_type !== "self_chat" ? (
                          <div className="mt-1 flex items-center gap-1 text-[11px]">
                            {msg.status === "failed" ? (
                              <button
                                type="button"
                                onClick={() => void onRetryMessage(msg.msg_id)}
                                className="inline-flex items-center gap-1 text-[#D83931] hover:underline dark:text-[#FF827D]"
                              >
                                <AlertCircle size={12} strokeWidth={1.75} />
                                发送失败，点击重发
                              </button>
                            ) : conversation.conv_type === "group" && group ? (
                              <button
                                type="button"
                                onClick={() =>
                                  onOpenGroupReadStatus(
                                    group.group_id,
                                    msg.msg_id,
                                  )
                                }
                                className="inline-flex items-center gap-1 text-[var(--lm-text-muted)] tabular-nums hover:text-[var(--lm-brand)]"
                              >
                                <CheckCheck size={12} strokeWidth={1.75} />
                                {msg.read_count}/{groupTargetCount} 已读
                              </button>
                            ) : msg.status === "read" || msg.read_count > 0 ? (
                              <span className="inline-flex items-center gap-1 text-[var(--lm-text-muted)]">
                                <CheckCheck
                                  size={12}
                                  strokeWidth={1.75}
                                  className="text-[#2EA121]"
                                />
                                已读
                              </span>
                            ) : msg.status === "delivered" ? (
                              <span className="inline-flex items-center gap-1 text-[var(--lm-brand)]">
                                <Check size={12} strokeWidth={1.75} />
                                未读
                              </span>
                            ) : msg.status === "sent" ? (
                              <span className="inline-flex items-center gap-1 text-[var(--lm-text-muted)]">
                                离线暂存
                              </span>
                            ) : (
                              <span className="text-[var(--lm-text-muted)]">
                                发送中...
                              </span>
                            )}
                          </div>
                        ) : null}
                      </div>
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </div>

      {/* Drag-and-drop overlay */}
      {isDragging ? (
        <div className="pointer-events-none absolute inset-3 z-40 flex flex-col items-center justify-center rounded-xl border-2 border-dashed border-[var(--lm-brand)] bg-[var(--lm-brand-soft)] backdrop-blur-xs">
          <UploadCloud
            size={32}
            strokeWidth={1.75}
            className="mb-2 text-[var(--lm-brand)]"
          />
          <p className="text-sm font-medium text-[var(--lm-text-primary)]">
            松开发送给「{conversation.title}」
          </p>
          <p className="mt-1 text-xs text-[var(--lm-text-secondary)]">
            松开后可确认文件数量与总大小
          </p>
        </div>
      ) : null}

      {/* Feishu / DingTalk Borderless Full-Bleed Composer */}
      <footer className="shrink-0 border-t border-[var(--lm-border)] bg-[var(--lm-canvas-bg)]">
        {replyTo ? (
          <div className="flex items-center justify-between gap-2 border-b border-[var(--lm-border-subtle)] bg-[var(--lm-canvas-subtle)] px-4 py-1.5 text-xs">
            <div className="min-w-0 truncate text-[var(--lm-text-secondary)]">
              <span className="mr-1.5 font-medium text-[var(--lm-text-primary)]">
                回复 {replyTo.sender_name}：
              </span>
              {replyTo.content}
            </div>
            <button
              type="button"
              onClick={() => {
                setReplyTo(null);
                persistDraftDebounced(conversation.conv_id, inputText, null);
              }}
              className="inline-flex h-5 w-5 shrink-0 items-center justify-center rounded text-[var(--lm-text-muted)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              aria-label="取消引用"
            >
              <X size={13} strokeWidth={1.75} />
            </button>
          </div>
        ) : null}

        {/* Composer icon strip */}
        <div className="flex h-9 items-center justify-between px-3">
          <div className="flex items-center gap-0.5">
            <Tooltip label="发送文件" shortcut="Ctrl+O" side="top">
              <button
                type="button"
                onClick={() => void handlePickFiles()}
                className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                aria-label="发送文件"
              >
                <Paperclip size={16} strokeWidth={1.75} />
              </button>
            </Tooltip>

            <Tooltip label="发送文件夹" side="top">
              <button
                type="button"
                onClick={() => void handlePickFolder()}
                className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                aria-label="发送文件夹"
              >
                <FolderUp size={16} strokeWidth={1.75} />
              </button>
            </Tooltip>

            <div className="mx-1 h-3.5 w-px bg-[var(--lm-border)]" />

            <div className="relative">
              <Tooltip label="发送震动提醒" side="top">
                <button
                  type="button"
                  onClick={() => {
                    if (conversation.conv_type !== "dm" || !peer) {
                      onNotify("请在同事单聊窗口中使用震动提醒");
                      return;
                    }
                    setNudgePopoverOpen((v) => !v);
                  }}
                  className={`inline-flex h-7 w-7 items-center justify-center rounded-md transition ${
                    nudgePopoverOpen
                      ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand)]"
                      : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  }`}
                  aria-label="发送震动提醒"
                >
                  <Bell size={16} strokeWidth={1.75} />
                </button>
              </Tooltip>

              {nudgePopoverOpen && peer ? (
                <div className="absolute bottom-9 left-0 z-40 w-72 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-3 shadow-xl">
                  <div className="mb-1.5 flex items-center justify-between">
                    <span className="text-xs font-semibold text-[var(--lm-text-primary)]">
                      震动呼唤 · {conversation.title}
                    </span>
                    <button
                      type="button"
                      onClick={() => setNudgePopoverOpen(false)}
                      className="text-[var(--lm-text-muted)] hover:text-[var(--lm-text-primary)]"
                      aria-label="关闭"
                    >
                      <X size={13} strokeWidth={1.75} />
                    </button>
                  </div>
                  <p className="mb-2 text-[11px] text-[var(--lm-text-muted)]">
                    对方最小化到托盘也能弹出置顶提醒（15 秒冷却；忙碌/勿扰自动静默）。
                  </p>
                  <textarea
                    value={nudgeText}
                    onChange={(e) => setNudgeText(e.target.value)}
                    rows={2}
                    maxLength={200}
                    placeholder="可选：输入紧急呼唤文案（留空则发送默认提醒）..."
                    className="w-full resize-none rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] p-2 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
                  />
                  <div className="mt-2 flex items-center justify-between">
                    <span className="text-[10px] text-[var(--lm-text-muted)] tabular-nums">
                      {nudgeText.length}/200
                    </span>
                    <button
                      type="button"
                      disabled={nudgeBusy}
                      onClick={() => void handleSendNudge()}
                      className="inline-flex h-7 items-center gap-1 rounded-md bg-[var(--lm-brand)] px-3 text-xs font-medium text-white hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
                    >
                      <Send size={12} strokeWidth={1.75} />
                      {nudgeBusy ? "发送中..." : "立即震动提醒"}
                    </button>
                  </div>
                </div>
              ) : null}
            </div>

            <Tooltip label="屏幕截图" shortcut="Ctrl+Alt+A" side="top">
              <button
                type="button"
                onClick={() => onNotify("屏幕截图与滚动长截屏功能即将开放")}
                className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                aria-label="屏幕截图"
              >
                <Scissors size={16} strokeWidth={1.75} />
              </button>
            </Tooltip>
          </div>
        </div>

        {/* Borderless transparent textarea */}
        <div className="px-4">
          <textarea
            value={inputText}
            onChange={(e) => {
              const next = e.target.value;
              setInputText(next);
              persistDraftDebounced(
                conversation.conv_id,
                next,
                replyTo?.msg_id ?? null,
              );
            }}
            onKeyDown={handleInputKeyDown}
            onPaste={(e) => void handlePaste(e)}
            rows={3}
            placeholder={`发送给 ${conversation.title}...`}
            className="max-h-36 min-h-16 w-full resize-none border-0 bg-transparent p-0 text-[13.5px] leading-relaxed text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:outline-none"
          />
        </div>

        {/* Quiet footer bar */}
        <div className="flex h-10 items-center justify-end gap-3 px-4 pb-1">
          <button
            type="button"
            onClick={() =>
              onChangeSendMode(sendMode === "enter" ? "ctrl_enter" : "enter")
            }
            className="truncate text-[11px] whitespace-nowrap text-[var(--lm-text-muted)] transition hover:text-[var(--lm-text-secondary)]"
          >
            {showBackButton
              ? sendMode === "enter"
                ? "Enter 发送"
                : "Ctrl+Enter 发送"
              : sendMode === "enter"
                ? "Enter 发送 / Shift+Enter 换行"
                : "Ctrl+Enter 发送 / Enter 换行"}
          </button>

          <button
            type="button"
            disabled={sending || !inputText.trim()}
            onClick={() => void handleSubmit()}
            className="inline-flex h-7 shrink-0 items-center justify-center whitespace-nowrap rounded-md bg-[var(--lm-brand)] px-4 text-xs font-medium text-white transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-40"
          >
            发送
          </button>
        </div>
      </footer>

      {pendingDropItems ? (
        <DropConfirmModal
          targetTitle={conversation.title}
          items={pendingDropItems}
          onCancel={() => setPendingDropItems(null)}
          onConfirm={async () => {
            const paths = pendingDropItems.map((i) => i.path);
            setPendingDropItems(null);
            await onSendFiles(conversation.conv_id, paths);
          }}
        />
      ) : null}

      {pendingPaste ? (
        <PasteImageModal
          targetTitle={conversation.title}
          previewUrl={pendingPaste.previewUrl}
          fileName={pendingPaste.fileName}
          sizeBytes={pendingPaste.sizeBytes}
          onCancel={() => setPendingPaste(null)}
          onConfirm={async () => {
            const payload = pendingPaste;
            setPendingPaste(null);
            await onSendPastedImage(
              conversation.conv_id,
              payload.fileName,
              payload.bytes,
            );
          }}
        />
      ) : null}

      {lightboxIndex !== null && conversationImages.length > 0 ? (
        <ImageLightbox
          items={conversationImages}
          initialIndex={lightboxIndex}
          onClose={() => setLightboxIndex(null)}
          onNotify={onNotify}
        />
      ) : null}
    </main>

    {drawerOpen ? (
      <ChatDrawer
        convId={conversation.conv_id}
        messages={messages}
        initialTab={drawerTab}
        onClose={() => setDrawerOpen(false)}
        onJumpToMessageId={(mid) => jumpToMessage(mid)}
        onJumpToDate={async (year, month, day) => {
          if (onJumpToDate) {
            await onJumpToDate(conversation.conv_id, year, month, day);
          }
        }}
        onOpenImagePath={(localPath) => {
          const idx = conversationImages.findIndex(
            (img) => img.localPath === localPath,
          );
          if (idx >= 0) {
            setLightboxIndex(idx);
          } else {
            void onOpenFile(localPath);
          }
        }}
        onOpenFile={onOpenFile}
        onRevealFile={onRevealFile}
      />
    ) : null}
    </div>
  );
}

function FolderSummaryCard({ content }: { content: string }) {
  const info = parseFolderSummary(content);
  return (
    <div className="flex w-full max-w-72 items-center gap-2.5 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-3">
      <span className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-md bg-[#FFF3E5] text-[#E37318] dark:bg-[#3F2E1A] dark:text-[#FFB156]">
        <Folder size={18} strokeWidth={1.75} />
      </span>
      <div className="min-w-0 flex-1">
        <div className="truncate text-[13px] font-medium text-[var(--lm-text-primary)]">
          {info.folderName}
        </div>
        <div className="mt-0.5 text-[11px] text-[var(--lm-text-muted)] tabular-nums">
          {info.totalFiles !== undefined
            ? `共 ${info.totalFiles} 个文件 · ${formatBytes(info.totalBytes ?? 0)}`
            : "文件夹流式传输"}
        </div>
      </div>
    </div>
  );
}
