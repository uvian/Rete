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
  BellRing,
  CalendarSearch,
  Camera,
  Check,
  CheckCheck,
  Copy,
  CornerUpLeft,
  ExternalLink,
  File,
  Folder,
  FolderOpen,
  FolderSearch,
  FolderUp,
  Forward,
  Megaphone,
  MessageSquare,
  Monitor,
  Paperclip,
  RotateCw,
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
  const [sendMode, setSendMode] = useState<"enter" | "ctrl_enter">("enter");
  const [sending, setSending] = useState(false);
  const [highlightedMsgId, setHighlightedMsgId] = useState<string | null>(null);
  const [announcementExpanded, setAnnouncementExpanded] = useState(false);

  // Drag-and-drop & paste preview states
  const [isDragging, setIsDragging] = useState(false);
  const [pendingDropItems, setPendingDropItems] = useState<
    DroppedItemInfoDto[] | null
  >(null);
  const [pendingPaste, setPendingPaste] = useState<PendingPasteImage | null>(
    null,
  );

  // Inline image previews cache (localPath -> data URL) & Lightbox state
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

  // Restore persisted draft whenever conversation changes (including after tray WebView rebuild!)
  useEffect(() => {
    const convId = conversation?.conv_id ?? null;
    if (activeConvIdRef.current !== convId) {
      activeConvIdRef.current = convId;
      setInputText(draft?.content ?? "");
      if (draft?.reply_to_id) {
        const quoted = messagesById.get(draft.reply_to_id) ?? null;
        setReplyTo(quoted);
      } else {
        setReplyTo(null);
      }
      setAnnouncementExpanded(false);
      setHighlightedMsgId(null);
    }
  }, [conversation?.conv_id, draft?.content, draft?.reply_to_id, messagesById]);

  // Cleanup paste object URL
  useEffect(() => {
    return () => {
      if (pendingPaste?.previewUrl) {
        URL.revokeObjectURL(pendingPaste.previewUrl);
      }
    };
  }, [pendingPaste]);

  // Debounced SQLite draft persistence
  const persistDraftDebounced = useCallback(
    (convId: string, content: string, replyId: string | null) => {
      onSaveDraftLocal(convId, content, replyId);
      if (draftTimerRef.current !== null) {
        window.clearTimeout(draftTimerRef.current);
      }
      draftTimerRef.current = window.setTimeout(() => {
        void limesApi.saveDraft(convId, content, replyId).catch(() => {});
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

  // Load image previews for completed image transfers in current conversation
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
            .catch(() => {
              // File moved or unsupported format; silently fall back to file card
            });
        }
      }
    }
  }, [messages]);

  // Native Tauri v2 drag-drop subscription for folder/file pre-send confirmation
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

  // Virtualizer setup (dynamic height measurement)
  const virtualizer = useVirtualizer({
    count: messages.length,
    getScrollElement: () => scrollParentRef.current,
    estimateSize: () => 84,
    overscan: 10,
    getItemKey: (index) => messages[index]?.msg_id ?? index,
  });

  // Scroll to bottom when switching conversation or new message arrives
  const prevCountRef = useRef(0);
  const prevConvForScrollRef = useRef<string | null>(null);
  useEffect(() => {
    const convId = conversation?.conv_id ?? null;
    if (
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
  }, [conversation?.conv_id, messages.length, virtualizer]);

  const jumpToMessage = (msgId: string) => {
    const idx = messages.findIndex((m) => m.msg_id === msgId);
    if (idx < 0) {
      onNotify("原消息不在当前已加载列表中");
      return;
    }
    virtualizer.scrollToIndex(idx, { align: "center" });
    setHighlightedMsgId(msgId);
    window.setTimeout(() => {
      setHighlightedMsgId((cur) => (cur === msgId ? null : cur));
    }, 1800);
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
    const dest = await limesApi.pickSavePath(transfer.file_name);
    if (dest) {
      await onAcceptTransfer(transfer.transfer_id, dest);
    }
  };

  // Global shortcut Ctrl+O for picking files inside active chat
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

  if (!conversation) {
    return (
      <main className="flex flex-1 flex-col items-center justify-center bg-slate-50/70 p-8 text-center dark:bg-slate-950/60">
        <div className="mb-3 inline-flex h-12 w-12 items-center justify-center rounded-2xl border border-slate-200 bg-white text-indigo-600 shadow-2xs dark:border-slate-800 dark:bg-slate-900 dark:text-indigo-400">
          <MessageSquare size={22} strokeWidth={1.75} />
        </div>
        <h2 className="text-sm font-semibold text-slate-800 dark:text-slate-200">
          选择左侧会话开始办公协作
        </h2>
        <p className="mt-1 max-w-sm text-xs text-slate-500 dark:text-slate-400">
          零外网局域网高速传输 · 支持拖放整个文件夹流式发送、Ctrl+V 截图预览、单聊/群聊已读回执与免建群批量群发。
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
    <main className="relative flex flex-1 flex-col overflow-hidden bg-slate-50/70 dark:bg-slate-950/60">
      {/* Chat Header */}
      <header className="flex h-14 shrink-0 items-center justify-between gap-4 border-b border-slate-200 bg-white px-5 dark:border-slate-800 dark:bg-slate-900">
        <div className="flex min-w-0 items-center gap-3">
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

          <div className="min-w-0">
            <div className="flex items-center gap-2">
              <h1 className="truncate text-sm font-semibold text-slate-900 dark:text-slate-100">
                {conversation.title}
              </h1>

              {conversation.conv_type === "group" && group ? (
                <span className="shrink-0 rounded-md bg-slate-100 px-1.5 py-0.5 text-[11px] font-medium text-slate-600 tabular-nums dark:bg-slate-800 dark:text-slate-300">
                  {group.members.length} 人
                </span>
              ) : null}

              {conversation.conv_type === "dm" && peer ? (
                <>
                  <span
                    className={`shrink-0 rounded-md border px-1.5 py-0.5 text-[10px] font-medium ${
                      peer.is_online
                        ? PRESENCE_META[peer.presence].badgeClass
                        : "border-slate-200 bg-slate-100 text-slate-500 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-400"
                    }`}
                  >
                    {peer.is_online ? PRESENCE_META[peer.presence].label : "离线"}
                  </span>
                  {routeMeta ? (
                    <span
                      className={`shrink-0 rounded-md border px-1.5 py-0.5 text-[10px] font-medium ${routeMeta.pillClass}`}
                    >
                      {routeMeta.label}
                    </span>
                  ) : null}
                  {hasDesktop ? (
                    <Tooltip label="电脑端在线" side="bottom">
                      <Monitor
                        size={14}
                        strokeWidth={1.75}
                        className="shrink-0 text-slate-400"
                      />
                    </Tooltip>
                  ) : null}
                  {hasAndroid ? (
                    <Tooltip label="安卓端在线" side="bottom">
                      <Smartphone
                        size={14}
                        strokeWidth={1.75}
                        className="shrink-0 text-slate-400"
                      />
                    </Tooltip>
                  ) : null}
                </>
              ) : null}
            </div>

            {peer?.status_text ? (
              <p className="truncate text-[11px] text-slate-500 dark:text-slate-400">
                {peer.status_text}
              </p>
            ) : conversation.conv_type === "self_chat" ? (
              <p className="truncate text-[11px] text-slate-500 dark:text-slate-400">
                同账号自有设备局域网加密同步 · 支持本地留档与跨端互传
              </p>
            ) : null}
          </div>
        </div>

        {/* Right header toolbar (uniform h-8 controls, Lucide 1.75px) */}
        <div className="flex shrink-0 items-center gap-1">
          {conversation.conv_type === "group" && group ? (
            <>
              <Tooltip label="发布 / 查看置顶群公告" side="bottom">
                <button
                  type="button"
                  onClick={() => onOpenGroupManage("announcement")}
                  className="inline-flex h-8 items-center gap-1.5 rounded-lg px-2.5 text-xs font-medium text-slate-600 transition hover:bg-slate-100 hover:text-slate-900 dark:text-slate-300 dark:hover:bg-slate-800 dark:hover:text-slate-100"
                >
                  <Megaphone size={15} strokeWidth={1.75} />
                  群公告
                </button>
              </Tooltip>
              <Tooltip label="群成员与离线补齐" side="bottom">
                <button
                  type="button"
                  onClick={() => onOpenGroupManage("members")}
                  className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-600 transition hover:bg-slate-100 hover:text-slate-900 dark:text-slate-300 dark:hover:bg-slate-800 dark:hover:text-slate-100"
                  aria-label="群成员管理"
                >
                  <Users size={16} strokeWidth={1.75} />
                </button>
              </Tooltip>
              <div className="mx-1 h-4 w-px bg-slate-200 dark:bg-slate-800" />
            </>
          ) : null}

          <Tooltip label="全局检索与日历跳转 (Session 6B 预留)" shortcut="Ctrl+K" side="bottom">
            <button
              type="button"
              onClick={onOpenGlobalSearch}
              className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-600 transition hover:bg-slate-100 hover:text-slate-900 dark:text-slate-300 dark:hover:bg-slate-800 dark:hover:text-slate-100"
              aria-label="日历与消息检索"
            >
              <CalendarSearch size={16} strokeWidth={1.75} />
            </button>
          </Tooltip>

          <Tooltip label="发送文件" shortcut="Ctrl+O" side="bottom">
            <button
              type="button"
              onClick={() => void handlePickFiles()}
              className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-600 transition hover:bg-slate-100 hover:text-slate-900 dark:text-slate-300 dark:hover:bg-slate-800 dark:hover:text-slate-100"
              aria-label="发送文件"
            >
              <Paperclip size={16} strokeWidth={1.75} />
            </button>
          </Tooltip>

          <Tooltip label="流式发送整个文件夹" side="bottom">
            <button
              type="button"
              onClick={() => void handlePickFolder()}
              className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-600 transition hover:bg-slate-100 hover:text-slate-900 dark:text-slate-300 dark:hover:bg-slate-800 dark:hover:text-slate-100"
              aria-label="流式发送文件夹"
            >
              <FolderUp size={16} strokeWidth={1.75} />
            </button>
          </Tooltip>
        </div>
      </header>

      {/* Pinned Group Announcement Banner */}
      {conversation.conv_type === "group" && group && group.announcement ? (
        <div className="shrink-0 border-b border-indigo-200/80 bg-indigo-50/80 px-5 py-2.5 dark:border-indigo-500/25 dark:bg-indigo-500/10">
          <div className="flex items-start justify-between gap-3">
            <div
              className="flex min-w-0 flex-1 cursor-pointer items-start gap-2"
              onClick={() => setAnnouncementExpanded((v) => !v)}
            >
              <Megaphone
                size={15}
                strokeWidth={1.75}
                className="mt-0.5 shrink-0 text-indigo-600 dark:text-indigo-400"
              />
              <div className="min-w-0 flex-1 text-xs text-indigo-950 dark:text-indigo-100">
                <span className="mr-1.5 font-semibold">置顶群公告：</span>
                <span className={announcementExpanded ? "whitespace-pre-wrap" : "line-clamp-1"}>
                  {group.announcement}
                </span>
              </div>
            </div>
            <div className="flex shrink-0 items-center gap-2">
              {latestAnnouncementMsg ? (
                <button
                  type="button"
                  onClick={() =>
                    onOpenGroupReadStatus(
                      group.group_id,
                      latestAnnouncementMsg.msg_id,
                    )
                  }
                  className="text-[11px] font-medium text-indigo-700 hover:underline dark:text-indigo-300"
                >
                  已读名单
                </button>
              ) : null}
              <button
                type="button"
                onClick={() => onOpenGroupManage("announcement")}
                className="text-[11px] font-medium text-indigo-700 hover:underline dark:text-indigo-300"
              >
                编辑
              </button>
            </div>
          </div>
        </div>
      ) : null}

      {/* Pre-synced Offline Notice Banner */}
      {offlineBannerText ? (
        <div className="shrink-0 border-b border-amber-200/80 bg-amber-50/80 px-5 py-2 text-xs text-amber-900 dark:border-amber-500/25 dark:bg-amber-500/10 dark:text-amber-200">
          <span className="font-semibold">对方离线留言：</span>
          {offlineBannerText}（发送文本将自动进入离线补发队列）
        </div>
      ) : null}

      {/* Virtualized Message Timeline */}
      <div
        ref={scrollParentRef}
        className="relative flex-1 overflow-y-auto px-5 py-4"
      >
        {messages.length === 0 ? (
          <div className="flex h-full flex-col items-center justify-center text-center">
            <p className="text-xs text-slate-400 dark:text-slate-500">
              暂无消息记录 · 可直接输入文字、按 Ctrl+V 粘贴截图或拖入文件/文件夹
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
                  className="pb-3.5"
                >
                  {/* Recalled / System centered notice */}
                  {msg.status === "recalled" ? (
                    <div className="flex justify-center py-1">
                      <span className="rounded-full bg-slate-200/70 px-3 py-1 text-[11px] text-slate-500 dark:bg-slate-800 dark:text-slate-400">
                        {isSelf ? "你撤回了一条消息" : `${msg.sender_name} 撤回了一条消息`}
                      </span>
                    </div>
                  ) : msg.msg_type === "system" ? (
                    <div className="flex justify-center py-1">
                      <div className="flex max-w-lg items-center gap-2 rounded-xl border border-indigo-200/70 bg-indigo-50/70 px-3.5 py-2 text-xs text-indigo-900 dark:border-indigo-500/25 dark:bg-indigo-500/10 dark:text-indigo-200">
                        <Megaphone size={14} strokeWidth={1.75} className="shrink-0" />
                        <span className="whitespace-pre-wrap">{msg.content}</span>
                        {conversation.conv_type === "group" && group ? (
                          <button
                            type="button"
                            onClick={() =>
                              onOpenGroupReadStatus(group.group_id, msg.msg_id)
                            }
                            className="ml-1 shrink-0 font-medium text-indigo-600 hover:underline dark:text-indigo-300"
                          >
                            已读明细
                          </button>
                        ) : null}
                      </div>
                    </div>
                  ) : (
                    <div
                      className={`group/msg flex items-start gap-2.5 rounded-xl px-1.5 py-1 transition-colors ${
                        isSelf ? "flex-row-reverse" : "flex-row"
                      } ${
                        isHighlighted
                          ? "bg-indigo-100/80 dark:bg-indigo-500/20"
                          : ""
                      }`}
                    >
                      <Avatar
                        name={msg.sender_name}
                        size="sm"
                        variant={
                          conversation.conv_type === "self_chat" ? "self" : "user"
                        }
                      />

                      <div
                        className={`flex max-w-[74%] flex-col ${
                          isSelf ? "items-end" : "items-start"
                        }`}
                      >
                        {/* Sender name & time */}
                        <div
                          className={`mb-1 flex items-center gap-2 text-[11px] text-slate-400 ${
                            isSelf ? "flex-row-reverse" : "flex-row"
                          }`}
                        >
                          <span className="font-medium text-slate-500 dark:text-slate-400">
                            {isSelf ? "我" : msg.sender_name}
                          </span>
                          <span className="tabular-nums">
                            {formatShortTime(msg.created_at)}
                          </span>
                        </div>

                        {/* Bubble + Hover Toolbar Row */}
                        <div
                          className={`flex items-end gap-2 ${
                            isSelf ? "flex-row-reverse" : "flex-row"
                          }`}
                        >
                          {/* Main Message Content */}
                          <div className="min-w-0">
                            {msg.msg_type === "text" ? (
                              <div
                                className={`rounded-2xl px-3.5 py-2.5 text-[13px] leading-relaxed shadow-2xs ${
                                  isSelf
                                    ? "rounded-tr-sm bg-indigo-600 text-white dark:bg-indigo-500"
                                    : "rounded-tl-sm border border-slate-200/90 bg-white text-slate-800 dark:border-slate-700/80 dark:bg-slate-800 dark:text-slate-100"
                                }`}
                              >
                                {msg.reply_to_id ? (
                                  <button
                                    type="button"
                                    onClick={() =>
                                      jumpToMessage(msg.reply_to_id!)
                                    }
                                    className={`mb-2 block w-full rounded-lg border-l-2 px-2.5 py-1.5 text-left text-[11px] transition ${
                                      isSelf
                                        ? "border-indigo-200 bg-indigo-700/50 text-indigo-100 hover:bg-indigo-700/70"
                                        : "border-indigo-500 bg-slate-100 text-slate-600 hover:bg-slate-200/80 dark:bg-slate-900/70 dark:text-slate-300"
                                    }`}
                                  >
                                    <div className="font-semibold">
                                      回复 {quoted?.sender_name ?? "历史消息"}
                                    </div>
                                    <div className="line-clamp-1 opacity-90">
                                      {quoted
                                        ? quoted.status === "recalled"
                                          ? "[消息已撤回]"
                                          : quoted.content
                                        : "点击尝试定位原消息"}
                                    </div>
                                  </button>
                                ) : null}

                                <p className="break-words whitespace-pre-wrap">
                                  {msg.content}
                                </p>
                              </div>
                            ) : (
                              /* File / Folder / Image Card(s) */
                              <div className="space-y-2">
                                {msg.msg_type === "folder" &&
                                msg.transfers.length === 0 ? (
                                  <FolderSummaryCard content={msg.content} />
                                ) : null}

                                {msg.transfers.length === 0 &&
                                msg.msg_type !== "folder" ? (
                                  <div className="flex items-center gap-3 rounded-xl border border-slate-200 bg-white px-3.5 py-2.5 text-xs text-slate-700 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200">
                                    <File size={18} strokeWidth={1.75} className="text-indigo-500" />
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
                                        className="overflow-hidden rounded-xl border border-slate-200 bg-white shadow-2xs dark:border-slate-700 dark:bg-slate-800"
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
                                        <div className="flex items-center justify-between gap-2 px-2.5 py-1.5 text-[11px] text-slate-500 dark:text-slate-400">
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
                                      className="w-76 rounded-xl border border-slate-200 bg-white p-3 shadow-2xs dark:border-slate-700 dark:bg-slate-800"
                                    >
                                      <div className="flex items-start gap-2.5">
                                        <span className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-indigo-50 text-indigo-600 dark:bg-indigo-500/15 dark:text-indigo-300">
                                          {ft.rel_path ? (
                                            <Folder size={18} strokeWidth={1.75} />
                                          ) : (
                                            <File size={18} strokeWidth={1.75} />
                                          )}
                                        </span>
                                        <div className="min-w-0 flex-1">
                                          <div className="truncate text-xs font-semibold text-slate-900 dark:text-slate-100">
                                            {ft.file_name}
                                          </div>
                                          <div className="mt-0.5 flex items-center gap-2 text-[11px] text-slate-500 tabular-nums dark:text-slate-400">
                                            <span>{formatBytes(total)}</span>
                                            <span
                                              className={`rounded border px-1 py-0 text-[10px] leading-4 ${stateMeta.badgeClass}`}
                                            >
                                              {stateMeta.label}
                                            </span>
                                            {live?.speed_bytes_per_sec &&
                                            ft.state === "transferring" ? (
                                              <span className="text-indigo-600 dark:text-indigo-400">
                                                {formatSpeed(
                                                  live.speed_bytes_per_sec,
                                                )}
                                              </span>
                                            ) : null}
                                          </div>
                                        </div>
                                      </div>

                                      {/* Progress bar */}
                                      {ft.state === "transferring" ||
                                      ft.state === "queued" ? (
                                        <div className="mt-2.5 flex items-center gap-2">
                                          <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-slate-100 dark:bg-slate-700">
                                            <div
                                              className="h-full rounded-full bg-indigo-600 transition-all dark:bg-indigo-500"
                                              style={{ width: `${pct}%` }}
                                            />
                                          </div>
                                          <span className="text-[10px] text-slate-500 tabular-nums">
                                            {pct}%
                                          </span>
                                        </div>
                                      ) : null}

                                      {/* Action buttons: Pending Large File [Accept / Save As / Reject] OR Done [Open / Reveal] */}
                                      {ft.state === "pending_manual" ? (
                                        <div className="mt-2.5 flex items-center gap-1.5 border-t border-slate-100 pt-2.5 dark:border-slate-700">
                                          <button
                                            type="button"
                                            onClick={() =>
                                              void onAcceptTransfer(
                                                ft.transfer_id,
                                              )
                                            }
                                            className="inline-flex h-7 flex-1 items-center justify-center gap-1 rounded-lg bg-indigo-600 px-2 text-[11px] font-medium text-white hover:bg-indigo-700 dark:bg-indigo-500"
                                          >
                                            <Check size={12} strokeWidth={2} />
                                            接收
                                          </button>
                                          <button
                                            type="button"
                                            onClick={() =>
                                              void handleSaveAsPending(ft)
                                            }
                                            className="inline-flex h-7 flex-1 items-center justify-center gap-1 rounded-lg border border-slate-200 bg-white px-2 text-[11px] font-medium text-slate-700 hover:bg-slate-50 dark:border-slate-600 dark:bg-slate-700 dark:text-slate-200"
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
                                            className="inline-flex h-7 items-center justify-center rounded-lg border border-slate-200 bg-white px-2 text-[11px] font-medium text-rose-600 hover:bg-rose-50 dark:border-slate-600 dark:bg-slate-700 dark:text-rose-400"
                                          >
                                            拒收
                                          </button>
                                        </div>
                                      ) : null}

                                      {ft.state === "done" && ft.local_path ? (
                                        <div className="mt-2.5 flex items-center gap-1.5 border-t border-slate-100 pt-2 dark:border-slate-700">
                                          <button
                                            type="button"
                                            onClick={() =>
                                              void onOpenFile(ft.local_path)
                                            }
                                            className="inline-flex h-7 items-center gap-1 rounded-md px-2 text-[11px] font-medium text-slate-600 hover:bg-slate-100 dark:text-slate-300 dark:hover:bg-slate-700"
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
                                            className="inline-flex h-7 items-center gap-1 rounded-md px-2 text-[11px] font-medium text-slate-600 hover:bg-slate-100 dark:text-slate-300 dark:hover:bg-slate-700"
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
                                            className="text-[11px] font-medium text-slate-500 hover:text-rose-600 dark:text-slate-400"
                                          >
                                            取消传输
                                          </button>
                                        </div>
                                      ) : null}
                                    </div>
                                  );
                                })}

                                {msg.transfers.length > 6 ? (
                                  <div className="text-[11px] text-slate-500 dark:text-slate-400">
                                    另有 {msg.transfers.length - 6} 个文件，可在「传输中心」查看全部进度
                                  </div>
                                ) : null}
                              </div>
                            )}
                          </div>

                          {/* Hover Action Bar */}
                          <div className="hidden shrink-0 items-center gap-0.5 rounded-lg border border-slate-200 bg-white/95 p-0.5 shadow-xs group-hover/msg:flex dark:border-slate-700 dark:bg-slate-800/95">
                            <Tooltip label="引用回复" side="top">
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
                                className="inline-flex h-6 w-6 items-center justify-center rounded-md text-slate-500 hover:bg-slate-100 hover:text-slate-900 dark:text-slate-400 dark:hover:bg-slate-700 dark:hover:text-slate-100"
                                aria-label="引用回复"
                              >
                                <CornerUpLeft size={13} strokeWidth={1.75} />
                              </button>
                            </Tooltip>

                            {msg.msg_type === "text" ? (
                              <Tooltip label="复制文本" side="top">
                                <button
                                  type="button"
                                  onClick={() => {
                                    void navigator.clipboard.writeText(
                                      msg.content,
                                    );
                                    onNotify("已复制到剪贴板");
                                  }}
                                  className="inline-flex h-6 w-6 items-center justify-center rounded-md text-slate-500 hover:bg-slate-100 hover:text-slate-900 dark:text-slate-400 dark:hover:bg-slate-700 dark:hover:text-slate-100"
                                  aria-label="复制文本"
                                >
                                  <Copy size={13} strokeWidth={1.75} />
                                </button>
                              </Tooltip>
                            ) : null}

                            <Tooltip label="转发" side="top">
                              <button
                                type="button"
                                onClick={() => onOpenForward(msg)}
                                className="inline-flex h-6 w-6 items-center justify-center rounded-md text-slate-500 hover:bg-slate-100 hover:text-slate-900 dark:text-slate-400 dark:hover:bg-slate-700 dark:hover:text-slate-100"
                                aria-label="转发"
                              >
                                <Forward size={13} strokeWidth={1.75} />
                              </button>
                            </Tooltip>

                            {isSelf ? (
                              <Tooltip label="撤回消息" side="top">
                                <button
                                  type="button"
                                  onClick={() => void onRecallMessage(msg.msg_id)}
                                  className="inline-flex h-6 w-6 items-center justify-center rounded-md text-slate-500 hover:bg-slate-100 hover:text-slate-900 dark:text-slate-400 dark:hover:bg-slate-700 dark:hover:text-slate-100"
                                  aria-label="撤回消息"
                                >
                                  <Undo2 size={13} strokeWidth={1.75} />
                                </button>
                              </Tooltip>
                            ) : null}

                            {isSelf &&
                            (msg.status === "failed" ||
                              msg.status === "sent") ? (
                              <Tooltip label="重新发送" side="top">
                                <button
                                  type="button"
                                  onClick={() => void onRetryMessage(msg.msg_id)}
                                  className="inline-flex h-6 w-6 items-center justify-center rounded-md text-amber-600 hover:bg-amber-50 dark:text-amber-400 dark:hover:bg-amber-500/20"
                                  aria-label="重新发送"
                                >
                                  <RotateCw size={13} strokeWidth={1.75} />
                                </button>
                              </Tooltip>
                            ) : null}

                            <Tooltip label="本地删除" side="top">
                              <button
                                type="button"
                                onClick={() => void onDeleteMessage(msg.msg_id)}
                                className="inline-flex h-6 w-6 items-center justify-center rounded-md text-slate-500 hover:bg-rose-50 hover:text-rose-600 dark:text-slate-400 dark:hover:bg-rose-500/20 dark:hover:text-rose-300"
                                aria-label="本地删除"
                              >
                                <Trash2 size={13} strokeWidth={1.75} />
                              </button>
                            </Tooltip>
                          </div>
                        </div>

                        {/* Read / Unread & Delivery Feedback Row */}
                        {isSelf && conversation.conv_type !== "self_chat" ? (
                          <div className="mt-1 flex items-center gap-1.5 text-[11px]">
                            {msg.status === "failed" ? (
                              <button
                                type="button"
                                onClick={() => void onRetryMessage(msg.msg_id)}
                                className="inline-flex items-center gap-1 font-medium text-rose-600 hover:underline dark:text-rose-400"
                              >
                                <AlertCircle size={12} strokeWidth={1.75} />
                                发送失败 · 点击重发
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
                                className="inline-flex items-center gap-1 text-slate-400 tabular-nums transition hover:text-indigo-600 dark:hover:text-indigo-400"
                              >
                                <CheckCheck size={12} strokeWidth={1.75} />
                                {msg.read_count}/{groupTargetCount} 已读
                              </button>
                            ) : msg.status === "read" || msg.read_count > 0 ? (
                              <span className="inline-flex items-center gap-1 text-indigo-600 dark:text-indigo-400">
                                <CheckCheck size={12} strokeWidth={1.75} />
                                已读
                              </span>
                            ) : msg.status === "delivered" ? (
                              <span className="inline-flex items-center gap-1 text-slate-400">
                                <Check size={12} strokeWidth={1.75} />
                                未读 · 已送达
                              </span>
                            ) : msg.status === "sent" ? (
                              <span className="inline-flex items-center gap-1 text-amber-600 dark:text-amber-400">
                                <Check size={12} strokeWidth={1.75} />
                                离线暂存（待对方上线补发）
                              </span>
                            ) : (
                              <span className="text-slate-400">发送中...</span>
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

      {/* Drag-and-drop visual overlay */}
      {isDragging ? (
        <div className="pointer-events-none absolute inset-3 z-40 flex flex-col items-center justify-center rounded-2xl border-2 border-dashed border-indigo-500 bg-indigo-50/90 backdrop-blur-xs dark:border-indigo-400 dark:bg-slate-900/90">
          <UploadCloud
            size={36}
            strokeWidth={1.75}
            className="mb-2 text-indigo-600 dark:text-indigo-400"
          />
          <p className="text-sm font-semibold text-indigo-950 dark:text-indigo-100">
            松开鼠标，预览并确认发送给「{conversation.title}」
          </p>
          <p className="mt-1 text-xs text-indigo-700/80 dark:text-indigo-300/80">
            支持任意文件与整个文件夹，拖入后将先展示文件数与总体积防止误拖
          </p>
        </div>
      ) : null}

      {/* Composer */}
      <footer className="shrink-0 border-t border-slate-200 bg-white px-4 pt-2 pb-3 dark:border-slate-800 dark:bg-slate-900">
        {/* Quoted reply banner */}
        {replyTo ? (
          <div className="mb-2 flex items-center justify-between gap-2 rounded-lg border border-slate-200 bg-slate-50 px-3 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-800/70">
            <div className="min-w-0 truncate text-slate-600 dark:text-slate-300">
              <span className="mr-1.5 font-semibold text-indigo-600 dark:text-indigo-400">
                回复 {replyTo.sender_name}:
              </span>
              {replyTo.content}
            </div>
            <button
              type="button"
              onClick={() => {
                setReplyTo(null);
                persistDraftDebounced(conversation.conv_id, inputText, null);
              }}
              className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded text-slate-400 hover:bg-slate-200/70 hover:text-slate-700 dark:hover:bg-slate-700"
              aria-label="取消引用"
            >
              <X size={13} strokeWidth={1.75} />
            </button>
          </div>
        ) : null}

        {/* Composer Toolbar */}
        <div className="mb-1.5 flex h-8 items-center justify-between">
          <div className="flex items-center gap-1">
            <Tooltip label="选择文件发送" shortcut="Ctrl+O" side="top">
              <button
                type="button"
                onClick={() => void handlePickFiles()}
                className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-500 transition hover:bg-slate-100 hover:text-slate-900 dark:text-slate-400 dark:hover:bg-slate-800 dark:hover:text-slate-100"
                aria-label="选择文件发送"
              >
                <Paperclip size={16} strokeWidth={1.75} />
              </button>
            </Tooltip>

            <Tooltip label="流式发送文件夹" side="top">
              <button
                type="button"
                onClick={() => void handlePickFolder()}
                className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-500 transition hover:bg-slate-100 hover:text-slate-900 dark:text-slate-400 dark:hover:bg-slate-800 dark:hover:text-slate-100"
                aria-label="流式发送文件夹"
              >
                <FolderUp size={16} strokeWidth={1.75} />
              </button>
            </Tooltip>

            <div className="mx-1 h-4 w-px bg-slate-200 dark:bg-slate-800" />

            <Tooltip label="震动呼唤弹窗 (Session 6B 预留)" side="top">
              <button
                type="button"
                onClick={() =>
                  onNotify("自定义文案震动独立置顶弹窗将在 Session 6B 上线")
                }
                className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-500 transition hover:bg-slate-100 hover:text-slate-900 dark:text-slate-400 dark:hover:bg-slate-800 dark:hover:text-slate-100"
                aria-label="震动呼唤"
              >
                <BellRing size={16} strokeWidth={1.75} />
              </button>
            </Tooltip>

            <Tooltip label="Win32 原生超级截图 (Session 7B 预留)" shortcut="Ctrl+Alt+A" side="top">
              <button
                type="button"
                onClick={() =>
                  onNotify("Win32 原生超级截图与滚动长截屏将在 Session 7B/7C 上线")
                }
                className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-500 transition hover:bg-slate-100 hover:text-slate-900 dark:text-slate-400 dark:hover:bg-slate-800 dark:hover:text-slate-100"
                aria-label="超级截图"
              >
                <Camera size={16} strokeWidth={1.75} />
              </button>
            </Tooltip>
          </div>

          <button
            type="button"
            onClick={() =>
              setSendMode((m) => (m === "enter" ? "ctrl_enter" : "enter"))
            }
            className="text-[11px] text-slate-400 transition hover:text-slate-600 dark:hover:text-slate-300"
          >
            {sendMode === "enter"
              ? "Enter 发送 · Shift+Enter 换行"
              : "Ctrl+Enter 发送 · Enter 换行"}
          </button>
        </div>

        {/* Input + Primary Send CTA */}
        <div className="flex items-end gap-2">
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
            rows={2}
            placeholder={`发消息给 ${conversation.title}（支持 Ctrl+V 粘贴截图预览、拖入文件/文件夹）...`}
            className="max-h-36 min-h-14 flex-1 resize-none rounded-xl border border-slate-200 bg-slate-50 px-3 py-2 text-[13px] leading-relaxed text-slate-900 placeholder:text-slate-400 focus:border-indigo-500 focus:bg-white focus:outline-none dark:border-slate-700 dark:bg-slate-800/80 dark:text-slate-100 dark:focus:border-indigo-400"
          />

          <button
            type="button"
            disabled={sending || !inputText.trim()}
            onClick={() => void handleSubmit()}
            className="inline-flex h-9 shrink-0 items-center justify-center gap-1.5 rounded-xl bg-indigo-600 px-4 text-xs font-medium text-white shadow-2xs transition hover:bg-indigo-700 disabled:opacity-45 dark:bg-indigo-500 dark:hover:bg-indigo-600"
          >
            <Send size={14} strokeWidth={1.75} />
            发送
          </button>
        </div>
      </footer>

      {/* Drop Confirmation Modal (Anti-Accidental Folder Drop) */}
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

      {/* Ctrl+V Clipboard Image Preview Modal */}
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

      {/* Built-in Image Lightbox */}
      {lightboxIndex !== null && conversationImages.length > 0 ? (
        <ImageLightbox
          items={conversationImages}
          initialIndex={lightboxIndex}
          onClose={() => setLightboxIndex(null)}
          onNotify={onNotify}
        />
      ) : null}
    </main>
  );
}

function FolderSummaryCard({ content }: { content: string }) {
  const info = parseFolderSummary(content);
  return (
    <div className="flex w-72 items-center gap-3 rounded-xl border border-slate-200 bg-white p-3 shadow-2xs dark:border-slate-700 dark:bg-slate-800">
      <span className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-amber-50 text-amber-600 dark:bg-amber-500/15 dark:text-amber-300">
        <Folder size={18} strokeWidth={1.75} />
      </span>
      <div className="min-w-0 flex-1">
        <div className="truncate text-xs font-semibold text-slate-900 dark:text-slate-100">
          {info.folderName}
        </div>
        <div className="mt-0.5 text-[11px] text-slate-500 tabular-nums dark:text-slate-400">
          {info.totalFiles !== undefined
            ? `共 ${info.totalFiles} 个文件 · ${formatBytes(info.totalBytes ?? 0)}`
            : "文件夹流式传输"}
        </div>
      </div>
    </div>
  );
}
