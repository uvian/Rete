import { useEffect, useState } from "react";
import { Camera } from "lucide-react";
import type {
  AppLockStatusDto,
  AppSettingsDto,
  SelfProfileDto,
} from "../../types/limes";
import type { AvatarPreviewTarget } from "../AvatarPreviewModal";
import { Avatar } from "../ui/Avatar";
import { Tooltip } from "../ui/Tooltip";
import { ACTION_BUTTON_CLASS } from "./settingsShared";

interface ProfileSettingsSectionProps {
  selfProfile: SelfProfileDto;
  appLock: AppLockStatusDto;
  appSettings: AppSettingsDto;
  onUpdateProfile: (payload: {
    displayName: string;
    department: string;
    statusText: string;
    offlineNotice: string;
  }) => Promise<boolean>;
  onOpenAvatarCrop: () => void;
  onPreviewAvatar?: (target: AvatarPreviewTarget) => void;
  onResetAvatar: () => Promise<void>;
  onOpenDevicesModal: () => void;
  onOpenAppLockModal: () => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

export function ProfileSettingsSection({
  selfProfile,
  appLock,
  appSettings,
  onUpdateProfile,
  onOpenAvatarCrop,
  onPreviewAvatar,
  onResetAvatar,
  onOpenDevicesModal,
  onOpenAppLockModal,
  onNotify,
}: ProfileSettingsSectionProps) {
  const [editingProfile, setEditingProfile] = useState(false);
  const [displayName, setDisplayName] = useState(selfProfile.display_name);
  const [department, setDepartment] = useState(selfProfile.department);
  const [statusText, setStatusText] = useState(selfProfile.status_text);
  const [offlineNotice, setOfflineNotice] = useState(selfProfile.offline_notice);
  const [savingProfile, setSavingProfile] = useState(false);
  const [resettingAvatar, setResettingAvatar] = useState(false);

  useEffect(() => {
    setDisplayName(selfProfile.display_name);
    setDepartment(selfProfile.department);
    setStatusText(selfProfile.status_text);
    setOfflineNotice(selfProfile.offline_notice);
  }, [selfProfile]);

  const handleSaveProfile = async () => {
    const trimmedName = displayName.trim();
    if (!trimmedName) {
      onNotify("姓名不能为空", "error");
      return;
    }
    setSavingProfile(true);
    try {
      const ok = await onUpdateProfile({
        displayName: trimmedName,
        department: department.trim(),
        statusText: statusText.trim(),
        offlineNotice: offlineNotice.trim(),
      });
      if (ok) {
        setEditingProfile(false);
      }
    } finally {
      setSavingProfile(false);
    }
  };

  return (
    <section>
      <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
        账号与安全
      </h2>
      <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
        <div className="py-4">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex min-w-0 items-center gap-3">
              {selfProfile.avatar_hash && onPreviewAvatar ? (
                <Tooltip label="查看高清头像" side="top">
                  <button
                    type="button"
                    onClick={() =>
                      onPreviewAvatar({
                        avatarHash: selfProfile.avatar_hash!,
                        displayName: selfProfile.display_name,
                        subtitle: selfProfile.department || null,
                      })
                    }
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
                  onClick={onOpenAvatarCrop}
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
                    ? "当前主设备"
                    : "已配对设备"}
                </div>
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                onClick={onOpenAvatarCrop}
                className={ACTION_BUTTON_CLASS}
              >
                更换头像
              </button>
              {selfProfile.avatar_hash ? (
                <button
                  type="button"
                  disabled={resettingAvatar}
                  onClick={() => {
                    if (resettingAvatar) return;
                    setResettingAvatar(true);
                    void onResetAvatar().finally(() =>
                      setResettingAvatar(false),
                    );
                  }}
                  className={ACTION_BUTTON_CLASS}
                >
                  {resettingAvatar ? "恢复中..." : "恢复默认"}
                </button>
              ) : null}
              <button
                type="button"
                onClick={() => {
                  if (editingProfile) {
                    setDisplayName(selfProfile.display_name);
                    setDepartment(selfProfile.department);
                    setStatusText(selfProfile.status_text);
                    setOfflineNotice(selfProfile.offline_notice);
                  }
                  setEditingProfile((v) => !v);
                }}
                className={ACTION_BUTTON_CLASS}
              >
                {editingProfile ? "收起" : "编辑资料"}
              </button>
            </div>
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
                  onClick={() => {
                    setDisplayName(selfProfile.display_name);
                    setDepartment(selfProfile.department);
                    setStatusText(selfProfile.status_text);
                    setOfflineNotice(selfProfile.offline_notice);
                    setEditingProfile(false);
                  }}
                  className={ACTION_BUTTON_CLASS}
                >
                  取消
                </button>
                <button
                  type="button"
                  disabled={savingProfile}
                  onClick={() => void handleSaveProfile()}
                  className="inline-flex h-8 items-center justify-center rounded-md bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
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
              生成 120 秒一次性配对二维码，管理并可一键移除遗失设备授权
            </p>
          </div>
          <button
            type="button"
            onClick={onOpenDevicesModal}
            className={ACTION_BUTTON_CLASS}
          >
            管理
          </button>
        </div>

        <div className="flex items-center justify-between gap-4 py-4">
          <div className="min-w-0">
            <div className="flex items-center gap-2 text-[13.5px] text-[var(--lm-text-primary)]">
              <span>应用安全锁屏</span>
              {appLock.enabled ? (
                <span className="rounded bg-[#E8F8E7] px-1.5 py-0.5 text-[10px] font-medium text-[#1D7F14] dark:bg-[#1D3521] dark:text-[#6CD368]">
                  已开启
                </span>
              ) : null}
            </div>
            <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
              {appLock.enabled
                ? `已开启密码保护（闲置 ${appSettings.auto_lock_minutes > 0 ? `${appSettings.auto_lock_minutes} 分钟` : "不"}自动锁屏），锁屏时后台传输照常运行`
                : "设置访问密码与恢复码，离开工位时保护聊天隐私"}
            </p>
          </div>
          <button
            type="button"
            onClick={onOpenAppLockModal}
            className={ACTION_BUTTON_CLASS}
          >
            {appLock.enabled ? "管理密码" : "设置"}
          </button>
        </div>
      </div>
    </section>
  );
}
