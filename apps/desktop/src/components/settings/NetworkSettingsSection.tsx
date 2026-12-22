import { useEffect, useState } from "react";
import {
  AlertCircle,
  AlertTriangle,
  CheckCircle2,
  Globe,
  Lock,
  RefreshCw,
  ShieldCheck,
  X,
} from "lucide-react";
import { formatSpeed } from "../../lib/format";
import { isTauriRuntime, limesApi } from "../../lib/ipc";
import type {
  AppSettingsDto,
  ElevatedActionResultDto,
  NetworkDiagnosticReportDto,
  NetworkProfileDto,
  NetworkStatusDto,
  UpdateAppSettingsPatch,
} from "../../types/limes";
import { ACTION_BUTTON_CLASS, Switch } from "./settingsShared";

interface NetworkSettingsSectionProps {
  appSettings: AppSettingsDto;
  networkStatus: NetworkStatusDto;
  diagReport: NetworkDiagnosticReportDto | null;
  onSetDiagReport: (report: NetworkDiagnosticReportDto | null) => void;
  onUpdateSettings: (patch: UpdateAppSettingsPatch) => Promise<boolean>;
  onToggleRelay: (enabled: boolean) => Promise<void>;
  onRefreshDiscovery: () => Promise<void>;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

export function NetworkSettingsSection({
  appSettings,
  networkStatus,
  diagReport,
  onSetDiagReport,
  onUpdateSettings,
  onToggleRelay,
  onRefreshDiscovery,
  onNotify,
}: NetworkSettingsSectionProps) {
  const [networkBusy, setNetworkBusy] = useState(false);
  const [editingNetworkId, setEditingNetworkId] = useState(false);
  const [networkIdDraft, setNetworkIdDraft] = useState(appSettings.network_id);
  const [diagLoading, setDiagLoading] = useState(false);
  const [includePublicFw, setIncludePublicFw] = useState(false);
  const [fwBusy, setFwBusy] = useState(false);
  const [switchingProfileIdx, setSwitchingProfileIdx] = useState<number | null>(null);
  const [netActionResult, setNetActionResult] = useState<ElevatedActionResultDto | null>(null);

  useEffect(() => {
    setNetworkIdDraft(appSettings.network_id);
  }, [appSettings.network_id]);

  const handleToggleRelay = async (next: boolean) => {
    if (networkBusy) return;
    setNetworkBusy(true);
    try {
      if (!isTauriRuntime()) {
        await onUpdateSettings({ relay_enabled: next });
        await onToggleRelay(next);
        return;
      }
      // Backend `update_app_settings` already applies live relay toggle and emits `relay_toggled`.
      const ok = await onUpdateSettings({ relay_enabled: next });
      if (ok) {
        onNotify(next ? "已开启跨网段转发" : "已暂停跨网段转发");
      }
    } finally {
      setNetworkBusy(false);
    }
  };

  const handleRefreshNet = async () => {
    setNetworkBusy(true);
    try {
      await onRefreshDiscovery();
    } finally {
      setNetworkBusy(false);
    }
  };

  const handleSaveNetworkId = async () => {
    if (networkBusy) return;
    const trimmed = networkIdDraft.trim();
    setNetworkBusy(true);
    try {
      const ok = await onUpdateSettings({ network_id: trimmed });
      if (ok) {
        setEditingNetworkId(false);
        onNotify(
          trimmed
            ? "已启用团队隔离暗号，仅与同暗号设备互通"
            : "已恢复默认局域网互通",
        );
      }
    } finally {
      setNetworkBusy(false);
    }
  };

  const runDiagnosticsCore = async () => {
    if (!isTauriRuntime()) {
      onSetDiagReport({
        checked_at_ms: Date.now(),
        overall_status: "ok",
        quic_port: 47682,
        discovery_port: 47681,
        nic_count: networkStatus.nics.length,
        is_bridge: networkStatus.is_bridge,
        network_profiles: [],
        items: [
          {
            title: "局域网物理网卡",
            status: "ok",
            detail: "检测到 2 块可用网卡（预览模式）",
            suggestion: null,
          },
        ],
      });
      return;
    }
    setDiagLoading(true);
    try {
      const report = await limesApi.diagnoseWindowsNetwork();
      onSetDiagReport(report);
    } catch (err) {
      onNotify(`网络自检失败：${String(err)}`, "error");
    } finally {
      setDiagLoading(false);
    }
  };

  const handleRunDiagnostics = async () => {
    await runDiagnosticsCore();
  };

  const handleAllowFirewall = async () => {
    if (fwBusy || switchingProfileIdx !== null) return;
    if (!isTauriRuntime()) {
      setNetActionResult({
        ok: false,
        code: "unsupported",
        message: "Windows 防火墙一键放行需在桌面客户端中运行。",
        method: null,
      });
      return;
    }
    setFwBusy(true);
    setNetActionResult(null);
    try {
      const res = await limesApi.configureWindowsFirewall(includePublicFw);
      setNetActionResult(res);
      if (res.ok) {
        onNotify(res.message);
      } else if (res.code !== "cancelled") {
        onNotify(res.message, "error");
      }
    } catch (err) {
      const msg = `防火墙规则配置失败：${String(err)}`;
      setNetActionResult({
        ok: false,
        code: "error",
        message: msg,
        method: null,
      });
      onNotify(msg, "error");
    } finally {
      setFwBusy(false);
      await runDiagnosticsCore();
    }
  };

  const handleSwitchProfileCategory = async (
    profile: NetworkProfileDto,
    targetCategory: "Private" | "Public",
  ) => {
    if (fwBusy || switchingProfileIdx !== null) return;
    if (profile.category === "DomainAuthenticated") return;
    if (!isTauriRuntime()) {
      setNetActionResult({
        ok: false,
        code: "unsupported",
        message: "网卡网络级别切换需在桌面客户端中运行。",
        method: null,
      });
      return;
    }
    setSwitchingProfileIdx(profile.interface_index);
    setNetActionResult(null);
    try {
      const res = await limesApi.setWindowsNetworkProfileCategory(
        profile.interface_index,
        targetCategory,
      );
      setNetActionResult(res);
      if (res.ok) {
        onNotify(res.message);
      } else if (res.code !== "cancelled") {
        onNotify(res.message, "error");
      }
    } catch (err) {
      const msg = `切换网络级别失败：${String(err)}`;
      setNetActionResult({
        ok: false,
        code: "error",
        message: msg,
        method: null,
      });
      onNotify(msg, "error");
    } finally {
      setSwitchingProfileIdx(null);
      await runDiagnosticsCore();
    }
  };

  return (
    <div className="space-y-8">
      <section>
        <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
          局域网发现与中继
        </h2>
        <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
          <div className="flex items-center justify-between gap-4 py-4">
            <div className="min-w-0">
              <div className="flex items-center gap-2 text-[13.5px] text-[var(--lm-text-primary)]">
                <span>跨网段转发</span>
                <span
                  className={`rounded px-1.5 py-0.5 text-[10px] font-medium ${
                    networkStatus.is_bridge
                      ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                      : "bg-[var(--lm-surface)] text-[var(--lm-text-secondary)]"
                  }`}
                >
                  {networkStatus.is_bridge ? "双网段桥接" : "单网段"}
                </span>
              </div>
              <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                为不同网段的同事提供加密消息与文件转发
              </p>
            </div>
            <Switch
              checked={networkStatus.relay_enabled}
              disabled={networkBusy}
              onChange={(next) => void handleToggleRelay(next)}
              ariaLabel="跨网段转发开关"
            />
          </div>

          <div className="flex flex-wrap items-center justify-between gap-4 py-4">
            <div className="min-w-0">
              <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                局域网连接状态
              </div>
              <p className="mt-0.5 text-xs text-[var(--lm-text-muted)] tabular-nums">
                在线 {networkStatus.online_peer_count} 人 · 正在转发{" "}
                {networkStatus.relay_active_streams}/
                {networkStatus.relay_max_streams} · 实时速率{" "}
                {formatSpeed(networkStatus.relay_bytes_per_sec)}
              </p>
            </div>
            <button
              type="button"
              disabled={networkBusy}
              onClick={() => void handleRefreshNet()}
              className={`${ACTION_BUTTON_CLASS} gap-1.5`}
            >
              <RefreshCw size={13} strokeWidth={1.75} />
              重新扫描
            </button>
          </div>

          <div className="py-4">
            <div className="flex items-center justify-between gap-4">
              <div className="min-w-0">
                <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                  团队网络暗号
                </div>
                <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                  {appSettings.network_id
                    ? "已设置隔离暗号，仅与输入相同暗号的局域网设备互相发现"
                    : "留空时与同一局域网设备互通；设置后仅发现相同暗号的同事"}
                </p>
              </div>
              <button
                type="button"
                onClick={() => {
                  if (editingNetworkId) {
                    setNetworkIdDraft(appSettings.network_id);
                  }
                  setEditingNetworkId((v) => !v);
                }}
                className={ACTION_BUTTON_CLASS}
              >
                {editingNetworkId
                  ? "收起"
                  : appSettings.network_id
                    ? "已设暗号"
                    : "默认局域网"}
              </button>
            </div>

            {editingNetworkId ? (
              <div className="mt-3 flex flex-wrap items-center gap-2 rounded-lg bg-[var(--lm-canvas-subtle)] p-3">
                <input
                  value={networkIdDraft}
                  onChange={(e) => setNetworkIdDraft(e.target.value)}
                  placeholder="留空表示默认开放局域网；输入暗号如 研发一组"
                  maxLength={64}
                  className="h-8 min-w-48 flex-1 rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-2.5 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
                />
                <button
                  type="button"
                  disabled={networkBusy}
                  onClick={() => void handleSaveNetworkId()}
                  className="inline-flex h-8 items-center rounded-md bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
                >
                  应用并重扫
                </button>
              </div>
            ) : null}
          </div>
        </div>
      </section>

      {/* Windows Network Profile & Firewall One-Click Self-Check */}
      <section>
        <div className="mb-3 flex items-center justify-between gap-2">
          <h2 className="text-xs font-medium text-[var(--lm-text-secondary)]">
            网络与防火墙检测
          </h2>
          <button
            type="button"
            disabled={diagLoading || fwBusy || switchingProfileIdx !== null}
            onClick={() => void handleRunDiagnostics()}
            className={`${ACTION_BUTTON_CLASS} gap-1.5`}
          >
            <RefreshCw
              size={14}
              strokeWidth={1.75}
              className={diagLoading ? "animate-spin" : ""}
            />
            {diagLoading
              ? "检测中..."
              : diagReport
                ? "重新检测"
                : "开始检测"}
          </button>
        </div>
        <div className="space-y-3 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-canvas-subtle)] p-4 text-xs">
          {/* One-click elevated firewall allow row */}
          <div className="flex flex-wrap items-center justify-between gap-3 border-b border-[var(--lm-border-subtle)] pb-3">
            <div className="min-w-0 flex-1 space-y-1.5">
              <div className="text-[13px] font-medium text-[var(--lm-text-primary)]">
                Windows 防火墙入站放行
              </div>
              <p className="text-[11px] leading-relaxed text-[var(--lm-text-muted)]">
                幂等重建当前程序与 UDP{" "}
                {diagReport
                  ? `${diagReport.discovery_port} / ${diagReport.quic_port}`
                  : "47681 / 47682"}{" "}
                入站规则；执行前将弹出系统管理员授权（UAC）确认窗口。
              </p>
              <label className="inline-flex cursor-pointer items-center gap-2 pt-0.5 text-[11px] text-[var(--lm-text-secondary)] select-none">
                <input
                  type="checkbox"
                  checked={includePublicFw}
                  disabled={fwBusy || switchingProfileIdx !== null}
                  onChange={(e) => setIncludePublicFw(e.target.checked)}
                  className="h-3.5 w-3.5 rounded border-[var(--lm-border)] accent-[var(--lm-brand)]"
                />
                <span>同时允许公用网络（未勾选时仅放行专用与域网络）</span>
              </label>
            </div>
            <button
              type="button"
              disabled={diagLoading || fwBusy || switchingProfileIdx !== null}
              onClick={() => void handleAllowFirewall()}
              title="通过系统 UAC 授权一键配置 Windows 防火墙入站放行规则"
              className="inline-flex h-8 shrink-0 items-center justify-center gap-1.5 rounded-md bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
            >
              <ShieldCheck size={15} strokeWidth={1.75} />
              {fwBusy ? "授权配置中..." : "一键放行防火墙"}
            </button>
          </div>

          {/* Elevated action feedback banner */}
          {netActionResult ? (
            <div
              className={`flex items-start gap-2 rounded-md border px-3 py-2 text-[11px] ${
                netActionResult.ok
                  ? "border-[#2EA121]/25 bg-[#E8F8E7]/70 text-[#1D7F14] dark:border-[#6CD368]/25 dark:bg-[#1D3521]/70 dark:text-[#6CD368]"
                  : netActionResult.code === "cancelled"
                    ? "border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] text-[var(--lm-text-secondary)]"
                    : "border-[#D97706]/30 bg-[#FFF3E5]/80 text-[#9A4E00] dark:border-[#FFB156]/30 dark:bg-[#3F2E1A]/70 dark:text-[#FFB156]"
              }`}
            >
              {netActionResult.ok ? (
                <CheckCircle2
                  size={14}
                  strokeWidth={1.75}
                  className="mt-0.5 shrink-0"
                />
              ) : netActionResult.code === "cancelled" ? (
                <AlertTriangle
                  size={14}
                  strokeWidth={1.75}
                  className="mt-0.5 shrink-0"
                />
              ) : (
                <AlertCircle
                  size={14}
                  strokeWidth={1.75}
                  className="mt-0.5 shrink-0"
                />
              )}
              <div className="min-w-0 flex-1 leading-relaxed">
                <div>{netActionResult.message}</div>
                {netActionResult.code === "gpo_blocked" ? (
                  <div className="mt-0.5 opacity-85">
                    提示：企业域组策略或第三方安全软件可能覆盖本地规则，请联系 IT 管理员协助放行。
                  </div>
                ) : null}
              </div>
              <button
                type="button"
                title="关闭提示"
                aria-label="关闭操作提示"
                onClick={() => setNetActionResult(null)}
                className="inline-flex h-5 w-5 shrink-0 items-center justify-center rounded opacity-70 transition hover:bg-black/5 hover:opacity-100 dark:hover:bg-white/10"
              >
                <X size={12} strokeWidth={1.75} />
              </button>
            </div>
          ) : null}

          {/* Diagnostic items */}
          {!diagReport ? (
            <p className="text-[var(--lm-text-muted)]">
              点击右上角「开始检测」校验当前活跃网络类型（公用 / 专用 / 域）及防火墙对本程序和局域网 UDP 端口的放行覆盖状态。
            </p>
          ) : (
            <div className="space-y-2">
              {diagReport.items.map((item) => (
                <div
                  key={item.title}
                  className="flex items-start gap-2.5 rounded-md bg-[var(--lm-surface-elevated)] p-2.5"
                >
                  {item.status === "ok" ? (
                    <CheckCircle2
                      size={15}
                      strokeWidth={1.75}
                      className="mt-0.5 shrink-0 text-[#2EA121] dark:text-[#6CD368]"
                    />
                  ) : item.status === "warn" ? (
                    <AlertTriangle
                      size={15}
                      strokeWidth={1.75}
                      className="mt-0.5 shrink-0 text-[#D97706] dark:text-[#FFB156]"
                    />
                  ) : (
                    <AlertCircle
                      size={15}
                      strokeWidth={1.75}
                      className="mt-0.5 shrink-0 text-[#D83931] dark:text-[#FF827D]"
                    />
                  )}
                  <div className="min-w-0 flex-1">
                    <div className="font-medium text-[var(--lm-text-primary)]">
                      {item.title}
                    </div>
                    <div className="mt-0.5 text-[11px] text-[var(--lm-text-secondary)]">
                      {item.detail}
                    </div>
                    {item.suggestion ? (
                      <div className="mt-1 text-[11px] text-[var(--lm-brand-text)]">
                        建议：{item.suggestion}
                      </div>
                    ) : null}
                  </div>
                </div>
              ))}
            </div>
          )}

          {/* Active Windows network profiles (Public <-> Private switch; Domain read-only) */}
          {diagReport && diagReport.network_profiles.length > 0 ? (
            <div className="space-y-2 border-t border-[var(--lm-border-subtle)] pt-3">
              <div className="flex items-center justify-between gap-2">
                <span className="text-[11px] font-medium text-[var(--lm-text-secondary)]">
                  活动网络连接级别
                </span>
                <span className="text-[10.5px] text-[var(--lm-text-muted)]">
                  切换需管理员 UAC 授权 · 域网络只读
                </span>
              </div>
              <div className="space-y-2">
                {diagReport.network_profiles.map((profile) => {
                  const isDomain = profile.category === "DomainAuthenticated";
                  const isPublic = profile.category === "Public";
                  const isSwitching =
                    switchingProfileIdx === profile.interface_index;
                  const targetCategory: "Private" | "Public" = isPublic
                    ? "Private"
                    : "Public";
                  return (
                    <div
                      key={`${profile.interface_index}-${profile.profile_name}`}
                      className="flex flex-wrap items-center justify-between gap-3 rounded-md bg-[var(--lm-surface-elevated)] px-3 py-2.5"
                    >
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="truncate font-medium text-[var(--lm-text-primary)]">
                            {profile.interface_alias}
                          </span>
                          {isDomain ? (
                            <span className="inline-flex shrink-0 items-center gap-1 rounded bg-[var(--lm-surface)] px-1.5 py-0.5 text-[10.5px] font-medium text-[var(--lm-text-secondary)]">
                              <Lock size={11} strokeWidth={1.75} />
                              域网络
                            </span>
                          ) : isPublic ? (
                            <span className="inline-flex shrink-0 items-center gap-1 rounded bg-[#FFF3E5] px-1.5 py-0.5 text-[10.5px] font-medium text-[#C86600] dark:bg-[#3F2E1A] dark:text-[#FFB156]">
                              <Globe size={11} strokeWidth={1.75} />
                              公用网络
                            </span>
                          ) : (
                            <span className="inline-flex shrink-0 items-center gap-1 rounded bg-[#E8F8E7] px-1.5 py-0.5 text-[10.5px] font-medium text-[#1D7F14] dark:bg-[#1D3521] dark:text-[#6CD368]">
                              <ShieldCheck size={11} strokeWidth={1.75} />
                              专用网络
                            </span>
                          )}
                        </div>
                        {profile.profile_name &&
                        profile.profile_name !== profile.interface_alias ? (
                          <div className="mt-0.5 truncate text-[11px] text-[var(--lm-text-muted)]">
                            配置文件：{profile.profile_name}
                          </div>
                        ) : null}
                      </div>
                      {isDomain ? (
                        <span className="shrink-0 rounded bg-[var(--lm-surface)] px-2 py-1 text-[11px] text-[var(--lm-text-muted)]">
                          由域控托管
                        </span>
                      ) : (
                        <button
                          type="button"
                          disabled={
                            diagLoading ||
                            fwBusy ||
                            switchingProfileIdx !== null
                          }
                          title={
                            isPublic
                              ? "弹出 UAC 授权并将此网卡设为专用网络"
                              : "弹出 UAC 授权并将此网卡设为公用网络"
                          }
                          onClick={() =>
                            void handleSwitchProfileCategory(
                              profile,
                              targetCategory,
                            )
                          }
                          className="inline-flex h-7 shrink-0 items-center justify-center rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-2.5 text-[11px] font-medium text-[var(--lm-text-primary)] transition hover:bg-[var(--lm-hover)] disabled:opacity-45"
                        >
                          {isSwitching
                            ? "切换中..."
                            : isPublic
                              ? "设为专用"
                              : "设为公用"}
                        </button>
                      )}
                    </div>
                  );
                })}
              </div>
            </div>
          ) : null}
        </div>
      </section>

      <section>
        <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
          可用物理网卡
        </h2>
        <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
          {networkStatus.nics.length === 0 ? (
            <div className="py-4 text-xs text-[var(--lm-text-muted)]">
              未检测到可用物理网卡，可点击上方「重新扫描」或在通讯录使用「指定 IP 直连」。
            </div>
          ) : (
            networkStatus.nics.map((nic) => (
              <div
                key={`${nic.name}-${nic.ip}`}
                className="flex items-center justify-between gap-3 py-3 text-xs"
              >
                <div className="min-w-0">
                  <div className="truncate font-medium text-[var(--lm-text-primary)]">
                    {nic.name}
                  </div>
                  <div className="mt-0.5 font-mono text-[11px] text-[var(--lm-text-muted)]">
                    网段 {nic.subnet}
                  </div>
                </div>
                <span className="shrink-0 rounded bg-[var(--lm-surface)] px-2 py-1 font-mono text-[11px] text-[var(--lm-text-secondary)] tabular-nums">
                  {nic.ip}/{nic.prefix_len}
                </span>
              </div>
            ))
          )}
        </div>
      </section>
    </div>
  );
}
