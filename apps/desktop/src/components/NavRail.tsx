import { useEffect, useRef, useState } from "react";
import {
  ArrowLeftRight,
  Camera,
  LayoutGrid,
  Lock,
  MessageSquare,
  Monitor,
  Moon,
  RotateCcw,
  Settings,
  Sun,
  Users,
} from "lucide-react";
import { PRESENCE_META } from "../lib/format";
import type {
  NavTab,
  NetworkStatusDto,
  SelfProfileDto,
  ThemeMode,
  UiPresence,
} from "../types/limes";
import type { AvatarPreviewTarget } from "./AvatarPreviewModal";
import { NetworkCapsule } from "./NetworkCapsule";
import { Avatar, PresenceBadge } from "./ui/Avatar";
import { AnchoredPopover } from "./ui/AnchoredPopover";
import { Tooltip } from "./ui/Tooltip";

interface NavRailProps {
  activeTab: NavTab;
  onSelectTab: (tab: NavTab) => void;
  selfProfile: SelfProfileDto;
  unreadTotal: number;
  activeTransferCount: number;
  hasUpdateAvailable?: boolean;
  networkStatus: NetworkStatusDto;
  onToggleRelay: (enabled: boolean) => Promise<void>;
  onRefreshDiscovery: () => Promise<void>;
  themeMode: ThemeMode;
  onCycleTheme: () => void;
  onChangePresence: (presence: UiPresence) => Promise<void>;
  onUpdateProfile: (payload: {
    displayName: string;
    department: string;
    statusText: string;
    offlineNotice: string;
  }) => Promise<boolean>;
  onOpenAvatarCrop: () => void;
  onPreviewAvatar?: (target: AvatarPreviewTarget) => void;
  onResetAvatar: () => Promise<void>;
  onClickLockPlaceholder: () => void;
}

const PRESENCE_OPTIONS: UiPresence[] = [
  "online",
  "busy",
  "away",
  "do_not_disturb",
  "invisible",
];

export function NavRail({
  activeTab,
  onSelectTab,
  selfProfile,
  unreadTotal,
  activeTransferCount,
  hasUpdateAvailable = false,
  networkStatus,
  onToggleRelay,
  onRefreshDiscovery,
  themeMode,
  onCycleTheme,
  onChangePresence,
  onUpdateProfile,
  onOpenAvatarCrop,
  onPreviewAvatar,
  onResetAvatar,
  onClickLockPlaceholder,
}: NavRailProps) {
  const [profileOpen, setProfileOpen] = useState(false);
  const [displayName, setDisplayName] = useState(selfProfile.display_name);
  const [department, setDepartment] = useState(selfProfile.department);
  const [statusText, setStatusText] = useState(selfProfile.status_text);
  const [offlineNotice, setOfflineNotice] = useState(selfProfile.offline_notice);
  const [saving, setSaving] = useState(false);
  const [presenceBusy, setPresenceBusy] = useState(false);
  const [resettingAvatar, setResettingAvatar] = useState(false);
  const [nameError, setNameError] = useState<string | null>(null);
  const avatarBtnRef = useRef<HTMLButtonElement>(null);
  const prevProfileOpenRef = useRef(profileOpen);

  useEffect(() => {
    const justOpened = profileOpen && !prevProfileOpenRef.current;
    prevProfileOpenRef.current = profileOpen;
    if (!profileOpen || justOpened) {
      setDisplayName(selfProfile.display_name);
      setDepartment(selfProfile.department);
      setStatusText(selfProfile.status_text);
      setOfflineNotice(selfProfile.offline_notice);
      setNameError(null);
    }
  }, [
    profileOpen,
    selfProfile.display_name,
    selfProfile.department,
    selfProfile.status_text,
    selfProfile.offline_notice,
  ]);

  const handleSaveProfile = async () => {
    if (saving) return;
    const trimmedName = displayName.trim();
    if (!trimmedName) {
      setNameError("姓名不能为空");
      return;
    }
    setNameError(null);
    setSaving(true);
    try {
      const ok = await onUpdateProfile({
        displayName: trimmedName,
        department: department.trim(),
        statusText: statusText.trim(),
        offlineNotice: offlineNotice.trim(),
      });
      if (ok) setProfileOpen(false);
    } finally {
      setSaving(false);
    }
  };

  const handlePresence = async (p: UiPresence) => {
    if (presenceBusy) return;
    setPresenceBusy(true);
    try {
      await onChangePresence(p);
    } finally {
      setPresenceBusy(false);
    }
  };

  const handleReset = async () => {
    if (resettingAvatar) return;
    setResettingAvatar(true);
    try {
      await onResetAvatar();
    } finally {
      setResettingAvatar(false);
    }
  };

  const primaryNavItems: Array<{
    id: NavTab;
    label: string;
    fullLabel: string;
    shortcut: string;
    icon: typeof MessageSquare;
    badge?: number;
  }> = [
    {
      id: "messages",
      label: "消息",
      fullLabel: "消息",
      shortcut: "Alt+1",
      icon: MessageSquare,
      badge: unreadTotal,
    },
    {
      id: "contacts",
      label: "通讯录",
      fullLabel: "通讯录",
      shortcut: "Alt+2",
      icon: Users,
    },
    {
      id: "transfers",
      label: "传输",
      fullLabel: "传输中心",
      shortcut: "Alt+3",
      icon: ArrowLeftRight,
      badge: activeTransferCount,
    },
    {
      id: "tools",
      label: "工作台",
      fullLabel: "办公工作台",
      shortcut: "Alt+4",
      icon: LayoutGrid,
    },
  ];

  const ThemeIcon =
    themeMode === "light" ? Sun : themeMode === "dark" ? Moon : Monitor;
  const themeLabel =
    themeMode === "light"
      ? "外观：浅色（点击切换）"
      : themeMode === "dark"
        ? "外观：深色（点击切换）"
        : "外观：跟随系统（点击切换）";

  return (
    <aside className="relative z-30 flex h-full w-16 shrink-0 flex-col items-center justify-between border-r border-[var(--lm-divider)] bg-[var(--lm-rail-bg)] pb-3 select-none">
      {/* Top: Draggable zone aligned to the 32px caption strip + 48px header band */}
      <div className="flex w-full flex-col items-center">
        <div
          data-tauri-drag-region
          className="h-8 w-full shrink-0"
        />
        <div
          data-tauri-drag-region
          className="relative flex h-12 w-full shrink-0 items-center justify-center"
        >
          <Tooltip
            label={`${selfProfile.display_name} · ${PRESENCE_META[selfProfile.presence].label}`}
            side="right"
            disabled={profileOpen}
          >
            <button
              ref={avatarBtnRef}
              type="button"
              onClick={() => setProfileOpen((v) => !v)}
              className="inline-flex h-10 w-10 items-center justify-center rounded-full transition hover:ring-2 hover:ring-[var(--lm-brand)]/25 focus:outline-none"
              aria-label="编辑在线状态与个人资料"
            >
              <Avatar
                name={selfProfile.display_name}
                avatarHash={selfProfile.avatar_hash}
                size="md"
                presence={selfProfile.presence}
                online
                showPresenceDot
              />
            </button>
          </Tooltip>

          <AnchoredPopover
            open={profileOpen}
            anchorRef={avatarBtnRef}
            onClose={() => {
              if (!saving) setProfileOpen(false);
            }}
            side="right"
            align="start"
            className="w-[336px] max-w-[calc(100vw-76px)] rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-4 shadow-xl"
          >
              <div className="mb-3 flex items-center gap-3">
                {selfProfile.avatar_hash && onPreviewAvatar ? (
                  <Tooltip label="查看高清头像" side="top">
                    <button
                      type="button"
                      onClick={() => {
                        setProfileOpen(false);
                        onPreviewAvatar({
                          avatarHash: selfProfile.avatar_hash!,
                          displayName: selfProfile.display_name,
                          subtitle: selfProfile.department || null,
                        });
                      }}
                      className="inline-flex shrink-0 cursor-pointer items-center justify-center rounded-full transition hover:ring-2 hover:ring-[var(--lm-brand)]/35 focus:outline-none"
                      aria-label="查看高清头像"
                    >
                      <Avatar
                        name={selfProfile.display_name}
                        avatarHash={selfProfile.avatar_hash}
                        size="lg"
                        presence={selfProfile.presence}
                        online
                        showPresenceDot
                      />
                    </button>
                  </Tooltip>
                ) : (
                  <button
                    type="button"
                    onClick={() => {
                      setProfileOpen(false);
                      onOpenAvatarCrop();
                    }}
                    title="点击更换头像"
                    className="group relative inline-flex shrink-0 items-center justify-center rounded-full focus:outline-none"
                  >
                    <Avatar
                      name={selfProfile.display_name}
                      avatarHash={selfProfile.avatar_hash}
                      size="lg"
                      presence={selfProfile.presence}
                      online
                      showPresenceDot
                    />
                    <span className="pointer-events-none absolute inset-0 flex items-center justify-center rounded-full bg-black/45 text-white opacity-0 transition group-hover:opacity-100">
                      <Camera size={15} strokeWidth={1.75} />
                    </span>
                  </button>
                )}
                <div className="min-w-0 flex-1">
                  <div className="truncate text-sm font-semibold text-[var(--lm-text-primary)]">
                    {selfProfile.display_name}
                  </div>
                  <div className="truncate text-xs text-[var(--lm-text-muted)]">
                    {selfProfile.device_name} · {selfProfile.user_id.slice(0, 8)}
                  </div>
                  <div className="mt-1.5 flex items-center gap-2">
                    <button
                      type="button"
                      onClick={() => {
                        setProfileOpen(false);
                        onOpenAvatarCrop();
                      }}
                      className="inline-flex h-6 items-center gap-1 rounded bg-[var(--lm-surface)] px-2 text-[11px] font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                    >
                      <Camera size={11} strokeWidth={1.75} />
                      更换头像
                    </button>
                    {selfProfile.avatar_hash ? (
                      <button
                        type="button"
                        disabled={resettingAvatar}
                        onClick={() => void handleReset()}
                        className="inline-flex h-6 items-center gap-1 rounded px-1.5 text-[11px] text-[var(--lm-text-muted)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] disabled:opacity-45"
                      >
                        <RotateCcw size={11} strokeWidth={1.75} />
                        {resettingAvatar ? "恢复中..." : "恢复默认"}
                      </button>
                    ) : null}
                  </div>
                </div>
              </div>

              <div className="mb-3">
                <div className="mb-1.5 text-[11px] font-medium text-[var(--lm-text-secondary)]">
                  个人状态
                </div>
                <div className="flex flex-wrap gap-1">
                  {PRESENCE_OPTIONS.map((p) => {
                    const active = selfProfile.presence === p;
                    return (
                      <button
                        key={p}
                        type="button"
                        disabled={presenceBusy}
                        onClick={() => void handlePresence(p)}
                        className={`inline-flex h-8 shrink-0 items-center justify-center gap-1 rounded-md border px-2 text-[11.5px] font-medium whitespace-nowrap transition disabled:opacity-50 ${
                          active
                            ? "border-[var(--lm-brand)] bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                            : "border-[var(--lm-border)] bg-transparent text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                        }`}
                      >
                        <PresenceBadge presence={p} size={10} />
                        {PRESENCE_META[p].label}
                      </button>
                    );
                  })}
                </div>
              </div>

              <div className="space-y-2.5 border-t border-[var(--lm-border-subtle)] pt-3">
                <div className="grid grid-cols-2 gap-2">
                  <label className="block">
                    <span className="mb-1 block text-[11px] text-[var(--lm-text-secondary)]">
                      姓名
                    </span>
                    <input
                      value={displayName}
                      onChange={(e) => {
                        setDisplayName(e.target.value);
                        if (nameError) setNameError(null);
                      }}
                      maxLength={32}
                      className="h-8 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-2.5 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
                    />
                    {nameError ? (
                      <span className="mt-1 block text-[10.5px] text-[#D83931] dark:text-[#FF827D]">
                        {nameError}
                      </span>
                    ) : null}
                  </label>
                  <label className="block">
                    <span className="mb-1 block text-[11px] text-[var(--lm-text-secondary)]">
                      部门
                    </span>
                    <input
                      value={department}
                      onChange={(e) => setDepartment(e.target.value)}
                      placeholder="如：研发部"
                      maxLength={32}
                      className="h-8 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-2.5 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
                    />
                  </label>
                </div>

                <label className="block">
                  <span className="mb-1 block text-[11px] text-[var(--lm-text-secondary)]">
                    工作签名
                  </span>
                  <input
                    value={statusText}
                    onChange={(e) => setStatusText(e.target.value)}
                    placeholder="例如：评审会议中，有事请留言"
                    maxLength={64}
                    className="h-8 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-2.5 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
                  />
                </label>

                <label className="block">
                  <span className="mb-1 block text-[11px] text-[var(--lm-text-secondary)]">
                    离线留言（离线后同事可见）
                  </span>
                  <input
                    value={offlineNotice}
                    onChange={(e) => setOfflineNotice(e.target.value)}
                    placeholder="例如：外勤踏勘中，预计 17:30 返回"
                    maxLength={128}
                    className="h-8 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-2.5 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
                  />
                </label>

                <div className="flex items-center justify-end gap-2 pt-1">
                  <button
                    type="button"
                    onClick={() => setProfileOpen(false)}
                    className="inline-flex h-8 items-center justify-center rounded-md border border-[var(--lm-border)] px-3 text-xs text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                  >
                    取消
                  </button>
                  <button
                    type="button"
                    disabled={saving}
                    onClick={() => void handleSaveProfile()}
                    className="inline-flex h-8 items-center justify-center rounded-md bg-[var(--lm-brand)] px-3 text-xs font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-50"
                  >
                    {saving ? "保存中..." : "保存"}
                  </button>
                </div>
              </div>
            </AnchoredPopover>
        </div>

        {/* Strict center-axis primary navigation rail */}
        <nav
          className="mt-2 flex w-full flex-col items-center gap-1.5"
          aria-label="主导航"
        >
          {primaryNavItems.map((item) => {
            const Icon = item.icon;
            const active = activeTab === item.id;
            return (
              <Tooltip
                key={item.id}
                label={item.fullLabel}
                shortcut={item.shortcut}
                side="right"
                className="w-full"
              >
                <button
                  type="button"
                  onClick={() => onSelectTab(item.id)}
                  className={`relative mx-auto flex h-11 w-12 shrink-0 flex-col items-center justify-center gap-0.5 rounded-lg text-center transition ${
                    active
                      ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                      : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  }`}
                  aria-label={item.fullLabel}
                  aria-current={active ? "page" : undefined}
                >
                  <Icon size={18} strokeWidth={1.75} className="shrink-0" />
                  <span className="whitespace-nowrap text-[10px] leading-3 font-medium">
                    {item.label}
                  </span>
                  {item.badge && item.badge > 0 ? (
                    <span className="absolute top-0.5 right-0.5 inline-flex h-4 min-w-4 items-center justify-center rounded-full bg-[#F54A45] px-1 text-[10px] leading-none font-medium text-white tabular-nums">
                      {item.badge > 99 ? "99+" : item.badge}
                    </span>
                  ) : null}
                </button>
              </Tooltip>
            );
          })}
        </nav>
      </div>

      {/* Bottom utility actions (Relay, Theme, Lock, Settings) */}
      <div className="flex w-full flex-col items-center gap-1.5">
        <div className="mb-1 h-px w-6 bg-[var(--lm-divider)]" />

        <NetworkCapsule
          variant="rail"
          status={networkStatus}
          onToggleRelay={onToggleRelay}
          onRefreshDiscovery={onRefreshDiscovery}
        />

        <Tooltip label={themeLabel} side="right" className="w-full">
          <button
            type="button"
            onClick={onCycleTheme}
            className="mx-auto inline-flex h-9 w-9 items-center justify-center rounded-lg text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
            aria-label={themeLabel}
          >
            <ThemeIcon size={18} strokeWidth={1.75} />
          </button>
        </Tooltip>

        <Tooltip
          label="安全锁屏"
          shortcut="Ctrl+Alt+Shift+L"
          side="right"
          className="w-full"
        >
          <button
            type="button"
            onClick={onClickLockPlaceholder}
            className="mx-auto inline-flex h-9 w-9 items-center justify-center rounded-lg text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
            aria-label="安全锁屏"
          >
            <Lock size={18} strokeWidth={1.75} />
          </button>
        </Tooltip>

        <Tooltip
          label={hasUpdateAvailable ? "设置（发现新版本）" : "设置"}
          shortcut="Alt+5"
          side="right"
          className="w-full"
        >
          <button
            type="button"
            onClick={() => onSelectTab("settings")}
            className={`relative mx-auto inline-flex h-9 w-9 items-center justify-center rounded-lg transition ${
              activeTab === "settings"
                ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
            }`}
            aria-label="设置"
            aria-current={activeTab === "settings" ? "page" : undefined}
          >
            <Settings size={18} strokeWidth={1.75} />
            {hasUpdateAvailable ? (
              <span
                aria-hidden="true"
                className="absolute top-1.5 right-1.5 h-2 w-2 rounded-full bg-[var(--lm-brand)] ring-2 ring-[var(--lm-rail-bg)]"
              />
            ) : null}
          </button>
        </Tooltip>
      </div>
    </aside>
  );
}
