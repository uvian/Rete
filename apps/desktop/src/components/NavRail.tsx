import { useEffect, useRef, useState } from "react";
import {
  ArrowLeftRight,
  Lock,
  MessageSquare,
  Monitor,
  Moon,
  Settings,
  Sparkles,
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
    shortcut: string;
    icon: typeof MessageSquare;
    badge?: number;
  }> = [
    {
      id: "messages",
      label: "消息",
      shortcut: "Alt+1",
      icon: MessageSquare,
      badge: unreadTotal,
    },
    {
      id: "contacts",
      label: "通讯录",
      shortcut: "Alt+2",
      icon: Users,
    },
    {
      id: "transfers",
      label: "传输中心",
      shortcut: "Alt+3",
      icon: ArrowLeftRight,
      badge: activeTransferCount,
    },
  ];

  const secondaryItems: Array<{
    id: NavTab;
    label: string;
    shortcut: string;
    icon: typeof Sparkles;
  }> = [
    {
      id: "tools",
      label: "效率工具 (7A/7B)",
      shortcut: "Alt+4",
      icon: Sparkles,
    },
    {
      id: "settings",
      label: "设置 (6B)",
      shortcut: "Alt+5",
      icon: Settings,
    },
  ];

  const ThemeIcon =
    themeMode === "light" ? Sun : themeMode === "dark" ? Moon : Monitor;
  const themeLabel =
    themeMode === "light"
      ? "主题：精致浅色"
      : themeMode === "dark"
        ? "主题：沉稳深色"
        : "主题：跟随系统";

  return (
    <aside className="relative z-30 flex h-full w-16 shrink-0 flex-col items-center justify-between border-r border-slate-200 bg-slate-100/90 py-3 dark:border-slate-800 dark:bg-slate-900/95">
      {/* Top: Self Avatar & Presence Switcher */}
      <div className="flex flex-col items-center gap-4">
        <div className="relative" ref={popoverRef}>
          <Tooltip
            label={`${selfProfile.display_name} · ${PRESENCE_META[selfProfile.presence].label}`}
            side="right"
          >
            <button
              type="button"
              onClick={() => setProfileOpen((v) => !v)}
              className="inline-flex items-center justify-center rounded-xl p-0.5 transition hover:bg-slate-200/80 focus:outline-none focus:ring-2 focus:ring-indigo-500/40 dark:hover:bg-slate-800"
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
            <div className="absolute top-0 left-14 z-50 w-80 rounded-xl border border-slate-200 bg-white p-4 shadow-xl dark:border-slate-700 dark:bg-slate-900">
              <div className="mb-3 flex items-center gap-3">
                <Avatar
                  name={selfProfile.display_name}
                  size="md"
                  presence={selfProfile.presence}
                  online
                  showPresenceDot
                />
                <div className="min-w-0 flex-1">
                  <div className="truncate text-sm font-semibold text-slate-900 dark:text-slate-100">
                    {selfProfile.display_name}
                  </div>
                  <div className="truncate text-xs text-slate-500 dark:text-slate-400">
                    {selfProfile.device_name} · ID {selfProfile.user_id.slice(0, 8)}
                  </div>
                </div>
              </div>

              <div className="mb-3">
                <div className="mb-1.5 text-[11px] font-medium text-slate-500 dark:text-slate-400">
                  在线状态
                </div>
                <div className="grid grid-cols-4 gap-1.5">
                  {PRESENCE_OPTIONS.map((p) => {
                    const active = selfProfile.presence === p;
                    return (
                      <button
                        key={p}
                        type="button"
                        onClick={() => void onChangePresence(p)}
                        className={`inline-flex h-8 items-center justify-center gap-1.5 rounded-lg border text-xs font-medium transition ${
                          active
                            ? "border-indigo-500 bg-indigo-50 text-indigo-700 dark:border-indigo-400 dark:bg-indigo-500/20 dark:text-indigo-200"
                            : "border-slate-200 bg-slate-50 text-slate-700 hover:bg-slate-100 dark:border-slate-700 dark:bg-slate-800/70 dark:text-slate-300 dark:hover:bg-slate-800"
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

              <div className="space-y-2.5 border-t border-slate-100 pt-3 dark:border-slate-800">
                <div className="grid grid-cols-2 gap-2">
                  <label className="block">
                    <span className="mb-1 block text-[11px] font-medium text-slate-500 dark:text-slate-400">
                      姓名
                    </span>
                    <input
                      value={displayName}
                      onChange={(e) => setDisplayName(e.target.value)}
                      maxLength={32}
                      className="h-8 w-full rounded-lg border border-slate-200 bg-slate-50 px-2.5 text-xs text-slate-900 focus:border-indigo-500 focus:bg-white focus:outline-none dark:border-slate-700 dark:bg-slate-800 dark:text-slate-100"
                    />
                  </label>
                  <label className="block">
                    <span className="mb-1 block text-[11px] font-medium text-slate-500 dark:text-slate-400">
                      部门
                    </span>
                    <input
                      value={department}
                      onChange={(e) => setDepartment(e.target.value)}
                      placeholder="如：研发部"
                      maxLength={32}
                      className="h-8 w-full rounded-lg border border-slate-200 bg-slate-50 px-2.5 text-xs text-slate-900 focus:border-indigo-500 focus:bg-white focus:outline-none dark:border-slate-700 dark:bg-slate-800 dark:text-slate-100"
                    />
                  </label>
                </div>

                <label className="block">
                  <span className="mb-1 block text-[11px] font-medium text-slate-500 dark:text-slate-400">
                    个性签名（实时同步给局域网同事）
                  </span>
                  <input
                    value={statusText}
                    onChange={(e) => setStatusText(e.target.value)}
                    placeholder="如：评审会议中，急事请直接发文件"
                    maxLength={64}
                    className="h-8 w-full rounded-lg border border-slate-200 bg-slate-50 px-2.5 text-xs text-slate-900 focus:border-indigo-500 focus:bg-white focus:outline-none dark:border-slate-700 dark:bg-slate-800 dark:text-slate-100"
                  />
                </label>

                <label className="block">
                  <span className="mb-1 block text-[11px] font-medium text-slate-500 dark:text-slate-400">
                    离线提示语（关机后同事仍可见）
                  </span>
                  <input
                    value={offlineNotice}
                    onChange={(e) => setOfflineNotice(e.target.value)}
                    placeholder="如：外勤踏勘中，预计 17:30 返回"
                    maxLength={128}
                    className="h-8 w-full rounded-lg border border-slate-200 bg-slate-50 px-2.5 text-xs text-slate-900 focus:border-indigo-500 focus:bg-white focus:outline-none dark:border-slate-700 dark:bg-slate-800 dark:text-slate-100"
                  />
                </label>

                <div className="flex items-center justify-end gap-2 pt-1">
                  <button
                    type="button"
                    onClick={() => setProfileOpen(false)}
                    className="inline-flex h-8 items-center justify-center rounded-lg border border-slate-200 px-3 text-xs font-medium text-slate-600 transition hover:bg-slate-100 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800"
                  >
                    取消
                  </button>
                  <button
                    type="button"
                    disabled={saving}
                    onClick={() => void handleSaveProfile()}
                    className="inline-flex h-8 items-center justify-center rounded-lg bg-indigo-600 px-3 text-xs font-medium text-white transition hover:bg-indigo-700 disabled:opacity-50 dark:bg-indigo-500 dark:hover:bg-indigo-600"
                  >
                    {saving ? "保存中..." : "保存并同步"}
                  </button>
                </div>
              </div>
            </div>
          ) : null}
        </div>

        {/* Primary navigation group */}
        <nav className="flex flex-col items-center gap-1.5" aria-label="主导航">
          {navItems.map((item) => {
            const Icon = item.icon;
            const active = activeTab === item.id;
            return (
              <Tooltip
                key={item.id}
                label={item.label}
                shortcut={item.shortcut}
                side="right"
              >
                <button
                  type="button"
                  onClick={() => onSelectTab(item.id)}
                  className={`relative inline-flex h-10 w-10 items-center justify-center rounded-xl transition ${
                    active
                      ? "bg-indigo-600 text-white shadow-sm dark:bg-indigo-500"
                      : "text-slate-600 hover:bg-slate-200/80 hover:text-slate-900 dark:text-slate-400 dark:hover:bg-slate-800 dark:hover:text-slate-100"
                  }`}
                  aria-label={item.label}
                  aria-current={active ? "page" : undefined}
                >
                  <Icon size={20} strokeWidth={1.75} />
                  {item.badge && item.badge > 0 ? (
                    <span className="absolute -top-0.5 -right-0.5 inline-flex h-4 min-w-4 items-center justify-center rounded-full bg-rose-500 px-1 text-[10px] font-semibold text-white tabular-nums">
                      {item.badge > 99 ? "99+" : item.badge}
                    </span>
                  ) : null}
                </button>
              </Tooltip>
            );
          })}

          <div className="my-1 h-px w-7 bg-slate-200 dark:bg-slate-800" />

          {secondaryItems.map((item) => {
            const Icon = item.icon;
            const active = activeTab === item.id;
            return (
              <Tooltip
                key={item.id}
                label={item.label}
                shortcut={item.shortcut}
                side="right"
              >
                <button
                  type="button"
                  onClick={() => onSelectTab(item.id)}
                  className={`inline-flex h-10 w-10 items-center justify-center rounded-xl transition ${
                    active
                      ? "bg-indigo-600 text-white shadow-sm dark:bg-indigo-500"
                      : "text-slate-500 hover:bg-slate-200/80 hover:text-slate-900 dark:text-slate-400 dark:hover:bg-slate-800 dark:hover:text-slate-100"
                  }`}
                  aria-label={item.label}
                  aria-current={active ? "page" : undefined}
                >
                  <Icon size={20} strokeWidth={1.75} />
                </button>
              </Tooltip>
            );
          })}
        </nav>
      </div>

      {/* Bottom utility actions */}
      <div className="flex flex-col items-center gap-1.5">
        <Tooltip label={themeLabel} side="right">
          <button
            type="button"
            onClick={onCycleTheme}
            className="inline-flex h-9 w-9 items-center justify-center rounded-lg text-slate-600 transition hover:bg-slate-200/80 hover:text-slate-900 dark:text-slate-400 dark:hover:bg-slate-800 dark:hover:text-slate-100"
            aria-label={themeLabel}
          >
            <ThemeIcon size={18} strokeWidth={1.75} />
          </button>
        </Tooltip>

        <Tooltip label="隐私锁屏 (Session 6B 预留)" shortcut="Ctrl+Alt+Shift+L" side="right">
          <button
            type="button"
            onClick={onClickLockPlaceholder}
            className="inline-flex h-9 w-9 items-center justify-center rounded-lg text-slate-500 transition hover:bg-slate-200/80 hover:text-slate-900 dark:text-slate-400 dark:hover:bg-slate-800 dark:hover:text-slate-100"
            aria-label="隐私锁屏"
          >
            <Lock size={18} strokeWidth={1.75} />
          </button>
        </Tooltip>
      </div>
    </aside>
  );
}
