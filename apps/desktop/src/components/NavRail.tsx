import { useEffect, useRef, useState } from "react";
import {
  ArrowLeftRight,
  LayoutGrid,
  Lock,
  MessageSquare,
  Monitor,
  Moon,
  Settings,
  Sun,
  Users,
} from "lucide-react";
import { PRESENCE_META } from "../lib/format";
import type {
  NavTab,
  SelfProfileDto,
  ThemeMode,
  UiPresence,
} from "../types/limes";
import { Avatar } from "./ui/Avatar";
import { Tooltip } from "./ui/Tooltip";

interface NavRailProps {
  activeTab: NavTab;
  onSelectTab: (tab: NavTab) => void;
  selfProfile: SelfProfileDto;
  unreadTotal: number;
  activeTransferCount: number;
  themeMode: ThemeMode;
  onCycleTheme: () => void;
  onChangePresence: (presence: UiPresence) => Promise<void>;
  onUpdateProfile: (payload: {
    displayName: string;
    department: string;
    statusText: string;
    offlineNotice: string;
  }) => Promise<void>;
  onClickLockPlaceholder: () => void;
}

const PRESENCE_OPTIONS: UiPresence[] = [
  "online",
  "busy",
  "away",
  "do_not_disturb",
];

export function NavRail({
  activeTab,
  onSelectTab,
  selfProfile,
  unreadTotal,
  activeTransferCount,
  themeMode,
  onCycleTheme,
  onChangePresence,
  onUpdateProfile,
  onClickLockPlaceholder,
}: NavRailProps) {
  const [profileOpen, setProfileOpen] = useState(false);
  const [displayName, setDisplayName] = useState(selfProfile.display_name);
  const [department, setDepartment] = useState(selfProfile.department);
  const [statusText, setStatusText] = useState(selfProfile.status_text);
  const [offlineNotice, setOfflineNotice] = useState(selfProfile.offline_notice);
  const [saving, setSaving] = useState(false);
  const popoverRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    setDisplayName(selfProfile.display_name);
    setDepartment(selfProfile.department);
    setStatusText(selfProfile.status_text);
    setOfflineNotice(selfProfile.offline_notice);
  }, [selfProfile]);

  useEffect(() => {
    if (!profileOpen) return;
    const handleOutside = (e: MouseEvent) => {
      if (popoverRef.current && !popoverRef.current.contains(e.target as Node)) {
        setProfileOpen(false);
      }
    };
    window.addEventListener("mousedown", handleOutside);
    return () => window.removeEventListener("mousedown", handleOutside);
  }, [profileOpen]);

  const handleSaveProfile = async () => {
    setSaving(true);
    try {
      await onUpdateProfile({
        displayName: displayName.trim() || selfProfile.display_name,
        department: department.trim(),
        statusText: statusText.trim(),
        offlineNotice: offlineNotice.trim(),
      });
      setProfileOpen(false);
    } finally {
      setSaving(false);
    }
  };

  const navItems: Array<{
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
      fullLabel: "效率工具 (Session 7)",
      shortcut: "Alt+4",
      icon: LayoutGrid,
    },
    {
      id: "settings",
      label: "设置",
      fullLabel: "系统设置 (Session 6B)",
      shortcut: "Alt+5",
      icon: Settings,
    },
  ];

  const ThemeIcon =
    themeMode === "light" ? Sun : themeMode === "dark" ? Moon : Monitor;
  const themeLabel =
    themeMode === "light"
      ? "当前：浅色外观（点击切换）"
      : themeMode === "dark"
        ? "当前：深色外观（点击切换）"
        : "当前：跟随系统（点击切换）";

  return (
    <aside className="relative z-30 flex h-full w-16 shrink-0 flex-col items-center justify-between border-r border-[var(--lm-border)] bg-[var(--lm-rail-bg)] py-3 select-none">
      {/* Top: Self Avatar & Presence Switcher */}
      <div className="flex w-full flex-col items-center gap-3">
        <div className="relative" ref={popoverRef}>
          <Tooltip
            label={`${selfProfile.display_name} · ${PRESENCE_META[selfProfile.presence].label}`}
            side="right"
          >
            <button
              type="button"
              onClick={() => setProfileOpen((v) => !v)}
              className="inline-flex items-center justify-center rounded-full p-0.5 transition hover:ring-2 hover:ring-[#3370FF]/25 focus:outline-none"
              aria-label="编辑在线状态与个人资料"
            >
              <Avatar
                name={selfProfile.display_name}
                size="md"
                presence={selfProfile.presence}
                online
                showPresenceDot
              />
            </button>
          </Tooltip>

          {profileOpen ? (
            <div className="absolute top-0 left-14 z-50 w-80 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-4 shadow-xl">
              <div className="mb-3 flex items-center gap-3">
                <Avatar
                  name={selfProfile.display_name}
                  size="md"
                  presence={selfProfile.presence}
                  online
                  showPresenceDot
                />
                <div className="min-w-0 flex-1">
                  <div className="truncate text-sm font-semibold text-[var(--lm-text-primary)]">
                    {selfProfile.display_name}
                  </div>
                  <div className="truncate text-xs text-[var(--lm-text-muted)]">
                    {selfProfile.device_name} · {selfProfile.user_id.slice(0, 8)}
                  </div>
                </div>
              </div>

              <div className="mb-3">
                <div className="mb-1.5 text-[11px] font-medium text-[var(--lm-text-secondary)]">
                  个人状态
                </div>
                <div className="grid grid-cols-4 gap-1.5">
                  {PRESENCE_OPTIONS.map((p) => {
                    const active = selfProfile.presence === p;
                    return (
                      <button
                        key={p}
                        type="button"
                        onClick={() => void onChangePresence(p)}
                        className={`inline-flex h-8 items-center justify-center gap-1.5 rounded-md border text-xs font-medium transition ${
                          active
                            ? "border-[#3370FF] bg-[var(--lm-brand-soft)] text-[var(--lm-brand)]"
                            : "border-[var(--lm-border)] bg-transparent text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                        }`}
                      >
                        <span
                          className={`h-2 w-2 rounded-full ${PRESENCE_META[p].dotClass}`}
                        />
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
                      onChange={(e) => setDisplayName(e.target.value)}
                      maxLength={32}
                      className="h-8 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-2.5 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
                    />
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
                    离线留言（关机后同事可见）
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
                    className="inline-flex h-8 items-center justify-center rounded-md bg-[var(--lm-brand)] px-3 text-xs font-medium text-white hover:bg-[var(--lm-brand-hover)] disabled:opacity-50"
                  >
                    {saving ? "保存中..." : "保存"}
                  </button>
                </div>
              </div>
            </div>
          ) : null}
        </div>

        {/* Feishu / DingTalk vertical rail: crisp icon + micro label */}
        <nav className="flex w-full flex-col items-center gap-1 px-1.5" aria-label="主导航">
          {navItems.map((item, idx) => {
            const Icon = item.icon;
            const active = activeTab === item.id;
            return (
              <div key={item.id} className="flex w-full flex-col items-center">
                {idx === 3 ? (
                  <div className="mx-auto my-1.5 h-px w-7 bg-[var(--lm-border)]" />
                ) : null}
                <Tooltip
                  label={item.fullLabel}
                  shortcut={item.shortcut}
                  side="right"
                >
                  <button
                    type="button"
                    onClick={() => onSelectTab(item.id)}
                    className={`relative flex w-12 flex-col items-center justify-center gap-0.5 rounded-lg py-1.5 transition ${
                      active
                        ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand)]"
                        : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                    }`}
                    aria-label={item.fullLabel}
                    aria-current={active ? "page" : undefined}
                  >
                    <Icon size={18} strokeWidth={1.75} />
                    <span className="text-[10px] leading-3.5 font-medium">
                      {item.label}
                    </span>
                    {item.badge && item.badge > 0 ? (
                      <span className="absolute top-0.5 right-1 inline-flex h-4 min-w-4 items-center justify-center rounded-full bg-[#F54A45] px-1 text-[10px] font-medium text-white tabular-nums">
                        {item.badge > 99 ? "99+" : item.badge}
                      </span>
                    ) : null}
                  </button>
                </Tooltip>
              </div>
            );
          })}
        </nav>
      </div>

      {/* Bottom utility actions */}
      <div className="flex flex-col items-center gap-1">
        <Tooltip label={themeLabel} side="right">
          <button
            type="button"
            onClick={onCycleTheme}
            className="inline-flex h-8 w-8 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
            aria-label={themeLabel}
          >
            <ThemeIcon size={17} strokeWidth={1.75} />
          </button>
        </Tooltip>

        <Tooltip label="隐私锁屏 (Session 6B)" shortcut="Ctrl+Alt+Shift+L" side="right">
          <button
            type="button"
            onClick={onClickLockPlaceholder}
            className="inline-flex h-8 w-8 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
            aria-label="隐私锁屏"
          >
            <Lock size={17} strokeWidth={1.75} />
          </button>
        </Tooltip>
      </div>
    </aside>
  );
}
