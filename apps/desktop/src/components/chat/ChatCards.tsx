import type { MouseEvent as ReactMouseEvent, ReactNode } from "react";
import {
  AlertCircle,
  Check,
  Clock,
  Download,
  ExternalLink,
  FileText,
  Folder,
  FolderOpen,
  FolderSearch,
  Image as ImageIcon,
  Loader2,
} from "lucide-react";
import { useCasMediaSrc } from "../../lib/casMediaCache";
import { useTransferProgress } from "../../stores/liveTransferStore";
import {
  classifyTransferCard,
  formatBytes,
  formatShortTime,
  formatSpeed,
  MISSING_LOCAL_BADGE,
  ON_DEMAND_TRANSFER_BADGE,
  TRANSFER_STATE_META,
} from "../../lib/format";
import type {
  ConversationDto,
  MessageDto,
  ReplyPreviewDto,
  StickerMetaDto,
  TransferDto,
} from "../../types/limes";
import { EmojiText } from "../ui/EmojiGlyph";
import { LazyThumbImage } from "../ui/LazyThumbImage";
import { Tooltip } from "../ui/Tooltip";
import { parseFolderSummary, TelegramBubbleTail } from "./chatHelpers";

/**
 * Telegram-style overlapping double check: compact front tick paired with a
 * slightly taller, wider back tick (前小后稍大).
 */
function TgDoubleCheck({
  size = 15,
  className = "",
}: {
  size?: number;
  className?: string;
}) {
  const height = Math.round((size * 14) / 18 * 10) / 10;
  return (
    <svg
      width={size}
      height={height}
      viewBox="0 0 18 14"
      fill="none"
      aria-hidden="true"
      className={`shrink-0 ${className}`}
    >
      {/* Front (smaller) tick */}
      <path
        d="M1.5 7.9L4.7 11.1L10.1 4.9"
        stroke="currentColor"
        strokeWidth="1.65"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      {/* Back (slightly larger & taller) tick */}
      <path
        d="M7.4 9.7L8.9 11.2L16.4 2.7"
        stroke="currentColor"
        strokeWidth="1.65"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

export interface BubbleMetaFooterProps {
  msg: MessageDto;
  isSelf: boolean;
  convType: ConversationDto["conv_type"];
  groupId?: string | null;
  groupTargetCount: number;
  variant?: "inline" | "overlay" | "sticker" | "card";
  onOpenGroupReadStatus?: (groupId: string, msgId: string) => void;
}

/**
 * Compact Telegram-style timestamp + delivery/read receipt indicator embedded
 * at the bottom-right of text bubbles, images, stickers, and file/collab cards.
 */
export function BubbleMetaFooter({
  msg,
  isSelf,
  convType,
  groupId,
  groupTargetCount,
  variant = "inline",
  onOpenGroupReadStatus,
}: BubbleMetaFooterProps) {
  const isOverlay = variant === "overlay";
  const isSticker = variant === "sticker";
  const timeLabel = formatShortTime(msg.created_at);
  const showReceipt = isSelf && convType !== "self_chat";

  const wrapperClass = isOverlay
    ? "inline-flex items-end gap-[3px] rounded-full bg-black/65 px-1.5 py-0.5 text-white shadow-2xs select-none"
    : isSticker
      ? "inline-flex items-end gap-[3px] rounded-full border border-black/[0.06] bg-[#EEF0F3] px-1.5 py-0.5 text-[#5F6672] shadow-2xs select-none dark:border-white/[0.1] dark:bg-[#2C2F36] dark:text-[#C5CAD3]"
      : "inline-flex items-end gap-[3px] text-[var(--lm-text-secondary)]/80 select-none";

  const readGreenClass = isOverlay
    ? "text-[#6CD368]"
    : "text-[#2EA121] dark:text-[#6CD368]";
  const subtleIconClass = isOverlay
    ? "text-white/85"
    : isSticker
      ? "text-[#5F6672] dark:text-[#C5CAD3]"
      : "text-[var(--lm-text-muted)] dark:text-[#9AA0A6]";
  const allGroupRead =
    groupTargetCount > 0 && msg.read_count >= groupTargetCount;

  let receiptNode: ReactNode = null;
  if (showReceipt) {
    if (msg.status === "failed") {
      receiptNode = (
        <Tooltip label="发送失败" side="top">
          <span
            className={`inline-flex shrink-0 items-center ${
              isOverlay ? "text-[#FF827D]" : "text-[#D83931] dark:text-[#FF827D]"
            }`}
            aria-label="发送失败"
          >
            <AlertCircle size={12} strokeWidth={1.75} />
          </span>
        </Tooltip>
      );
    } else if (convType === "group" && groupId && onOpenGroupReadStatus) {
      receiptNode = (
        <Tooltip label="查看已读明细" side="top">
          <button
            type="button"
            onClick={(e) => {
              e.stopPropagation();
              onOpenGroupReadStatus(groupId, msg.msg_id);
            }}
            aria-label={`已读 ${msg.read_count}/${groupTargetCount}，查看已读明细`}
            className={`inline-flex shrink-0 items-end gap-[3px] rounded px-0.5 text-[10.5px] leading-none tabular-nums transition focus:outline-none ${
              allGroupRead
                ? `${readGreenClass} hover:opacity-80`
                : isOverlay
                  ? "text-white/90 hover:text-white"
                  : "text-[var(--lm-text-secondary)] hover:text-[var(--lm-brand-text)]"
            }`}
          >
            <span>
              {msg.read_count}/{groupTargetCount}
            </span>
            <TgDoubleCheck size={15} />
          </button>
        </Tooltip>
      );
    } else if (msg.status === "read" || msg.read_count > 0) {
      receiptNode = (
        <Tooltip label="已读" side="top">
          <span
            className={`inline-flex shrink-0 items-center ${readGreenClass}`}
            aria-label="已读"
          >
            <TgDoubleCheck size={15} />
          </span>
        </Tooltip>
      );
    } else if (msg.status === "delivered") {
      receiptNode = (
        <Tooltip label="未读（已送达）" side="top">
          <span
            className={`inline-flex shrink-0 items-center ${subtleIconClass}`}
            aria-label="未读（已送达）"
          >
            <Check size={13} strokeWidth={1.75} />
          </span>
        </Tooltip>
      );
    } else if (msg.status === "sent") {
      receiptNode = (
        <Tooltip label="离线暂存，对方上线后自动送达" side="top">
          <span
            className={`inline-flex shrink-0 items-center ${subtleIconClass}`}
            aria-label="离线暂存，对方上线后自动送达"
          >
            <Clock size={11} strokeWidth={1.75} />
          </span>
        </Tooltip>
      );
    } else {
      receiptNode = (
        <Tooltip label="发送中..." side="top">
          <span
            className={`inline-flex shrink-0 items-center ${subtleIconClass}`}
            aria-label="发送中"
          >
            <Loader2 size={11} strokeWidth={1.75} className="animate-spin" />
          </span>
        </Tooltip>
      );
    }
  }

  return (
    <span className={wrapperClass}>
      <span className="whitespace-nowrap text-[10.5px] leading-none tabular-nums">
        {timeLabel}
      </span>
      {receiptNode}
    </span>
  );
}

export function StickerBubble({
  sticker,
  metaFooter,
  onOpenPreview,
  onLoaded,
}: {
  sticker: StickerMetaDto;
  metaFooter?: ReactNode;
  onOpenPreview?: () => void;
  onLoaded?: () => void;
}) {
  const src = useCasMediaSrc(sticker.cas_hash);

  return (
    <div className="relative inline-flex w-fit max-w-full flex-col items-end">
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
      {metaFooter ? (
        <div className="mt-1 flex justify-end">{metaFooter}</div>
      ) : null}
    </div>
  );
}

export function ReplyQuoteCard({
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

export function FolderSummaryCard({
  content,
  isSelf,
  showTail,
  radiusClass,
  metaFooter,
  onOpenFile,
  onRevealFile,
}: {
  content: string;
  isSelf: boolean;
  showTail: boolean;
  radiusClass: string;
  metaFooter?: ReactNode;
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
          <div className="mt-2 flex flex-wrap items-center justify-between gap-x-2 gap-y-1 border-t border-[var(--lm-border-subtle)] pt-2">
            <div className="flex flex-wrap items-center gap-1">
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
            {metaFooter ? <div className="ml-auto shrink-0">{metaFooter}</div> : null}
          </div>
        ) : metaFooter ? (
          <div className="mt-2 flex justify-end">{metaFooter}</div>
        ) : null}
      </div>
    </div>
  );
}

export function PlainFileFallbackCard({
  content,
  isSelf,
  showTail,
  radiusClass,
  metaFooter,
}: {
  content: string;
  isSelf: boolean;
  showTail: boolean;
  radiusClass: string;
  metaFooter?: ReactNode;
}) {
  return (
    <div className="relative max-w-full min-w-0">
      {showTail ? (
        <TelegramBubbleTail
          isSelf={isSelf}
          fill="var(--lm-surface-elevated)"
          stroke="var(--lm-border)"
        />
      ) : null}
      <div
        className={`flex min-w-0 max-w-full items-center gap-2.5 border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-3.5 py-2.5 text-xs text-[var(--lm-text-primary)] ${radiusClass}`}
      >
        <FileText
          size={18}
          strokeWidth={1.75}
          className="shrink-0 text-[var(--lm-brand-text)]"
        />
        <span className="min-w-0 truncate font-medium">{content}</span>
        {metaFooter ? (
          <div className="ml-auto shrink-0 self-end pl-1">{metaFooter}</div>
        ) : null}
      </div>
    </div>
  );
}

export function ImageTransferCard({
  msg,
  transfer,
  cardRadiusClass,
  lbIdx,
  metaFooter,
  onContextMenu,
  onOpenLightbox,
  onRevealFile,
  onLoaded,
}: {
  msg: MessageDto;
  transfer: TransferDto;
  cardRadiusClass: string;
  lbIdx: number;
  metaFooter?: ReactNode;
  onContextMenu: (
    e: ReactMouseEvent<HTMLElement>,
    msg: MessageDto,
    transferId: string | null,
  ) => void;
  onOpenLightbox: (index: number) => void;
  onRevealFile: (path: string) => Promise<void>;
  onLoaded: (msgId: string) => void;
}) {
  return (
    <div
      onContextMenu={(e) => onContextMenu(e, msg, transfer.transfer_id)}
      className="group/img relative w-fit min-w-0 max-w-full"
    >
      <div
        className={`w-fit max-w-full overflow-hidden border border-black/[0.08] bg-transparent dark:border-white/[0.1] ${cardRadiusClass}`}
      >
        <button
          type="button"
          onClick={() => {
            if (lbIdx >= 0) onOpenLightbox(lbIdx);
          }}
          aria-label={`查看图片 ${transfer.file_name}`}
          title={transfer.file_name}
          className="block min-h-[44px] min-w-[76px] w-fit max-w-full cursor-pointer overflow-hidden focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--lm-brand)]/40"
        >
          <LazyThumbImage
            localPath={transfer.local_path}
            alt={transfer.file_name}
            maxDim={560}
            className="max-w-full"
            placeholderClassName="h-36 w-44 bg-[var(--lm-surface)]"
            imgClassName="block h-auto w-auto max-h-[260px] max-w-[280px] object-cover transition hover:opacity-95"
            onLoaded={() => onLoaded(msg.msg_id)}
          />
        </button>
      </div>

      {/* Hover quick-reveal button relocated to top-right to avoid colliding with bottom-right time pill */}
      <div className="pointer-events-none absolute top-1.5 right-1.5 z-10 opacity-0 transition-opacity duration-150 group-hover/img:pointer-events-auto group-hover/img:opacity-100 focus-within:pointer-events-auto focus-within:opacity-100">
        <Tooltip label="在文件夹中显示" side="top">
          <button
            type="button"
            onClick={(e) => {
              e.stopPropagation();
              void onRevealFile(transfer.local_path);
            }}
            aria-label="在文件夹中显示"
            className="inline-flex h-6 w-6 items-center justify-center rounded-md bg-black/70 text-white transition hover:bg-black/80 focus:outline-none focus-visible:ring-2 focus-visible:ring-white/60"
          >
            <FolderSearch size={13} strokeWidth={1.75} />
          </button>
        </Tooltip>
      </div>

      {metaFooter ? (
        <div className="absolute right-1.5 bottom-1.5 z-10">{metaFooter}</div>
      ) : null}
    </div>
  );
}

export function FileTransferCard({
  msg,
  transfer: ft,
  isSelf,
  showCardTail,
  cardRadiusClass,
  canOpenLocal,
  canRevealLocal,
  busyTransferIds,
  promptedTransferIds,
  dismissedTransferIds,
  metaFooter,
  onContextMenu,
  onRunTransferAction,
  onAcceptTransfer,
  onSaveAsPending,
  onRejectTransfer,
  onCancelTransfer,
  onOpenFile,
  onRevealFile,
}: {
  msg: MessageDto;
  transfer: TransferDto;
  isSelf: boolean;
  showCardTail: boolean;
  cardRadiusClass: string;
  canOpenLocal: boolean;
  canRevealLocal: boolean;
  busyTransferIds: ReadonlySet<string>;
  promptedTransferIds?: ReadonlySet<string>;
  dismissedTransferIds?: ReadonlySet<string>;
  metaFooter?: ReactNode;
  onContextMenu: (
    e: ReactMouseEvent<HTMLElement>,
    msg: MessageDto,
    transferId: string | null,
  ) => void;
  onRunTransferAction: (
    transferId: string,
    action: () => Promise<void>,
  ) => Promise<void>;
  onAcceptTransfer: (
    transferId: string,
    customSavePath?: string | null,
  ) => Promise<void>;
  onSaveAsPending: (transfer: TransferDto) => Promise<void>;
  onRejectTransfer: (transferId: string) => Promise<void>;
  onCancelTransfer: (transferId: string) => Promise<void>;
  onOpenFile: (path: string) => Promise<void>;
  onRevealFile: (path: string) => Promise<void>;
}) {
  const live = useTransferProgress(ft.transfer_id);
  const cardKind = classifyTransferCard(
    ft,
    promptedTransferIds,
    dismissedTransferIds,
  );
  const transferred =
    ft.state === "done"
      ? ft.total_size
      : (live?.transferred_bytes ?? ft.transferred);
  const total = live?.total_bytes ?? ft.total_size;
  const pct =
    total > 0
      ? Math.min(100, Math.round((transferred / total) * 100))
      : ft.state === "done"
        ? 100
        : 0;
  const stateMeta =
    cardKind === "on_demand_sync"
      ? ON_DEMAND_TRANSFER_BADGE
      : cardKind === "redownload"
        ? MISSING_LOCAL_BADGE
        : TRANSFER_STATE_META[ft.state];

  return (
    <div
      onContextMenu={(e) => onContextMenu(e, msg, ft.transfer_id)}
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
              <Folder size={18} strokeWidth={1.75} />
            ) : (
              <FileText size={18} strokeWidth={1.75} />
            )}
          </span>
          <div className="min-w-0 flex-1">
            <div className="truncate text-[13px] font-medium text-[var(--lm-text-primary)]">
              {ft.file_name}
            </div>
            <div className="mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[11px] text-[var(--lm-text-muted)] tabular-nums">
              <span>{formatBytes(total)}</span>
              <span
                className={`rounded px-1.5 py-0 text-[10px] leading-4 font-medium ${stateMeta.badgeClass}`}
              >
                {stateMeta.label}
              </span>
              {live?.speed_bytes_per_sec && ft.state === "transferring" ? (
                <span className="text-[var(--lm-brand-text)]">
                  {formatSpeed(live.speed_bytes_per_sec)}
                </span>
              ) : null}
            </div>
          </div>
        </div>

        {ft.state === "transferring" || ft.state === "queued" ? (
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
                void onRunTransferAction(ft.transfer_id, () =>
                  onAcceptTransfer(ft.transfer_id),
                )
              }
              className="inline-flex h-7 flex-1 items-center justify-center gap-1 whitespace-nowrap rounded-md bg-[var(--lm-brand)] px-2 text-[11px] font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
            >
              <Check size={12} strokeWidth={1.75} />
              接收
            </button>
            <button
              type="button"
              disabled={busyTransferIds.has(ft.transfer_id)}
              onClick={() => void onSaveAsPending(ft)}
              className="inline-flex h-7 flex-1 items-center justify-center gap-1 whitespace-nowrap rounded-md border border-[var(--lm-border)] px-2 text-[11px] text-[var(--lm-text-primary)] hover:bg-[var(--lm-hover)] disabled:opacity-45"
            >
              <FolderOpen size={12} strokeWidth={1.75} />
              另存为
            </button>
            <button
              type="button"
              disabled={busyTransferIds.has(ft.transfer_id)}
              onClick={() =>
                void onRunTransferAction(ft.transfer_id, () =>
                  onRejectTransfer(ft.transfer_id),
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
                void onRunTransferAction(ft.transfer_id, () =>
                  onAcceptTransfer(ft.transfer_id),
                )
              }
              className="inline-flex h-7 flex-1 items-center justify-center gap-1 whitespace-nowrap rounded-md bg-[var(--lm-brand)] px-2.5 text-[11px] font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
            >
              <Download size={12} strokeWidth={1.75} />
              下载
            </button>
            <button
              type="button"
              disabled={busyTransferIds.has(ft.transfer_id)}
              onClick={() => void onSaveAsPending(ft)}
              className="inline-flex h-7 flex-1 items-center justify-center gap-1 whitespace-nowrap rounded-md border border-[var(--lm-border)] px-2.5 text-[11px] text-[var(--lm-text-primary)] hover:bg-[var(--lm-hover)] disabled:opacity-45"
            >
              <FolderOpen size={12} strokeWidth={1.75} />
              另存为
            </button>
          </div>
        ) : null}

        {cardKind === "redownload" ? (
          <div className="mt-2 flex flex-wrap items-center justify-between gap-x-2 gap-y-1 border-t border-[var(--lm-border-subtle)] pt-2">
            <div className="flex flex-wrap items-center gap-1.5">
              <button
                type="button"
                disabled={busyTransferIds.has(ft.transfer_id)}
                onClick={() =>
                  void onRunTransferAction(ft.transfer_id, () =>
                    onAcceptTransfer(ft.transfer_id),
                  )
                }
                className="inline-flex h-7 items-center justify-center gap-1 whitespace-nowrap rounded-md bg-[var(--lm-brand)] px-2.5 text-[11px] font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
              >
                <Download size={12} strokeWidth={1.75} />
                重新下载
              </button>
              {canRevealLocal ? (
                <button
                  type="button"
                  onClick={() => void onRevealFile(ft.local_path)}
                  className="inline-flex h-6 items-center gap-1 whitespace-nowrap rounded px-2 text-[11px] text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                >
                  <FolderSearch size={12} strokeWidth={1.75} />
                  打开所在目录
                </button>
              ) : null}
            </div>
            {metaFooter ? <div className="ml-auto shrink-0">{metaFooter}</div> : null}
          </div>
        ) : null}

        {cardKind !== "ask_offer" &&
        cardKind !== "on_demand_sync" &&
        cardKind !== "redownload" &&
        (canOpenLocal ||
          canRevealLocal ||
          ft.state === "queued" ||
          ft.state === "transferring") ? (
          <div className="mt-2 flex flex-wrap items-center justify-between gap-x-2 gap-y-1 border-t border-[var(--lm-border-subtle)] pt-2">
            <div className="flex flex-wrap items-center gap-1">
              {canOpenLocal ? (
                <button
                  type="button"
                  onClick={() => void onOpenFile(ft.local_path)}
                  className="inline-flex h-6 items-center gap-1 whitespace-nowrap rounded px-2 text-[11px] text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                >
                  <ExternalLink size={12} strokeWidth={1.75} />
                  打开
                </button>
              ) : null}
              {canRevealLocal ? (
                <button
                  type="button"
                  onClick={() => void onRevealFile(ft.local_path)}
                  className="inline-flex h-6 items-center gap-1 whitespace-nowrap rounded px-2 text-[11px] text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                >
                  <FolderSearch size={12} strokeWidth={1.75} />
                  打开所在目录
                </button>
              ) : null}
            </div>

            <div className="ml-auto flex shrink-0 items-center gap-2">
              {ft.state === "queued" || ft.state === "transferring" ? (
                <button
                  type="button"
                  disabled={busyTransferIds.has(ft.transfer_id)}
                  onClick={() =>
                    void onRunTransferAction(ft.transfer_id, () =>
                      onCancelTransfer(ft.transfer_id),
                    )
                  }
                  className="inline-flex h-6 items-center whitespace-nowrap rounded px-1.5 text-[11px] text-[var(--lm-text-muted)] transition hover:bg-[var(--lm-hover)] hover:text-[#D83931] disabled:opacity-45 dark:hover:text-[#FF827D]"
                >
                  取消
                </button>
              ) : null}
              {metaFooter}
            </div>
          </div>
        ) : cardKind !== "redownload" && metaFooter ? (
          <div className="mt-1.5 flex justify-end">{metaFooter}</div>
        ) : null}
      </div>
    </div>
  );
}
