import type { MouseEvent as ReactMouseEvent } from "react";
import {
  Check,
  Download,
  ExternalLink,
  Eye,
  FileText,
  Folder,
  FolderOpen,
  FolderSearch,
  Image as ImageIcon,
} from "lucide-react";
import { useCasMediaSrc } from "../../lib/casMediaCache";
import {
  classifyTransferCard,
  formatBytes,
  formatSpeed,
  MISSING_LOCAL_BADGE,
  ON_DEMAND_TRANSFER_BADGE,
  TRANSFER_STATE_META,
} from "../../lib/format";
import type {
  LiveTransferProgress,
  MessageDto,
  ReplyPreviewDto,
  StickerMetaDto,
  TransferDto,
} from "../../types/limes";
import { EmojiText } from "../ui/EmojiGlyph";
import { LazyThumbImage } from "../ui/LazyThumbImage";
import { Tooltip } from "../ui/Tooltip";
import { parseFolderSummary, TelegramBubbleTail } from "./chatHelpers";

export function StickerBubble({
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

export function PlainFileFallbackCard({
  content,
  isSelf,
  showTail,
  radiusClass,
}: {
  content: string;
  isSelf: boolean;
  showTail: boolean;
  radiusClass: string;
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
      </div>
    </div>
  );
}

export function ImageTransferCard({
  msg,
  transfer,
  cardRadiusClass,
  lbIdx,
  onContextMenu,
  onOpenLightbox,
  onRevealFile,
  onLoaded,
}: {
  msg: MessageDto;
  transfer: TransferDto;
  cardRadiusClass: string;
  lbIdx: number;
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
      className="relative min-w-0 max-w-full"
    >
      <div
        className={`min-w-0 max-w-full overflow-hidden border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] ${cardRadiusClass}`}
      >
        <button
          type="button"
          onClick={() => {
            if (lbIdx >= 0) onOpenLightbox(lbIdx);
          }}
          className="block max-w-full overflow-hidden focus:outline-none sm:max-w-xs"
        >
          <LazyThumbImage
            localPath={transfer.local_path}
            alt={transfer.file_name}
            maxDim={480}
            className="min-h-40 min-w-48 max-w-full bg-[var(--lm-surface)]"
            imgClassName="max-h-60 max-w-full w-auto object-cover transition hover:opacity-95"
            onLoaded={() => onLoaded(msg.msg_id)}
          />
        </button>
        <div className="flex min-w-0 items-center justify-between gap-2 px-2.5 py-1.5 text-[11px] text-[var(--lm-text-muted)]">
          <span className="min-w-0 truncate">{transfer.file_name}</span>
          <div className="flex shrink-0 items-center gap-1.5">
            <span className="tabular-nums">
              {formatBytes(transfer.total_size)}
            </span>
            {lbIdx >= 0 ? (
              <Tooltip label="查看原图" side="top">
                <button
                  type="button"
                  onClick={() => onOpenLightbox(lbIdx)}
                  aria-label="查看原图"
                  className="inline-flex h-5 w-5 items-center justify-center rounded text-[var(--lm-text-muted)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                >
                  <Eye size={12} strokeWidth={1.75} />
                </button>
              </Tooltip>
            ) : null}
            <Tooltip label="在文件夹中显示" side="top">
              <button
                type="button"
                onClick={() => void onRevealFile(transfer.local_path)}
                aria-label="在文件夹中显示"
                className="inline-flex h-5 w-5 items-center justify-center rounded text-[var(--lm-text-muted)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              >
                <FolderSearch size={12} strokeWidth={1.75} />
              </button>
            </Tooltip>
          </div>
        </div>
      </div>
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
  live,
  busyTransferIds,
  promptedTransferIds,
  dismissedTransferIds,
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
  live: LiveTransferProgress | undefined;
  busyTransferIds: ReadonlySet<string>;
  promptedTransferIds?: ReadonlySet<string>;
  dismissedTransferIds?: ReadonlySet<string>;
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
          <div className="mt-2 flex flex-wrap items-center justify-between gap-1.5 border-t border-[var(--lm-border-subtle)] pt-2">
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
          </div>
        ) : null}
      </div>
    </div>
  );
}
