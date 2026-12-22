import {
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ClipboardEvent,
  type KeyboardEvent,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import {
  AlertCircle,
  ArrowDown,
  BarChart3,
  Bell,
  BookMarked,
  BookmarkPlus,
  Check,
  CheckCheck,
  ChevronLeft,
  ClipboardCheck,
  Copy,
  CornerUpLeft,
  Dices,
  Download,
  ExternalLink,
  Eye,
  FileText,
  Folder,
  FolderOpen,
  FolderSearch,
  FolderUp,
  Forward,
  Image as ImageIcon,
  Monitor,
  Paperclip,
  Pin,
  RotateCcw,
  RotateCw,
  ScanText,
  Scissors,
  Search,
  Send,
  Smartphone,
  Smile,
  SmilePlus,
  Trash2,
  Undo2,
  Upload,
  UploadCloud,
  Users,
  X,
} from "lucide-react";
import {
  DEFAULT_EMPTY_STATE_QUOTE,
  getWallpaperPresetStyle,
  WALLPAPER_PRESETS,
} from "../lib/appearance";
import { useCasMediaSrc } from "../lib/casMediaCache";
import {
  classifyTransferCard,
  CONNECTION_META,
  formatBytes,
  formatDateDivider,
  formatShortTime,
  formatSpeed,
  isImageName,
  localDayKey,
  MISSING_LOCAL_BADGE,
  ON_DEMAND_TRANSFER_BADGE,
  PRESENCE_META,
  TRANSFER_STATE_META,
} from "../lib/format";
import { getCachedThumbnail } from "../lib/imageThumbCache";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import type {
  ConversationDto,
  CustomStickerDto,
  DraftDto,
  DroppedItemInfoDto,
  FontSizePreset,
  GroupDto,
  LiveTransferProgress,
  MessageDto,
  PeerDto,
  PollMode,
  QuickPhraseDto,
  ReplyPreviewDto,
  StickerMetaDto,
  TransferDto,
} from "../types/limes";
import {
  AckNoticeCard,
  CreatePollModal,
  CreateRaffleModal,
  LiveRaffleCard,
  PollJielongCard,
  type CreateRaffleSubmitPayload,
} from "./CollabCards";
import { EmojiStickerPicker } from "./EmojiStickerPicker";
import { ImageLightbox, type LightboxImageItem } from "./ImageLightbox";
import { DropConfirmModal, PasteImageModal } from "./Modals";
import { AnchoredPopover } from "./ui/AnchoredPopover";
import { OcrResultModal, type OcrTargetRequest } from "./OcrResultModal";
import { QuickPhrasePopover } from "./QuickPhrasePopover";
import {
  FloatingReactionPopover,
  QuickReactionCapsule,
} from "./ReactionPickerBar";
import { Avatar } from "./ui/Avatar";
import { ContextMenu, type ContextMenuGroup } from "./ui/ContextMenu";
import { EmojiGlyph, EmojiText } from "./ui/EmojiGlyph";
import { LazyThumbImage } from "./ui/LazyThumbImage";
import { Tooltip } from "./ui/Tooltip";
import {
  formatTypingLabel,
  TypingDots,
  type TypingUserEntry,
} from "./ui/TypingDots";
import type { UnifiedSearchTab } from "./UnifiedSearchModal";

const COMPOSER_HEIGHT_STORAGE_KEY = "limes.desktop.composer_height";
const GROUP_MERGE_WINDOW_MS = 2 * 60 * 1000;

function getInitialComposerHeight(): number {
  try {
    const raw = localStorage.getItem(COMPOSER_HEIGHT_STORAGE_KEY);
    const parsed = Number(raw);
    if (Number.isFinite(parsed) && parsed >= 56 && parsed <= 300) {
      return Math.round(parsed);
    }
  } catch {
    // Ignore storage error
  }
  return 84;
}

interface ChatPaneProps {
  conversation: ConversationDto | null;
  peer: PeerDto | null;
  peersById: Map<string, PeerDto>;
  group: GroupDto | null;
  selfUserId: string;
  selfAvatarHash: string | null;
  messages: MessageDto[];
  draft: DraftDto | undefined;
  liveProgress: Record<string, LiveTransferProgress>;
  offlineNoticeOverride: string | null;
  typingUsers?: TypingUserEntry[];
  sendMode: "enter" | "ctrl_enter";
  onChangeSendMode: (mode: "enter" | "ctrl_enter") => void;
  isDark: boolean;
  fontSize: FontSizePreset;
  fontFamily: string;
  globalWallpaper: string;
  convWallpaperOverride: string | null;
  wallpaperOpacity: number;
  wallpaperBlur: number;
  wallpaperDarkDim: boolean;
  emptyStateQuote?: string;
  onUpdateConvWallpaper: (
    convId: string,
    wallpaperRef: string | null,
  ) => Promise<boolean>;
  hasMoreOlder: boolean;
  loadingOlder: boolean;
  onLoadOlderMessages: (convId: string) => Promise<void>;
  showBackButton?: boolean;
  onBack?: () => void;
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
  onSendPollCard: (payload: {
    convId: string;
    mode: PollMode;
    title: string;
    description: string;
    options: string[];
    replyToId: string | null;
  }) => Promise<void>;
  onConfirmAck: (msgId: string) => Promise<void>;
  onVotePoll: (msgId: string, optionIds: string[]) => Promise<void>;
  onSubmitJielong: (msgId: string, text: string) => Promise<void>;
  onClosePoll: (msgId: string) => Promise<void>;
  onSendRaffleCard: (
    payload: CreateRaffleSubmitPayload & { replyToId?: string | null },
  ) => Promise<void>;
  onJoinSignupRaffle: (msgId: string) => Promise<void>;
  onFinalizeSignupRaffle: (msgId: string) => Promise<void>;
  onDrawBlindBoxLot: (msgId: string) => Promise<void>;
  onRevealBlindBoxRaffle: (msgId: string) => Promise<void>;
  quickPhrases: QuickPhraseDto[];
  onUseQuickPhrase: (phraseId: string) => void;
  onOpenManagePhrases: () => void;
  pendingInsertText: { id: number; text: string } | null;
  onConsumePendingInsert: () => void;
  onSendFiles: (convId: string, paths: string[]) => Promise<void>;
  onSendPastedImage: (
    convId: string,
    fileName: string,
    bytes: number[],
  ) => Promise<void>;
  customStickers: CustomStickerDto[];
  uploadingSticker?: boolean;
  onSendSticker: (
    convId: string,
    sticker: CustomStickerDto,
    replyToId: string | null,
  ) => Promise<boolean>;
  onUploadSticker: () => Promise<void>;
  onDeleteSticker: (stickerId: string) => Promise<void>;
  onReorderStickers: (orderedIds: string[]) => Promise<void>;
  onSaveMessageAsSticker: (payload: {
    casHash?: string | null;
    localPath?: string | null;
    name?: string | null;
  }) => Promise<void>;
  onToggleReaction: (msgId: string, emoji: string) => Promise<void>;
  onRetryMessage: (msgId: string) => Promise<void>;
  onRecallMessage: (msgId: string) => Promise<void>;
  onDeleteMessage: (msgId: string) => Promise<void>;
  onOpenForward: (msg: MessageDto) => void;
  onOpenGroupReadStatus: (groupId: string, msgId: string) => void;
  onOpenGroupManage: (tab: "announcement" | "members") => void;
  onOpenChatSearch: (initialTab?: UnifiedSearchTab) => void;
  jumpTargetMsgId?: string | null;
  isHistoryWindow?: boolean;
  onConsumeJumpTarget?: () => void;
  onJumpToMessageAround?: (convId: string, msgId: string) => Promise<void>;
  onReturnToLatest?: (convId: string) => Promise<void>;
  onAcceptTransfer: (
    transferId: string,
    customSavePath?: string | null,
  ) => Promise<void>;
  onRejectTransfer: (transferId: string) => Promise<void>;
  onCancelTransfer: (transferId: string) => Promise<void>;
  promptedTransferIds?: ReadonlySet<string>;
  dismissedTransferIds?: ReadonlySet<string>;
  onRevealFile: (path: string) => Promise<void>;
  onOpenFile: (path: string) => Promise<void>;
  onSaveDraftLocal: (
    convId: string,
    content: string,
    replyToId: string | null,
  ) => void;
  onStartScreenshot: (hideMain: boolean) => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

interface PendingPasteImage {
  fileName: string;
  previewUrl: string;
  bytes: number[];
  sizeBytes: number;
}

function estimateTextLines(text: string): number {
  if (!text) return 1;
  const paragraphs = text.split("\n");
  let lines = 0;
  for (const p of paragraphs) {
    let weighted = 0;
    for (let i = 0; i < p.length; i += 1) {
      weighted += p.charCodeAt(i) > 0xff ? 1.85 : 1;
    }
    lines += Math.max(1, Math.ceil(weighted / 36));
  }
  return Math.min(lines, 24);
}

function estimateStreamItemSize(item: StreamItem | undefined): number {
  if (!item) return 72;
  if (item.kind === "date") return 36;
  const { msg, groupedWithPrev } = item;
  if (msg.status === "recalled" || msg.msg_type === "system") return 40;

  let height: number;
  const hasImageTransfer = msg.transfers.some(
    (ft) =>
      ft.state !== "pending_manual" &&
      (msg.msg_type === "image" || isImageName(ft.file_name)),
  );
  if (msg.sticker) {
    height = 156;
  } else if (hasImageTransfer || msg.msg_type === "image") {
    height = 268;
  } else if (msg.ack_card || msg.poll_card || msg.raffle_card) {
    height = 180;
  } else if (
    msg.msg_type === "file" ||
    msg.msg_type === "folder" ||
    msg.transfers.length > 0
  ) {
    height = 124;
  } else {
    const base = groupedWithPrev ? 26 : 50;
    height = base + estimateTextLines(msg.content) * 22;
  }

  if (msg.reply_to_id) height += 44;
  if (msg.reactions.length > 0) height += 30;
  return height;
}

type StreamItem =
  | { kind: "date"; key: string; label: string }
  | {
      kind: "message";
      key: string;
      msg: MessageDto;
      groupedWithPrev: boolean;
      groupedWithNext: boolean;
    };

function TelegramBubbleTail({
  isSelf,
  fill,
  stroke,
}: {
  isSelf: boolean;
  fill?: string;
  stroke?: string;
}) {
  const resolvedFill =
    fill ?? (isSelf ? "var(--lm-bubble-out)" : "var(--lm-bubble-in)");
  return (
    <svg
      width={9}
      height={10}
      viewBox="0 0 9 10"
      aria-hidden="true"
      className={`pointer-events-none absolute top-0 z-[2] ${
        isSelf ? "-right-[8px] -scale-x-100" : "-left-[8px]"
      }`}
    >
      <path
        d="M9 0H1.4C0.35 0 0 0.9 0.7 1.65C4.2 4.1 6.8 6.8 8 10H9V0Z"
        fill={resolvedFill}
      />
      {stroke ? (
        <path
          d="M9 0.5H1.4C0.45 0.5 0.25 1.15 0.75 1.68C4.15 4.05 6.72 6.72 7.95 9.85"
          fill="none"
          stroke={stroke}
          strokeWidth={1}
        />
      ) : null}
    </svg>
  );
}

function getBubbleRadiusClass(
  isSelf: boolean,
  groupedWithPrev: boolean,
  groupedWithNext: boolean,
): string {
  if (!groupedWithPrev) {
    if (groupedWithNext) {
      return isSelf
        ? "rounded-xl rounded-tr-none rounded-br-[5px]"
        : "rounded-xl rounded-tl-none rounded-bl-[5px]";
    }
    return isSelf
      ? "rounded-xl rounded-tr-none"
      : "rounded-xl rounded-tl-none";
  }
  if (groupedWithNext) {
    return isSelf
      ? "rounded-xl rounded-r-[5px]"
      : "rounded-xl rounded-l-[5px]";
  }
  return isSelf
    ? "rounded-xl rounded-tr-[5px]"
    : "rounded-xl rounded-tl-[5px]";
}

function parseFolderSummary(content: string): {
  folderName: string;
  totalFiles?: number;
  totalBytes?: number;
  localPath?: string;
} {
  try {
    const parsed = JSON.parse(content) as {
      folder_name?: string;
      total_files?: number;
      total_bytes?: number;
      local_path?: string;
    };
    if (parsed && typeof parsed.folder_name === "string") {
      return {
        folderName: parsed.folder_name,
        totalFiles: parsed.total_files,
        totalBytes: parsed.total_bytes,
        localPath:
          typeof parsed.local_path === "string" && parsed.local_path.trim()
            ? parsed.local_path.trim()
            : undefined,
      };
    }
  } catch {
    // Plain folder name fallback
  }
  return { folderName: content };
}

function hasUsableLocalTransferPath(ft: TransferDto): boolean {
  return (
    Boolean(ft.local_path && ft.local_path.trim().length > 0) &&
    (ft.local_exists || ft.state === "done" || ft.direction === "send")
  );
}

function stripTrailingPathSegments(rawPath: string, count: number): string {
  if (count <= 0) return rawPath;
  const trimmed = rawPath.replace(/[\\/]+$/, "");
  let current = trimmed;
  for (let i = 0; i < count; i += 1) {
    const idx = Math.max(current.lastIndexOf("\\"), current.lastIndexOf("/"));
    if (idx <= 0) return rawPath;
    // Preserve drive root like "D:\"
    if (idx === 2 && current[1] === ":") {
      return current.slice(0, 3);
    }
    current = current.slice(0, idx);
  }
  return current || rawPath;
}

function resolveFolderRootFromTransfer(ft: TransferDto): string {
  const local = ft.local_path.trim();
  const relSegments = ft.rel_path
    .split(/[\\/]/)
    .map((s) => s.trim())
    .filter(Boolean);
  if (relSegments.length > 1) {
    return stripTrailingPathSegments(local, relSegments.length - 1);
  }
  return stripTrailingPathSegments(local, 1);
}

interface ResolvedMessageMediaTarget {
  openPath: string | null;
  revealPath: string | null;
  lightboxId: string | null;
  imageTransfer: TransferDto | null;
  isFolder: boolean;
}

function resolveMessageMediaTarget(
  msg: MessageDto,
  preferredTransferId?: string | null,
): ResolvedMessageMediaTarget {
  if (preferredTransferId) {
    const exact = msg.transfers.find(
      (ft) => ft.transfer_id === preferredTransferId && hasUsableLocalTransferPath(ft),
    );
    if (exact) {
      const isImg =
        exact.is_image ||
        msg.msg_type === "image" ||
        isImageName(exact.file_name);
      return {
        openPath: exact.local_path,
        revealPath: exact.local_path,
        lightboxId: isImg ? exact.transfer_id : null,
        imageTransfer: isImg ? exact : null,
        isFolder: false,
      };
    }
  }

  if (msg.sticker) {
    const casPath = msg.sticker.local_path?.trim() || null;
    return {
      openPath: null,
      revealPath: casPath,
      lightboxId: `sticker:${msg.msg_id}`,
      imageTransfer: null,
      isFolder: false,
    };
  }

  const usableTransfers = msg.transfers.filter(hasUsableLocalTransferPath);

  if (msg.msg_type === "folder") {
    const summary = parseFolderSummary(msg.content);
    if (summary.localPath) {
      return {
        openPath: summary.localPath,
        revealPath: summary.localPath,
        lightboxId: null,
        imageTransfer: null,
        isFolder: true,
      };
    }
    const firstFt = usableTransfers[0];
    if (firstFt) {
      const folderRoot = resolveFolderRootFromTransfer(firstFt);
      return {
        openPath: folderRoot,
        revealPath: folderRoot,
        lightboxId: null,
        imageTransfer: null,
        isFolder: true,
      };
    }
  }

  const firstImg = usableTransfers.find(
    (ft) =>
      ft.is_image || msg.msg_type === "image" || isImageName(ft.file_name),
  );
  if (firstImg) {
    return {
      openPath: firstImg.local_path,
      revealPath: firstImg.local_path,
      lightboxId: firstImg.transfer_id,
      imageTransfer: firstImg,
      isFolder: false,
    };
  }

  const firstFile = usableTransfers[0];
  if (firstFile) {
    return {
      openPath: firstFile.local_path,
      revealPath: firstFile.local_path,
      lightboxId: null,
      imageTransfer: null,
      isFolder: false,
    };
  }

  return {
    openPath: null,
    revealPath: null,
    lightboxId: null,
    imageTransfer: null,
    isFolder: false,
  };
}

function buildReplyPreviewFromMessage(msg: MessageDto): ReplyPreviewDto {
  const isRecalled = msg.status === "recalled";
  if (isRecalled) {
    return {
      msg_id: msg.msg_id,
      sender_uid: msg.sender_uid,
      sender_name: msg.sender_name,
      msg_type: msg.msg_type,
      summary: "原消息已撤回",
      image_path: null,
      file_name: null,
      is_recalled: true,
      is_deleted: false,
    };
  }

  let summary = msg.content;
  let fileName: string | null = null;
  let imagePath: string | null = null;
  let resolvedType = msg.msg_type;

  if (msg.sticker) {
    resolvedType = "image";
    summary = msg.sticker.name ? `[表情] ${msg.sticker.name}` : "[表情]";
  } else if (msg.ack_card) {
    summary = msg.ack_card.title
      ? `[确认通知] ${msg.ack_card.title}`
      : `[确认通知] ${msg.content.replace(/\s+/g, " ").trim()}`;
  } else if (msg.poll_card) {
    summary = `${msg.poll_card.mode === "jielong" ? "[接龙]" : "[投票]"} ${msg.poll_card.title}`;
  } else if (msg.raffle_card) {
    summary = `${msg.raffle_card.mode === "blind_box" ? "[盲盒抽签]" : "[互动抓阄]"} ${msg.raffle_card.title}`;
  } else if (msg.msg_type === "folder") {
    const info = parseFolderSummary(msg.content);
    fileName = info.folderName;
    summary =
      info.totalFiles !== undefined && info.totalFiles > 0
        ? `[文件夹] ${info.folderName} (${info.totalFiles} 项)`
        : `[文件夹] ${info.folderName}`;
  } else if (msg.msg_type === "image" || (msg.msg_type === "file" && isImageName(msg.content))) {
    resolvedType = "image";
    fileName = msg.content || null;
    summary = msg.content ? `[图片] ${msg.content}` : "[图片]";
  } else if (msg.msg_type === "file") {
    fileName = msg.content || null;
    summary = `[文件] ${msg.content}`;
  } else {
    summary = msg.content.replace(/\s+/g, " ").trim();
  }

  const imgTransfer = msg.transfers.find(
    (ft) =>
      ft.local_path &&
      (ft.is_image || msg.msg_type === "image" || isImageName(ft.file_name)) &&
      (ft.state === "done" || ft.direction === "send"),
  );
  if (imgTransfer) {
    imagePath = imgTransfer.local_path;
    resolvedType = "image";
    fileName = fileName ?? imgTransfer.file_name;
  }

  return {
    msg_id: msg.msg_id,
    sender_uid: msg.sender_uid,
    sender_name: msg.sender_name,
    msg_type: resolvedType,
    summary,
    image_path: imagePath,
    file_name: fileName,
    is_recalled: false,
    is_deleted: false,
  };
}

export const ChatPane = memo(function ChatPane({
  conversation,
  peer,
  peersById,
  group,
  selfUserId,
  selfAvatarHash,
  messages,
  draft,
  liveProgress,
  offlineNoticeOverride,
  typingUsers = [],
  sendMode,
  onChangeSendMode,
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
  const [inputText, setInputText] = useState("");
  const [replyTo, setReplyTo] = useState<MessageDto | null>(null);
  const [sending, setSending] = useState(false);
  const [highlightedMsgId, setHighlightedMsgId] = useState<string | null>(null);
  const [announcementExpanded, setAnnouncementExpanded] = useState(false);
  const [nudgePopoverOpen, setNudgePopoverOpen] = useState(false);
  const [nudgeText, setNudgeText] = useState("");
  const [nudgeBusy, setNudgeBusy] = useState(false);
  const [peerPopoverOpen, setPeerPopoverOpen] = useState(false);
  const [wallpaperPopoverOpen, setWallpaperPopoverOpen] = useState(false);
  const [wallpaperBusy, setWallpaperBusy] = useState(false);
  const [wallpaperDataCache, setWallpaperDataCache] = useState<
    Record<string, string>
  >({});
  const [failedWallpapers, setFailedWallpapers] = useState<
    Record<string, boolean>
  >({});

  const [composerHeight, setComposerHeight] = useState<number>(
    getInitialComposerHeight,
  );
  const [resizingComposer, setResizingComposer] = useState(false);

  const [unreadBelowCount, setUnreadBelowCount] = useState(0);
  const [showScrollBottomBtn, setShowScrollBottomBtn] = useState(false);
  const [msgContextMenu, setMsgContextMenu] = useState<{
    msgId: string;
    transferId: string | null;
    x: number;
    y: number;
    selectedText: string;
  } | null>(null);
  const [contextReactionExpanded, setContextReactionExpanded] = useState(false);
  const [emojiPickerOpen, setEmojiPickerOpen] = useState(false);
  const [phrasePopoverOpen, setPhrasePopoverOpen] = useState(false);
  const [ackMode, setAckMode] = useState(false);
  const [ackTitle, setAckTitle] = useState("");
  const [createPollOpen, setCreatePollOpen] = useState(false);
  const [createRaffleOpen, setCreateRaffleOpen] = useState(false);
  const [floatingReaction, setFloatingReaction] = useState<{
    msgId: string;
    rect: { left: number; top: number; right: number; bottom: number };
  } | null>(null);

  const [isDragging, setIsDragging] = useState(false);
  const [pendingDropItems, setPendingDropItems] = useState<
    DroppedItemInfoDto[] | null
  >(null);
  const [pendingPaste, setPendingPaste] = useState<PendingPasteImage | null>(
    null,
  );
  const [ocrTarget, setOcrTarget] = useState<OcrTargetRequest | null>(null);

  const requestedWallpapersRef = useRef<Set<string>>(new Set());
  const [lightboxIndex, setLightboxIndex] = useState<number | null>(null);

  const scrollParentRef = useRef<HTMLDivElement>(null);
  const messagesRef = useRef(messages);
  messagesRef.current = messages;
  const peerAvatarBtnRef = useRef<HTMLButtonElement>(null);
  const wallpaperBtnRef = useRef<HTMLButtonElement>(null);
  const nudgeBtnRef = useRef<HTMLButtonElement>(null);
  const emojiBtnRef = useRef<HTMLButtonElement>(null);
  const phraseBtnRef = useRef<HTMLButtonElement>(null);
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
  const activeConvIdRef = useRef<string | null>(null);
  const isNearBottomRef = useRef(true);
  const pickingRef = useRef(false);
  const sendingStickerRef = useRef(false);
  const resizeCleanupRef = useRef<(() => void) | null>(null);
  const highlightTimerRef = useRef<number | null>(null);
  const innerMeasureRafRef = useRef<number | null>(null);
  const scrollBottomRafRef = useRef<number | null>(null);
  const scrollBottomRaf2Ref = useRef<number | null>(null);
  const jumpRafRef = useRef<number | null>(null);
  const [busyTransferIds, setBusyTransferIds] = useState<Set<string>>(
    () => new Set(),
  );
  const inFlightReactionsRef = useRef<Set<string>>(new Set());
  const inFlightRetriesRef = useRef<Set<string>>(new Set());
  const prependAnchorRef = useRef<{
    scrollHeight: number;
    scrollTop: number;
    firstMsgId: string | null;
  } | null>(null);

  const effectiveWallpaper = convWallpaperOverride ?? globalWallpaper ?? "none";

  // Load local image wallpaper into memory cache when needed (runs even when no conversation is selected)
  useEffect(() => {
    if (!effectiveWallpaper.startsWith("image:")) return;
    if (wallpaperDataCache[effectiveWallpaper]) return;
    if (requestedWallpapersRef.current.has(effectiveWallpaper)) return;
    if (!isTauriRuntime()) return;

    requestedWallpapersRef.current.add(effectiveWallpaper);
    void limesApi
      .readChatWallpaper(effectiveWallpaper)
      .then((dataUrl) => {
        setWallpaperDataCache((prev) => ({
          ...prev,
          [effectiveWallpaper]: dataUrl,
        }));
      })
      .catch((err) => {
        console.warn("Failed to load chat wallpaper:", err);
        setFailedWallpapers((prev) => ({
          ...prev,
          [effectiveWallpaper]: true,
        }));
      });
  }, [effectiveWallpaper, wallpaperDataCache]);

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
  }, [flushPendingDraft]);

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
      activeConvIdRef.current = convId;
      setInputText(draft?.content ?? "");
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
      setContextReactionExpanded(false);
      setEmojiPickerOpen(false);
      setPhrasePopoverOpen(false);
      setAckMode(false);
      setAckTitle("");
      setCreatePollOpen(false);
      setCreateRaffleOpen(false);
      setIsDragging(false);
      setPendingDropItems(null);
      setPendingPaste(null);
      setOcrTarget(null);
      setLightboxIndex(null);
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
  ]);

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

  const conversationImages = useMemo<LightboxImageItem[]>(() => {
    const list: LightboxImageItem[] = [];
    for (const m of messages) {
      if (m.status === "recalled") continue;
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

  useEffect(() => {
    const convId = conversation?.conv_id ?? null;
    if (!isTauriRuntime() || !convId) return;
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
                if (active && items.length > 0) {
                  setPendingDropItems(items);
                }
              })
              .catch((err) => {
                if (active) {
                  onNotify(`读取拖放文件信息失败：${String(err)}`, "error");
                }
              });
          }
        }
      })
      .then((fn) => {
        if (!active) {
          fn();
          return;
        }
        unlisten = fn;
      })
      .catch((err) => {
        console.warn("Failed to attach drag-drop listener:", err);
      });

    return () => {
      active = false;
      setIsDragging(false);
      unlisten?.();
    };
  }, [conversation?.conv_id, onNotify]);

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
          const cardPart = m.ack_card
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
  }, [conversation, onNotify]);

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
  }, [conversation, onNotify]);

  const handlePickConvWallpaperImage = async () => {
    if (!conversation || wallpaperBusy) return;
    if (!isTauriRuntime()) {
      onNotify("上传本地背景图片需在桌面客户端中运行");
      return;
    }
    setWallpaperBusy(true);
    try {
      const picked = await limesApi.pickImageFile("选择当前会话的背景图片");
      if (!picked) return;
      const wpRef = await limesApi.importChatWallpaper(picked);
      const ok = await onUpdateConvWallpaper(conversation.conv_id, wpRef);
      if (ok) {
        onNotify("已更新当前会话聊天背景");
      }
    } catch (err) {
      onNotify(`设置会话背景失败：${String(err)}`, "error");
    } finally {
      setWallpaperBusy(false);
    }
  };

  const handleSaveAsPending = async (transfer: TransferDto) => {
    if (!isTauriRuntime() || busyTransferIds.has(transfer.transfer_id)) return;
    setBusyTransferIds((prev) => new Set(prev).add(transfer.transfer_id));
    try {
      const dest = await limesApi.pickSavePath(transfer.file_name);
      if (dest) {
        await onAcceptTransfer(transfer.transfer_id, dest);
      }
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
    [conversation, onSaveDraftLocal, onSendSticker, replyTo?.msg_id],
  );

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

  const contextMenuMsg = useMemo(
    () =>
      msgContextMenu ? messagesById.get(msgContextMenu.msgId) ?? null : null,
    [msgContextMenu, messagesById],
  );

  const msgContextMenuGroups = useMemo<ContextMenuGroup[]>(() => {
    if (!conversation || !contextMenuMsg || !msgContextMenu) return [];
    const msg = contextMenuMsg;
    const isSelf = msg.sender_uid === selfUserId;
    const hasSelection = msgContextMenu.selectedText.length > 0;
    const mediaTarget = resolveMessageMediaTarget(
      msg,
      msgContextMenu.transferId,
    );
    const doneImageTransfer = mediaTarget.imageTransfer;
    const lightboxIdx = mediaTarget.lightboxId
      ? conversationImages.findIndex((it) => it.id === mediaTarget.lightboxId)
      : -1;

    const primaryItems: ContextMenuGroup["items"] = [];
    if (msg.status !== "recalled" && msg.msg_type !== "system") {
      primaryItems.push({
        id: "reply",
        label: "引用回复",
        icon: CornerUpLeft,
        onSelect: () => {
          setReplyTo(msg);
          pendingReplyDraftIdRef.current = null;
          persistDraftDebounced(
            conversation.conv_id,
            inputTextRef.current,
            msg.msg_id,
          );
          requestAnimationFrame(() => textareaRef.current?.focus());
        },
      });
    }

    if (hasSelection) {
      const textToCopy = msgContextMenu.selectedText;
      primaryItems.push({
        id: "copy-selection",
        label: "复制选中文字",
        icon: Copy,
        onSelect: () => {
          void (async () => {
            try {
              if (isTauriRuntime()) {
                await limesApi.copyPlainText(textToCopy);
              } else {
                await navigator.clipboard.writeText(textToCopy);
              }
              onNotify("已复制选中内容");
            } catch (err) {
              onNotify(`复制失败：${String(err)}`, "error");
            }
          })();
        },
      });
    }

    if (
      (msg.msg_type === "text" || msg.msg_type === "system") &&
      msg.status !== "recalled"
    ) {
      primaryItems.push({
        id: "copy-full",
        label: hasSelection ? "复制整条消息" : "复制",
        icon: Copy,
        onSelect: () => {
          void (async () => {
            try {
              if (isTauriRuntime()) {
                await limesApi.copyPlainText(msg.content);
              } else {
                await navigator.clipboard.writeText(msg.content);
              }
              onNotify("已复制");
            } catch (err) {
              onNotify(`复制失败：${String(err)}`, "error");
            }
          })();
        },
      });
    }

    if (msg.status !== "recalled" && msg.msg_type !== "system") {
      primaryItems.push({
        id: "forward",
        label: "转发",
        icon: Forward,
        onSelect: () => onOpenForward(msg),
      });
    }

    if (
      msg.status !== "recalled" &&
      (msg.sticker || doneImageTransfer)
    ) {
      primaryItems.push(
        {
          id: "ocr-image",
          label: "识别文字",
          icon: ScanText,
          onSelect: () => {
            if (msg.sticker) {
              setOcrTarget({
                fileName: msg.sticker.name || "图片表情",
                casHash: msg.sticker.cas_hash,
              });
            } else if (doneImageTransfer) {
              setOcrTarget({
                fileName: doneImageTransfer.file_name,
                localPath: doneImageTransfer.local_path,
                previewSrc:
                  getCachedThumbnail(doneImageTransfer.local_path, 480) ?? null,
              });
            }
          },
        },
        {
          id: "save-to-stickers",
          label: "保存到表情库",
          icon: BookmarkPlus,
          onSelect: () => {
            if (msg.sticker) {
              void onSaveMessageAsSticker({
                casHash: msg.sticker.cas_hash,
                name: msg.sticker.name || null,
              });
            } else if (doneImageTransfer) {
              void onSaveMessageAsSticker({
                localPath: doneImageTransfer.local_path,
                name: doneImageTransfer.file_name.replace(/\.[^.]+$/, ""),
              });
            }
          },
        },
      );
    }

    if (msg.status !== "recalled") {
      if (lightboxIdx >= 0) {
        primaryItems.push({
          id: "view-original-image",
          label: "查看原图",
          icon: Eye,
          onSelect: () => setLightboxIndex(lightboxIdx),
        });
      }
      if (mediaTarget.openPath) {
        const targetOpen = mediaTarget.openPath;
        primaryItems.push({
          id: "open-file",
          label: mediaTarget.isFolder ? "打开文件夹" : "打开文件",
          icon: ExternalLink,
          onSelect: () => void onOpenFile(targetOpen),
        });
      }
      if (mediaTarget.revealPath) {
        const targetReveal = mediaTarget.revealPath;
        primaryItems.push({
          id: "reveal-file",
          label: "在文件夹中显示",
          icon: FolderSearch,
          onSelect: () => void onRevealFile(targetReveal),
        });
      }
    }

    const lifecycleItems: ContextMenuGroup["items"] = [];
    if (isSelf && (msg.status === "failed" || msg.status === "sent")) {
      lifecycleItems.push({
        id: "retry",
        label: "重新发送",
        icon: RotateCw,
        onSelect: () => void handleRetryMessageGuarded(msg.msg_id),
      });
    }
    if (isSelf && msg.status !== "recalled" && msg.msg_type !== "system") {
      lifecycleItems.push({
        id: "recall",
        label: "撤回",
        icon: Undo2,
        onSelect: () => void onRecallMessage(msg.msg_id),
      });
    }

    const groups: ContextMenuGroup[] = [];
    if (primaryItems.length > 0) {
      groups.push({ id: "msg-primary", items: primaryItems });
    }
    if (lifecycleItems.length > 0) {
      groups.push({ id: "msg-lifecycle", items: lifecycleItems });
    }
    groups.push({
      id: "msg-danger",
      items: [
        {
          id: "delete",
          label: "删除",
          icon: Trash2,
          danger: true,
          onSelect: () => void onDeleteMessage(msg.msg_id),
        },
      ],
    });
    return groups;
  }, [
    conversation,
    conversationImages,
    contextMenuMsg,
    msgContextMenu,
    selfUserId,
    persistDraftDebounced,
    onNotify,
    onOpenForward,
    onSaveMessageAsSticker,
    onOpenFile,
    onRevealFile,
    onRetryMessage,
    onRecallMessage,
    onDeleteMessage,
  ]);

  if (!conversation) {
    const idleWallpaperRef = globalWallpaper || "none";
    const isCustomImageWallpaper = idleWallpaperRef.startsWith("image:");
    const idleWallpaperImageUrl = isCustomImageWallpaper
      ? (wallpaperDataCache[idleWallpaperRef] ?? null)
      : null;
    const idleWallpaperFailed =
      isCustomImageWallpaper && Boolean(failedWallpapers[idleWallpaperRef]);
    const idleWallpaperLoading =
      isCustomImageWallpaper &&
      !idleWallpaperImageUrl &&
      !idleWallpaperFailed &&
      isTauriRuntime();
    const idlePresetStyle = !isCustomImageWallpaper
      ? getWallpaperPresetStyle(idleWallpaperRef, isDark)
      : null;
    const resolvedQuote = emptyStateQuote.trim() || DEFAULT_EMPTY_STATE_QUOTE;

    return (
      <main className="relative flex min-w-0 flex-1 flex-col items-center justify-center overflow-hidden bg-[var(--lm-canvas-bg)] p-8">
        {idleWallpaperImageUrl ? (
          <div
            aria-hidden="true"
            className="pointer-events-none absolute inset-0 z-0 overflow-hidden"
          >
            <div
              style={{
                backgroundImage: `url("${idleWallpaperImageUrl}")`,
                backgroundSize: "cover",
                backgroundPosition: "center",
                opacity: Math.max(0.05, wallpaperOpacity / 100),
                filter:
                  wallpaperBlur > 0 ? `blur(${wallpaperBlur}px)` : undefined,
                transform: wallpaperBlur > 0 ? "scale(1.06)" : undefined,
              }}
              className="absolute inset-0 transition-opacity duration-200"
            />
            {isDark && wallpaperDarkDim ? (
              <div className="absolute inset-0 bg-[#0e1014]/55" />
            ) : null}
          </div>
        ) : idlePresetStyle ? (
          <div
            aria-hidden="true"
            className="pointer-events-none absolute inset-0 z-0 overflow-hidden"
          >
            <div
              style={{
                ...idlePresetStyle,
                opacity: Math.min(
                  1,
                  Math.max(0.2, (wallpaperOpacity + 40) / 100),
                ),
                filter:
                  wallpaperBlur > 0 ? `blur(${wallpaperBlur}px)` : undefined,
                transform: wallpaperBlur > 0 ? "scale(1.04)" : undefined,
              }}
              className="absolute inset-0 transition-opacity duration-200"
            />
            {isDark && wallpaperDarkDim ? (
              <div className="absolute inset-0 bg-[#0e1014]/25" />
            ) : null}
          </div>
        ) : null}

        {!idleWallpaperImageUrl && !idleWallpaperLoading ? (
          <p
            className="relative z-10 max-w-md select-none px-4 text-center font-serif text-[15px] leading-relaxed tracking-[0.04em] text-[var(--lm-text-muted)]/85 italic dark:text-[var(--lm-text-secondary)]/65"
            style={{
              fontFamily:
                'Georgia, "Kaiti SC", "STKaiti", "KaiTi", "Songti SC", serif',
            }}
          >
            {resolvedQuote}
          </p>
        ) : null}
      </main>
    );
  }

  const routeMeta =
    peer && peer.is_online ? CONNECTION_META[peer.connection_kind] : null;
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
    ? wallpaperDataCache[effectiveWallpaper] ?? null
    : null;
  const hasActiveWallpaper =
    effectiveWallpaper !== "none" &&
    (wallpaperPresetStyle !== null || wallpaperImageUrl !== null);
  const headerTypingLabel = formatTypingLabel(
    typingUsers,
    conversation.conv_type === "group",
  );

  return (
    <div className="relative flex min-w-0 flex-1 overflow-hidden bg-[var(--lm-canvas-bg)]">
      <main className="relative flex min-w-0 flex-1 flex-col overflow-hidden bg-[var(--lm-canvas-bg)]">
        {/* Pure 48px app chat header (caption controls live in dedicated top window strip) */}
        <header className="relative z-20 flex h-12 shrink-0 items-center justify-between gap-2 border-b border-[var(--lm-divider)] bg-[var(--lm-sidebar-bg)] px-3 sm:px-5">
          <div className="flex min-w-0 flex-1 items-center gap-2.5">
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

            {conversation.conv_type === "dm" && peer ? (
              <div className="relative shrink-0">
                <Tooltip
                  label="查看状态与连接详情"
                  side="bottom"
                  disabled={peerPopoverOpen}
                >
                  <button
                    ref={peerAvatarBtnRef}
                    type="button"
                    onClick={() => {
                      setWallpaperPopoverOpen(false);
                      setPeerPopoverOpen((v) => !v);
                    }}
                    aria-label="查看联系人状态与连接详情"
                    aria-expanded={peerPopoverOpen}
                    className="inline-flex rounded-full transition hover:ring-2 hover:ring-[var(--lm-brand)]/25 focus:outline-none"
                  >
                    <Avatar
                      name={conversation.title}
                      avatarHash={peer.avatar_hash}
                      size="sm"
                      variant="user"
                      presence={peer.presence}
                      online={peer.is_online}
                      showPresenceDot
                    />
                  </button>
                </Tooltip>

                <AnchoredPopover
                  open={peerPopoverOpen}
                  anchorRef={peerAvatarBtnRef}
                  onClose={() => setPeerPopoverOpen(false)}
                  side="bottom"
                  align="start"
                  ariaLabel="联系人状态详情"
                  className="w-72 max-w-[calc(100vw-24px)] rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-4 shadow-xl"
                >
                  <div className="flex items-start gap-3">
                    <Avatar
                      name={conversation.title}
                      avatarHash={peer.avatar_hash}
                      size="lg"
                      variant="user"
                      presence={peer.presence}
                      online={peer.is_online}
                      showPresenceDot
                    />
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-sm font-semibold text-[var(--lm-text-primary)]">
                        {conversation.title}
                      </div>
                      <div className="mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[11px] text-[var(--lm-text-muted)]">
                        {peer.remark && peer.remark !== peer.display_name ? (
                          <span className="truncate">{peer.display_name}</span>
                        ) : null}
                        {peer.department ? (
                          <span className="truncate">{peer.department}</span>
                        ) : null}
                      </div>
                      <div className="mt-2 flex flex-wrap items-center gap-1.5">
                        <span
                          className={`rounded px-1.5 py-0.5 text-[10.5px] font-medium ${
                            peer.is_online
                              ? PRESENCE_META[peer.presence].badgeClass
                              : "bg-[var(--lm-surface)] text-[var(--lm-text-muted)]"
                          }`}
                        >
                          {peer.is_online
                            ? PRESENCE_META[peer.presence].label
                            : "离线"}
                        </span>
                        {routeMeta ? (
                          <span
                            className={`rounded px-1.5 py-0.5 text-[10.5px] font-medium ${routeMeta.pillClass}`}
                          >
                            {routeMeta.label}
                          </span>
                        ) : null}
                      </div>
                    </div>
                  </div>

                  {peer.status_text ? (
                    <div className="mt-3 rounded-lg bg-[var(--lm-surface)] px-3 py-2 text-xs text-[var(--lm-text-secondary)]">
                      <div className="mb-0.5 text-[10.5px] text-[var(--lm-text-muted)]">
                        工作签名
                      </div>
                      <div className="[overflow-wrap:anywhere]">{peer.status_text}</div>
                    </div>
                  ) : null}

                  {!peer.is_online && offlineBannerText ? (
                    <div className="mt-3 rounded-lg bg-[var(--lm-surface)] px-3 py-2 text-xs text-[var(--lm-text-secondary)]">
                      <div className="mb-0.5 text-[10.5px] text-[var(--lm-text-muted)]">
                        离线留言
                      </div>
                      <div className="[overflow-wrap:anywhere]">{offlineBannerText}</div>
                    </div>
                  ) : null}

                  {peer.online_devices.length > 0 ? (
                    <div className="mt-3 border-t border-[var(--lm-border-subtle)] pt-3">
                      <div className="mb-1.5 text-[11px] font-medium text-[var(--lm-text-muted)]">
                        在线设备（{peer.online_devices.length}）
                      </div>
                      <div className="space-y-1.5">
                        {peer.online_devices.map((dev) => {
                          const DevIcon =
                            dev.device_type === "android" ? Smartphone : Monitor;
                          const devRoute = CONNECTION_META[dev.connection_kind];
                          return (
                            <div
                              key={dev.device_id}
                              className="flex items-center justify-between gap-2 rounded-md bg-[var(--lm-surface)] px-2.5 py-1.5 text-xs"
                            >
                              <div className="flex min-w-0 items-center gap-2">
                                <DevIcon
                                  size={13}
                                  strokeWidth={1.75}
                                  className="shrink-0 text-[var(--lm-text-secondary)]"
                                />
                                <span className="truncate font-medium text-[var(--lm-text-primary)]">
                                  {dev.device_name}
                                </span>
                              </div>
                              <div className="flex shrink-0 items-center gap-1.5 text-[10.5px] text-[var(--lm-text-muted)] tabular-nums">
                                <span>{devRoute.shortLabel}</span>
                                {dev.rtt_ms !== null ? (
                                  <span>{dev.rtt_ms}ms</span>
                                ) : null}
                              </div>
                            </div>
                          );
                        })}
                      </div>
                    </div>
                  ) : null}
                </AnchoredPopover>
              </div>
            ) : (
              <Avatar
                name={conversation.title}
                avatarHash={null}
                size="sm"
                variant={
                  conversation.conv_type === "self_chat" ? "self" : "group"
                }
                online={conversation.conv_type === "self_chat"}
              />
            )}

            <div className="flex h-6 min-w-0 flex-1 items-center gap-2 select-none">
              <h1 className="truncate text-[14px] leading-6 font-semibold text-[var(--lm-text-primary)]">
                {conversation.title}
              </h1>

              {headerTypingLabel ? (
                <span
                  aria-live="polite"
                  className="inline-flex shrink-0 items-center gap-1.5 rounded-full bg-[var(--lm-brand-soft)] px-2 py-0.5 text-[11px] leading-4 font-medium text-[var(--lm-brand-text)]"
                >
                  <TypingDots />
                  <span className="max-w-[160px] truncate">{headerTypingLabel}</span>
                </span>
              ) : conversation.conv_type === "group" && group ? (
                <span className="shrink-0 text-xs text-[var(--lm-text-muted)] tabular-nums">
                  ({group.members.length})
                </span>
              ) : conversation.conv_type === "dm" && peer ? (
                <span
                  className={`shrink-0 rounded px-1.5 py-0.5 text-[10.5px] leading-4 font-medium ${
                    peer.is_online
                      ? PRESENCE_META[peer.presence].badgeClass
                      : "bg-[var(--lm-surface)] text-[var(--lm-text-muted)]"
                  }`}
                >
                  {peer.is_online
                    ? PRESENCE_META[peer.presence].label
                    : "离线"}
                </span>
              ) : null}
            </div>
          </div>

          {/* Pure borderless ghost header actions (zero OS chrome mixed in) */}
          <div className="flex h-full shrink-0 items-center gap-0.5">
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

            <Tooltip label="查找聊天记录" shortcut="Ctrl+F" side="bottom">
              <button
                type="button"
                onClick={() => onOpenChatSearch("all")}
                className="inline-flex h-8 w-8 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                aria-label="查找聊天记录"
              >
                <Search size={16} strokeWidth={1.75} />
              </button>
            </Tooltip>

            <Tooltip label="会话文件与图片" side="bottom">
              <button
                type="button"
                onClick={() => onOpenChatSearch("files")}
                className="inline-flex h-8 w-8 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                aria-label="会话文件与图片"
              >
                <FolderOpen size={16} strokeWidth={1.75} />
              </button>
            </Tooltip>

            <div className="relative">
              <Tooltip
                label="本会话聊天背景"
                side="bottom"
                disabled={wallpaperPopoverOpen}
              >
                <button
                  ref={wallpaperBtnRef}
                  type="button"
                  onClick={() => {
                    setEmojiPickerOpen(false);
                    setPhrasePopoverOpen(false);
                    setNudgePopoverOpen(false);
                    setPeerPopoverOpen(false);
                    setWallpaperPopoverOpen((v) => !v);
                  }}
                  className={`inline-flex h-8 w-8 items-center justify-center rounded-md transition ${
                    wallpaperPopoverOpen
                      ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                      : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  }`}
                  aria-label="本会话聊天背景"
                  aria-expanded={wallpaperPopoverOpen}
                >
                  <ImageIcon size={16} strokeWidth={1.75} />
                </button>
              </Tooltip>

              <AnchoredPopover
                open={wallpaperPopoverOpen}
                anchorRef={wallpaperBtnRef}
                onClose={() => setWallpaperPopoverOpen(false)}
                side="bottom"
                align="end"
                ariaLabel="当前会话背景"
                className="w-64 rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-3 shadow-xl"
              >
                <div className="mb-2 flex items-center justify-between gap-2">
                  <span className="text-xs font-semibold text-[var(--lm-text-primary)]">
                    当前会话背景
                  </span>
                  {convWallpaperOverride !== null ? (
                    <button
                      type="button"
                      disabled={wallpaperBusy}
                      onClick={() =>
                        void onUpdateConvWallpaper(conversation.conv_id, null)
                      }
                      className="inline-flex items-center gap-1 text-[11px] font-medium text-[var(--lm-brand-text)] hover:underline disabled:opacity-45"
                    >
                      <RotateCcw size={11} strokeWidth={1.75} />
                      跟随全局
                    </button>
                  ) : (
                    <span className="text-[10px] text-[var(--lm-text-muted)]">
                      当前跟随全局
                    </span>
                  )}
                </div>

                <div className="grid grid-cols-3 gap-1.5">
                  {WALLPAPER_PRESETS.map((preset) => {
                    const active = effectiveWallpaper === preset.id;
                    return (
                      <button
                        key={preset.id}
                        type="button"
                        disabled={wallpaperBusy}
                        onClick={() =>
                          void onUpdateConvWallpaper(
                            conversation.conv_id,
                            preset.id,
                          )
                        }
                        className={`group flex min-w-0 flex-col items-center gap-1 rounded-lg border p-1 transition disabled:opacity-45 ${
                          active
                            ? "border-[var(--lm-brand)] bg-[var(--lm-brand-soft)]"
                            : "border-[var(--lm-border)] hover:bg-[var(--lm-surface)]"
                        }`}
                      >
                        <span
                          style={
                            isDark ? preset.previewDark : preset.previewLight
                          }
                          className="h-9 w-full rounded border border-[var(--lm-border-subtle)]"
                        />
                        <span className="max-w-full truncate text-[10px] text-[var(--lm-text-secondary)]">
                          {preset.label}
                        </span>
                      </button>
                    );
                  })}
                </div>

                <div className="mt-2.5 border-t border-[var(--lm-border-subtle)] pt-2.5">
                  <button
                    type="button"
                    disabled={wallpaperBusy}
                    onClick={() => void handlePickConvWallpaperImage()}
                    className="inline-flex h-8 w-full items-center justify-center gap-1.5 rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] text-xs font-medium text-[var(--lm-text-primary)] transition hover:bg-[var(--lm-hover)] disabled:opacity-45"
                  >
                    <Upload size={13} strokeWidth={1.75} />
                    {wallpaperBusy ? "导入中..." : "选择本地图片..."}
                  </button>
                </div>
              </AnchoredPopover>
            </div>
          </div>
        </header>

        {/* Pinned Group Announcement Strip */}
        {conversation.conv_type === "group" && group && group.announcement ? (
          <div className="relative z-10 shrink-0 border-b border-[var(--lm-border-subtle)] bg-[var(--lm-brand-soft)] px-3 py-2 sm:px-5">
            <div className="flex items-start justify-between gap-3">
              <div
                className="flex min-w-0 flex-1 cursor-pointer items-start gap-2"
                onClick={() => setAnnouncementExpanded((v) => !v)}
              >
                <Pin
                  size={13}
                  strokeWidth={1.75}
                  className="mt-0.5 shrink-0 text-[var(--lm-brand-text)]"
                />
                <div className="min-w-0 flex-1 text-xs text-[var(--lm-text-primary)]">
                  <span className="mr-1.5 font-medium text-[var(--lm-brand-text)]">
                    群公告
                  </span>
                  <span
                    className={
                      announcementExpanded
                        ? "whitespace-pre-wrap [overflow-wrap:anywhere]"
                        : "line-clamp-1"
                    }
                  >
                    <EmojiText text={group.announcement} />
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
                    className="font-medium text-[var(--lm-brand-text)] hover:underline"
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
          <div className="relative z-10 min-w-0 shrink-0 border-b border-[var(--lm-border-subtle)] bg-[#FFF7EB] px-3 py-2 text-xs whitespace-pre-wrap [overflow-wrap:anywhere] text-[#A85500] sm:px-5 dark:bg-[#3A2B18] dark:text-[#FFBE73]">
            <span className="font-medium">对方离线留言：</span>
            {offlineBannerText}
          </div>
        ) : null}

        {/* History Date/Search Jump Strip */}
        {isHistoryWindow && onReturnToLatest ? (
          <div className="relative z-10 flex shrink-0 items-center justify-between gap-2 border-b border-[var(--lm-border-subtle)] bg-[var(--lm-brand-soft)] px-3 py-1.5 text-xs text-[var(--lm-text-primary)] sm:px-5">
            <span className="truncate">正在查看历史聊天记录片段</span>
            <button
              type="button"
              onClick={() => void onReturnToLatest(conversation.conv_id)}
              className="shrink-0 font-medium text-[var(--lm-brand-text)] hover:underline"
            >
              回到最新消息
            </button>
          </div>
        ) : null}

        {/* Message Stream Area + Fixed Wallpaper Backdrop */}
        <div className="relative flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
          {/* Wallpaper Layer */}
          {hasActiveWallpaper ? (
            <div
              aria-hidden="true"
              className="pointer-events-none absolute inset-0 z-0 overflow-hidden"
            >
              {wallpaperImageUrl ? (
                <div
                  style={{
                    backgroundImage: `url("${wallpaperImageUrl}")`,
                    backgroundSize: "cover",
                    backgroundPosition: "center",
                    opacity: Math.max(0.05, wallpaperOpacity / 100),
                    filter:
                      wallpaperBlur > 0
                        ? `blur(${wallpaperBlur}px)`
                        : undefined,
                    transform:
                      wallpaperBlur > 0 ? "scale(1.06)" : undefined,
                  }}
                  className="absolute inset-0 transition-opacity duration-200"
                />
              ) : wallpaperPresetStyle ? (
                <div
                  style={{
                    ...wallpaperPresetStyle,
                    opacity: Math.min(1, Math.max(0.2, (wallpaperOpacity + 40) / 100)),
                    filter:
                      wallpaperBlur > 0
                        ? `blur(${wallpaperBlur}px)`
                        : undefined,
                    transform:
                      wallpaperBlur > 0 ? "scale(1.04)" : undefined,
                  }}
                  className="absolute inset-0 transition-opacity duration-200"
                />
              ) : null}

              {isDark && wallpaperDarkDim ? (
                <div
                  className={`absolute inset-0 ${
                    wallpaperImageUrl ? "bg-[#0e1014]/55" : "bg-[#0e1014]/25"
                  }`}
                />
              ) : null}
            </div>
          ) : null}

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
                {/* Top history pagination status strip */}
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
                          <span className="rounded-full bg-[var(--lm-surface)]/90 px-3 py-0.5 text-[11px] font-medium text-[var(--lm-text-muted)] shadow-2xs backdrop-blur-xs">
                            {item.label}
                          </span>
                        </div>
                      );
                    }

                    const { msg, groupedWithPrev, groupedWithNext } = item;
                    const isSelf = msg.sender_uid === selfUserId;
                    const quotedMsg = msg.reply_to_id
                      ? messagesById.get(msg.reply_to_id)
                      : undefined;
                    const replyPreview: ReplyPreviewDto | null = msg.reply_to_id
                      ? msg.reply_preview ??
                        (quotedMsg ? buildReplyPreviewFromMessage(quotedMsg) : null)
                      : null;
                    const isHighlighted = highlightedMsgId === msg.msg_id;
                    const isContextSelected =
                      msgContextMenu?.msgId === msg.msg_id;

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
                        {msg.status === "recalled" ? (
                          <div className="flex justify-center py-1">
                            <span className="max-w-full rounded-full bg-[var(--lm-surface)]/85 px-2.5 py-0.5 text-center text-[11px] [overflow-wrap:anywhere] text-[var(--lm-text-muted)]">
                              {isSelf
                                ? "你撤回了一条消息"
                                : `${msg.sender_name} 撤回了一条消息`}
                            </span>
                          </div>
                        ) : msg.msg_type === "system" ? (
                          <div className="flex justify-center py-1">
                            <div className="flex max-w-full min-w-0 items-center gap-2 rounded-lg bg-[var(--lm-surface)]/95 px-3.5 py-2 text-xs text-[var(--lm-text-secondary)] sm:max-w-lg">
                              <Pin
                                size={13}
                                strokeWidth={1.75}
                                className="shrink-0 text-[var(--lm-brand-text)]"
                              />
                              <span className="min-w-0 whitespace-pre-wrap [overflow-wrap:anywhere]">
                                <EmojiText text={msg.content} />
                              </span>
                              {conversation.conv_type === "group" && group ? (
                                <button
                                  type="button"
                                  onClick={() =>
                                    onOpenGroupReadStatus(
                                      group.group_id,
                                      msg.msg_id,
                                    )
                                  }
                                  className="ml-1 shrink-0 font-medium text-[var(--lm-brand-text)] hover:underline"
                                >
                                  已读明细
                                </button>
                              ) : null}
                            </div>
                          </div>
                        ) : (
                          <div
                            onContextMenu={(e) =>
                              handleOpenMessageContextMenu(e, msg)
                            }
                            className={`group/msg relative flex min-w-0 max-w-full items-start gap-2.5 rounded-lg px-1.5 py-0.5 transition-colors ${
                              isSelf ? "flex-row-reverse" : "flex-row"
                            } ${
                              isHighlighted
                                ? "bg-[var(--lm-brand-soft)]"
                                : isContextSelected
                                  ? "bg-[var(--lm-brand-soft)]/55"
                                  : ""
                            }`}
                          >
                            {groupedWithPrev ? (
                              <div className="w-8 shrink-0" aria-hidden="true" />
                            ) : (
                              <Avatar
                                name={msg.sender_name}
                                avatarHash={
                                  isSelf
                                    ? selfAvatarHash
                                    : (peersById.get(msg.sender_uid)
                                        ?.avatar_hash ?? null)
                                }
                                size="sm"
                                variant={
                                  conversation.conv_type === "self_chat"
                                    ? "self"
                                    : "user"
                                }
                              />
                            )}

                            <div
                              className={`flex min-w-0 max-w-[calc(100%-44px)] flex-1 flex-col ${
                                isSelf ? "items-end" : "items-start"
                              }`}
                            >
                              {/* Sender & time (hidden on consecutive 2-min merged messages) */}
                              {!groupedWithPrev ? (
                                <div
                                  className={`mb-1 flex min-w-0 max-w-full items-center gap-2 text-[11px] text-[var(--lm-text-muted)] ${
                                    isSelf ? "flex-row-reverse" : "flex-row"
                                  }`}
                                >
                                  <span className="truncate">
                                    {isSelf ? "我" : msg.sender_name}
                                  </span>
                                  <span className="shrink-0 tabular-nums">
                                    {formatShortTime(msg.created_at)}
                                  </span>
                                </div>
                              ) : null}

                              {/* Bubble container with strict narrow-window constraints */}
                              <div
                                className={`flex w-full min-w-0 max-w-full items-end gap-1.5 ${
                                  isSelf ? "flex-row-reverse" : "flex-row"
                                }`}
                              >
                                <div
                                  className={`relative min-w-0 max-w-[calc(100%-44px)] sm:max-w-[78%] ${
                                    msg.ack_card || msg.poll_card || msg.raffle_card
                                      ? "w-full sm:w-auto"
                                      : "w-fit"
                                  }`}
                                >
                                  {msg.ack_card ? (
                                    <div
                                      className={`flex min-w-0 max-w-full flex-col ${
                                        isSelf ? "items-end" : "items-start"
                                      }`}
                                    >
                                      {msg.reply_to_id ? (
                                        <div className="w-full max-w-[320px]">
                                          <ReplyQuoteCard
                                            replyToId={msg.reply_to_id}
                                            preview={replyPreview}
                                            onJump={() => {
                                              if (replyPreview?.is_deleted) {
                                                onNotify("原消息已被删除");
                                                return;
                                              }
                                              jumpToMessage(msg.reply_to_id!);
                                            }}
                                          />
                                        </div>
                                      ) : null}
                                      <AckNoticeCard
                                        msgId={msg.msg_id}
                                        body={msg.content}
                                        card={msg.ack_card}
                                        isSelf={isSelf}
                                        onConfirm={onConfirmAck}
                                      />
                                    </div>
                                  ) : msg.poll_card ? (
                                    <div
                                      className={`flex min-w-0 max-w-full flex-col ${
                                        isSelf ? "items-end" : "items-start"
                                      }`}
                                    >
                                      {msg.reply_to_id ? (
                                        <div className="w-full max-w-[340px]">
                                          <ReplyQuoteCard
                                            replyToId={msg.reply_to_id}
                                            preview={replyPreview}
                                            onJump={() => {
                                              if (replyPreview?.is_deleted) {
                                                onNotify("原消息已被删除");
                                                return;
                                              }
                                              jumpToMessage(msg.reply_to_id!);
                                            }}
                                          />
                                        </div>
                                      ) : null}
                                      <PollJielongCard
                                        msgId={msg.msg_id}
                                        card={msg.poll_card}
                                        onVote={onVotePoll}
                                        onSubmitJielong={onSubmitJielong}
                                        onClosePoll={onClosePoll}
                                      />
                                    </div>
                                  ) : msg.raffle_card ? (
                                    <div
                                      className={`flex min-w-0 max-w-full flex-col ${
                                        isSelf ? "items-end" : "items-start"
                                      }`}
                                    >
                                      {msg.reply_to_id ? (
                                        <div className="w-full max-w-[340px]">
                                          <ReplyQuoteCard
                                            replyToId={msg.reply_to_id}
                                            preview={replyPreview}
                                            onJump={() => {
                                              if (replyPreview?.is_deleted) {
                                                onNotify("原消息已被删除");
                                                return;
                                              }
                                              jumpToMessage(msg.reply_to_id!);
                                            }}
                                          />
                                        </div>
                                      ) : null}
                                      <LiveRaffleCard
                                        msgId={msg.msg_id}
                                        card={msg.raffle_card}
                                        onJoinSignup={onJoinSignupRaffle}
                                        onFinalizeSignup={onFinalizeSignupRaffle}
                                        onDrawBlindBox={onDrawBlindBoxLot}
                                        onRevealBlindBox={onRevealBlindBoxRaffle}
                                      />
                                    </div>
                                  ) : msg.msg_type === "text" ? (
                                    (() => {
                                      const showTail = !groupedWithPrev;
                                      const radiusClass = getBubbleRadiusClass(
                                        isSelf,
                                        groupedWithPrev,
                                        groupedWithNext,
                                      );
                                      const bubbleFilter = hasActiveWallpaper
                                        ? isDark
                                          ? "drop-shadow(0 0 0.75px rgba(255,255,255,0.16)) drop-shadow(0 1px 2px rgba(0,0,0,0.28))"
                                          : "drop-shadow(0 0 0.75px rgba(0,0,0,0.12)) drop-shadow(0 1px 2px rgba(0,0,0,0.06))"
                                        : undefined;

                                      return (
                                        <div
                                          className="relative max-w-full min-w-0"
                                          style={
                                            bubbleFilter
                                              ? { filter: bubbleFilter }
                                              : undefined
                                          }
                                        >
                                          {showTail ? (
                                            <TelegramBubbleTail isSelf={isSelf} />
                                          ) : null}
                                          <div
                                            style={{
                                              fontSize: "var(--lm-chat-font-size)",
                                            }}
                                            className={`relative min-w-0 max-w-full px-3.5 py-2 leading-[1.6] text-[var(--lm-text-primary)] ${radiusClass} ${
                                              isSelf
                                                ? "bg-[var(--lm-bubble-out)]"
                                                : "bg-[var(--lm-bubble-in)]"
                                            }`}
                                          >
                                            {msg.reply_to_id ? (
                                              <ReplyQuoteCard
                                                replyToId={msg.reply_to_id}
                                                preview={replyPreview}
                                                onJump={() => {
                                                  if (replyPreview?.is_deleted) {
                                                    onNotify("原消息已被删除");
                                                    return;
                                                  }
                                                  jumpToMessage(msg.reply_to_id!);
                                                }}
                                              />
                                            ) : null}

                                            <p className="whitespace-pre-wrap [overflow-wrap:anywhere]">
                                              <EmojiText text={msg.content} />
                                            </p>
                                          </div>
                                        </div>
                                      );
                                    })()
                                  ) : msg.sticker ? (
                                    <div
                                      className={`flex min-w-0 max-w-full flex-col ${
                                        isSelf ? "items-end" : "items-start"
                                      }`}
                                    >
                                      {msg.reply_to_id ? (
                                        <div className="w-full max-w-[220px]">
                                          <ReplyQuoteCard
                                            replyToId={msg.reply_to_id}
                                            preview={replyPreview}
                                            onJump={() => {
                                              if (replyPreview?.is_deleted) {
                                                onNotify("原消息已被删除");
                                                return;
                                              }
                                              jumpToMessage(msg.reply_to_id!);
                                            }}
                                          />
                                        </div>
                                      ) : null}
                                      <StickerBubble
                                        sticker={msg.sticker}
                                        onLoaded={() =>
                                          handleMediaLoaded(msg.msg_id)
                                        }
                                        onOpenPreview={() => {
                                          const idx =
                                            conversationImages.findIndex(
                                              (it) =>
                                                it.id ===
                                                `sticker:${msg.msg_id}`,
                                            );
                                          if (idx >= 0) setLightboxIndex(idx);
                                        }}
                                      />
                                    </div>
                                  ) : (
                                    <div className="min-w-0 max-w-full space-y-2">
                                      {msg.msg_type === "folder" &&
                                      msg.transfers.length === 0 ? (
                                        <FolderSummaryCard
                                          content={msg.content}
                                          isSelf={isSelf}
                                          showTail={!groupedWithPrev}
                                          radiusClass={getBubbleRadiusClass(
                                            isSelf,
                                            groupedWithPrev,
                                            groupedWithNext,
                                          )}
                                          onOpenFile={onOpenFile}
                                          onRevealFile={onRevealFile}
                                        />
                                      ) : null}

                                      {msg.transfers.length === 0 &&
                                      msg.msg_type !== "folder" ? (
                                        <div className="relative max-w-full min-w-0">
                                          {!groupedWithPrev ? (
                                            <TelegramBubbleTail
                                              isSelf={isSelf}
                                              fill="var(--lm-surface-elevated)"
                                              stroke="var(--lm-border)"
                                            />
                                          ) : null}
                                          <div
                                            className={`flex min-w-0 max-w-full items-center gap-2.5 border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-3.5 py-2.5 text-xs text-[var(--lm-text-primary)] ${getBubbleRadiusClass(
                                              isSelf,
                                              groupedWithPrev,
                                              groupedWithNext,
                                            )}`}
                                          >
                                            <FileText
                                              size={18}
                                              strokeWidth={1.75}
                                              className="shrink-0 text-[var(--lm-brand-text)]"
                                            />
                                            <span className="min-w-0 truncate font-medium">
                                              {msg.content}
                                            </span>
                                          </div>
                                        </div>
                                      ) : null}

                                      {msg.transfers.slice(0, 6).map((ft, ftIdx) => {
                                        const visibleTransfers = msg.transfers.slice(0, 6);
                                        const cardGroupedPrev =
                                          groupedWithPrev || ftIdx > 0;
                                        const cardGroupedNext =
                                          ftIdx < visibleTransfers.length - 1
                                            ? true
                                            : groupedWithNext;
                                        const showCardTail = !cardGroupedPrev;
                                        const cardRadiusClass = getBubbleRadiusClass(
                                          isSelf,
                                          cardGroupedPrev,
                                          cardGroupedNext,
                                        );
                                        const hasLocalPath = Boolean(
                                          ft.local_path &&
                                            ft.local_path.trim().length > 0,
                                        );
                                        const canOpenLocal =
                                          hasLocalPath &&
                                          ft.local_exists &&
                                          (ft.direction === "send" ||
                                            ft.state === "done");
                                        const canRevealLocal =
                                          hasLocalPath && ft.local_exists;
                                        const cardKind = classifyTransferCard(
                                          ft,
                                          promptedTransferIds,
                                          dismissedTransferIds,
                                        );
                                        const isImageTransfer =
                                          canOpenLocal &&
                                          (ft.is_image ||
                                            msg.msg_type === "image" ||
                                            isImageName(ft.file_name));
                                        const live =
                                          liveProgress[ft.transfer_id];
                                        const transferred =
                                          ft.state === "done"
                                            ? ft.total_size
                                            : (live?.transferred_bytes ??
                                              ft.transferred);
                                        const total =
                                          live?.total_bytes ?? ft.total_size;
                                        const pct =
                                          total > 0
                                            ? Math.min(
                                                100,
                                                Math.round(
                                                  (transferred / total) * 100,
                                                ),
                                              )
                                            : ft.state === "done"
                                              ? 100
                                              : 0;
                                        const stateMeta =
                                          cardKind === "on_demand_sync"
                                            ? ON_DEMAND_TRANSFER_BADGE
                                            : cardKind === "redownload"
                                              ? MISSING_LOCAL_BADGE
                                              : TRANSFER_STATE_META[ft.state];

                                        if (
                                          isImageTransfer &&
                                          ft.state !== "pending_manual"
                                        ) {
                                          const lbIdx =
                                            conversationImages.findIndex(
                                              (it) => it.id === ft.transfer_id,
                                            );
                                          return (
                                            <div
                                              key={ft.transfer_id}
                                              onContextMenu={(e) =>
                                                handleOpenMessageContextMenu(
                                                  e,
                                                  msg,
                                                  ft.transfer_id,
                                                )
                                              }
                                              className="relative min-w-0 max-w-full"
                                            >
                                              {showCardTail ? (
                                                <TelegramBubbleTail
                                                  isSelf={isSelf}
                                                  fill="var(--lm-surface-elevated)"
                                                  stroke="var(--lm-border)"
                                                />
                                              ) : null}
                                              <div
                                                className={`min-w-0 max-w-full overflow-hidden border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] ${cardRadiusClass}`}
                                              >
                                                <button
                                                type="button"
                                                onClick={() => {
                                                  if (lbIdx >= 0)
                                                    setLightboxIndex(lbIdx);
                                                }}
                                                className="block max-w-full overflow-hidden focus:outline-none sm:max-w-xs"
                                              >
                                                <LazyThumbImage
                                                  localPath={ft.local_path}
                                                  alt={ft.file_name}
                                                  maxDim={480}
                                                  className="min-h-40 min-w-48 max-w-full bg-[var(--lm-surface)]"
                                                  imgClassName="max-h-60 max-w-full w-auto object-cover transition hover:opacity-95"
                                                  onLoaded={() =>
                                                    handleMediaLoaded(
                                                      msg.msg_id,
                                                    )
                                                  }
                                                />
                                              </button>
                                              <div className="flex min-w-0 items-center justify-between gap-2 px-2.5 py-1.5 text-[11px] text-[var(--lm-text-muted)]">
                                                <span className="min-w-0 truncate">
                                                  {ft.file_name}
                                                </span>
                                                <div className="flex shrink-0 items-center gap-1.5">
                                                  <span className="tabular-nums">
                                                    {formatBytes(ft.total_size)}
                                                  </span>
                                                  {lbIdx >= 0 ? (
                                                    <Tooltip
                                                      label="查看原图"
                                                      side="top"
                                                    >
                                                      <button
                                                        type="button"
                                                        onClick={() =>
                                                          setLightboxIndex(
                                                            lbIdx,
                                                          )
                                                        }
                                                        aria-label="查看原图"
                                                        className="inline-flex h-5 w-5 items-center justify-center rounded text-[var(--lm-text-muted)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                                                      >
                                                        <Eye
                                                          size={12}
                                                          strokeWidth={1.75}
                                                        />
                                                      </button>
                                                    </Tooltip>
                                                  ) : null}
                                                  <Tooltip
                                                    label="在文件夹中显示"
                                                    side="top"
                                                  >
                                                    <button
                                                      type="button"
                                                      onClick={() =>
                                                        void onRevealFile(
                                                          ft.local_path,
                                                        )
                                                      }
                                                      aria-label="在文件夹中显示"
                                                      className="inline-flex h-5 w-5 items-center justify-center rounded text-[var(--lm-text-muted)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                                                    >
                                                      <FolderSearch
                                                        size={12}
                                                        strokeWidth={1.75}
                                                      />
                                                    </button>
                                                  </Tooltip>
                                                </div>
                                              </div>
                                              </div>
                                            </div>
                                          );
                                        }

                                        return (
                                          <div
                                            key={ft.transfer_id}
                                            onContextMenu={(e) =>
                                              handleOpenMessageContextMenu(
                                                e,
                                                msg,
                                                ft.transfer_id,
                                              )
                                            }
                                            className="relative w-full min-w-0 max-w-full sm:w-80"
                                          >
                                            {showCardTail ? (
                                              <TelegramBubbleTail
                                                isSelf={isSelf}
                                                fill="var(--lm-surface-elevated)"
                                                stroke="var(--lm-border)"
                                              />
                                            ) : null}
                                            <div
                                              className={`w-full min-w-0 max-w-full overflow-hidden border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-3 ${cardRadiusClass}`}
                                            >
                                            <div className="flex min-w-0 items-start gap-2.5">
                                              <span className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-md bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]">
                                                {ft.rel_path ? (
                                                  <Folder
                                                    size={18}
                                                    strokeWidth={1.75}
                                                  />
                                                ) : (
                                                  <FileText
                                                    size={18}
                                                    strokeWidth={1.75}
                                                  />
                                                )}
                                              </span>
                                              <div className="min-w-0 flex-1">
                                                <div className="truncate text-[13px] font-medium text-[var(--lm-text-primary)]">
                                                  {ft.file_name}
                                                </div>
                                                <div className="mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                                                  <span>
                                                    {formatBytes(total)}
                                                  </span>
                                                  <span
                                                    className={`rounded px-1.5 py-0 text-[10px] leading-4 font-medium ${stateMeta.badgeClass}`}
                                                  >
                                                    {stateMeta.label}
                                                  </span>
                                                  {live?.speed_bytes_per_sec &&
                                                  ft.state ===
                                                    "transferring" ? (
                                                    <span className="text-[var(--lm-brand-text)]">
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

                                            {cardKind === "on_demand_sync" ? (
                                              <p className="mt-2 text-[11px] text-[var(--lm-text-muted)]">
                                                已同步记录，点击下载至本机
                                              </p>
                                            ) : null}

                                            {cardKind === "ask_offer" ? (
                                              <div className="mt-2.5 flex flex-wrap items-center gap-1.5 border-t border-[var(--lm-border-subtle)] pt-2.5">
                                                <button
                                                  type="button"
                                                  disabled={busyTransferIds.has(ft.transfer_id)}
                                                  onClick={() =>
                                                    void runTransferAction(
                                                      ft.transfer_id,
                                                      () =>
                                                        onAcceptTransfer(
                                                          ft.transfer_id,
                                                        ),
                                                    )
                                                  }
                                                  className="inline-flex h-7 flex-1 items-center justify-center gap-1 whitespace-nowrap rounded-md bg-[var(--lm-brand)] px-2 text-[11px] font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
                                                >
                                                  <Check
                                                    size={12}
                                                    strokeWidth={1.75}
                                                  />
                                                  接收
                                                </button>
                                                <button
                                                  type="button"
                                                  disabled={busyTransferIds.has(ft.transfer_id)}
                                                  onClick={() =>
                                                    void handleSaveAsPending(ft)
                                                  }
                                                  className="inline-flex h-7 flex-1 items-center justify-center gap-1 whitespace-nowrap rounded-md border border-[var(--lm-border)] px-2 text-[11px] text-[var(--lm-text-primary)] hover:bg-[var(--lm-hover)] disabled:opacity-45"
                                                >
                                                  <FolderOpen
                                                    size={12}
                                                    strokeWidth={1.75}
                                                  />
                                                  另存为
                                                </button>
                                                <button
                                                  type="button"
                                                  disabled={busyTransferIds.has(ft.transfer_id)}
                                                  onClick={() =>
                                                    void runTransferAction(
                                                      ft.transfer_id,
                                                      () =>
                                                        onRejectTransfer(
                                                          ft.transfer_id,
                                                        ),
                                                    )
                                                  }
                                                  className="inline-flex h-7 items-center justify-center whitespace-nowrap rounded-md border border-[var(--lm-border)] px-2 text-[11px] text-[#D83931] hover:bg-[#FEECEB] disabled:opacity-45 dark:text-[#FF827D] dark:hover:bg-[#422325]"
                                                >
                                                  拒收
                                                </button>
                                              </div>
                                            ) : null}

                                            {cardKind === "on_demand_sync" ? (
                                              <div className="mt-2 flex flex-wrap items-center gap-1.5 border-t border-[var(--lm-border-subtle)] pt-2">
                                                <button
                                                  type="button"
                                                  disabled={busyTransferIds.has(ft.transfer_id)}
                                                  onClick={() =>
                                                    void runTransferAction(
                                                      ft.transfer_id,
                                                      () =>
                                                        onAcceptTransfer(
                                                          ft.transfer_id,
                                                        ),
                                                    )
                                                  }
                                                  className="inline-flex h-7 flex-1 items-center justify-center gap-1 whitespace-nowrap rounded-md bg-[var(--lm-brand)] px-2.5 text-[11px] font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
                                                >
                                                  <Download
                                                    size={12}
                                                    strokeWidth={1.75}
                                                  />
                                                  下载
                                                </button>
                                                <button
                                                  type="button"
                                                  disabled={busyTransferIds.has(ft.transfer_id)}
                                                  onClick={() =>
                                                    void handleSaveAsPending(ft)
                                                  }
                                                  className="inline-flex h-7 flex-1 items-center justify-center gap-1 whitespace-nowrap rounded-md border border-[var(--lm-border)] px-2.5 text-[11px] text-[var(--lm-text-primary)] hover:bg-[var(--lm-hover)] disabled:opacity-45"
                                                >
                                                  <FolderOpen
                                                    size={12}
                                                    strokeWidth={1.75}
                                                  />
                                                  另存为
                                                </button>
                                              </div>
                                            ) : null}

                                            {cardKind === "redownload" ? (
                                              <div className="mt-2 flex flex-wrap items-center justify-between gap-1.5 border-t border-[var(--lm-border-subtle)] pt-2">
                                                <button
                                                  type="button"
                                                  disabled={busyTransferIds.has(ft.transfer_id)}
                                                  onClick={() =>
                                                    void runTransferAction(
                                                      ft.transfer_id,
                                                      () =>
                                                        onAcceptTransfer(
                                                          ft.transfer_id,
                                                        ),
                                                    )
                                                  }
                                                  className="inline-flex h-7 items-center justify-center gap-1 whitespace-nowrap rounded-md bg-[var(--lm-brand)] px-2.5 text-[11px] font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
                                                >
                                                  <Download
                                                    size={12}
                                                    strokeWidth={1.75}
                                                  />
                                                  重新下载
                                                </button>
                                                {canRevealLocal ? (
                                                  <button
                                                    type="button"
                                                    onClick={() =>
                                                      void onRevealFile(
                                                        ft.local_path,
                                                      )
                                                    }
                                                    className="inline-flex h-6 items-center gap-1 whitespace-nowrap rounded px-2 text-[11px] text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                                                  >
                                                    <FolderSearch
                                                      size={12}
                                                      strokeWidth={1.75}
                                                    />
                                                    打开所在目录
                                                  </button>
                                                ) : null}
                                              </div>
                                            ) : null}

                                            {cardKind !== "ask_offer" &&
                                            cardKind !== "on_demand_sync" &&
                                            cardKind !== "redownload" &&
                                            (canOpenLocal ||
                                              canRevealLocal ||
                                              ft.state === "queued" ||
                                              ft.state === "transferring") ? (
                                              <div className="mt-2 flex flex-wrap items-center justify-between gap-1 border-t border-[var(--lm-border-subtle)] pt-2">
                                                <div className="flex flex-wrap items-center gap-1">
                                                  {canOpenLocal ? (
                                                    <button
                                                      type="button"
                                                      onClick={() =>
                                                        void onOpenFile(
                                                          ft.local_path,
                                                        )
                                                      }
                                                      className="inline-flex h-6 items-center gap-1 whitespace-nowrap rounded px-2 text-[11px] text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                                                    >
                                                      <ExternalLink
                                                        size={12}
                                                        strokeWidth={1.75}
                                                      />
                                                      打开
                                                    </button>
                                                  ) : null}
                                                  {canRevealLocal ? (
                                                    <button
                                                      type="button"
                                                      onClick={() =>
                                                        void onRevealFile(
                                                          ft.local_path,
                                                        )
                                                      }
                                                      className="inline-flex h-6 items-center gap-1 whitespace-nowrap rounded px-2 text-[11px] text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                                                    >
                                                      <FolderSearch
                                                        size={12}
                                                        strokeWidth={1.75}
                                                      />
                                                      打开所在目录
                                                    </button>
                                                  ) : null}
                                                </div>

                                                {ft.state === "queued" ||
                                                ft.state === "transferring" ? (
                                                  <button
                                                    type="button"
                                                    disabled={busyTransferIds.has(ft.transfer_id)}
                                                    onClick={() =>
                                                      void runTransferAction(
                                                        ft.transfer_id,
                                                        () =>
                                                          onCancelTransfer(
                                                            ft.transfer_id,
                                                          ),
                                                      )
                                                    }
                                                    className="inline-flex h-6 items-center whitespace-nowrap rounded px-1.5 text-[11px] text-[var(--lm-text-muted)] transition hover:bg-[var(--lm-hover)] hover:text-[#D83931] disabled:opacity-45 dark:hover:text-[#FF827D]"
                                                  >
                                                    取消
                                                  </button>
                                                ) : null}
                                              </div>
                                            ) : null}
                                            </div>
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

                                  {/* Minimalist hover quick-reaction circular button outside bubble corner (never squeezes layout) */}
                                  <button
                                    type="button"
                                    onClick={(e) => {
                                      e.stopPropagation();
                                      const r = e.currentTarget.getBoundingClientRect();
                                      setFloatingReaction((cur) =>
                                        cur?.msgId === msg.msg_id
                                          ? null
                                          : {
                                              msgId: msg.msg_id,
                                              rect: {
                                                left: r.left,
                                                top: r.top,
                                                right: r.right,
                                                bottom: r.bottom,
                                              },
                                            },
                                      );
                                    }}
                                    title="添加表情评论"
                                    aria-label="添加表情评论"
                                    className={`absolute bottom-0.5 z-10 inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-full border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] text-[var(--lm-text-muted)] shadow-xs transition-opacity duration-150 hover:border-[var(--lm-brand)]/45 hover:text-[var(--lm-brand-text)] ${
                                      isSelf ? "-left-7" : "-right-7"
                                    } ${
                                      floatingReaction?.msgId === msg.msg_id
                                        ? "opacity-100"
                                        : "opacity-0 pointer-events-none group-hover/msg:opacity-100 group-hover/msg:pointer-events-auto"
                                    }`}
                                  >
                                    <SmilePlus size={13} strokeWidth={1.75} />
                                  </button>
                                </div>
                              </div>

                              {/* Telegram-style Reaction Capsule Badges */}
                              {msg.reactions.length > 0 ? (
                                <div
                                  className={`mt-1 flex max-w-full flex-wrap items-center gap-1 ${
                                    isSelf ? "justify-end" : "justify-start"
                                  }`}
                                >
                                  {msg.reactions.map((rxn) => (
                                    <Tooltip
                                      key={`${msg.msg_id}-rxn-${rxn.emoji}`}
                                      label={rxn.reactor_names.join("、")}
                                      side="top"
                                    >
                                      <button
                                        type="button"
                                        onClick={() =>
                                          void handleToggleReactionGuarded(
                                            msg.msg_id,
                                            rxn.emoji,
                                          )
                                        }
                                        className={`inline-flex h-6 items-center gap-1 rounded-full border px-2 text-[12px] leading-none transition ${
                                          rxn.reacted_by_me
                                            ? "border-[var(--lm-brand)]/45 bg-[var(--lm-brand-soft)] font-medium text-[var(--lm-brand-text)]"
                                            : "border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                                        }`}
                                      >
                                        <EmojiGlyph
                                          emoji={rxn.emoji}
                                          size={14}
                                        />
                                        <span className="text-[11px] tabular-nums">
                                          {rxn.count}
                                        </span>
                                      </button>
                                    </Tooltip>
                                  ))}
                                </div>
                              ) : null}

                              {/* Read / Unread Receipt Line */}
                              {isSelf && conversation.conv_type !== "self_chat" ? (
                                <div className="mt-1 flex items-center gap-1 text-[11px]">
                                  {msg.status === "failed" ? (
                                    <button
                                      type="button"
                                      onClick={() =>
                                        void handleRetryMessageGuarded(msg.msg_id)
                                      }
                                      className="inline-flex items-center gap-1 text-[#D83931] hover:underline dark:text-[#FF827D]"
                                    >
                                      <AlertCircle
                                        size={12}
                                        strokeWidth={1.75}
                                      />
                                      发送失败，点击重发
                                    </button>
                                  ) : conversation.conv_type === "group" &&
                                    group ? (
                                    <button
                                      type="button"
                                      onClick={() =>
                                        onOpenGroupReadStatus(
                                          group.group_id,
                                          msg.msg_id,
                                        )
                                      }
                                      className="inline-flex items-center gap-1 text-[var(--lm-text-muted)] tabular-nums hover:text-[var(--lm-brand-text)]"
                                    >
                                      <CheckCheck
                                        size={12}
                                        strokeWidth={1.75}
                                      />
                                      {msg.read_count}/{groupTargetCount} 已读
                                    </button>
                                  ) : msg.status === "read" ||
                                    msg.read_count > 0 ? (
                                    <span className="inline-flex items-center gap-1 text-[var(--lm-text-muted)]">
                                      <CheckCheck
                                        size={12}
                                        strokeWidth={1.75}
                                        className="text-[#2EA121] dark:text-[#6CD368]"
                                      />
                                      已读
                                    </span>
                                  ) : msg.status === "delivered" ? (
                                    <span className="inline-flex items-center gap-1 text-[var(--lm-brand-text)]">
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
              </>
            )}
          </div>

          {/* Floating Scroll-to-Bottom / Unread New Messages Capsule */}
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

        {/* Drag-and-drop overlay */}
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

        {/* Resizable Borderless Full-Bleed Composer */}
        <footer className="relative z-20 shrink-0 border-t border-[var(--lm-divider)] bg-[var(--lm-canvas-bg)]">
          {/* Draggable Top Resize Handle */}
          <div
            role="separator"
            aria-orientation="horizontal"
            aria-label="拖拽调整输入框高度"
            onPointerDown={handleComposerResizeStart}
            className={`group absolute -top-1 right-0 left-0 z-30 flex h-2.5 cursor-row-resize items-center justify-center select-none ${
              resizingComposer ? "bg-[var(--lm-brand)]/15" : ""
            }`}
          >
            <span
              className={`h-0.5 w-10 rounded-full transition ${
                resizingComposer
                  ? "bg-[var(--lm-brand)]"
                  : "bg-transparent group-hover:bg-[var(--lm-brand)]/60"
              }`}
            />
          </div>

          {replyTo ? (() => {
            const composerReply = buildReplyPreviewFromMessage(replyTo);
            return (
              <div className="flex items-center justify-between gap-2.5 border-b border-[var(--lm-border-subtle)] bg-[var(--lm-canvas-subtle)] px-4 py-2 text-xs">
                <div className="flex min-w-0 flex-1 items-center gap-2 border-l-2 border-[var(--lm-brand)] pl-2.5">
                  {composerReply.image_path ? (
                    <LazyThumbImage
                      localPath={composerReply.image_path}
                      alt={composerReply.file_name ?? "图片"}
                      maxDim={96}
                      iconSize={13}
                      className="h-7 w-7 shrink-0 rounded bg-[var(--lm-surface)]"
                      imgClassName="h-full w-full object-cover"
                    />
                  ) : composerReply.msg_type === "image" ? (
                    <span className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]">
                      <ImageIcon size={13} strokeWidth={1.75} />
                    </span>
                  ) : composerReply.msg_type === "folder" ? (
                    <span className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded bg-[#FFF3E5] text-[#E37318] dark:bg-[#3F2E1A] dark:text-[#FFB156]">
                      <Folder size={13} strokeWidth={1.75} />
                    </span>
                  ) : composerReply.msg_type === "file" ? (
                    <span className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]">
                      <FileText size={13} strokeWidth={1.75} />
                    </span>
                  ) : null}

                  <div className="min-w-0 flex-1">
                    <div className="truncate text-[11px] font-medium text-[var(--lm-brand-text)]">
                      回复 {composerReply.sender_name}
                    </div>
                    <div className="truncate text-[11px] text-[var(--lm-text-secondary)]">
                      <EmojiText text={composerReply.summary} />
                    </div>
                  </div>
                </div>
                <button
                  type="button"
                  onClick={() => {
                    setReplyTo(null);
                    pendingReplyDraftIdRef.current = null;
                    persistDraftDebounced(conversation.conv_id, inputText, null);
                    requestAnimationFrame(() => textareaRef.current?.focus());
                  }}
                  className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded text-[var(--lm-text-muted)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  aria-label="取消引用"
                >
                  <X size={14} strokeWidth={1.75} />
                </button>
              </div>
            );
          })() : null}

          {/* Composer icon strip */}
          <div className="flex h-9 items-center justify-between px-3">
            <div className="flex min-w-0 items-center gap-0.5 overflow-x-auto no-scrollbar">
              <Tooltip
                label="表情与自定义表情"
                side="top"
                disabled={emojiPickerOpen}
              >
                <button
                  ref={emojiBtnRef}
                  type="button"
                  onClick={() => {
                    setPhrasePopoverOpen(false);
                    setNudgePopoverOpen(false);
                    setWallpaperPopoverOpen(false);
                    setEmojiPickerOpen((v) => !v);
                  }}
                  className={`inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-md transition ${
                    emojiPickerOpen
                      ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                      : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  }`}
                  aria-label="表情与自定义表情"
                >
                  <Smile size={16} strokeWidth={1.75} />
                </button>
              </Tooltip>

              <Tooltip
                label="常用短语"
                side="top"
                disabled={phrasePopoverOpen}
              >
                <button
                  ref={phraseBtnRef}
                  type="button"
                  onClick={() => {
                    setEmojiPickerOpen(false);
                    setNudgePopoverOpen(false);
                    setWallpaperPopoverOpen(false);
                    setPhrasePopoverOpen((v) => !v);
                  }}
                  className={`inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-md transition ${
                    phrasePopoverOpen
                      ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                      : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  }`}
                  aria-label="常用短语"
                >
                  <BookMarked size={16} strokeWidth={1.75} />
                </button>
              </Tooltip>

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

              <div className="relative shrink-0">
                <Tooltip
                  label="发送震动提醒"
                  side="top"
                  disabled={nudgePopoverOpen}
                >
                  <button
                    ref={nudgeBtnRef}
                    type="button"
                    onClick={() => {
                      if (conversation.conv_type !== "dm" || !peer) {
                        onNotify("请在同事单聊窗口中使用震动提醒");
                        return;
                      }
                      setEmojiPickerOpen(false);
                      setPhrasePopoverOpen(false);
                      setWallpaperPopoverOpen(false);
                      setNudgePopoverOpen((v) => !v);
                    }}
                    className={`inline-flex h-7 w-7 items-center justify-center rounded-md transition ${
                      nudgePopoverOpen
                        ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                        : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                    }`}
                    aria-label="发送震动提醒"
                  >
                    <Bell size={16} strokeWidth={1.75} />
                  </button>
                </Tooltip>

                <AnchoredPopover
                  open={nudgePopoverOpen && peer !== null}
                  anchorRef={nudgeBtnRef}
                  onClose={() => setNudgePopoverOpen(false)}
                  side="top"
                  align="start"
                  ariaLabel="发送震动提醒"
                  className="w-72 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-3 shadow-xl"
                >
                  <div className="mb-1.5 flex items-center justify-between gap-2">
                    <span className="min-w-0 truncate text-xs font-semibold text-[var(--lm-text-primary)]">
                      震动提醒 · {conversation.title}
                    </span>
                    <button
                      type="button"
                      onClick={() => setNudgePopoverOpen(false)}
                      className="shrink-0 text-[var(--lm-text-muted)] hover:text-[var(--lm-text-primary)]"
                      aria-label="关闭"
                    >
                      <X size={13} strokeWidth={1.75} />
                    </button>
                  </div>
                  <p className="mb-2 text-[11px] text-[var(--lm-text-muted)]">
                    对方在后台时也会弹出提醒卡片（15 秒内不重复提醒，忙碌或勿扰时静默）。
                  </p>
                  <textarea
                    value={nudgeText}
                    onChange={(e) => setNudgeText(e.target.value)}
                    rows={2}
                    maxLength={200}
                    autoFocus
                    placeholder="可选：输入提醒内容（留空则发送默认提醒）..."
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
                      className="inline-flex h-7 items-center gap-1 rounded-md bg-[var(--lm-brand)] px-3 text-xs font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
                    >
                      <Send size={12} strokeWidth={1.75} />
                      {nudgeBusy ? "发送中..." : "立即提醒"}
                    </button>
                  </div>
                </AnchoredPopover>
              </div>

              <Tooltip label="发起投票或接龙" side="top">
                <button
                  type="button"
                  onClick={() => setCreatePollOpen(true)}
                  className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  aria-label="发起投票或接龙"
                >
                  <BarChart3 size={16} strokeWidth={1.75} />
                </button>
              </Tooltip>

              {conversation.conv_type === "group" ? (
                <Tooltip label="发起群互动抓阄 / 盲盒抽签" side="top">
                  <button
                    type="button"
                    onClick={() => setCreateRaffleOpen(true)}
                    className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                    aria-label="发起群互动抓阄"
                  >
                    <Dices size={16} strokeWidth={1.75} />
                  </button>
                </Tooltip>
              ) : null}

              <Tooltip
                label={
                  ackMode
                    ? "取消「需要确认」通知模式"
                    : "切换「需要确认」模式（接收方点击“已收到”回执）"
                }
                side="top"
              >
                <button
                  type="button"
                  onClick={() => setAckMode((v) => !v)}
                  className={`inline-flex h-7 items-center gap-1 rounded-md px-2 text-[11px] font-medium transition ${
                    ackMode
                      ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                      : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  }`}
                  aria-label="需要确认模式"
                >
                  <ClipboardCheck size={15} strokeWidth={1.75} />
                  <span className="hidden sm:inline">需确认</span>
                </button>
              </Tooltip>

              <Tooltip
                label="屏幕截图（Shift+点击隐藏主窗）"
                shortcut="Ctrl+Alt+A"
                side="top"
              >
                <button
                  type="button"
                  onClick={(e) => onStartScreenshot(e.shiftKey)}
                  onContextMenu={(e) => {
                    e.preventDefault();
                    onStartScreenshot(true);
                  }}
                  className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  aria-label="屏幕截图"
                >
                  <Scissors size={16} strokeWidth={1.75} />
                </button>
              </Tooltip>
            </div>
          </div>

          {/* Optional Strong-Ack Mode Strip */}
          {ackMode ? (
            <div className="flex flex-wrap items-center gap-2 border-y border-[var(--lm-border-subtle)] bg-[var(--lm-brand-soft)]/55 px-4 py-1.5 text-xs">
              <span className="inline-flex shrink-0 items-center gap-1 font-medium text-[var(--lm-brand-text)]">
                <ClipboardCheck size={13} strokeWidth={1.75} />
                确认通知
              </span>
              <input
                value={ackTitle}
                onChange={(e) => setAckTitle(e.target.value)}
                maxLength={80}
                placeholder="可选：输入通知标题（如：图纸提交节点）"
                className="h-6 min-w-[140px] flex-1 rounded bg-[var(--lm-canvas-bg)]/90 px-2 text-[11.5px] text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:ring-1 focus:ring-[var(--lm-brand)] focus:outline-none"
              />
              <button
                type="button"
                onClick={() => {
                  setAckMode(false);
                  setAckTitle("");
                }}
                className="inline-flex h-5 w-5 shrink-0 items-center justify-center rounded text-[var(--lm-text-muted)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                aria-label="退出确认通知模式"
              >
                <X size={12} strokeWidth={1.75} />
              </button>
            </div>
          ) : null}

          {/* Borderless transparent textarea with resizable height */}
          <div className="px-4">
            <textarea
              ref={textareaRef}
              value={inputText}
              onChange={(e) => {
                const next = e.target.value;
                setInputText(next);
                persistDraftDebounced(
                  conversation.conv_id,
                  next,
                  replyTo?.msg_id ?? null,
                );
                notifyTypingActivity(conversation.conv_id, next);
              }}
              onKeyDown={handleInputKeyDown}
              onPaste={(e) => void handlePaste(e)}
              style={{
                height: `${composerHeight}px`,
                fontSize: "var(--lm-chat-font-size)",
              }}
              placeholder={
                ackMode
                  ? `输入需要「${conversation.title}」确认收到的通知正文...`
                  : `发送给 ${conversation.title}...`
              }
              className="w-full resize-none border-0 bg-transparent p-0 leading-relaxed text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:outline-none"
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
              className="inline-flex h-7 shrink-0 items-center justify-center whitespace-nowrap rounded-md bg-[var(--lm-brand)] px-4 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-40"
            >
              {ackMode ? "发送确认通知" : "发送"}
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
            onRevealFile={onRevealFile}
            onRequestOcr={(req) => setOcrTarget(req)}
            onNotify={onNotify}
          />
        ) : null}

        <OcrResultModal
          target={ocrTarget}
          onClose={() => setOcrTarget(null)}
          onInsertToChat={handleInsertEmojiAtCursor}
          onNotify={onNotify}
        />
      </main>

      <EmojiStickerPicker
        open={emojiPickerOpen}
        anchorRef={emojiBtnRef}
        stickers={customStickers}
        uploadingSticker={uploadingSticker}
        onClose={() => setEmojiPickerOpen(false)}
        onSelectEmoji={handleInsertEmojiAtCursor}
        onSelectSticker={(st) => void handleSendStickerClick(st)}
        onUploadSticker={onUploadSticker}
        onDeleteSticker={onDeleteSticker}
        onReorderStickers={onReorderStickers}
      />

      <QuickPhrasePopover
        open={phrasePopoverOpen}
        anchorRef={phraseBtnRef}
        phrases={quickPhrases}
        onClose={() => setPhrasePopoverOpen(false)}
        onSelect={(phrase) => {
          handleInsertEmojiAtCursor(phrase.content);
          onUseQuickPhrase(phrase.phrase_id);
        }}
        onOpenManage={onOpenManagePhrases}
      />

      {createPollOpen ? (
        <CreatePollModal
          targetTitle={conversation.title}
          onClose={() => setCreatePollOpen(false)}
          onSubmit={async (payload) => {
            await onSendPollCard({
              convId: conversation.conv_id,
              mode: payload.mode,
              title: payload.title,
              description: payload.description,
              options: payload.options,
              replyToId: replyTo?.msg_id ?? null,
            });
            setReplyTo(null);
            onSaveDraftLocal(conversation.conv_id, inputText, null);
          }}
        />
      ) : null}

      {createRaffleOpen ? (
        <CreateRaffleModal
          fixedConvId={conversation.conv_id}
          fixedTargetTitle={conversation.title}
          onClose={() => setCreateRaffleOpen(false)}
          onSubmit={async (payload) => {
            await onSendRaffleCard({
              ...payload,
              replyToId: replyTo?.msg_id ?? null,
            });
            setReplyTo(null);
            onSaveDraftLocal(conversation.conv_id, inputText, null);
          }}
        />
      ) : null}

      <FloatingReactionPopover
        open={floatingReaction !== null}
        anchorRect={floatingReaction?.rect ?? null}
        reactedByMeEmojis={
          new Set(
            (floatingReaction
              ? messagesById.get(floatingReaction.msgId)?.reactions ?? []
              : []
            )
              .filter((r) => r.reacted_by_me)
              .map((r) => r.emoji),
          )
        }
        onPick={(emoji) => {
          if (floatingReaction) {
            void handleToggleReactionGuarded(floatingReaction.msgId, emoji);
          }
        }}
        onClose={() => setFloatingReaction(null)}
      />

      <ContextMenu
        open={msgContextMenu !== null && contextMenuMsg !== null}
        x={msgContextMenu?.x ?? 0}
        y={msgContextMenu?.y ?? 0}
        groups={msgContextMenuGroups}
        headerSlot={
          contextMenuMsg &&
          contextMenuMsg.status !== "recalled" &&
          contextMenuMsg.msg_type !== "system" ? (
            <QuickReactionCapsule
              reactedByMeEmojis={
                new Set(
                  contextMenuMsg.reactions
                    .filter((r) => r.reacted_by_me)
                    .map((r) => r.emoji),
                )
              }
              expanded={contextReactionExpanded}
              onToggleExpand={() => setContextReactionExpanded((v) => !v)}
              onPick={(emoji) => {
                const mid = contextMenuMsg.msg_id;
                setMsgContextMenu(null);
                setContextReactionExpanded(false);
                void handleToggleReactionGuarded(mid, emoji);
              }}
            />
          ) : null
        }
        onClose={() => {
          setMsgContextMenu(null);
          setContextReactionExpanded(false);
        }}
      />
    </div>
  );
});

function StickerBubble({
  sticker,
  onOpenPreview,
  onLoaded,
}: {
  sticker: StickerMetaDto;
  onOpenPreview?: () => void;
  onLoaded?: () => void;
}) {
  const src = useCasMediaSrc(sticker.cas_hash);

  return (
    <button
      type="button"
      onClick={onOpenPreview}
      title={sticker.name || "自定义表情"}
      className="inline-flex max-h-[140px] max-w-[140px] items-center justify-center overflow-hidden rounded-lg border border-black/[0.05] bg-transparent p-0.5 transition hover:border-[var(--lm-border)] focus:outline-none dark:border-white/[0.06]"
    >
      {src ? (
        <img
          src={src}
          alt={sticker.name || "自定义表情"}
          draggable={false}
          onLoad={() => onLoaded?.()}
          className="max-h-[136px] max-w-[136px] rounded-md object-contain"
        />
      ) : (
        <div className="flex h-32 w-32 items-center justify-center rounded-md bg-[var(--lm-surface)] text-[11px] text-[var(--lm-text-muted)]">
          加载表情...
        </div>
      )}
    </button>
  );
}

function ReplyQuoteCard({
  replyToId,
  preview,
  onJump,
}: {
  replyToId: string;
  preview: ReplyPreviewDto | null;
  onJump: () => void;
}) {
  const isMutedState = Boolean(preview?.is_recalled || preview?.is_deleted);
  const senderLabel = preview?.sender_name || "历史消息";
  const summaryText = preview?.summary || "点击定位原消息";
  const msgType = preview?.msg_type ?? "text";

  return (
    <button
      key={replyToId}
      type="button"
      onClick={onJump}
      className="mb-2 flex w-full min-w-0 max-w-full items-center gap-2 overflow-hidden rounded-md border-l-2 border-[var(--lm-brand)] bg-black/[0.045] px-2.5 py-1.5 text-left transition hover:bg-black/[0.08] dark:bg-white/[0.07] dark:hover:bg-white/[0.12]"
    >
      {!isMutedState && preview?.image_path ? (
        <LazyThumbImage
          localPath={preview.image_path}
          alt={preview.file_name ?? "引用图片"}
          maxDim={96}
          iconSize={14}
          className="h-8 w-8 shrink-0 rounded bg-[var(--lm-surface)]"
          imgClassName="h-full w-full object-cover"
        />
      ) : !isMutedState && msgType === "image" ? (
        <span className="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]">
          <ImageIcon size={14} strokeWidth={1.75} />
        </span>
      ) : !isMutedState && msgType === "folder" ? (
        <span className="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded bg-[#FFF3E5] text-[#E37318] dark:bg-[#3F2E1A] dark:text-[#FFB156]">
          <Folder size={14} strokeWidth={1.75} />
        </span>
      ) : !isMutedState && msgType === "file" ? (
        <span className="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]">
          <FileText size={14} strokeWidth={1.75} />
        </span>
      ) : null}

      <div className="min-w-0 flex-1">
        <div className="truncate text-[11px] font-medium text-[var(--lm-brand-text)]">
          {senderLabel}
        </div>
        <div
          className={`line-clamp-1 text-[11px] [overflow-wrap:anywhere] ${
            isMutedState
              ? "italic text-[var(--lm-text-muted)]"
              : "text-[var(--lm-text-secondary)]"
          }`}
        >
          <EmojiText text={summaryText} />
        </div>
      </div>
    </button>
  );
}

function FolderSummaryCard({
  content,
  isSelf,
  showTail,
  radiusClass,
  onOpenFile,
  onRevealFile,
}: {
  content: string;
  isSelf: boolean;
  showTail: boolean;
  radiusClass: string;
  onOpenFile: (path: string) => Promise<void>;
  onRevealFile: (path: string) => Promise<void>;
}) {
  const info = parseFolderSummary(content);
  return (
    <div className="relative w-full min-w-0 max-w-full sm:w-80">
      {showTail ? (
        <TelegramBubbleTail
          isSelf={isSelf}
          fill="var(--lm-surface-elevated)"
          stroke="var(--lm-border)"
        />
      ) : null}
      <div
        className={`w-full min-w-0 max-w-full overflow-hidden border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-3 ${radiusClass}`}
      >
        <div className="flex min-w-0 items-center gap-2.5">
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
                : "文件夹传输"}
            </div>
          </div>
        </div>
        {info.localPath ? (
          <div className="mt-2 flex flex-wrap items-center gap-1 border-t border-[var(--lm-border-subtle)] pt-2">
            <button
              type="button"
              onClick={() => void onOpenFile(info.localPath!)}
              className="inline-flex h-6 items-center gap-1 whitespace-nowrap rounded px-2 text-[11px] text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
            >
              <ExternalLink size={12} strokeWidth={1.75} />
              打开文件夹
            </button>
            <button
              type="button"
              onClick={() => void onRevealFile(info.localPath!)}
              className="inline-flex h-6 items-center gap-1 whitespace-nowrap rounded px-2 text-[11px] text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
            >
              <FolderSearch size={12} strokeWidth={1.75} />
              在文件夹中显示
            </button>
          </div>
        ) : null}
      </div>
    </div>
  );
}
