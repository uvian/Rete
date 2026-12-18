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
      className="relative border-t border-[var(--lm-border)] bg-[var(--lm-sidebar-bg)] px-2.5 py-2"
    >
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        className="flex h-8 w-full items-center justify-between gap-2 rounded-md bg-[var(--lm-surface)] px-2.5 text-xs text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
      >
        <span className="flex min-w-0 items-center gap-2 truncate">
          <span
            className={`h-2 w-2 shrink-0 rounded-full ${
              status.nics.length > 0 ? "bg-[#2EA121]" : "bg-[#FF8800]"
            }`}
          />
          <span className="truncate font-normal tabular-nums">
            在线 · {status.online_peer_count}人 · {relaySummary}
          </span>
        </span>
        <ChevronUp
          size={14}
          strokeWidth={1.75}
          className={`shrink-0 text-[var(--lm-text-muted)] transition-transform ${
            open ? "rotate-180" : ""
          }`}
        />
      </button>

      {open ? (
        <div className="absolute bottom-12 left-2.5 z-50 w-80 max-w-[calc(100vw-84px)] rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-4 shadow-xl">
          <div className="mb-3 flex items-center justify-between gap-2">
            <div className="flex min-w-0 items-center gap-2">
              <Network
                size={16}
                strokeWidth={1.75}
                className="shrink-0 text-[var(--lm-brand)]"
              />
              <span className="truncate text-[13px] font-semibold text-[var(--lm-text-primary)]">
                局域网与中继状态
              </span>
            </div>
            <span
              className={`shrink-0 rounded px-1.5 py-0.5 text-[11px] font-medium ${
                status.is_bridge
                  ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand)]"
                  : "bg-[var(--lm-surface)] text-[var(--lm-text-secondary)]"
              }`}
            >
              {status.is_bridge ? "双网卡桥接" : "单网段"}
            </span>
          </div>

          {/* Physical NICs */}
          <div className="mb-3">
            <div className="mb-1.5 text-[11px] text-[var(--lm-text-muted)]">
              可用物理网卡
            </div>
            {status.nics.length === 0 ? (
              <div className="rounded-md bg-[var(--lm-surface)] px-3 py-2 text-xs text-[var(--lm-text-muted)]">
                未检测到可用物理网卡，可点击刷新或在通讯录使用「指定 IP 直连」。
              </div>
            ) : (
              <div className="max-h-32 space-y-1 overflow-y-auto">
                {status.nics.map((nic) => (
                  <div
                    key={`${nic.name}-${nic.ip}`}
                    className="flex items-center justify-between rounded-md bg-[var(--lm-surface)] px-2.5 py-1.5 text-xs"
                  >
                    <span className="truncate font-medium text-[var(--lm-text-primary)]">
                      {nic.name}
                    </span>
                    <span className="ml-2 shrink-0 font-mono text-[11px] text-[var(--lm-text-secondary)] tabular-nums">
                      {nic.ip}/{nic.prefix_len}
                    </span>
                  </div>
                ))}
              </div>
            )}
          </div>

          {/* Relay Telemetry */}
          <div className="mb-3 rounded-md bg-[var(--lm-surface)] p-2.5 text-xs">
            <div className="mb-1.5 flex items-center justify-between text-[var(--lm-text-primary)]">
              <span className="inline-flex items-center gap-1.5 font-medium">
                <Activity
                  size={14}
                  strokeWidth={1.75}
                  className="text-[var(--lm-brand)]"
                />
                加密中继转发
              </span>
              <span className="font-mono text-[11px] text-[var(--lm-text-secondary)] tabular-nums">
                {status.relay_active_streams}/{status.relay_max_streams} 流
              </span>
            </div>
            <div className="grid grid-cols-2 gap-1.5 text-[11px] text-[var(--lm-text-secondary)] tabular-nums">
              <div>实时带宽：{formatSpeed(status.relay_bytes_per_sec)}</div>
              <div>累计转发：{formatBytes(status.relay_total_bytes)}</div>
              <div>传输端口：{status.quic_addr}</div>
              <div>发现端口：{status.discovery_addr}</div>
            </div>
          </div>

          <div className="mb-3 flex items-center gap-1.5 text-[11px] text-[var(--lm-text-muted)]">
            <ShieldCheck
              size={14}
              strokeWidth={1.75}
              className="shrink-0 text-[#2EA121]"
            />
            <span>中继全程纯内存端到端加密转发，不写入本机磁盘</span>
          </div>

          {/* Actions */}
          <div className="flex items-center gap-2">
            <button
              type="button"
              disabled={busy}
              onClick={() => void handleRefresh()}
              className="inline-flex h-8 flex-1 items-center justify-center gap-1.5 rounded-md border border-[var(--lm-border)] bg-transparent px-2.5 text-xs font-medium text-[var(--lm-text-primary)] transition hover:bg-[var(--lm-hover)] disabled:opacity-50"
            >
              <RefreshCw size={14} strokeWidth={1.75} />
              刷新发现
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => void handleToggle()}
              className={`inline-flex h-8 flex-1 items-center justify-center gap-1.5 rounded-md px-2.5 text-xs font-medium text-white transition disabled:opacity-50 ${
                status.relay_enabled
                  ? "bg-[#4E5969] hover:bg-[#3A4350]"
                  : "bg-[var(--lm-brand)] hover:bg-[var(--lm-brand-hover)]"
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
