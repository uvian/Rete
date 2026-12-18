import { useMemo, useState } from "react";
import {
  ArrowDownLeft,
  ArrowUpRight,
  Check,
  ExternalLink,
  FolderOpen,
  FolderSearch,
  HardDriveDownload,
  RefreshCw,
  X,
} from "lucide-react";
import {
  CONNECTION_META,
  formatBytes,
  formatSpeed,
  formatTimestamp,
  TRANSFER_STATE_META,
} from "../lib/format";
import { limesApi } from "../lib/ipc";
import type {
  LiveTransferProgress,
  NetworkStatusDto,
  TransferDto,
} from "../types/limes";
import { NetworkCapsule } from "./NetworkCapsule";
import { Tooltip } from "./ui/Tooltip";

interface TransferCenterPaneProps {
  isCompact?: boolean;
  transfers: TransferDto[];
  liveProgress: Record<string, LiveTransferProgress>;
  networkStatus: NetworkStatusDto;
  onRefreshTransfers: () => Promise<void>;
  onAcceptTransfer: (transferId: string, customPath?: string | null) => Promise<void>;
  onRejectTransfer: (transferId: string) => Promise<void>;
  onCancelTransfer: (transferId: string) => Promise<void>;
  onRevealFile: (path: string) => Promise<void>;
  onOpenFile: (path: string) => Promise<void>;
  onToggleRelay: (enabled: boolean) => Promise<void>;
  onRefreshDiscovery: () => Promise<void>;
}

type TransferTab = "all" | "pending" | "active" | "done" | "ended";

export function TransferCenterPane({
  isCompact = false,
  transfers,
  liveProgress,
  networkStatus,
  onRefreshTransfers,
  onAcceptTransfer,
  onRejectTransfer,
  onCancelTransfer,
  onRevealFile,
  onOpenFile,
  onToggleRelay,
  onRefreshDiscovery,
}: TransferCenterPaneProps) {
  const [tab, setTab] = useState<TransferTab>("all");

  const counts = useMemo(() => {
    let pending = 0;
    let active = 0;
    let done = 0;
    let ended = 0;
    for (const t of transfers) {
      if (t.state === "pending_manual") pending += 1;
      else if (t.state === "queued" || t.state === "transferring" || t.state === "paused")
        active += 1;
      else if (t.state === "done") done += 1;
      else ended += 1;
    }
    return { all: transfers.length, pending, active, done, ended };
  }, [transfers]);

  const filtered = useMemo(() => {
    return transfers.filter((t) => {
      if (tab === "pending") return t.state === "pending_manual";
      if (tab === "active")
        return (
          t.state === "queued" ||
          t.state === "transferring" ||
          t.state === "paused"
        );
      if (tab === "done") return t.state === "done";
      if (tab === "ended") return t.state === "failed" || t.state === "canceled";
      return true;
    });
  }, [transfers, tab]);

  const handleSaveAs = async (transfer: TransferDto) => {
    const dest = await limesApi.pickSavePath(transfer.file_name);
    if (dest) {
      await onAcceptTransfer(transfer.transfer_id, dest);
    }
  };

  const tabItems = [
    { id: "all" as const, label: "全部任务", shortLabel: "全部", count: counts.all },
    { id: "pending" as const, label: "待确认大文件", shortLabel: "待确认", count: counts.pending },
    { id: "active" as const, label: "正在传输", shortLabel: "传输中", count: counts.active },
    { id: "done" as const, label: "已完成", shortLabel: "已完成", count: counts.done },
    { id: "ended" as const, label: "已取消 / 失败", shortLabel: "已结束", count: counts.ended },
  ];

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
            暂无传输任务
          </p>
          <p className="mt-1 text-xs text-[var(--lm-text-muted)]">
            可在聊天窗口拖入文件或文件夹直接开始传输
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
            const stateMeta = TRANSFER_STATE_META[t.state];
            const routeMeta = CONNECTION_META[t.connection_kind];

            return (
              <div key={t.transfer_id} className="px-4 py-3.5">
                <div className="flex flex-wrap items-start justify-between gap-3">
                  <div className="flex min-w-0 flex-1 items-start gap-3">
                    <span
                      className={`mt-0.5 inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-full ${
                        t.direction === "send"
                          ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand)]"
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
                        <span className="truncate text-[13px] font-medium text-[var(--lm-text-primary)]">
                          {t.file_name}
                        </span>
                        <span
                          className={`rounded px-1.5 py-0.5 text-[10px] font-medium ${stateMeta.badgeClass}`}
                        >
                          {stateMeta.label}
                        </span>
                        {t.connection_kind !== "offline" ? (
                          <span
                            className={`rounded px-1.5 py-0.5 text-[10px] font-medium ${routeMeta.pillClass}`}
                          >
                            {routeMeta.shortLabel}
                          </span>
                        ) : null}
                      </div>

                      <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-0.5 text-xs text-[var(--lm-text-muted)] tabular-nums">
                        <span>
                          {t.direction === "send" ? "发给" : "来自"} {t.peer_name}
                        </span>
                        <span>
                          {formatBytes(transferred)} / {formatBytes(total)}
                        </span>
                        {live?.speed_bytes_per_sec &&
                        t.state === "transferring" ? (
                          <span className="font-medium text-[var(--lm-brand)]">
                            {formatSpeed(live.speed_bytes_per_sec)}
                          </span>
                        ) : null}
                        {t.rel_path ? (
                          <span className="truncate font-mono text-[11px]">
                            {t.rel_path}
                          </span>
                        ) : null}
                        <span>{formatTimestamp(t.updated_at)}</span>
                      </div>
                    </div>
                  </div>

                  <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                    {t.state === "pending_manual" ? (
                      <>
                        <button
                          type="button"
                          onClick={() => void onAcceptTransfer(t.transfer_id)}
                          className="inline-flex h-7 items-center gap-1 rounded-md bg-[var(--lm-brand)] px-2.5 text-xs font-medium text-white hover:bg-[var(--lm-brand-hover)]"
                        >
                          <Check size={13} strokeWidth={1.75} />
                          接收
                        </button>
                        <button
                          type="button"
                          onClick={() => void handleSaveAs(t)}
                          className="inline-flex h-7 items-center gap-1 rounded-md border border-[var(--lm-border)] px-2.5 text-xs text-[var(--lm-text-primary)] hover:bg-[var(--lm-hover)]"
                        >
                          <FolderOpen size={13} strokeWidth={1.75} />
                          另存为
                        </button>
                        <button
                          type="button"
                          onClick={() => void onRejectTransfer(t.transfer_id)}
                          className="inline-flex h-7 items-center gap-1 rounded-md border border-[var(--lm-border)] px-2.5 text-xs text-[#D83931] hover:bg-[#FEECEB] dark:text-[#FF827D] dark:hover:bg-[#422325]"
                        >
                          <X size={13} strokeWidth={1.75} />
                          拒收
                        </button>
                      </>
                    ) : null}

                    {t.state === "queued" || t.state === "transferring" ? (
                      <button
                        type="button"
                        onClick={() => void onCancelTransfer(t.transfer_id)}
                        className="inline-flex h-7 items-center gap-1 rounded-md px-2.5 text-xs text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[#D83931]"
                      >
                        <X size={13} strokeWidth={1.75} />
                        取消
                      </button>
                    ) : null}

                    {t.state === "done" && t.local_path ? (
                      <>
                        <button
                          type="button"
                          onClick={() => void onOpenFile(t.local_path)}
                          className="inline-flex h-7 items-center gap-1 rounded-md px-2 text-xs text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                        >
                          <ExternalLink size={13} strokeWidth={1.75} />
                          打开
                        </button>
                        <button
                          type="button"
                          onClick={() => void onRevealFile(t.local_path)}
                          className="inline-flex h-7 items-center gap-1 rounded-md px-2 text-xs text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                        >
                          <FolderSearch size={13} strokeWidth={1.75} />
                          定位文件
                        </button>
                      </>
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
                onClick={() => void onRefreshTransfers()}
                className="inline-flex h-8 w-8 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                aria-label="刷新列表"
              >
                <RefreshCw size={15} strokeWidth={1.75} />
              </button>
            </Tooltip>
          </div>
          <div className="no-scrollbar flex items-center gap-1 overflow-x-auto px-3 pb-2.5">
            {tabItems.map((item) => (
              <button
                key={item.id}
                type="button"
                onClick={() => setTab(item.id)}
                className={`inline-flex h-7 shrink-0 items-center gap-1 rounded-md px-2.5 text-xs font-medium whitespace-nowrap transition tabular-nums ${
                  tab === item.id
                    ? "bg-[var(--lm-brand)] text-white"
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
              onClick={() => void onRefreshTransfers()}
              className="inline-flex h-8 w-8 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              aria-label="刷新列表"
            >
              <RefreshCw size={15} strokeWidth={1.75} />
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
                  ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand)]"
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
        <header className="flex h-13 shrink-0 items-center justify-between gap-4 border-b border-[var(--lm-border)] px-6">
          <div className="truncate text-sm font-semibold text-[var(--lm-text-primary)]">
            文件与文件夹传输队列
          </div>
          <div className="hidden truncate text-xs text-[var(--lm-text-muted)] lg:block">
            断点续传 · 完整校验 · 传输完成自动归档
          </div>
        </header>

        {transferListBody}
      </main>
    </div>
  );
}
