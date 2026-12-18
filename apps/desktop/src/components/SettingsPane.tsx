import { useEffect, useState } from "react";
import {
  Bell,
  Info,
  Keyboard,
  Monitor,
  Moon,
  Network,
  RefreshCw,
  ShieldCheck,
  SlidersHorizontal,
  Sun,
  User,
} from "lucide-react";
import { formatSpeed } from "../lib/format";
import type {
  AppLockStatusDto,
  NetworkStatusDto,
  SelfProfileDto,
  ThemeMode,
} from "../types/limes";
import { NetworkCapsule } from "./NetworkCapsule";
import { Avatar } from "./ui/Avatar";

export type SettingsCategory =
  | "account"
  | "general"
  | "network"
  | "notifications"
  | "shortcuts"
  | "about";

interface LocalPrefs {
  autoAcceptFiles: boolean;
  autoAcceptLimitMb: number;
  desktopNotify: boolean;
  notifySound: boolean;
  hidePreview: boolean;
  allowNudge: boolean;
}

const PREFS_STORAGE_KEY = "limes.desktop.ui_prefs";

function loadLocalPrefs(): LocalPrefs {
  const defaults: LocalPrefs = {
    autoAcceptFiles: true,
    autoAcceptLimitMb: 100,
    desktopNotify: true,
    notifySound: true,
    hidePreview: false,
    allowNudge: true,
  };
  try {
    const raw = localStorage.getItem(PREFS_STORAGE_KEY);
    if (!raw) return defaults;
    const parsed = JSON.parse(raw) as Partial<LocalPrefs>;
    return {
      autoAcceptFiles: parsed.autoAcceptFiles ?? defaults.autoAcceptFiles,
      autoAcceptLimitMb:
        typeof parsed.autoAcceptLimitMb === "number" &&
        parsed.autoAcceptLimitMb >= 1 &&
        parsed.autoAcceptLimitMb <= 4096
          ? Math.round(parsed.autoAcceptLimitMb)
          : defaults.autoAcceptLimitMb,
      desktopNotify: parsed.desktopNotify ?? defaults.desktopNotify,
      notifySound: parsed.notifySound ?? defaults.notifySound,
      hidePreview: parsed.hidePreview ?? defaults.hidePreview,
      allowNudge: parsed.allowNudge ?? defaults.allowNudge,
    };
  } catch {
    return defaults;
  }
}

interface SettingsPaneProps {
  isCompact: boolean;
  selfProfile: SelfProfileDto;
  appLock: AppLockStatusDto;
  themeMode: ThemeMode;
  sendMode: "enter" | "ctrl_enter";
  networkStatus: NetworkStatusDto;
  onSelectTheme: (mode: ThemeMode) => void;
  onChangeSendMode: (mode: "enter" | "ctrl_enter") => void;
  onUpdateProfile: (payload: {
    displayName: string;
    department: string;
    statusText: string;
    offlineNotice: string;
  }) => Promise<void>;
  onToggleRelay: (enabled: boolean) => Promise<void>;
  onRefreshDiscovery: () => Promise<void>;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

const CATEGORIES: Array<{
  id: SettingsCategory;
  label: string;
  shortLabel: string;
  icon: typeof User;
}> = [
  { id: "account", label: "账号与存储", shortLabel: "账号存储", icon: User },
  { id: "general", label: "通用", shortLabel: "通用", icon: SlidersHorizontal },
  { id: "network", label: "网络与中继", shortLabel: "网络", icon: Network },
  { id: "notifications", label: "通知", shortLabel: "通知", icon: Bell },
  { id: "shortcuts", label: "快捷键", shortLabel: "快捷键", icon: Keyboard },
  { id: "about", label: "关于 Limes", shortLabel: "关于", icon: Info },
];

function Switch({
  checked,
  disabled,
  onChange,
  ariaLabel,
}: {
  checked: boolean;
  disabled?: boolean;
  onChange: (next: boolean) => void;
  ariaLabel: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={ariaLabel}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={`relative inline-flex h-5 w-9 shrink-0 items-center rounded-full transition-colors focus:outline-none disabled:opacity-45 ${
        checked
          ? "bg-[var(--lm-brand)]"
          : "bg-[#D0D3D9] dark:bg-[#3F434C]"
      }`}
    >
      <span
        className={`inline-block h-4 w-4 rounded-full bg-white shadow-xs transition-transform ${
          checked ? "translate-x-[18px]" : "translate-x-[2px]"
        }`}
      />
    </button>
  );
}

export function SettingsPane({
  isCompact,
  selfProfile,
  appLock,
  themeMode,
  sendMode,
  networkStatus,
  onSelectTheme,
  onChangeSendMode,
  onUpdateProfile,
  onToggleRelay,
  onRefreshDiscovery,
  onNotify,
}: SettingsPaneProps) {
  const [category, setCategory] = useState<SettingsCategory>("account");
  const [prefs, setPrefs] = useState<LocalPrefs>(loadLocalPrefs);
  const [editingProfile, setEditingProfile] = useState(false);
  const [displayName, setDisplayName] = useState(selfProfile.display_name);
  const [department, setDepartment] = useState(selfProfile.department);
  const [statusText, setStatusText] = useState(selfProfile.status_text);
  const [offlineNotice, setOfflineNotice] = useState(selfProfile.offline_notice);
  const [savingProfile, setSavingProfile] = useState(false);
  const [networkBusy, setNetworkBusy] = useState(false);

  useEffect(() => {
    setDisplayName(selfProfile.display_name);
    setDepartment(selfProfile.department);
    setStatusText(selfProfile.status_text);
    setOfflineNotice(selfProfile.offline_notice);
  }, [selfProfile]);

  const updatePref = <K extends keyof LocalPrefs>(
    key: K,
    value: LocalPrefs[K],
  ) => {
    setPrefs((prev) => {
      const next = { ...prev, [key]: value };
      try {
        localStorage.setItem(PREFS_STORAGE_KEY, JSON.stringify(next));
      } catch {
        // Ignore storage error
      }
      return next;
    });
  };

  const handleSaveProfile = async () => {
    setSavingProfile(true);
    try {
      await onUpdateProfile({
        displayName: displayName.trim() || selfProfile.display_name,
        department: department.trim(),
        statusText: statusText.trim(),
        offlineNotice: offlineNotice.trim(),
      });
      setEditingProfile(false);
    } finally {
      setSavingProfile(false);
    }
  };

  const handleToggleRelay = async (next: boolean) => {
    setNetworkBusy(true);
    try {
      await onToggleRelay(next);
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

  const actionButtonClass =
    "inline-flex h-8 shrink-0 items-center justify-center rounded-md bg-[var(--lm-surface)] px-3.5 text-xs font-medium text-[var(--lm-text-primary)] transition hover:bg-[var(--lm-hover)] disabled:opacity-45";

  const renderContent = () => {
    switch (category) {
      case "account":
        return (
          <div className="space-y-8">
            {/* Section 1: 账号 */}
            <section>
              <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
                账号
              </h2>
              <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
                <div className="py-4">
                  <div className="flex flex-wrap items-center justify-between gap-3">
                    <div className="flex min-w-0 items-center gap-3">
                      <Avatar
                        name={selfProfile.display_name}
                        size="md"
                        presence={selfProfile.presence}
                        online
                        showPresenceDot
                      />
                      <div className="min-w-0">
                        <div className="flex items-center gap-2">
                          <span className="truncate text-sm font-medium text-[var(--lm-text-primary)]">
                            {selfProfile.display_name}
                          </span>
                          {selfProfile.department ? (
                            <span className="truncate rounded bg-[var(--lm-surface)] px-1.5 py-0.5 text-[11px] text-[var(--lm-text-secondary)]">
                              {selfProfile.department}
                            </span>
                          ) : null}
                        </div>
                        <div className="mt-0.5 truncate text-xs text-[var(--lm-text-muted)]">
                          {selfProfile.device_name} ·{" "}
                          {selfProfile.has_master_user_key
                            ? "主控桌面端"
                            : "附属设备"}
                        </div>
                      </div>
                    </div>

                    <button
                      type="button"
                      onClick={() => setEditingProfile((v) => !v)}
                      className={actionButtonClass}
                    >
                      {editingProfile ? "收起" : "编辑资料"}
                    </button>
                  </div>

                  {editingProfile ? (
                    <div className="mt-4 space-y-3 rounded-lg bg-[var(--lm-canvas-subtle)] p-4">
                      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                        <label className="block">
                          <span className="mb-1 block text-xs text-[var(--lm-text-secondary)]">
                            姓名
                          </span>
                          <input
                            value={displayName}
                            onChange={(e) => setDisplayName(e.target.value)}
                            maxLength={32}
                            className="h-8 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-2.5 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
                          />
                        </label>
                        <label className="block">
                          <span className="mb-1 block text-xs text-[var(--lm-text-secondary)]">
                            部门
                          </span>
                          <input
                            value={department}
                            onChange={(e) => setDepartment(e.target.value)}
                            placeholder="如：结构设计一组"
                            maxLength={32}
                            className="h-8 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-2.5 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
                          />
                        </label>
                      </div>
                      <label className="block">
                        <span className="mb-1 block text-xs text-[var(--lm-text-secondary)]">
                          工作签名
                        </span>
                        <input
                          value={statusText}
                          onChange={(e) => setStatusText(e.target.value)}
                          placeholder="例如：评审会议中，有事请留言"
                          maxLength={64}
                          className="h-8 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-2.5 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
                        />
                      </label>
                      <label className="block">
                        <span className="mb-1 block text-xs text-[var(--lm-text-secondary)]">
                          离线留言（离线后同事可见）
                        </span>
                        <input
                          value={offlineNotice}
                          onChange={(e) => setOfflineNotice(e.target.value)}
                          placeholder="例如：外勤踏勘中，预计 17:30 返回"
                          maxLength={128}
                          className="h-8 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-2.5 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
                        />
                      </label>
                      <div className="flex justify-end gap-2 pt-1">
                        <button
                          type="button"
                          onClick={() => setEditingProfile(false)}
                          className={actionButtonClass}
                        >
                          取消
                        </button>
                        <button
                          type="button"
                          disabled={savingProfile}
                          onClick={() => void handleSaveProfile()}
                          className="inline-flex h-8 items-center justify-center rounded-md bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-white transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
                        >
                          {savingProfile ? "保存中..." : "保存更改"}
                        </button>
                      </div>
                    </div>
                  ) : null}
                </div>

                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      我的设备与扫码配对
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      绑定本人电脑或手机设备，局域网内自动同步聊天与文件
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={() => onNotify("多设备扫码绑定与管理功能即将开放")}
                    className={actionButtonClass}
                  >
                    管理
                  </button>
                </div>

                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      应用安全锁屏
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      {appLock.enabled
                        ? "已开启访问密码保护，离开工位可快速锁屏"
                        : "设置本地访问密码与闲置自动锁屏，保护工作隐私"}
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={() => onNotify("本地安全锁屏与恢复码设置即将开放")}
                    className={actionButtonClass}
                  >
                    {appLock.enabled ? "管理密码" : "设置"}
                  </button>
                </div>
              </div>
            </section>

            {/* Section 2: 存储 */}
            <section>
              <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
                存储
              </h2>
              <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      存储空间与记录备份
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      查看本地占用、清理临时缓存或导出加密聊天记录快照
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={() => onNotify("存储空间清理与加密备份功能即将开放")}
                    className={actionButtonClass}
                  >
                    管理
                  </button>
                </div>

                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      存储位置
                    </div>
                    <p className="mt-0.5 truncate font-mono text-xs text-[var(--lm-text-muted)] select-all">
                      {selfProfile.data_dir}
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={() => onNotify("数据目录迁移与接收路径修改即将开放")}
                    className={actionButtonClass}
                  >
                    更改
                  </button>
                </div>

                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="flex flex-wrap items-center gap-1.5 text-[13.5px] text-[var(--lm-text-primary)]">
                      <span>自动接收小于</span>
                      <input
                        type="number"
                        min={1}
                        max={4096}
                        value={prefs.autoAcceptLimitMb}
                        disabled={!prefs.autoAcceptFiles}
                        onChange={(e) => {
                          const v = Number(e.target.value);
                          if (Number.isFinite(v) && v >= 1 && v <= 4096) {
                            updatePref("autoAcceptLimitMb", Math.round(v));
                          }
                        }}
                        aria-label="自动接收文件大小阈值（MB）"
                        className="h-7 w-14 [appearance:textfield] rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-1.5 text-center text-xs font-medium text-[var(--lm-text-primary)] tabular-nums focus:border-[var(--lm-brand)] focus:outline-none disabled:opacity-50 [&::-webkit-inner-spin-button]:appearance-none [&::-webkit-outer-spin-button]:appearance-none"
                      />
                      <span>MB 的文件</span>
                    </div>
                    <p className="mt-1 text-xs text-[var(--lm-text-muted)]">
                      超过阈值的大文件将先询问确认接收或另存为
                    </p>
                  </div>
                  <Switch
                    checked={prefs.autoAcceptFiles}
                    onChange={(next) => updatePref("autoAcceptFiles", next)}
                    ariaLabel="自动接收小文件开关"
                  />
                </div>
              </div>
            </section>
          </div>
        );

      case "general":
        return (
          <div className="space-y-8">
            <section>
              <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
                外观与输入
              </h2>
              <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
                <div className="flex flex-wrap items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      外观主题
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      切换界面浅色、深色或跟随系统外观
                    </p>
                  </div>
                  <div className="inline-flex shrink-0 items-center gap-1 rounded-lg bg-[var(--lm-surface)] p-1">
                    {(
                      [
                        { id: "light", label: "浅色", icon: Sun },
                        { id: "dark", label: "深色", icon: Moon },
                        { id: "system", label: "跟随系统", icon: Monitor },
                      ] as const
                    ).map((opt) => {
                      const Icon = opt.icon;
                      const active = themeMode === opt.id;
                      return (
                        <button
                          key={opt.id}
                          type="button"
                          onClick={() => onSelectTheme(opt.id)}
                          className={`inline-flex h-7 items-center gap-1.5 rounded-md px-2.5 text-xs font-medium transition ${
                            active
                              ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-brand)] shadow-2xs"
                              : "text-[var(--lm-text-secondary)] hover:text-[var(--lm-text-primary)]"
                          }`}
                        >
                          <Icon size={13} strokeWidth={1.75} />
                          {opt.label}
                        </button>
                      );
                    })}
                  </div>
                </div>

                <div className="flex flex-wrap items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      发送消息快捷键
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      {sendMode === "enter"
                        ? "按 Enter 发送消息，Shift+Enter 换行"
                        : "按 Ctrl+Enter 发送消息，Enter 换行"}
                    </p>
                  </div>
                  <div className="inline-flex shrink-0 items-center gap-1 rounded-lg bg-[var(--lm-surface)] p-1">
                    {(
                      [
                        { id: "enter", label: "Enter" },
                        { id: "ctrl_enter", label: "Ctrl+Enter" },
                      ] as const
                    ).map((opt) => {
                      const active = sendMode === opt.id;
                      return (
                        <button
                          key={opt.id}
                          type="button"
                          onClick={() => onChangeSendMode(opt.id)}
                          className={`inline-flex h-7 items-center rounded-md px-3 text-xs font-medium transition ${
                            active
                              ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-brand)] shadow-2xs"
                              : "text-[var(--lm-text-secondary)] hover:text-[var(--lm-text-primary)]"
                          }`}
                        >
                          {opt.label}
                        </button>
                      );
                    })}
                  </div>
                </div>
              </div>
            </section>

            <section>
              <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
                系统
              </h2>
              <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      关闭主窗口时
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      释放界面内存并保持核心引擎在托盘后台收发与中继
                    </p>
                  </div>
                  <span className="shrink-0 rounded-md bg-[var(--lm-surface)] px-2.5 py-1 text-xs text-[var(--lm-text-secondary)]">
                    最小化到托盘
                  </span>
                </div>

                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      开机自动启动
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      登录系统时自动在托盘静默运行
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={() => onNotify("开机自启动设置即将开放")}
                    className={actionButtonClass}
                  >
                    即将开放
                  </button>
                </div>
              </div>
            </section>
          </div>
        );

      case "network":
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
                      <span>跨网段加密中继</span>
                      <span
                        className={`rounded px-1.5 py-0.5 text-[10px] font-medium ${
                          networkStatus.is_bridge
                            ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand)]"
                            : "bg-[var(--lm-surface)] text-[var(--lm-text-secondary)]"
                        }`}
                      >
                        {networkStatus.is_bridge ? "双网卡桥接" : "单网段"}
                      </span>
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      为不同网段同事提供纯内存端到端加密转发，全程不写入本机磁盘
                    </p>
                  </div>
                  <Switch
                    checked={networkStatus.relay_enabled}
                    disabled={networkBusy}
                    onChange={(next) => void handleToggleRelay(next)}
                    ariaLabel="跨网段加密中继开关"
                  />
                </div>

                <div className="flex flex-wrap items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      局域网节点状态
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)] tabular-nums">
                      在线 {networkStatus.online_peer_count} 人 · 活跃转发流{" "}
                      {networkStatus.relay_active_streams}/
                      {networkStatus.relay_max_streams} · 实时带宽{" "}
                      {formatSpeed(networkStatus.relay_bytes_per_sec)}
                    </p>
                  </div>
                  <button
                    type="button"
                    disabled={networkBusy}
                    onClick={() => void handleRefreshNet()}
                    className={`${actionButtonClass} gap-1.5`}
                  >
                    <RefreshCw size={13} strokeWidth={1.75} />
                    重新扫描
                  </button>
                </div>

                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      团队暗号隔离
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      配置后仅与输入相同暗号的局域网设备互相发现
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={() => onNotify("团队暗号隔离配置即将开放")}
                    className={actionButtonClass}
                  >
                    默认局域网
                  </button>
                </div>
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

      case "notifications":
        return (
          <div className="space-y-8">
            <section>
              <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
                消息提醒
              </h2>
              <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      桌面消息通知
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      收到新消息或大文件传输请求时弹出桌面通知
                    </p>
                  </div>
                  <Switch
                    checked={prefs.desktopNotify}
                    onChange={(next) => updatePref("desktopNotify", next)}
                    ariaLabel="桌面消息通知"
                  />
                </div>

                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      新消息提示音
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      未开启免打扰的会话收到消息时播放提示音
                    </p>
                  </div>
                  <Switch
                    checked={prefs.notifySound}
                    onChange={(next) => updatePref("notifySound", next)}
                    ariaLabel="新消息提示音"
                  />
                </div>

                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      隐藏通知消息正文
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      弹窗仅提示有新消息，避免旁人窥视聊天内容
                    </p>
                  </div>
                  <Switch
                    checked={prefs.hidePreview}
                    onChange={(next) => updatePref("hidePreview", next)}
                    ariaLabel="隐藏通知消息正文"
                  />
                </div>
              </div>
            </section>

            <section>
              <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
                提醒与自动回复
              </h2>
              <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      接收紧急震动提醒
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      允许同事在紧急事项时发送置顶提醒
                    </p>
                  </div>
                  <Switch
                    checked={prefs.allowNudge}
                    onChange={(next) => updatePref("allowNudge", next)}
                    ariaLabel="接收紧急震动提醒"
                  />
                </div>

                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      离开自动回复
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      处于「离开」或「忙碌」状态时，自动向来信同事回复说明
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={() => onNotify("离开自动回复文案配置即将开放")}
                    className={actionButtonClass}
                  >
                    设置
                  </button>
                </div>
              </div>
            </section>
          </div>
        );

      case "shortcuts": {
        const rows = [
          { label: "快速搜索与跳转会话", keys: "Ctrl + K" },
          { label: "选择并发送文件", keys: "Ctrl + O" },
          { label: "切换到消息", keys: "Alt + 1" },
          { label: "切换到通讯录", keys: "Alt + 2" },
          { label: "切换到传输中心", keys: "Alt + 3" },
          { label: "切换到工作台", keys: "Alt + 4" },
          { label: "打开设置", keys: "Alt + 5" },
          { label: "屏幕截图", keys: "Ctrl + Alt + A", upcoming: true },
          {
            label: "快速锁屏",
            keys: "Ctrl + Alt + Shift + L",
            upcoming: true,
          },
        ];

        return (
          <section>
            <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
              键盘快捷键
            </h2>
            <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
              {rows.map((row) => (
                <div
                  key={row.label}
                  className="flex items-center justify-between gap-4 py-3.5"
                >
                  <div className="flex items-center gap-2 text-[13.5px] text-[var(--lm-text-primary)]">
                    <span>{row.label}</span>
                    {row.upcoming ? (
                      <span className="rounded bg-[var(--lm-surface)] px-1.5 py-0.5 text-[10px] text-[var(--lm-text-muted)]">
                        即将支持
                      </span>
                    ) : null}
                  </div>
                  <kbd className="shrink-0 rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-2.5 py-1 font-mono text-[11px] text-[var(--lm-text-secondary)]">
                    {row.keys}
                  </kbd>
                </div>
              ))}
            </div>
          </section>
        );
      }

      case "about":
        return (
          <div className="space-y-8">
            <section className="flex items-center gap-4 border-b border-[var(--lm-border-subtle)] pb-6">
              <div className="inline-flex h-12 w-12 shrink-0 items-center justify-center rounded-xl bg-[var(--lm-brand)] text-lg font-semibold text-white">
                L
              </div>
              <div className="min-w-0">
                <h2 className="text-base font-semibold text-[var(--lm-text-primary)]">
                  Limes
                </h2>
                <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                  局域网办公即时通讯与文件传输 · 版本 0.1.0
                </p>
              </div>
            </section>

            <section>
              <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
                运行信息
              </h2>
              <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)] text-[13px]">
                <div className="flex items-center justify-between gap-4 py-3.5">
                  <span className="text-[var(--lm-text-secondary)]">
                    网络模式
                  </span>
                  <span className="text-right text-[var(--lm-text-primary)]">
                    纯局域网离线运行（零云端依赖）
                  </span>
                </div>
                <div className="flex items-center justify-between gap-4 py-3.5">
                  <span className="text-[var(--lm-text-secondary)]">
                    安全保护
                  </span>
                  <span className="inline-flex items-center gap-1.5 text-right text-[var(--lm-text-primary)]">
                    <ShieldCheck
                      size={14}
                      strokeWidth={1.75}
                      className="text-[#2EA121]"
                    />
                    端到端加密 · 中继零落盘
                  </span>
                </div>
                <div className="flex items-center justify-between gap-4 py-3.5">
                  <span className="text-[var(--lm-text-secondary)]">
                    本机设备
                  </span>
                  <span className="truncate text-right text-[var(--lm-text-primary)]">
                    {selfProfile.device_name}
                  </span>
                </div>
                <div className="flex items-center justify-between gap-4 py-3.5">
                  <span className="text-[var(--lm-text-secondary)]">
                    服务端口
                  </span>
                  <span className="font-mono text-xs text-[var(--lm-text-primary)]">
                    {networkStatus.quic_addr}
                  </span>
                </div>
              </div>
            </section>
          </div>
        );
    }
  };

  if (isCompact) {
    return (
      <div className="flex h-full min-w-0 flex-1 flex-col overflow-hidden bg-[var(--lm-canvas-bg)]">
        <header className="shrink-0 border-b border-[var(--lm-border)] bg-[var(--lm-sidebar-bg)]">
          <div className="flex h-12 items-center px-4">
            <h1 className="text-sm font-semibold text-[var(--lm-text-primary)]">
              设置
            </h1>
          </div>
          <div className="no-scrollbar flex items-center gap-1 overflow-x-auto px-3 pb-2.5">
            {CATEGORIES.map((item) => {
              const active = category === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => setCategory(item.id)}
                  className={`inline-flex h-7 shrink-0 items-center rounded-md px-2.5 text-xs font-medium whitespace-nowrap transition ${
                    active
                      ? "bg-[var(--lm-brand)] text-white"
                      : "bg-[var(--lm-surface)] text-[var(--lm-text-secondary)] hover:text-[var(--lm-text-primary)]"
                  }`}
                >
                  {item.shortLabel}
                </button>
              );
            })}
          </div>
        </header>

        <main className="flex-1 overflow-y-auto px-4 py-5">
          {renderContent()}
        </main>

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
      {/* WeChat-style clean left category menu */}
      <aside className="flex h-full w-60 shrink-0 flex-col border-r border-[var(--lm-border)] bg-[var(--lm-sidebar-bg)]">
        <div className="flex h-13 shrink-0 items-center border-b border-[var(--lm-border-subtle)] px-5">
          <h1 className="text-sm font-semibold text-[var(--lm-text-primary)]">
            设置
          </h1>
        </div>

        <nav
          className="flex-1 space-y-0.5 py-2"
          aria-label="设置分类"
        >
          {CATEGORIES.map((item) => {
            const Icon = item.icon;
            const active = category === item.id;
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => setCategory(item.id)}
                className={`flex h-10 w-full items-center gap-3 px-5 text-left text-[13px] font-medium transition ${
                  active
                    ? "bg-[var(--lm-brand)] text-white"
                    : "text-[var(--lm-text-primary)] hover:bg-[var(--lm-surface)]"
                }`}
              >
                <Icon
                  size={16}
                  strokeWidth={1.75}
                  className={
                    active ? "text-white" : "text-[var(--lm-text-secondary)]"
                  }
                />
                <span className="truncate">{item.label}</span>
              </button>
            );
          })}
        </nav>

        <NetworkCapsule
          status={networkStatus}
          onToggleRelay={onToggleRelay}
          onRefreshDiscovery={onRefreshDiscovery}
        />
      </aside>

      {/* Clean white WeChat-style settings detail area */}
      <main className="min-w-0 flex-1 overflow-y-auto bg-[var(--lm-canvas-bg)] px-8 py-7">
        <div className="mx-auto max-w-xl">{renderContent()}</div>
      </main>
    </div>
  );
}
