import { useEffect, useMemo, useState } from "react";
import {
  AlertOctagon,
  AlertTriangle,
  ArrowRight,
  CheckCircle2,
  Clock,
  Info,
  Laptop,
  RefreshCw,
  ShieldCheck,
  Smartphone,
  X,
} from "lucide-react";
import type {
  ClockProbeResponseDto,
  ClockSourceKind,
  PeerClockMeasurementDto,
} from "../../types/limes";

interface ClockSyncPanelProps {
  report: ClockProbeResponseDto | null;
  probing: boolean;
  calibrating: boolean;
  manualReference: boolean;
  trustedDeviceIds: string[];
  onRefresh: () => Promise<void>;
  onToggleManualReference: (enabled: boolean) => Promise<void>;
  onToggleTrustDevice: (deviceId: string, trusted: boolean) => Promise<void>;
  onApplyOffset: (offsetMs: number, sourceLabel: string) => Promise<void>;
}

const TEN_MINUTES_MS = 600_000;

interface ConfirmTarget {
  offsetMs: number;
  sourceLabel: string;
  isLargeJump: boolean;
  isNonHigherPeer: boolean;
  peerStratum: number | null;
}

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

function formatDateTime(ms: number): string {
  const d = new Date(ms);
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`;
}

function formatTzOffset(): string {
  const offsetMin = -new Date().getTimezoneOffset();
  const sign = offsetMin >= 0 ? "+" : "-";
  const abs = Math.abs(offsetMin);
  return `UTC${sign}${pad2(Math.floor(abs / 60))}:${pad2(abs % 60)}`;
}

function formatDuration(absMs: number): string {
  if (absMs < 1_000) return `${Math.round(absMs)} 毫秒`;
  if (absMs < 60_000) return `${(absMs / 1_000).toFixed(1)} 秒`;
  const totalSec = Math.round(absMs / 1_000);
  const hours = Math.floor(totalSec / 3_600);
  const mins = Math.floor((totalSec % 3_600) / 60);
  const secs = totalSec % 60;
  if (hours > 0) return `${hours} 小时 ${mins} 分 ${secs} 秒`;
  return secs > 0 ? `${mins} 分 ${secs} 秒` : `${mins} 分钟`;
}

export function formatClockDriftCompact(offsetMs: number): string {
  const sign = offsetMs >= 0 ? "+" : "-";
  const absSec = Math.round(Math.abs(offsetMs) / 1_000);
  if (absSec < 60) return `${sign}${absSec}s`;
  const mins = Math.floor(absSec / 60);
  const secs = absSec % 60;
  if (mins < 60) return secs > 0 ? `${sign}${mins}m${secs}s` : `${sign}${mins}m`;
  const hours = Math.floor(mins / 60);
  const remM = mins % 60;
  return remM > 0 ? `${sign}${hours}h${remM}m` : `${sign}${hours}h`;
}

function formatOffsetDescription(offsetMs: number): string {
  const abs = Math.abs(offsetMs);
  if (abs < 200) return "几乎无偏差";
  return offsetMs > 0
    ? `本机慢 ${formatDuration(abs)}`
    : `本机快 ${formatDuration(abs)}`;
}

function sourceLabelOf(kind: ClockSourceKind | null): string {
  switch (kind) {
    case "ManualReference":
      return "内网基准源";
    case "MobileNetwork":
      return "移动网络校时";
    case "ExternalNtp":
      return "系统 NTP / 域控";
    case "LanCalibrated":
      return "内网已校准";
    case "LocalCmos":
      return "本地 CMOS 时钟";
    default:
      return "未知来源";
  }
}

function stratumBadgeClasses(stratum: number | null): string {
  switch (stratum) {
    case 1:
      return "border-emerald-300/70 bg-emerald-50 text-emerald-700 dark:border-emerald-500/30 dark:bg-emerald-500/15 dark:text-emerald-300";
    case 2:
      return "border-sky-300/70 bg-sky-50 text-sky-700 dark:border-sky-500/30 dark:bg-sky-500/15 dark:text-sky-300";
    case 3:
      return "border-amber-300/70 bg-amber-50 text-amber-700 dark:border-amber-500/30 dark:bg-amber-500/15 dark:text-amber-300";
    case 4:
      return "border-[var(--lm-border)] bg-[var(--lm-surface)] text-[var(--lm-text-secondary)]";
    default:
      return "border-[var(--lm-border)] bg-[var(--lm-surface)] text-[var(--lm-text-muted)]";
  }
}

export function ClockSyncPanel({
  report,
  probing,
  calibrating,
  manualReference,
  trustedDeviceIds,
  onRefresh,
  onToggleManualReference,
  onToggleTrustDevice,
  onApplyOffset,
}: ClockSyncPanelProps) {
  const [nowMs, setNowMs] = useState<number>(() => Date.now());
  const [togglingRef, setTogglingRef] = useState(false);
  const [confirmTarget, setConfirmTarget] = useState<ConfirmTarget | null>(null);

  useEffect(() => {
    const id = window.setInterval(() => setNowMs(Date.now()), 1_000);
    return () => window.clearInterval(id);
  }, []);

  const trustedSet = useMemo(() => new Set(trustedDeviceIds), [trustedDeviceIds]);
  const localAuth = report?.local_authority ?? null;
  const consensus = report?.consensus ?? null;
  const isDomainJoined =
    Boolean(localAuth?.is_domain_joined) || Boolean(report?.os_status.is_domain_joined);
  const effectiveStratum = localAuth?.stratum ?? (manualReference ? 1 : 4);
  const effectiveSource =
    localAuth?.source_kind ?? (manualReference ? "ManualReference" : "LocalCmos");

  const handleToggleManual = async () => {
    if (togglingRef) return;
    setTogglingRef(true);
    try {
      await onToggleManualReference(!manualReference);
    } finally {
      setTogglingRef(false);
    }
  };

  const requestConsensusCalibration = () => {
    if (!consensus || consensus.recommended_offset_ms === null) return;
    const offset = consensus.recommended_offset_ms;
    const label = consensus.reference_stratum
      ? `可信 L${consensus.reference_stratum} 共识源（${consensus.source_count} 台）`
      : "可信局域网共识源";
    if (consensus.requires_extra_confirm || Math.abs(offset) > TEN_MINUTES_MS) {
      setConfirmTarget({
        offsetMs: offset,
        sourceLabel: label,
        isLargeJump: true,
        isNonHigherPeer: false,
        peerStratum: consensus.reference_stratum,
      });
      return;
    }
    void onApplyOffset(offset, label);
  };

  const requestPeerCalibration = (peer: PeerClockMeasurementDto) => {
    if (peer.offset_ms === null) return;
    const offset = peer.offset_ms;
    const label = `${peer.display_name}（${peer.device_name}）`;
    const isLargeJump = Math.abs(offset) > TEN_MINUTES_MS;
    const isNonHigherPeer = peer.stratum === null || peer.stratum >= effectiveStratum;
    if (isLargeJump || isNonHigherPeer) {
      setConfirmTarget({
        offsetMs: offset,
        sourceLabel: label,
        isLargeJump,
        isNonHigherPeer,
        peerStratum: peer.stratum,
      });
      return;
    }
    void onApplyOffset(offset, label);
  };

  const handleConfirmApply = async () => {
    if (!confirmTarget) return;
    const target = confirmTarget;
    setConfirmTarget(null);
    await onApplyOffset(target.offsetMs, target.sourceLabel);
  };

  return (
    <div className="mx-auto max-w-4xl space-y-5 pb-6">
      {/* Header */}
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <h2 className="text-base font-semibold text-[var(--lm-text-primary)]">
            局域网校时
          </h2>
          <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
            后台默认只读监测本机与局域网设备时钟偏差，绝不静默改写系统时间。
          </p>
        </div>

        <button
          type="button"
          disabled={probing || calibrating}
          onClick={() => void onRefresh()}
          className="inline-flex h-8 shrink-0 items-center gap-1.5 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-3 text-xs font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] disabled:cursor-not-allowed disabled:opacity-60"
        >
          <RefreshCw
            size={14}
            strokeWidth={1.75}
            className={probing ? "animate-spin" : ""}
          />
          <span>{probing ? "检测中..." : "立即检测"}</span>
        </button>
      </div>

      {/* Local Clock & Authority Card */}
      <section className="rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-5">
        <div className="flex flex-wrap items-start justify-between gap-4">
          <div className="min-w-0">
            <div className="flex items-center gap-2">
              <span className="text-xs font-medium text-[var(--lm-text-muted)]">
                本机系统时间
              </span>
              <span className="rounded bg-[var(--lm-surface)] px-1.5 py-0.5 text-[10.5px] font-medium text-[var(--lm-text-secondary)] tabular-nums">
                {formatTzOffset()}
              </span>
            </div>
            <div className="mt-1.5 text-2xl font-semibold tracking-tight text-[var(--lm-text-primary)] tabular-nums">
              {formatDateTime(nowMs)}
            </div>
            <div className="mt-2 flex flex-wrap items-center gap-2">
              <span
                className={`inline-flex items-center gap-1 rounded-md border px-2 py-0.5 text-[11px] font-semibold tabular-nums ${stratumBadgeClasses(effectiveStratum)}`}
              >
                <ShieldCheck size={12} strokeWidth={1.75} />
                L{effectiveStratum}
              </span>
              <span className="text-xs font-medium text-[var(--lm-text-secondary)]">
                {sourceLabelOf(effectiveSource)}
              </span>
              {report?.os_status.raw_summary ? (
                <span className="text-[11px] text-[var(--lm-text-muted)]">
                  · {report.os_status.raw_summary}
                </span>
              ) : null}
            </div>
          </div>

          <div className="flex shrink-0 flex-col items-end gap-1.5">
            {report ? (
              <span className="text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                上次检测：{formatDateTime(report.checked_at_ms)}
              </span>
            ) : (
              <span className="text-[11px] text-[var(--lm-text-muted)]">
                尚未完成探测
              </span>
            )}
            {localAuth?.last_calibrated_at_ms ? (
              <span className="text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                上次校准：{formatDateTime(localAuth.last_calibrated_at_ms)}
              </span>
            ) : null}
          </div>
        </div>

        {isDomainJoined ? (
          <div className="mt-4 flex items-start gap-2.5 rounded-lg border border-sky-300/60 bg-sky-50/70 px-3.5 py-2.5 text-xs text-sky-800 dark:border-sky-500/30 dark:bg-sky-500/10 dark:text-sky-200">
            <Info size={15} strokeWidth={1.75} className="mt-0.5 shrink-0" />
            <p className="leading-relaxed">
              检测到当前电脑处于企业 AD 域环境，系统时间通常由域控统一同步。如无明确故障，建议保持域时间同步，避免手动覆盖后引发域策略或证书校验异常。
            </p>
          </div>
        ) : null}

        <div className="mt-4 flex items-center justify-between gap-4 border-t border-[var(--lm-border-subtle)] pt-4">
          <div className="min-w-0">
            <div className="text-[13px] font-medium text-[var(--lm-text-primary)]">
              将本机设为内网基准时间源（L1）
            </div>
            <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
              仅建议在时间已核准的办公主机开启。开启后本机将作为最高等级参考源响应局域网探测，且不再推荐从其他设备校准。
            </p>
          </div>

          <button
            type="button"
            role="switch"
            aria-checked={manualReference}
            aria-label="将本机设为内网基准时间源（L1）"
            disabled={togglingRef || calibrating}
            onClick={() => void handleToggleManual()}
            className={`relative inline-flex h-6 w-11 shrink-0 items-center rounded-full transition focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--lm-brand)] focus-visible:ring-offset-2 disabled:opacity-60 ${
              manualReference
                ? "bg-[var(--lm-brand)]"
                : "bg-[var(--lm-border)]"
            }`}
          >
            <span
              className={`inline-block h-4.5 w-4.5 transform rounded-full bg-white shadow-xs transition ${
                manualReference ? "translate-x-5.5" : "translate-x-1"
              }`}
            />
          </button>
        </div>
      </section>

      {/* Recommended Calibration Card */}
      <section className="rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-5">
        <div className="flex flex-wrap items-center justify-between gap-4">
          <div className="flex min-w-0 items-start gap-3">
            {consensus?.status === "synced" ? (
              <span className="inline-flex h-10 w-10 shrink-0 items-center justify-center rounded-lg bg-emerald-50 text-emerald-600 dark:bg-emerald-500/15 dark:text-emerald-400">
                <CheckCircle2 size={20} strokeWidth={1.75} />
              </span>
            ) : consensus?.status === "drift_detected" ? (
              <span className="inline-flex h-10 w-10 shrink-0 items-center justify-center rounded-lg bg-amber-50 text-amber-600 dark:bg-amber-500/15 dark:text-amber-400">
                <AlertTriangle size={20} strokeWidth={1.75} />
              </span>
            ) : consensus?.status === "conflict" ? (
              <span className="inline-flex h-10 w-10 shrink-0 items-center justify-center rounded-lg bg-rose-50 text-rose-600 dark:bg-rose-500/15 dark:text-rose-400">
                <AlertOctagon size={20} strokeWidth={1.75} />
              </span>
            ) : (
              <span className="inline-flex h-10 w-10 shrink-0 items-center justify-center rounded-lg bg-[var(--lm-surface)] text-[var(--lm-text-secondary)]">
                <Clock size={20} strokeWidth={1.75} />
              </span>
            )}

            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2">
                <h3 className="text-[13.5px] font-semibold text-[var(--lm-text-primary)]">
                  {consensus?.status === "synced"
                    ? "本机时间已同步"
                    : consensus?.status === "drift_detected"
                      ? "检测到时钟偏移"
                      : consensus?.status === "conflict"
                        ? "时间源冲突，已暂停自动推荐"
                        : probing && !report
                          ? "正在探测局域网时间源..."
                          : "暂无更高等级的可信参考源"}
                </h3>
                {consensus?.reference_stratum ? (
                  <span
                    className={`inline-flex items-center rounded border px-1.5 py-0.5 text-[10.5px] font-semibold tabular-nums ${stratumBadgeClasses(consensus.reference_stratum)}`}
                  >
                    参考层 L{consensus.reference_stratum} · {consensus.source_count} 台
                  </span>
                ) : null}
              </div>

              <p className="mt-1 text-xs leading-relaxed text-[var(--lm-text-secondary)]">
                {consensus?.status === "synced" ? (
                  <>
                    与可信参考源误差在 ±2 秒安全死区内
                    {consensus.measured_offset_ms !== null
                      ? `（当前实测 ${consensus.measured_offset_ms >= 0 ? "+" : ""}${consensus.measured_offset_ms} ms）`
                      : ""}
                    ，无需校准。
                  </>
                ) : consensus?.status === "drift_detected" &&
                  consensus.recommended_offset_ms !== null ? (
                  <>
                    <span className="font-medium text-amber-700 dark:text-amber-300">
                      {formatOffsetDescription(consensus.recommended_offset_ms)}
                    </span>
                    <span className="mx-1.5 text-[var(--lm-text-muted)]">·</span>
                    <span className="tabular-nums">
                      {formatDateTime(nowMs)} →{" "}
                      {formatDateTime(nowMs + consensus.recommended_offset_ms)}
                    </span>
                    {consensus.requires_extra_confirm ? (
                      <span className="ml-2 text-rose-600 dark:text-rose-400">
                        （偏差超过 10 分钟，校准前需二次确认）
                      </span>
                    ) : null}
                  </>
                ) : consensus?.status === "conflict" ? (
                  <>
                    同层可信时间源之间最大分歧达到{" "}
                    <span className="font-medium text-rose-600 dark:text-rose-400 tabular-nums">
                      {formatDuration(consensus.spread_ms ?? 0)}
                    </span>
                    （超过 5 秒安全阈值），已触发熔断。请核实下方设备时间后再勾选信任源。
                  </>
                ) : manualReference ? (
                  "本机当前已设为 L1 人工基准时间源，不采信其他设备的时间推荐。"
                ) : (
                  "仅采信严格高于本机权威等级（L" +
                  effectiveStratum +
                  "）的同账号自有设备或已勾选信任的设备（手机接入移动网络时自动作为 L2 高置信源）。"
                )}
              </p>

              {consensus?.in_cooldown ? (
                <p className="mt-1.5 text-[11px] text-amber-700 dark:text-amber-400">
                  提示：距上次校准不足 1 小时，若时钟反复大幅漂移，请检查主板 CMOS 电池或系统时间服务。
                </p>
              ) : null}
            </div>
          </div>

          {consensus?.status === "drift_detected" &&
          consensus.recommended_offset_ms !== null ? (
            <button
              type="button"
              disabled={calibrating || probing}
              onClick={requestConsensusCalibration}
              className="inline-flex h-9 shrink-0 items-center gap-1.5 rounded-lg bg-[var(--lm-brand)] px-4 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:cursor-not-allowed disabled:opacity-60"
            >
              <Clock size={14} strokeWidth={1.75} />
              <span>{calibrating ? "正在授权校准..." : "一键校准本机时间"}</span>
            </button>
          ) : null}
        </div>
      </section>

      {/* Peer Clock List */}
      <section className="overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)]">
        <div className="flex items-center justify-between gap-3 border-b border-[var(--lm-border-subtle)] px-4 py-3">
          <div className="min-w-0">
            <h3 className="text-[13px] font-semibold text-[var(--lm-text-primary)]">
              局域网在线设备时钟
            </h3>
            <p className="mt-0.5 text-[11px] text-[var(--lm-text-muted)]">
              同账号自有设备默认纳入可信集合；其他同事设备需手动勾选「信任源」后才会参与自动共识推荐。
            </p>
          </div>
          <span className="shrink-0 whitespace-nowrap rounded-full bg-[var(--lm-surface)] px-2 py-0.5 text-[11px] font-medium text-[var(--lm-text-secondary)] tabular-nums">
            {report?.peers.length ?? 0} 台在线
          </span>
        </div>

        {!report || report.peers.length === 0 ? (
          <div className="flex flex-col items-center justify-center px-6 py-12 text-center">
            <Clock
              size={24}
              strokeWidth={1.5}
              className="text-[var(--lm-text-muted)]"
            />
            <p className="mt-2.5 text-xs font-medium text-[var(--lm-text-secondary)]">
              {probing ? "正在探测局域网设备..." : "暂未发现可探测的在线设备"}
            </p>
            <p className="mt-1 text-[11px] text-[var(--lm-text-muted)]">
              确保手机或同事电脑已连接同一局域网并打开 Rete。
            </p>
          </div>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full border-collapse text-left">
              <thead>
                <tr className="border-b border-[var(--lm-border-subtle)] bg-[var(--lm-canvas-subtle)] text-[11px] font-medium text-[var(--lm-text-muted)]">
                  <th className="px-3 py-2.5 font-medium lg:px-4">设备</th>
                  <th className="px-2 py-2.5 font-medium lg:px-3">权威等级</th>
                  <th className="px-2 py-2.5 font-medium lg:px-3">RTT</th>
                  <th className="px-2 py-2.5 font-medium lg:px-3">实测偏差</th>
                  <th className="px-2 py-2.5 font-medium lg:px-3">信任源</th>
                  <th className="px-3 py-2.5 text-right font-medium lg:px-4">操作</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-[var(--lm-border-subtle)] text-xs">
                {report.peers.map((peer) => {
                  const isMobile = peer.device_type === "android";
                  const DeviceIcon = isMobile ? Smartphone : Laptop;
                  const checked =
                    peer.is_own_device || trustedSet.has(peer.device_id);
                  const canCalibrateOne =
                    peer.supported &&
                    peer.offset_ms !== null &&
                    !manualReference &&
                    !calibrating &&
                    !probing;

                  return (
                    <tr
                      key={peer.device_id}
                      className="transition hover:bg-[var(--lm-hover)]/50"
                    >
                      <td className="px-3 py-3 lg:px-4">
                        <div className="flex items-center gap-2 lg:gap-2.5">
                          <span className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-[var(--lm-surface)] text-[var(--lm-text-secondary)]">
                            <DeviceIcon size={15} strokeWidth={1.75} />
                          </span>
                          <div className="min-w-0">
                            <div className="flex items-center gap-1.5">
                              <span className="truncate font-medium text-[var(--lm-text-primary)]">
                                {peer.display_name}
                              </span>
                              {peer.is_own_device ? (
                                <span className="shrink-0 rounded bg-[var(--lm-brand-soft)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--lm-brand-text)]">
                                  自有设备
                                </span>
                              ) : null}
                            </div>
                            <div className="truncate text-[11px] text-[var(--lm-text-muted)]">
                              {peer.device_name}
                            </div>
                          </div>
                        </div>
                      </td>

                      <td className="px-2 py-3 whitespace-nowrap lg:px-3">
                        {peer.supported && peer.stratum !== null ? (
                          <div className="flex flex-col items-start gap-0.5">
                            <span
                              className={`inline-flex items-center rounded border px-1.5 py-0.5 text-[10.5px] font-semibold tabular-nums ${stratumBadgeClasses(peer.stratum)}`}
                            >
                              L{peer.stratum}
                            </span>
                            <span className="text-[11px] text-[var(--lm-text-muted)]">
                              {sourceLabelOf(peer.source_kind)}
                            </span>
                          </div>
                        ) : (
                          <span className="text-[11px] text-[var(--lm-text-muted)]">
                            旧版本不支持
                          </span>
                        )}
                      </td>

                      <td className="px-2 py-3 whitespace-nowrap tabular-nums text-[var(--lm-text-secondary)] lg:px-3">
                        {peer.rtt_ms !== null ? (
                          <span>{peer.rtt_ms} ms</span>
                        ) : (
                          <span className="text-[var(--lm-text-muted)]">—</span>
                        )}
                      </td>

                      <td className="px-2 py-3 whitespace-nowrap lg:px-3">
                        {!peer.supported ? (
                          <span className="text-[11px] text-[var(--lm-text-muted)]">
                            —
                          </span>
                        ) : peer.offset_ms === null ? (
                          <span className="text-[11px] text-[var(--lm-text-muted)]">
                            {peer.rejected_sample_count > 0
                              ? "延迟过高已丢弃"
                              : "暂无有效样本"}
                          </span>
                        ) : Math.abs(peer.offset_ms) < 2_000 ? (
                          <span className="font-medium text-emerald-600 dark:text-emerald-400 tabular-nums">
                            {formatOffsetDescription(peer.offset_ms)}
                          </span>
                        ) : (
                          <span className="font-medium text-amber-700 dark:text-amber-300 tabular-nums">
                            {formatOffsetDescription(peer.offset_ms)}
                          </span>
                        )}
                      </td>

                      <td className="px-2 py-3 whitespace-nowrap lg:px-3">
                        <label
                          className={`inline-flex items-center gap-1.5 text-[11px] ${
                            peer.is_own_device
                              ? "cursor-default text-[var(--lm-text-muted)]"
                              : "cursor-pointer text-[var(--lm-text-secondary)]"
                          }`}
                          title={
                            peer.is_own_device
                              ? "同账号自有设备默认信任"
                              : "勾选后纳入自动共识推荐候选集"
                          }
                        >
                          <input
                            type="checkbox"
                            checked={checked}
                            disabled={peer.is_own_device || probing}
                            onChange={(e) =>
                              void onToggleTrustDevice(
                                peer.device_id,
                                e.target.checked,
                              )
                            }
                            className="h-3.5 w-3.5 rounded border-[var(--lm-border)] accent-[var(--lm-brand)] disabled:cursor-default disabled:opacity-70"
                          />
                          <span>{peer.is_own_device ? "默认" : "信任"}</span>
                        </label>
                      </td>

                      <td className="px-3 py-3 text-right whitespace-nowrap lg:px-4">
                        <button
                          type="button"
                          disabled={!canCalibrateOne}
                          onClick={() => requestPeerCalibration(peer)}
                          title={
                            manualReference
                              ? "本机当前为 L1 人工基准源，请先关闭开关"
                              : !peer.supported || peer.offset_ms === null
                                ? "该设备暂无可用时间样本"
                                : "弹出管理员授权框并按该设备时间校准"
                          }
                          className="inline-flex h-7 items-center rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-2.5 text-[11.5px] font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] disabled:cursor-not-allowed disabled:opacity-45"
                        >
                          以此校准
                        </button>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </section>

      {/* Secondary Confirmation Modal (offset > 10m or non-higher single peer) */}
      {confirmTarget ? (
        <div
          className="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4 backdrop-blur-[1px]"
          role="dialog"
          aria-modal="true"
          aria-labelledby="clock-confirm-title"
        >
          <div className="w-full max-w-md rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-5 shadow-xl">
            <div className="flex items-start justify-between gap-3">
              <div className="flex items-center gap-2.5">
                <span className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-amber-50 text-amber-600 dark:bg-amber-500/15 dark:text-amber-400">
                  <AlertTriangle size={18} strokeWidth={1.75} />
                </span>
                <div>
                  <h3
                    id="clock-confirm-title"
                    className="text-sm font-semibold text-[var(--lm-text-primary)]"
                  >
                    确认修改系统时间
                  </h3>
                  <p className="text-[11px] text-[var(--lm-text-muted)]">
                    参考源：{confirmTarget.sourceLabel}
                  </p>
                </div>
              </div>
              <button
                type="button"
                aria-label="关闭确认框"
                onClick={() => setConfirmTarget(null)}
                className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-muted)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              >
                <X size={16} strokeWidth={1.75} />
              </button>
            </div>

            <div className="mt-4 space-y-2.5 rounded-lg border border-[var(--lm-border-subtle)] bg-[var(--lm-canvas-subtle)] p-3.5 text-xs">
              <div className="flex items-center justify-between gap-2">
                <span className="text-[var(--lm-text-muted)]">当前本机时间</span>
                <span className="font-medium text-[var(--lm-text-primary)] tabular-nums">
                  {formatDateTime(nowMs)}
                </span>
              </div>
              <div className="flex items-center justify-center text-[var(--lm-text-muted)]">
                <ArrowRight size={14} strokeWidth={1.75} className="rotate-90" />
              </div>
              <div className="flex items-center justify-between gap-2">
                <span className="text-[var(--lm-text-muted)]">目标校准时间</span>
                <span className="font-semibold text-[var(--lm-brand-text)] tabular-nums">
                  {formatDateTime(nowMs + confirmTarget.offsetMs)}
                </span>
              </div>
              <div className="border-t border-[var(--lm-border-subtle)] pt-2 text-[11px] text-[var(--lm-text-secondary)] tabular-nums">
                调整幅度：{formatOffsetDescription(confirmTarget.offsetMs)}（执行时会请求 Windows 管理员授权，并在授权完成后自动重算实时目标时间）
              </div>
            </div>

            <div className="mt-3 space-y-1.5 text-[11.5px] leading-relaxed text-[var(--lm-text-secondary)]">
              {confirmTarget.isLargeJump ? (
                <p className="text-amber-700 dark:text-amber-300">
                  本次跨度超过 10 分钟，可能影响文件修改时间戳、计划任务及本地证书有效期判断，请仔细核对目标时间。
                </p>
              ) : null}
              {confirmTarget.isNonHigherPeer ? (
                <p className="text-amber-700 dark:text-amber-300">
                  该设备权威等级{confirmTarget.peerStratum !== null ? `（L${confirmTarget.peerStratum}）` : ""}不高于本机（L{effectiveStratum}），确认后将强制以此设备为准进行校准。
                </p>
              ) : null}
            </div>

            <div className="mt-5 flex items-center justify-end gap-2">
              <button
                type="button"
                onClick={() => setConfirmTarget(null)}
                className="inline-flex h-8 items-center rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-3.5 text-xs font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              >
                取消
              </button>
              <button
                type="button"
                onClick={() => void handleConfirmApply()}
                className="inline-flex h-8 items-center rounded-lg bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)]"
              >
                确认校准
              </button>
            </div>
          </div>
        </div>
      ) : null}
    </div>
  );
}
