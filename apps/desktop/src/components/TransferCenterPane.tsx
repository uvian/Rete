import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";
import {
  ArrowDownLeft,
  ArrowUpRight,
  Check,
  ChevronDown,
  Download,
  ExternalLink,
  FolderOpen,
  FolderSearch,
  HardDriveDownload,
  LocateFixed,
  RefreshCw,
  Search,
  Trash2,
  X,
} from "lucide-react";
import {
  classifyTransferCard,
  CONNECTION_META,
  formatBytes,
  formatSpeed,
  formatTimestamp,
  MISSING_LOCAL_BADGE,
  ON_DEMAND_TRANSFER_BADGE,
  TRANSFER_STATE_META,
} from "../lib/format";
import { limesApi } from "../lib/ipc";
import { useEscapeClose } from "../lib/useEscapeClose";
import type {
  LiveTransferProgress,
  NetworkStatusDto,
  TransferCleanupScope,
  TransferDto,
} from "../types/limes";
import { NetworkCapsule } from "./NetworkCapsule";
import { Tooltip } from "./ui/Tooltip";

interface TransferCenterPaneProps {
  isCompact?: boolean;
  transfers: TransferDto[];
  liveProgress: Record<string, LiveTransferProgress>;
  promptedTransferIds?: ReadonlySet<string>;
  dismissedTransferIds?: ReadonlySet<string>;
  networkStatus: NetworkStatusDto;
  onRefreshTransfers: () => Promise<void>;
  onAcceptTransfer: (
    transferId: string,
    customPath?: string | null,
  ) => Promise<void>;
  onRejectTransfer: (transferId: string) => Promise<void>;
  onCancelTransfer: (transferId: string) => Promise<void>;
  onDeleteTransfer: (transferId: string) => Promise<void>;
  onClearTransfers: (scope: TransferCleanupScope) => Promise<void>;
  onJumpToMessage: (convId: string, msgId: string) => void;
  onRevealFile: (path: string) => Promise<void>;
  onOpenFile: (path: string) => Promise<void>;
  onToggleRelay: (enabled: boolean) => Promise<void>;
  onRefreshDiscovery: () => Promise<void>;
}

type TransferTab = "all" | "pending" | "active" | "done" | "ended";

function isEndedState(state: TransferDto["state"]): boolean {
  return state === "done" || state === "failed" || state === "canceled";
}

const CLEANUP_META: Record<
  TransferCleanupScope,
  { label: string; confirmTitle: string; description: string }
> = {
  done: {
    label: "清空已完成",
    confirmTitle: "清空已完成的传输记录？",
    description: "仅移除列表中的已完成记录，不会删除本地磁盘上的文件。",
  },
  failed_and_canceled: {
    label: "清空失败与取消",
    confirmTitle: "清空失败与已取消记录？",
    description: "仅移除已失败与已取消的传输记录，进行中的任务将保留。",
  },
  all_ended: {
    label: "清空全部历史",
    confirmTitle: "清空全部已结束记录？",
    description:
      "将清空全部已完成、失败及取消的传输记录，自动跳过进行中的任务，且不会删除本地文件。",
  },
};

export function TransferCenterPane({
  isCompact = false,
  transfers,
  liveProgress,
  promptedTransferIds,
  dismissedTransferIds,
  networkStatus,
  onRefreshTransfers,
  onAcceptTransfer,
  onRejectTransfer,
  onCancelTransfer,
  onDeleteTransfer,
  onClearTransfers,
  onJumpToMessage,
  onRevealFile,
  onOpenFile,
  onToggleRelay,
  onRefreshDiscovery,
}: TransferCenterPaneProps) {
  const [tab, setTab] = useState<TransferTab>("all");
  const [searchQuery, setSearchQuery] = useState("");
  const [cleanupMenuOpen, setCleanupMenuOpen] = useState(false);
  const [pendingCleanup, setPendingCleanup] =
    useState<TransferCleanupScope | null>(null);
  const [cleanupBusy, setCleanupBusy] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [busyTransferIds, setBusyTransferIds] = useState<Set<string>>(() => new Set());
  const [deletingIds, setDeletingIds] = useState<Set<string>>(() => new Set());

  useEscapeClose(Boolean(pendingCleanup) && !cleanupBusy, () =>
    setPendingCleanup(null),
  );

  const cleanupBtnRef = useRef<HTMLButtonElement>(null);
  const cleanupMenuRef = useRef<HTMLDivElement>(null);
  const [menuPos, setMenuPos] = useState<{
    left: number;
    top: number;
    ready: boolean;
  }>({ left: 0, top: 0, ready: false });

  const counts = useMemo(() => {
    let pending = 0;
    let active = 0;
    let done = 0;
    let ended = 0;
    for (const t of transfers) {
      if (t.state === "pending_manual") pending += 1;
      else if (
        t.state === "queued" ||
        t.state === "transferring" ||
        t.state === "paused"
      )
        active += 1;
      else if (t.state === "done") done += 1;
      else ended += 1;
    }
    return {
      all: transfers.length,
      pending,
      active,
      done,
      ended,
      totalEnded: done + ended,
    };
  }, [transfers]);

  const filtered = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return transfers.filter((t) => {
      if (tab === "pending" && t.state !== "pending_manual") return false;
      if (
        tab === "active" &&
        t.state !== "queued" &&
        t.state !== "transferring" &&
        t.state !== "paused"
      ) {
        return false;
      }
      if (tab === "done" && t.state !== "done") return false;
      if (tab === "ended" && t.state !== "failed" && t.state !== "canceled") {
        return false;
      }
      if (!q) return true;
      return (
        t.file_name.toLowerCase().includes(q) ||
        t.rel_path.toLowerCase().includes(q) ||
        t.peer_name.toLowerCase().includes(q)
      );
    });
  }, [transfers, tab, searchQuery]);

  // Portal dropdown positioning with viewport collision clamping
  useLayoutEffect(() => {
    if (!cleanupMenuOpen) {
      setMenuPos((p) => (p.ready ? { ...p, ready: false } : p));
      return;
    }
    const updatePos = () => {
      const btn = cleanupBtnRef.current;
      const menu = cleanupMenuRef.current;
      if (!btn || !menu) return;
      const bRect = btn.getBoundingClientRect();
      const mRect = menu.getBoundingClientRect();
      const margin = 8;
      let left = bRect.right - mRect.width;
      left = Math.min(
        Math.max(margin, left),
        Math.max(margin, window.innerWidth - mRect.width - margin),
      );
      let top = bRect.bottom + 4;
      if (top + mRect.height > window.innerHeight - margin) {
        top = Math.max(margin, bRect.top - mRect.height - 4);
      }
      setMenuPos({ left, top, ready: true });
    };
    updatePos();
    window.addEventListener("resize", updatePos);
    return () => window.removeEventListener("resize", updatePos);
  }, [cleanupMenuOpen]);

  useEffect(() => {
    if (!cleanupMenuOpen) return;
    const onOutside = (e: MouseEvent) => {
      const target = e.target as Node;
      if (cleanupMenuRef.current?.contains(target)) return;
      if (cleanupBtnRef.current?.contains(target)) return;
      setCleanupMenuOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setCleanupMenuOpen(false);
    };
    window.addEventListener("mousedown", onOutside, true);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", onOutside, true);
      window.removeEventListener("keydown", onKey);
    };
  }, [cleanupMenuOpen]);

  const withTransferBusy = async (id: string, fn: () => Promise<void>) => {
    setBusyTransferIds((prev) => {
      if (prev.has(id)) return prev;
      const next = new Set(prev);
      next.add(id);
      return next;
    });
    try {
      await fn();
    } finally {
      setBusyTransferIds((prev) => {
        const next = new Set(prev);
        next.delete(id);
        return next;
      });
    }
  };

  const handleRefresh = async () => {
    if (refreshing) return;
    setRefreshing(true);
    try {
      await onRefreshTransfers();
    } finally {
      setRefreshing(false);
    }
  };

  const handleSaveAs = async (transfer: TransferDto) => {
    if (busyTransferIds.has(transfer.transfer_id)) return;
    await withTransferBusy(transfer.transfer_id, async () => {
      try {
        const dest = await limesApi.pickSavePath(transfer.file_name);
        if (dest) {
          await onAcceptTransfer(transfer.transfer_id, dest);
        }
      } catch (err) {
        console.error("Failed to save transfer:", err);
      }
    });
  };

  const handleSingleDelete = async (transferId: string) => {
    setDeletingIds((prev) => {
      const next = new Set(prev);
      next.add(transferId);
      return next;
    });
    try {
      await onDeleteTransfer(transferId);
    } finally {
      setDeletingIds((prev) => {
        const next = new Set(prev);
        next.delete(transferId);
        return next;
      });
    }
  };

  const handleConfirmCleanup = async () => {
    if (!pendingCleanup || cleanupBusy) return;
    setCleanupBusy(true);
    try {
      await onClearTransfers(pendingCleanup);
      setPendingCleanup(null);
    } finally {
      setCleanupBusy(false);
    }
  };

  const cleanupCountForScope = (scope: TransferCleanupScope): number => {
    if (scope === "done") return counts.done;
    if (scope === "failed_and_canceled") return counts.ended;
    return counts.totalEnded;
  };

  const tabItems = [
    { id: "all" as const, label: "全部任务", shortLabel: "全部", count: counts.all },
    {
      id: "pending" as const,
      label: "待接收",
      shortLabel: "待接收",
      count: counts.pending,
    },
    {
      id: "active" as const,
      label: "正在传输",
      shortLabel: "传输中",
      count: counts.active,
    },
    {
      id: "done" as const,
      label: "已完成",
      shortLabel: "已完成",
      count: counts.done,
    },
    {
      id: "ended" as const,
      label: "已取消 / 失败",
      shortLabel: "已结束",
      count: counts.ended,
    },
  ];

  const searchAndCleanupControls = (
    <div className="flex min-w-0 items-center gap-2">
      <div className="relative min-w-0 flex-1 sm:w-56 sm:flex-none">
        <Search
          size={13}
          strokeWidth={1.75}
          className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-[var(--lm-text-muted)]"
        />
        <input
          value={searchQuery}
          onChange={(e) => setSearchQuery(e.target.value)}
          placeholder="搜索文件名、路径或同事..."
          className="h-8 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] pr-7 pl-8 text-xs text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
        />
        {searchQuery ? (
          <button
            type="button"
            onClick={() => setSearchQuery("")}
            className="absolute top-1/2 right-2 -translate-y-1/2 text-[var(--lm-text-muted)] hover:text-[var(--lm-text-primary)]"
            aria-label="清空搜索"
          >
            <X size={12} strokeWidth={1.75} />
          </button>
        ) : null}
      </div>

      <button
        ref={cleanupBtnRef}
        type="button"
        disabled={counts.totalEnded === 0}
        onClick={() => setCleanupMenuOpen((v) => !v)}
        className={`inline-flex h-8 shrink-0 items-center gap-1.5 rounded-md border px-2.5 text-xs font-medium transition disabled:opacity-45 ${
          cleanupMenuOpen
            ? "border-[var(--lm-brand)] bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
            : "border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
        }`}
      >
        <Trash2 size={13} strokeWidth={1.75} />
        <span>清理记录</span>
        <ChevronDown size={13} strokeWidth={1.75} />
      </button>
    </div>
  );

  const transferListBody = (
    <div className="flex-1 overflow-y-auto p-4 sm:p-5">
      {filtered.length === 0 ? (
        <div className="flex h-full flex-col items-center justify-center text-center">
          <HardDriveDownload
            size={28}
            strokeWidth={1.5}
            className="mb-2.5 text-[var(--lm-text-muted)] opacity-50"
          />
          <p className="text-sm font-medium text-[var(--lm-text-secondary)]">
            {searchQuery.trim() ? "未找到匹配的传输记录" : "暂无传输任务"}
          </p>
          <p className="mt-1 text-xs text-[var(--lm-text-muted)]">
            {searchQuery.trim()
              ? "可尝试更换文件名、相对路径或同事名称关键词"
              : "可在聊天窗口拖入文件或文件夹直接开始传输"}
          </p>
        </div>
      ) : (
        <div className="divide-y divide-[var(--lm-border-subtle)] rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)]">
          {filtered.map((t) => {
            const live = liveProgress[t.transfer_id];
            const transferred =
              t.state === "done"
                ? t.total_size
                : (live?.transferred_bytes ?? t.transferred);
            const total = live?.total_bytes ?? t.total_size;
            const pct =
              total > 0
                ? Math.min(100, Math.round((transferred / total) * 100))
                : t.state === "done"
                  ? 100
                  : 0;
            const cardKind = classifyTransferCard(
              t,
              promptedTransferIds,
              dismissedTransferIds,
            );
            const stateMeta =
              cardKind === "on_demand_sync"
                ? ON_DEMAND_TRANSFER_BADGE
                : cardKind === "redownload"
                  ? MISSING_LOCAL_BADGE
                  : TRANSFER_STATE_META[t.state];
            const routeMeta = CONNECTION_META[t.connection_kind];
            const ended = isEndedState(t.state);
            const hasLocalPath = t.local_path.trim().length > 0;
            const canOpenLocal =
              hasLocalPath &&
              t.local_exists &&
              (t.direction === "send" || t.state === "done");
            const canRevealLocal = hasLocalPath && t.local_exists;
            const canJumpToMsg = Boolean(t.conv_id && t.msg_id);
            const isDeleting = deletingIds.has(t.transfer_id);
            const isActionBusy = busyTransferIds.has(t.transfer_id);

            return (
              <div key={t.transfer_id} className="px-4 py-3.5">
                <div className="flex flex-col gap-2.5 lg:flex-row lg:items-start lg:justify-between lg:gap-3">
                  <div className="flex min-w-0 flex-1 items-start gap-3">
                    <span
                      className={`mt-0.5 inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-full ${
                        t.direction === "send"
                          ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                          : "bg-[#E8F7EA] text-[#1D7F14] dark:bg-[#1E3A24] dark:text-[#6CD368]"
                      }`}
                    >
                      {t.direction === "send" ? (
                        <ArrowUpRight size={16} strokeWidth={1.75} />
                      ) : (
                        <ArrowDownLeft size={16} strokeWidth={1.75} />
                      )}
                    </span>

                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="min-w-0 truncate text-[13px] font-medium text-[var(--lm-text-primary)]">
                          {t.file_name}
                        </span>
                        <span
                          className={`shrink-0 whitespace-nowrap rounded px-1.5 py-0.5 text-[10px] font-medium ${stateMeta.badgeClass}`}
                        >
                          {stateMeta.label}
                        </span>
                        {t.connection_kind !== "offline" ? (
                          <span
                            className={`shrink-0 whitespace-nowrap rounded px-1.5 py-0.5 text-[10px] font-medium ${routeMeta.pillClass}`}
                          >
                            {routeMeta.shortLabel}
                          </span>
                        ) : null}
                      </div>

                      <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-0.5 text-xs text-[var(--lm-text-muted)] tabular-nums">
                        <span className="max-w-full truncate">
                          {t.direction === "send" ? "发给" : "来自"}{" "}
                          {t.peer_name}
                        </span>
                        <span className="whitespace-nowrap">
                          {formatBytes(transferred)} / {formatBytes(total)}
                        </span>
                        {live?.speed_bytes_per_sec &&
                        t.state === "transferring" ? (
                          <span className="whitespace-nowrap font-medium text-[var(--lm-brand-text)]">
                            {formatSpeed(live.speed_bytes_per_sec)}
                          </span>
                        ) : null}
                        {t.rel_path ? (
                          <span className="max-w-full truncate font-mono text-[11px]">
                            {t.rel_path}
                          </span>
                        ) : null}
                        <span className="whitespace-nowrap">
                          {formatTimestamp(t.updated_at)}
                        </span>
                        {cardKind === "on_demand_sync" ? (
                          <span className="whitespace-nowrap text-[var(--lm-text-secondary)]">
                            · 已同步记录，点击下载
                          </span>
                        ) : null}
                      </div>
                    </div>
                  </div>

                  <div className="flex shrink-0 flex-wrap items-center gap-1 pl-11 lg:pl-0">
                    {cardKind === "ask_offer" ? (
                      <>
                        <button
                          type="button"
                          disabled={isActionBusy}
                          onClick={() =>
                            void withTransferBusy(t.transfer_id, () =>
                              onAcceptTransfer(t.transfer_id),
                            )
                          }
                          className="inline-flex h-7 items-center gap-1 rounded-md bg-[var(--lm-brand)] px-2.5 text-xs font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
                        >
                          <Check size={13} strokeWidth={1.75} />
                          接收
                        </button>
                        <button
                          type="button"
                          disabled={isActionBusy}
                          onClick={() => void handleSaveAs(t)}
                          className="inline-flex h-7 items-center gap-1 rounded-md border border-[var(--lm-border)] px-2.5 text-xs text-[var(--lm-text-primary)] hover:bg-[var(--lm-hover)] disabled:opacity-45"
                        >
                          <FolderOpen size={13} strokeWidth={1.75} />
                          另存为
                        </button>
                        <button
                          type="button"
                          disabled={isActionBusy}
                          onClick={() =>
                            void withTransferBusy(t.transfer_id, () =>
                              onRejectTransfer(t.transfer_id),
                            )
                          }
                          className="inline-flex h-7 items-center gap-1 rounded-md border border-[var(--lm-border)] px-2.5 text-xs text-[#D83931] hover:bg-[#FEECEB] disabled:opacity-45 dark:text-[#FF827D] dark:hover:bg-[#422325]"
                        >
                          <X size={13} strokeWidth={1.75} />
                          拒收
                        </button>
                      </>
                    ) : null}

                    {cardKind === "on_demand_sync" ? (
                      <>
                        <button
                          type="button"
                          disabled={isActionBusy}
                          onClick={() =>
                            void withTransferBusy(t.transfer_id, () =>
                              onAcceptTransfer(t.transfer_id),
                            )
                          }
                          className="inline-flex h-7 items-center gap-1 rounded-md bg-[var(--lm-brand)] px-2.5 text-xs font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
                        >
                          <Download size={13} strokeWidth={1.75} />
                          下载
                        </button>
                        <button
                          type="button"
                          disabled={isActionBusy}
                          onClick={() => void handleSaveAs(t)}
                          className="inline-flex h-7 items-center gap-1 rounded-md border border-[var(--lm-border)] px-2.5 text-xs text-[var(--lm-text-primary)] hover:bg-[var(--lm-hover)] disabled:opacity-45"
                        >
                          <FolderOpen size={13} strokeWidth={1.75} />
                          另存为
                        </button>
                      </>
                    ) : null}

                    {cardKind === "redownload" ? (
                      <button
                        type="button"
                        disabled={isActionBusy}
                        onClick={() =>
                          void withTransferBusy(t.transfer_id, () =>
                            onAcceptTransfer(t.transfer_id),
                          )
                        }
                        className="inline-flex h-7 items-center gap-1 rounded-md bg-[var(--lm-brand)] px-2.5 text-xs font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
                      >
                        <Download size={13} strokeWidth={1.75} />
                        重新下载
                      </button>
                    ) : null}

                    {t.state === "queued" || t.state === "transferring" ? (
                      <button
                        type="button"
                        disabled={isActionBusy}
                        onClick={() =>
                          void withTransferBusy(t.transfer_id, () =>
                            onCancelTransfer(t.transfer_id),
                          )
                        }
                        className="inline-flex h-7 items-center gap-1 rounded-md px-2 text-xs text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[#D83931] disabled:opacity-45 dark:hover:text-[#FF827D]"
                      >
                        <X size={13} strokeWidth={1.75} />
                        取消
                      </button>
                    ) : null}

                    {canOpenLocal ? (
                      <button
                        type="button"
                        onClick={() => void onOpenFile(t.local_path)}
                        className="inline-flex h-7 items-center gap-1 rounded-md px-2 text-xs text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                      >
                        <ExternalLink size={13} strokeWidth={1.75} />
                        打开
                      </button>
                    ) : null}

                    {canRevealLocal ? (
                      <button
                        type="button"
                        onClick={() => void onRevealFile(t.local_path)}
                        className="inline-flex h-7 items-center gap-1 rounded-md px-2 text-xs text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                      >
                        <FolderSearch size={13} strokeWidth={1.75} />
                        打开所在目录
                      </button>
                    ) : null}

                    {canJumpToMsg ? (
                      <Tooltip label="跳转至聊天消息" side="top">
                        <button
                          type="button"
                          onClick={() => onJumpToMessage(t.conv_id!, t.msg_id)}
                          aria-label="跳转至聊天消息"
                          className="inline-flex h-7 items-center gap-1 rounded-md px-2 text-xs text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-brand-soft)] hover:text-[var(--lm-brand-text)]"
                        >
                          <LocateFixed size={13} strokeWidth={1.75} />
                          <span>定位消息</span>
                        </button>
                      </Tooltip>
                    ) : null}

                    {ended ? (
                      <Tooltip label="删除此记录（不删本地文件）" side="top">
                        <button
                          type="button"
                          disabled={isDeleting}
                          onClick={() => void handleSingleDelete(t.transfer_id)}
                          aria-label="删除此记录"
                          className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-muted)] transition hover:bg-[#FEECEB] hover:text-[#D83931] disabled:opacity-40 dark:hover:bg-[#422325] dark:hover:text-[#FF827D]"
                        >
                          <Trash2 size={13} strokeWidth={1.75} />
                        </button>
                      </Tooltip>
                    ) : null}
                  </div>
                </div>

                {t.state === "transferring" ||
                t.state === "queued" ||
                t.state === "paused" ? (
                  <div className="mt-2.5 flex items-center gap-3 pl-11">
                    <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-[var(--lm-surface)]">
                      <div
                        className="h-full rounded-full bg-[var(--lm-brand)] transition-all duration-200"
                        style={{ width: `${pct}%` }}
                      />
                    </div>
                    <span className="w-9 text-right text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                      {pct}%
                    </span>
                  </div>
                ) : null}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );

  const cleanupDropdownPortal =
    cleanupMenuOpen && typeof document !== "undefined"
      ? createPortal(
          <div
            ref={cleanupMenuRef}
            style={{
              position: "fixed",
              left: `${menuPos.left}px`,
              top: `${menuPos.top}px`,
              opacity: menuPos.ready ? 1 : 0,
            }}
            className="z-[9995] w-48 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-1 shadow-xl transition-opacity duration-75"
          >
            {(
              [
                "done",
                "failed_and_canceled",
                "all_ended",
              ] as TransferCleanupScope[]
            ).map((scope) => {
              const cnt = cleanupCountForScope(scope);
              const isDanger = scope === "all_ended";
              return (
                <button
                  key={scope}
                  type="button"
                  disabled={cnt === 0}
                  onClick={() => {
                    setCleanupMenuOpen(false);
                    setPendingCleanup(scope);
                  }}
                  className={`flex h-8 w-full items-center justify-between rounded-md px-2.5 text-xs transition disabled:opacity-40 ${
                    isDanger
                      ? "text-[#D83931] hover:bg-[#FEECEB] dark:text-[#FF827D] dark:hover:bg-[#422325]"
                      : "text-[var(--lm-text-primary)] hover:bg-[var(--lm-hover)]"
                  }`}
                >
                  <span>{CLEANUP_META[scope].label}</span>
                  <span className="text-[11px] opacity-70 tabular-nums">
                    {cnt}
                  </span>
                </button>
              );
            })}
          </div>,
          document.body,
        )
      : null;

  const confirmCleanupModal =
    pendingCleanup && typeof document !== "undefined"
      ? createPortal(
          <div
            className="fixed inset-0 z-[9998] flex items-center justify-center bg-black/45 p-4 backdrop-blur-[1px]"
            onClick={() => {
              if (!cleanupBusy) setPendingCleanup(null);
            }}
          >
            <div
              role="dialog"
              aria-modal="true"
              aria-label={CLEANUP_META[pendingCleanup].confirmTitle}
              onClick={(e) => e.stopPropagation()}
              className="w-full max-w-sm rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-5 shadow-2xl"
            >
              <div className="flex items-start justify-between gap-3">
                <h2 className="text-sm font-semibold text-[var(--lm-text-primary)]">
                  {CLEANUP_META[pendingCleanup].confirmTitle}
                </h2>
                <button
                  type="button"
                  disabled={cleanupBusy}
                  onClick={() => setPendingCleanup(null)}
                  className="inline-flex h-6 w-6 items-center justify-center rounded-md text-[var(--lm-text-muted)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  aria-label="关闭"
                >
                  <X size={14} strokeWidth={1.75} />
                </button>
              </div>
              <p className="mt-2 text-xs leading-relaxed text-[var(--lm-text-secondary)]">
                即将清理{" "}
                <span className="font-semibold text-[var(--lm-text-primary)] tabular-nums">
                  {cleanupCountForScope(pendingCleanup)}
                </span>{" "}
                条传输记录。{CLEANUP_META[pendingCleanup].description}
              </p>
              <div className="mt-4 flex items-center justify-end gap-2">
                <button
                  type="button"
                  disabled={cleanupBusy}
                  onClick={() => setPendingCleanup(null)}
                  className="inline-flex h-8 items-center rounded-md border border-[var(--lm-border)] px-3 text-xs font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                >
                  取消
                </button>
                <button
                  type="button"
                  disabled={cleanupBusy}
                  onClick={() => void handleConfirmCleanup()}
                  className="inline-flex h-8 items-center rounded-md bg-[#D83931] px-3.5 text-xs font-medium text-white transition hover:bg-[#BE2F28] disabled:opacity-50"
                >
                  {cleanupBusy ? "清理中..." : "确认清理"}
                </button>
              </div>
            </div>
          </div>,
          document.body,
        )
      : null;

  if (isCompact) {
    return (
      <div className="flex h-full min-w-0 flex-1 flex-col overflow-hidden bg-[var(--lm-canvas-bg)]">
        <header className="shrink-0 border-b border-[var(--lm-border)] bg-[var(--lm-sidebar-bg)]">
          <div className="flex h-12 items-center justify-between px-4">
            <h1 className="text-sm font-semibold text-[var(--lm-text-primary)]">
              传输中心
            </h1>
            <Tooltip label="刷新列表" side="bottom">
              <button
                type="button"
                disabled={refreshing}
                onClick={() => void handleRefresh()}
                className="inline-flex h-8 w-8 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] disabled:opacity-50"
                aria-label="刷新列表"
              >
                <RefreshCw
                  size={15}
                  strokeWidth={1.75}
                  className={refreshing ? "animate-spin" : ""}
                />
              </button>
            </Tooltip>
          </div>
          <div className="px-3 pb-2">{searchAndCleanupControls}</div>
          <div className="no-scrollbar flex items-center gap-1 overflow-x-auto px-3 pb-2.5">
            {tabItems.map((item) => (
              <button
                key={item.id}
                type="button"
                onClick={() => setTab(item.id)}
                className={`inline-flex h-7 shrink-0 items-center gap-1 rounded-md px-2.5 text-xs font-medium whitespace-nowrap transition tabular-nums ${
                  tab === item.id
                    ? "bg-[var(--lm-brand)] text-[var(--lm-brand-fg)]"
                    : "bg-[var(--lm-surface)] text-[var(--lm-text-secondary)] hover:text-[var(--lm-text-primary)]"
                }`}
              >
                <span>{item.shortLabel}</span>
                <span className="text-[11px] opacity-80">{item.count}</span>
              </button>
            ))}
          </div>
        </header>

        {transferListBody}

        <NetworkCapsule
          status={networkStatus}
          onToggleRelay={onToggleRelay}
          onRefreshDiscovery={onRefreshDiscovery}
        />

        {cleanupDropdownPortal}
        {confirmCleanupModal}
      </div>
    );
  }

  return (
    <div className="flex h-full min-w-0 flex-1 overflow-hidden">
      <aside className="flex h-full w-60 shrink-0 flex-col border-r border-[var(--lm-border)] bg-[var(--lm-sidebar-bg)]">
        <div className="flex h-13 items-center justify-between border-b border-[var(--lm-border-subtle)] px-4">
          <h1 className="text-sm font-semibold text-[var(--lm-text-primary)]">
            传输中心
          </h1>
          <Tooltip label="刷新列表" side="bottom">
            <button
              type="button"
              disabled={refreshing}
              onClick={() => void handleRefresh()}
              className="inline-flex h-8 w-8 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] disabled:opacity-50"
              aria-label="刷新列表"
            >
              <RefreshCw
                size={15}
                strokeWidth={1.75}
                className={refreshing ? "animate-spin" : ""}
              />
            </button>
          </Tooltip>
        </div>

        <div className="flex-1 space-y-0.5 p-2">
          {tabItems.map((item) => (
            <button
              key={item.id}
              type="button"
              onClick={() => setTab(item.id)}
              className={`flex h-9 w-full items-center justify-between rounded-md px-3 text-xs font-medium transition ${
                tab === item.id
                  ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                  : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-surface)] hover:text-[var(--lm-text-primary)]"
              }`}
            >
              <span>{item.label}</span>
              <span className="text-[11px] opacity-75 tabular-nums">
                {item.count}
              </span>
            </button>
          ))}
        </div>

        <NetworkCapsule
          status={networkStatus}
          onToggleRelay={onToggleRelay}
          onRefreshDiscovery={onRefreshDiscovery}
        />
      </aside>

      <main className="flex min-w-0 flex-1 flex-col overflow-hidden bg-[var(--lm-canvas-bg)]">
        <header className="flex h-13 shrink-0 items-center justify-between gap-4 border-b border-[var(--lm-border)] px-5">
          <div className="truncate text-sm font-semibold text-[var(--lm-text-primary)]">
            传输记录
          </div>
          {searchAndCleanupControls}
        </header>

        {transferListBody}
      </main>

      {cleanupDropdownPortal}
      {confirmCleanupModal}
    </div>
  );
}
