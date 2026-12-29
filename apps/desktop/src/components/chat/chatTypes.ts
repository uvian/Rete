import type {
  ConversationDto,
  CustomStickerDto,
  DraftDto,
  FontSizePreset,
  GroupDto,
  LiveTransferProgress,
  MessageDto,
  PeerDto,
  PollMode,
  QuickPhraseDto,
  SelfProfileDto,
} from "../../types/limes";
import type { AvatarPreviewTarget } from "../AvatarPreviewModal";
import type { CreateRaffleSubmitPayload } from "../CollabCards";
import type { TypingUserEntry } from "../ui/TypingDots";
import type { UnifiedSearchTab } from "../UnifiedSearchModal";

export interface ChatPaneProps {
  conversation: ConversationDto | null;
  peer: PeerDto | null;
  peersById: Map<string, PeerDto>;
  group: GroupDto | null;
  selfProfile?: SelfProfileDto | null;
  selfUserId: string;
  selfDisplayName?: string;
  selfDepartment?: string;
  selfAvatarHash: string | null;
  onPreviewAvatar?: (target: AvatarPreviewTarget) => void;
  messages: MessageDto[];
  draft: DraftDto | undefined;
  liveProgress: Record<string, LiveTransferProgress>;
  offlineNoticeOverride: string | null;
  typingUsers?: TypingUserEntry[];
  sendMode: "enter" | "ctrl_enter";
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
    mentions?: string[],
    mentionAll?: boolean,
  ) => Promise<boolean>;
  onSendBurnText: (
    convId: string,
    text: string,
    ttlSecs: number,
    replyToId: string | null,
  ) => Promise<boolean>;
  onSendBurnImages: (
    convId: string,
    paths: string[],
    ttlSecs: number,
  ) => Promise<void>;
  onSendBurnPastedImage: (
    convId: string,
    fileName: string,
    bytes: number[],
    ttlSecs: number,
  ) => Promise<void>;
  onRevealBurn: (msgId: string) => Promise<void>;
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
  pendingMention?: { id: number; userId: string; displayName: string } | null;
  onConsumePendingMention?: () => void;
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
  onOpenGroupManage: (tab: "profile" | "announcement" | "members") => void;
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
