import { useEffect, useRef, useState } from "react";
import {
  Activity,
  ChevronUp,
  Network,
  PauseCircle,
  PlayCircle,
  RefreshCw,
  ShieldCheck,
} from "lucide-react";
import { formatBytes, formatSpeed } from "../lib/format";
import type { NetworkStatusDto } from "../types/limes";

interface NetworkCapsuleProps {
  status: NetworkStatusDto;
  onToggleRelay: (enabled: boolean) => Promise<void>;
  onRefreshDiscovery: () => Promise<void>;
}

export function NetworkCapsule({
  status,
  onToggleRelay,
  onRefreshDiscovery,
}: NetworkCapsuleProps) {
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const containerRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onOutside = (e: MouseEvent) => {
      if (
        containerRef.current &&
        !containerRef.current.contains(e.target as Node)
      ) {
        setOpen(false);
      }
    };
    window.addEventListener("mousedown", onOutside);
    return () => window.removeEventListener("mousedown", onOutside);
  }, [open]);

  const handleToggle = async () => {
    setBusy(true);
    try {
      await onToggleRelay(!status.relay_enabled);
    } finally {
      setBusy(false);
    }
  };

  const handleRefresh = async () => {
    setBusy(true);
    try {
      await onRefreshDiscovery();
    } finally {
      setBusy(false);
    }
  };

  const relaySummary = status.relay_enabled
    ? `中继 ${formatSpeed(status.relay_bytes_per_sec)}`
    : "中继已暂停";

  return (
    <div
      ref={containerRef}
      className="relative border-t border-slate-200 bg-slate-50/90 px-3 py-2 dark:border-slate-800 dark:bg-slate-900/90"
    >
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        className="flex h-8 w-full items-center justify-between gap-2 rounded-lg border border-slate-200/90 bg-white px-2.5 text-xs text-slate-700 transition hover:border-slate-300 hover:bg-slate-50 dark:border-slate-700/80 dark:bg-slate-800/80 dark:text-slate-200 dark:hover:border-slate-600"
      >
        <span className="flex min-w-0 items-center gap-2 truncate">
          <span
            className={`h-2 w-2 shrink-0 rounded-full ${
              status.nics.length > 0 ? "bg-emerald-500" : "bg-amber-500"
            }`}
          />
          <span className="truncate font-medium tabular-nums">
            在线 · {status.online_peer_count}人 · {relaySummary}
          </span>
        </span>
        <ChevronUp
          size={14}
          strokeWidth={1.75}
          className={`shrink-0 text-slate-400 transition-transform ${
            open ? "rotate-180" : ""
          }`}
        />
      </button>

      {open ? (
        <div className="absolute bottom-12 left-3 z-50 w-80 rounded-xl border border-slate-200 bg-white p-4 shadow-xl dark:border-slate-700 dark:bg-slate-900">
          <div className="mb-3 flex items-center justify-between">
            <div className="flex items-center gap-2">
              <Network size={16} strokeWidth={1.75} className="text-indigo-600 dark:text-indigo-400" />
              <span className="text-sm font-semibold text-slate-900 dark:text-slate-100">
                本机网络与跃点中继
              </span>
            </div>
            <span
              className={`rounded-md border px-1.5 py-0.5 text-[11px] font-medium ${
                status.is_bridge
                  ? "border-indigo-200 bg-indigo-50 text-indigo-700 dark:border-indigo-500/30 dark:bg-indigo-500/15 dark:text-indigo-300"
                  : "border-slate-200 bg-slate-50 text-slate-600 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-300"
              }`}
            >
              {status.is_bridge ? "双网卡桥接节点" : "普通节点"}
            </span>
          </div>

          {/* Physical NICs */}
          <div className="mb-3">
            <div className="mb-1.5 text-[11px] font-medium text-slate-500 dark:text-slate-400">
              活跃物理网卡（已自动过滤虚拟网卡）
            </div>
            {status.nics.length === 0 ? (
              <div className="rounded-lg border border-dashed border-slate-200 px-3 py-2 text-xs text-slate-500 dark:border-slate-700 dark:text-slate-400">
                未检测到物理 IPv4 网卡，可点击下方刷新或使用手动 IP 兜底。
              </div>
            ) : (
              <div className="max-h-32 space-y-1.5 overflow-y-auto">
                {status.nics.map((nic) => (
                  <div
                    key={`${nic.name}-${nic.ip}`}
                    className="flex items-center justify-between rounded-lg border border-slate-100 bg-slate-50 px-2.5 py-1.5 text-xs dark:border-slate-800 dark:bg-slate-800/60"
                  >
                    <span className="truncate font-medium text-slate-700 dark:text-slate-200">
                      {nic.name}
                    </span>
                    <span className="ml-2 shrink-0 font-mono text-[11px] text-slate-500 tabular-nums dark:text-slate-400">
                      {nic.ip}/{nic.prefix_len}
                    </span>
                  </div>
                ))}
              </div>
            )}
          </div>

          {/* Relay Telemetry */}
          <div className="mb-3 rounded-lg border border-slate-100 bg-slate-50/90 p-2.5 text-xs dark:border-slate-800 dark:bg-slate-800/50">
            <div className="mb-1.5 flex items-center justify-between text-slate-600 dark:text-slate-300">
              <span className="inline-flex items-center gap-1.5 font-medium">
                <Activity size={14} strokeWidth={1.75} className="text-indigo-500" />
                零落盘 E2EE 转发状态
              </span>
              <span className="font-mono text-[11px] tabular-nums">
                {status.relay_active_streams}/{status.relay_max_streams} 流
              </span>
            </div>
            <div className="grid grid-cols-2 gap-2 text-[11px] text-slate-500 tabular-nums dark:text-slate-400">
              <div>实时带宽：{formatSpeed(status.relay_bytes_per_sec)}</div>
              <div>累计转发：{formatBytes(status.relay_total_bytes)}</div>
              <div>QUIC：{status.quic_addr}</div>
              <div>发现端口：{status.discovery_addr}</div>
            </div>
          </div>

          <div className="mb-3 flex items-center gap-1.5 text-[11px] text-slate-500 dark:text-slate-400">
            <ShieldCheck size={14} strokeWidth={1.75} className="shrink-0 text-emerald-600 dark:text-emerald-400" />
            <span>转发数据全程纯内存 E2EE 管道，桥接节点零落盘</span>
          </div>

          {/* Actions */}
          <div className="flex items-center gap-2">
            <button
              type="button"
              disabled={busy}
              onClick={() => void handleRefresh()}
              className="inline-flex h-8 flex-1 items-center justify-center gap-1.5 rounded-lg border border-slate-200 bg-white px-2.5 text-xs font-medium text-slate-700 transition hover:bg-slate-50 disabled:opacity-50 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200 dark:hover:bg-slate-700"
            >
              <RefreshCw size={14} strokeWidth={1.75} />
              刷新发现
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => void handleToggle()}
              className={`inline-flex h-8 flex-1 items-center justify-center gap-1.5 rounded-lg px-2.5 text-xs font-medium text-white transition disabled:opacity-50 ${
                status.relay_enabled
                  ? "bg-slate-700 hover:bg-slate-800 dark:bg-slate-600 dark:hover:bg-slate-500"
                  : "bg-indigo-600 hover:bg-indigo-700 dark:bg-indigo-500 dark:hover:bg-indigo-600"
              }`}
            >
              {status.relay_enabled ? (
                <>
                  <PauseCircle size={14} strokeWidth={1.75} />
                  暂停中继
                </>
              ) : (
                <>
                  <PlayCircle size={14} strokeWidth={1.75} />
                  恢复中继
                </>
              )}
            </button>
          </div>
        </div>
      ) : null}
    </div>
  );
}
