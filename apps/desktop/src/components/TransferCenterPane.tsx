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

  return (
    <div className="flex h-full flex-1 overflow-hidden">
      {/* Compact Transfer Filter Sidebar (keeps bottom NetworkCapsule consistently anchored) */}
      <aside className="flex h-full w-64 shrink-0 flex-col border-r border-slate-200 bg-white dark:border-slate-800 dark:bg-slate-900/70">
        <div className="flex h-14 items-center justify-between border-b border-slate-200 px-4 dark:border-slate-800">
          <h1 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
            传输中心
          </h1>
          <Tooltip label="刷新传输列表" side="bottom">
            <button
              type="button"
              onClick={() => void onRefreshTransfers()}
              className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-500 transition hover:bg-slate-100 hover:text-slate-900 dark:text-slate-400 dark:hover:bg-slate-800 dark:hover:text-slate-100"
              aria-label="刷新传输列表"
            >
              <RefreshCw size={16} strokeWidth={1.75} />
            </button>
          </Tooltip>
        </div>

        <div className="flex-1 space-y-1 p-2">
          {(
            [
              { id: "all", label: "全部任务", count: counts.all },
              { id: "pending", label: "待确认大文件", count: counts.pending },
              { id: "active", label: "正在传输 / 队列", count: counts.active },
              { id: "done", label: "已完成", count: counts.done },
              { id: "ended", label: "已取消 / 失败", count: counts.ended },
            ] as const
          ).map((item) => (
            <button
              key={item.id}
              type="button"
              onClick={() => setTab(item.id)}
              className={`flex h-9 w-full items-center justify-between rounded-lg px-3 text-xs font-medium transition ${
                tab === item.id
                  ? "bg-indigo-50 text-indigo-700 dark:bg-indigo-500/15 dark:text-indigo-200"
                  : "text-slate-600 hover:bg-slate-100 dark:text-slate-300 dark:hover:bg-slate-800"
              }`}
            >
              <span>{item.label}</span>
              <span className="rounded-md bg-slate-100 px-1.5 py-0.5 text-[11px] text-slate-600 tabular-nums dark:bg-slate-800 dark:text-slate-400">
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

      {/* Main transfer list */}
      <main className="flex flex-1 flex-col overflow-hidden bg-slate-50/70 dark:bg-slate-950/60">
        <header className="flex h-14 shrink-0 items-center justify-between border-b border-slate-200 bg-white px-6 dark:border-slate-800 dark:bg-slate-900">
          <div className="text-sm font-semibold text-slate-900 dark:text-slate-100">
            文件与文件夹传输队列
          </div>
          <div className="text-xs text-slate-500 tabular-nums dark:text-slate-400">
            大文件断点续传 · BLAKE3 块级校验 · 同卷 .part 原子落盘
          </div>
        </header>

        <div className="flex-1 overflow-y-auto p-6">
          {filtered.length === 0 ? (
            <div className="flex flex-col items-center justify-center rounded-2xl border border-dashed border-slate-200 bg-white py-16 text-center dark:border-slate-800 dark:bg-slate-900/50">
              <HardDriveDownload
                size={28}
                strokeWidth={1.75}
                className="mb-3 text-slate-300 dark:text-slate-600"
              />
              <p className="text-sm font-medium text-slate-700 dark:text-slate-300">
                当前分类下暂无传输任务
              </p>
              <p className="mt-1 text-xs text-slate-500 dark:text-slate-400">
                可在聊天窗口直接拖入文件/文件夹或按 Ctrl+V 发送图片
              </p>
            </div>
          ) : (
            <div className="space-y-2.5">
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
                  <div
                    key={t.transfer_id}
                    className="rounded-xl border border-slate-200 bg-white p-4 shadow-2xs dark:border-slate-800 dark:bg-slate-900"
                  >
                    <div className="flex items-start justify-between gap-4">
                      <div className="flex min-w-0 items-start gap-3">
                        <span
                          className={`mt-0.5 inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-lg ${
                            t.direction === "send"
                              ? "bg-indigo-50 text-indigo-600 dark:bg-indigo-500/15 dark:text-indigo-300"
                              : "bg-emerald-50 text-emerald-600 dark:bg-emerald-500/15 dark:text-emerald-300"
                          }`}
                        >
                          {t.direction === "send" ? (
                            <ArrowUpRight size={18} strokeWidth={1.75} />
                          ) : (
                            <ArrowDownLeft size={18} strokeWidth={1.75} />
                          )}
                        </span>

                        <div className="min-w-0">
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="truncate text-sm font-semibold text-slate-900 dark:text-slate-100">
                              {t.file_name}
                            </span>
                            <span
                              className={`rounded border px-1.5 py-0.5 text-[10px] font-medium ${stateMeta.badgeClass}`}
                            >
                              {stateMeta.label}
                            </span>
                            {t.connection_kind !== "offline" ? (
                              <span
                                className={`rounded border px-1.5 py-0.5 text-[10px] font-medium ${routeMeta.pillClass}`}
                              >
                                {routeMeta.shortLabel}
                              </span>
                            ) : null}
                          </div>

                          <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-0.5 text-xs text-slate-500 tabular-nums dark:text-slate-400">
                            <span>
                              {t.direction === "send" ? "发给" : "来自"}：{t.peer_name}
                            </span>
                            <span>
                              {formatBytes(transferred)} / {formatBytes(total)}
                            </span>
                            {live?.speed_bytes_per_sec &&
                            t.state === "transferring" ? (
                              <span className="font-medium text-indigo-600 dark:text-indigo-400">
                                {formatSpeed(live.speed_bytes_per_sec)}
                              </span>
                            ) : null}
                            {t.rel_path ? (
                              <span className="truncate font-mono text-[11px]">
                                路径：{t.rel_path}
                              </span>
                            ) : null}
                            <span>{formatTimestamp(t.updated_at)}</span>
                          </div>
                        </div>
                      </div>

                      {/* Row Actions */}
                      <div className="flex shrink-0 items-center gap-2">
                        {t.state === "pending_manual" ? (
                          <>
                            <button
                              type="button"
                              onClick={() => void onAcceptTransfer(t.transfer_id)}
                              className="inline-flex h-8 items-center gap-1 rounded-lg bg-indigo-600 px-3 text-xs font-medium text-white transition hover:bg-indigo-700 dark:bg-indigo-500 dark:hover:bg-indigo-600"
                            >
                              <Check size={14} strokeWidth={1.75} />
                              接收
                            </button>
                            <button
                              type="button"
                              onClick={() => void handleSaveAs(t)}
                              className="inline-flex h-8 items-center gap-1 rounded-lg border border-slate-200 bg-white px-2.5 text-xs font-medium text-slate-700 transition hover:bg-slate-50 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200 dark:hover:bg-slate-700"
                            >
                              <FolderOpen size={14} strokeWidth={1.75} />
                              另存为...
                            </button>
                            <button
                              type="button"
                              onClick={() => void onRejectTransfer(t.transfer_id)}
                              className="inline-flex h-8 items-center gap-1 rounded-lg border border-slate-200 bg-white px-2.5 text-xs font-medium text-rose-600 transition hover:bg-rose-50 dark:border-slate-700 dark:bg-slate-800 dark:text-rose-400 dark:hover:bg-rose-500/15"
                            >
                              <X size={14} strokeWidth={1.75} />
                              拒收
                            </button>
                          </>
                        ) : null}

                        {t.state === "queued" || t.state === "transferring" ? (
                          <button
                            type="button"
                            onClick={() => void onCancelTransfer(t.transfer_id)}
                            className="inline-flex h-8 items-center gap-1 rounded-lg border border-slate-200 bg-white px-2.5 text-xs font-medium text-slate-600 transition hover:bg-rose-50 hover:text-rose-600 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-300 dark:hover:bg-rose-500/15 dark:hover:text-rose-300"
                          >
                            <X size={14} strokeWidth={1.75} />
                            取消
                          </button>
                        ) : null}

                        {t.state === "done" && t.local_path ? (
                          <>
                            <Tooltip label="使用系统默认程序打开" side="top">
                              <button
                                type="button"
                                onClick={() => void onOpenFile(t.local_path)}
                                className="inline-flex h-8 items-center gap-1 rounded-lg border border-slate-200 bg-white px-2.5 text-xs font-medium text-slate-700 transition hover:bg-slate-50 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200 dark:hover:bg-slate-700"
                              >
                                <ExternalLink size={14} strokeWidth={1.75} />
                                打开
                              </button>
                            </Tooltip>
                            <Tooltip label="在资源管理器中定位并选中" side="top">
                              <button
                                type="button"
                                onClick={() => void onRevealFile(t.local_path)}
                                className="inline-flex h-8 items-center gap-1 rounded-lg border border-slate-200 bg-white px-2.5 text-xs font-medium text-slate-700 transition hover:bg-slate-50 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200 dark:hover:bg-slate-700"
                              >
                                <FolderSearch size={14} strokeWidth={1.75} />
                                定位文件
                              </button>
                            </Tooltip>
                          </>
                        ) : null}
                      </div>
                    </div>

                    {/* Progress bar for active/pending transfers */}
                    {t.state === "transferring" ||
                    t.state === "queued" ||
                    t.state === "paused" ? (
                      <div className="mt-3 flex items-center gap-3">
                        <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-slate-100 dark:bg-slate-800">
                          <div
                            className="h-full rounded-full bg-indigo-600 transition-all duration-200 dark:bg-indigo-500"
                            style={{ width: `${pct}%` }}
                          />
                        </div>
                        <span className="w-10 text-right text-[11px] font-medium text-slate-600 tabular-nums dark:text-slate-300">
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
      </main>
    </div>
  );
}
