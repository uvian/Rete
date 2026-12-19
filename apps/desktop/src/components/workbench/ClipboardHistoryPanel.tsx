import { useCallback, useEffect, useRef, useState } from "react";
import {
  ClipboardList,
  Copy,
  FileText,
  Image as ImageIcon,
  MessageSquarePlus,
  Pause,
  Pin,
  PinOff,
  Play,
  Search,
  Send,
  ShieldCheck,
  Trash2,
} from "lucide-react";
import { useCasMediaSrc } from "../../lib/casMediaCache";
import { formatBytes, formatShortTime } from "../../lib/format";
import { isTauriRuntime, limesApi } from "../../lib/ipc";
import type {
  ClipboardEntryDto,
  ClipboardMonitorStatusDto,
} from "../../types/limes";
import { Tooltip } from "../ui/Tooltip";
import { AnchoredPopover } from "../ui/AnchoredPopover";

interface ClipboardHistoryPanelProps {
  entries: ClipboardEntryDto[];
  status: ClipboardMonitorStatusDto;
  activeConvTitle: string | null;
  onRefresh: (query?: string, kind?: "all" | "text" | "image") => Promise<void>;
  onUpdateStatus: (patch: {
    paused?: boolean;
    ignoreSensitive?: boolean;
  }) => Promise<void>;
  onCopyEntry: (entry: ClipboardEntryDto) => Promise<void>;
  onInsertTextToChat: (text: string) => void;
  onSendImageToChat: (entryId: string) => Promise<void>;
  onTogglePin: (entryId: string, pinned: boolean) => Promise<void>;
  onDeleteEntry: (entryId: string) => Promise<void>;
  onClearHistory: (keepPinned: boolean) => Promise<void>;
}

export function ClipboardHistoryPanel({
  entries,
  status,
  activeConvTitle,
  onRefresh,
  onUpdateStatus,
  onCopyEntry,
  onInsertTextToChat,
  onSendImageToChat,
  onTogglePin,
  onDeleteEntry,
  onClearHistory,
}: ClipboardHistoryPanelProps) {
  const [query, setQuery] = useState("");
  const [kind, setKind] = useState<"all" | "text" | "image">("all");
  const [clearConfirmOpen, setClearConfirmOpen] = useState(false);
  const [busyAction, setBusyAction] = useState(false);
  const [busyIds, setBusyIds] = useState<Set<string>>(() => new Set());
  const clearBtnRef = useRef<HTMLButtonElement>(null);

  const withEntryBusy = async (id: string, fn: () => Promise<void>) => {
    setBusyIds((prev) => {
      if (prev.has(id)) return prev;
      const next = new Set(prev);
      next.add(id);
      return next;
    });
    try {
      await fn();
    } finally {
      setBusyIds((prev) => {
        const next = new Set(prev);
        next.delete(id);
        return next;
      });
    }
  };

  const runSearch = useCallback(
    async (q: string, k: "all" | "text" | "image") => {
      await onRefresh(q, k);
    },
    [onRefresh],
  );

  useEffect(() => {
    const timer = window.setTimeout(() => {
      void runSearch(query, kind);
    }, 120);
    return () => window.clearTimeout(timer);
  }, [query, kind, runSearch]);

  return (
    <div className="mx-auto flex h-full max-w-4xl flex-col gap-4">
      {/* Top Header & Monitor Controls */}
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <h2 className="text-base font-semibold text-[var(--lm-text-primary)]">
            剪贴板历史
          </h2>
          <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
            自动记录最近 100 条本机复制的文本与图片，支持中英文快速检索
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            onClick={() => void onUpdateStatus({ paused: !status.paused })}
            className={`inline-flex h-8 items-center gap-1.5 rounded-lg border px-3 text-xs font-medium transition ${
              status.paused
                ? "border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                : "border-[var(--lm-brand)]/35 bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
            }`}
          >
            {status.paused ? (
              <>
                <Play size={13} strokeWidth={1.75} />
                已暂停记录
              </>
            ) : (
              <>
                <Pause size={13} strokeWidth={1.75} />
                自动记录中
              </>
            )}
          </button>

          <Tooltip
            label="自动跳过密码管理器标记或私钥类敏感文本"
            side="bottom"
          >
            <button
              type="button"
              onClick={() =>
                void onUpdateStatus({
                  ignoreSensitive: !status.ignore_sensitive,
                })
              }
              className={`inline-flex h-8 items-center gap-1.5 rounded-lg border px-2.5 text-xs font-medium transition ${
                status.ignore_sensitive
                  ? "border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] text-[var(--lm-text-primary)] hover:bg-[var(--lm-hover)]"
                  : "border-transparent bg-[var(--lm-surface)] text-[var(--lm-text-muted)] hover:text-[var(--lm-text-primary)]"
              }`}
            >
              <ShieldCheck
                size={13}
                strokeWidth={1.75}
                className={
                  status.ignore_sensitive ? "text-[#1D7F14] dark:text-[#6CD368]" : ""
                }
              />
              忽略敏感内容
            </button>
          </Tooltip>

          <button
            ref={clearBtnRef}
            type="button"
            disabled={entries.length === 0 || busyAction}
            onClick={() => setClearConfirmOpen((v) => !v)}
            className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-2.5 text-xs text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[#D83931] disabled:opacity-40 dark:hover:text-[#FF827D]"
          >
            <Trash2 size={13} strokeWidth={1.75} />
            清空
          </button>
          <AnchoredPopover
            open={clearConfirmOpen}
            anchorRef={clearBtnRef}
            onClose={() => setClearConfirmOpen(false)}
            align="end"
            side="bottom"
            className="w-44 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-1.5 shadow-lg"
          >
            <button
              type="button"
              disabled={busyAction}
              onClick={() => {
                setClearConfirmOpen(false);
                setBusyAction(true);
                void onClearHistory(true).finally(() => setBusyAction(false));
              }}
              className="flex w-full items-center rounded-md px-2.5 py-1.5 text-left text-xs text-[var(--lm-text-primary)] hover:bg-[var(--lm-hover)] disabled:opacity-45"
            >
              仅清空未置顶记录
            </button>
            <button
              type="button"
              disabled={busyAction}
              onClick={() => {
                setClearConfirmOpen(false);
                setBusyAction(true);
                void onClearHistory(false).finally(() => setBusyAction(false));
              }}
              className="flex w-full items-center rounded-md px-2.5 py-1.5 text-left text-xs text-[#D83931] hover:bg-[#FEECEB] disabled:opacity-45 dark:text-[#FF827D] dark:hover:bg-[#422325]"
            >
              全部清空（含置顶）
            </button>
          </AnchoredPopover>
        </div>
      </div>

      {/* Search Bar & Kind Filter Pills */}
      <div className="flex flex-wrap items-center gap-2.5">
        <div className="relative min-w-[200px] flex-1">
          <Search
            size={14}
            strokeWidth={1.75}
            className="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-[var(--lm-text-muted)]"
          />
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="输入中英文关键词秒搜历史记录..."
            className="h-9 w-full rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] pr-3 pl-8.5 text-xs text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:border-[var(--lm-brand)] focus:outline-none"
          />
        </div>

        <div className="inline-flex items-center gap-1 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-0.5">
          {(
            [
              { id: "all", label: "全部" },
              { id: "text", label: "文本" },
              { id: "image", label: "图片" },
            ] as const
          ).map((tab) => (
            <button
              key={tab.id}
              type="button"
              onClick={() => setKind(tab.id)}
              className={`h-7 rounded-md px-3 text-xs font-medium transition ${
                kind === tab.id
                  ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                  : "text-[var(--lm-text-secondary)] hover:text-[var(--lm-text-primary)]"
              }`}
            >
              {tab.label}
            </button>
          ))}
        </div>
      </div>

      {/* History List */}
      {entries.length === 0 ? (
        <div className="flex flex-1 flex-col items-center justify-center rounded-xl border border-dashed border-[var(--lm-border)] bg-[var(--lm-surface-elevated)]/60 p-8 text-center">
          <span className="mb-3 inline-flex h-11 w-11 items-center justify-center rounded-xl bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]">
            <ClipboardList size={20} strokeWidth={1.75} />
          </span>
          <p className="text-sm font-medium text-[var(--lm-text-primary)]">
            {query.trim() ? "未找到匹配的剪贴板内容" : "暂无剪贴板记录"}
          </p>
          <p className="mt-1 max-w-xs text-xs text-[var(--lm-text-muted)]">
            {query.trim()
              ? "可尝试缩短关键词或切换类型筛选"
              : "在本机复制文字或截图后，会自动去重保存在这里，随时一键复用到聊天中。"}
          </p>
        </div>
      ) : (
        <div className="space-y-2 pb-4">
          {entries.map((entry) => (
            <ClipboardEntryCard
              key={entry.entry_id}
              entry={entry}
              busy={busyIds.has(entry.entry_id)}
              activeConvTitle={activeConvTitle}
              onCopy={() => void onCopyEntry(entry)}
              onInsertText={() => onInsertTextToChat(entry.text_content)}
              onSendImage={() =>
                void withEntryBusy(entry.entry_id, () =>
                  onSendImageToChat(entry.entry_id),
                )
              }
              onTogglePin={() =>
                void withEntryBusy(entry.entry_id, () =>
                  onTogglePin(entry.entry_id, !entry.is_pinned),
                )
              }
              onDelete={() =>
                void withEntryBusy(entry.entry_id, () =>
                  onDeleteEntry(entry.entry_id),
                )
              }
            />
          ))}
        </div>
      )}
    </div>
  );
}

function ClipboardEntryCard({
  entry,
  busy,
  activeConvTitle,
  onCopy,
  onInsertText,
  onSendImage,
  onTogglePin,
  onDelete,
}: {
  entry: ClipboardEntryDto;
  busy: boolean;
  activeConvTitle: string | null;
  onCopy: () => void;
  onInsertText: () => void;
  onSendImage: () => void;
  onTogglePin: () => void;
  onDelete: () => void;
}) {
  const imgSrc = useCasMediaSrc(
    entry.content_kind === "image" ? entry.cas_hash : null,
  );

  return (
    <div
      className={`group flex min-w-0 items-start gap-3 rounded-xl border bg-[var(--lm-surface-elevated)] p-3.5 transition hover:border-[var(--lm-brand)]/40 ${
        entry.is_pinned
          ? "border-[var(--lm-brand)]/35 bg-[var(--lm-brand-soft)]/15"
          : "border-[var(--lm-border)]"
      }`}
    >
      {/* Type Icon or Image Preview */}
      {entry.content_kind === "image" ? (
        <div className="flex h-14 w-16 shrink-0 items-center justify-center overflow-hidden rounded-lg border border-[var(--lm-border-subtle)] bg-[var(--lm-surface)]">
          {imgSrc ? (
            <img
              src={imgSrc}
              alt={entry.text_content}
              className="h-full w-full object-cover"
            />
          ) : (
            <ImageIcon
              size={18}
              strokeWidth={1.75}
              className="text-[var(--lm-text-muted)]"
            />
          )}
        </div>
      ) : (
        <span className="mt-0.5 inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-[var(--lm-surface)] text-[var(--lm-text-secondary)]">
          <FileText size={15} strokeWidth={1.75} />
        </span>
      )}

      {/* Content */}
      <div className="min-w-0 flex-1">
        <p className="line-clamp-3 text-[13px] leading-relaxed whitespace-pre-wrap [overflow-wrap:anywhere] text-[var(--lm-text-primary)]">
          {entry.text_content}
        </p>
        <div className="mt-1.5 flex flex-wrap items-center gap-2 text-[11px] text-[var(--lm-text-muted)]">
          {entry.is_pinned ? (
            <span className="inline-flex items-center gap-0.5 font-medium text-[var(--lm-brand-text)]">
              <Pin size={10} strokeWidth={2} />
              已置顶
            </span>
          ) : null}
          <span>{entry.content_kind === "image" ? "图片" : "文本"}</span>
          <span>·</span>
          <span className="tabular-nums">{formatBytes(entry.byte_size)}</span>
          <span>·</span>
          <span className="tabular-nums">{formatShortTime(entry.updated_at)}</span>
        </div>
      </div>

      {/* Actions */}
      <div className="flex shrink-0 items-center gap-1">
        <Tooltip label="复制到剪贴板" side="top">
          <button
            type="button"
            onClick={onCopy}
            className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
            aria-label="复制"
          >
            <Copy size={14} strokeWidth={1.75} />
          </button>
        </Tooltip>

        {entry.content_kind === "text" ? (
          <Tooltip
            label={
              activeConvTitle
                ? `插入到「${activeConvTitle}」输入框`
                : "插入到当前聊天输入框"
            }
            side="top"
          >
            <button
              type="button"
              onClick={onInsertText}
              className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-brand-soft)] hover:text-[var(--lm-brand-text)]"
              aria-label="插入到聊天"
            >
              <MessageSquarePlus size={14} strokeWidth={1.75} />
            </button>
          </Tooltip>
        ) : (
          <Tooltip
            label={
              activeConvTitle
                ? `发送到「${activeConvTitle}」`
                : "发送到当前聊天"
            }
            side="top"
          >
            <button
              type="button"
              disabled={busy || !activeConvTitle || !isTauriRuntime()}
              onClick={onSendImage}
              className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-brand-soft)] hover:text-[var(--lm-brand-text)] disabled:opacity-40"
              aria-label="发送到聊天"
            >
              <Send size={14} strokeWidth={1.75} />
            </button>
          </Tooltip>
        )}

        <Tooltip label={entry.is_pinned ? "取消置顶" : "置顶"} side="top">
          <button
            type="button"
            disabled={busy}
            onClick={onTogglePin}
            className={`inline-flex h-7 w-7 items-center justify-center rounded-md transition disabled:opacity-40 ${
              entry.is_pinned
                ? "text-[var(--lm-brand-text)] hover:bg-[var(--lm-brand-soft)]"
                : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
            }`}
            aria-label={entry.is_pinned ? "取消置顶" : "置顶"}
          >
            {entry.is_pinned ? (
              <PinOff size={14} strokeWidth={1.75} />
            ) : (
              <Pin size={14} strokeWidth={1.75} />
            )}
          </button>
        </Tooltip>

        <Tooltip label="删除" side="top">
          <button
            type="button"
            disabled={busy}
            onClick={onDelete}
            className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-muted)] transition hover:bg-[#FEECEB] hover:text-[#D83931] disabled:opacity-40 dark:hover:bg-[#422325] dark:hover:text-[#FF827D]"
            aria-label="删除"
          >
            <Trash2 size={14} strokeWidth={1.75} />
          </button>
        </Tooltip>
      </div>
    </div>
  );
}

export async function copyTextSafely(text: string): Promise<void> {
  if (isTauriRuntime()) {
    await limesApi.copyPlainText(text);
    return;
  }
  await navigator.clipboard.writeText(text);
}
