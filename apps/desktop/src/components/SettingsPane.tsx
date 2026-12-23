import { lazy, Suspense, useEffect, useState } from "react";
import {
  Bell,
  Info,
  Keyboard,
  Network,
  SlidersHorizontal,
  User,
} from "lucide-react";
import type {
  AppLockStatusDto,
  AppSettingsDto,
  ConversationDto,
  NetworkDiagnosticReportDto,
  NetworkStatusDto,
  SelfProfileDto,
  ThemeMode,
  UpdateAppSettingsPatch,
  UpdateStatusDto,
} from "../types/limes";
import type { AvatarPreviewTarget } from "./AvatarPreviewModal";
import { AboutSettingsSection } from "./settings/AboutSettingsSection";
import { AppearanceSettingsSection } from "./settings/AppearanceSettingsSection";
import { MultiDeviceSettingsSection } from "./settings/MultiDeviceSettingsSection";
import { NetworkSettingsSection } from "./settings/NetworkSettingsSection";
import { NotificationSettingsSection } from "./settings/NotificationSettingsSection";
import { ProfileSettingsSection } from "./settings/ProfileSettingsSection";
import { ShortcutsSettingsSection } from "./settings/ShortcutsSettingsSection";
import { StorageSettingsSection } from "./settings/StorageSettingsSection";

const AppLockManageModal = lazy(() =>
  import("./SettingsModals").then((m) => ({ default: m.AppLockManageModal })),
);
const AutoReplyModal = lazy(() =>
  import("./SettingsModals").then((m) => ({ default: m.AutoReplyModal })),
);
const DevicesAndPairingModal = lazy(() =>
  import("./SettingsModals").then((m) => ({
    default: m.DevicesAndPairingModal,
  })),
);
const StorageAndBackupModal = lazy(() =>
  import("./SettingsModals").then((m) => ({
    default: m.StorageAndBackupModal,
  })),
);
const StorageLocationModal = lazy(() =>
  import("./SettingsModals").then((m) => ({
    default: m.StorageLocationModal,
  })),
);

export type SettingsCategory =
  | "account"
  | "general"
  | "network"
  | "notifications"
  | "shortcuts"
  | "about";

interface SettingsPaneProps {
  isCompact: boolean;
  isDark: boolean;
  selfProfile: SelfProfileDto;
  appLock: AppLockStatusDto;
  appSettings: AppSettingsDto;
  conversations: ConversationDto[];
  themeMode: ThemeMode;
  sendMode: "enter" | "ctrl_enter";
  networkStatus: NetworkStatusDto;
  updateStatus: UpdateStatusDto | null;
  onCheckUpdates: () => Promise<void>;
  onDownloadUpdate: () => Promise<void>;
  onCancelUpdateDownload: () => Promise<void>;
  onApplyUpdate: () => Promise<void>;
  onImportRelease: (packagePath: string, manifestPath: string) => Promise<boolean>;
  onClearSharedRelease: () => Promise<void>;
  initialCategory?: SettingsCategory | null;
  onConsumeInitialCategory?: () => void;
  initialOpenAppLock?: boolean;
  onConsumeInitialOpenAppLock?: () => void;
  onSelectTheme: (mode: ThemeMode) => void;
  onChangeSendMode: (mode: "enter" | "ctrl_enter") => void;
  onUpdateSettings: (patch: UpdateAppSettingsPatch) => Promise<boolean>;
  onReloadSettings: () => Promise<void>;
  onRefreshSnapshot: () => Promise<void>;
  onUpdateProfile: (payload: {
    displayName: string;
    department: string;
    statusText: string;
    offlineNotice: string;
  }) => Promise<boolean>;
  onOpenAvatarCrop: () => void;
  onPreviewAvatar?: (target: AvatarPreviewTarget) => void;
  onResetAvatar: () => Promise<void>;
  onToggleRelay: (enabled: boolean) => Promise<void>;
  onRefreshDiscovery: () => Promise<void>;
  multiDeviceEventTick?: number;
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
  { id: "about", label: "关于与更新", shortLabel: "关于", icon: Info },
];

export function SettingsPane({
  isCompact,
  isDark,
  selfProfile,
  appLock,
  appSettings,
  conversations,
  themeMode,
  sendMode,
  networkStatus,
  updateStatus,
  onCheckUpdates,
  onDownloadUpdate,
  onCancelUpdateDownload,
  onApplyUpdate,
  onImportRelease,
  onClearSharedRelease,
  initialCategory = null,
  onConsumeInitialCategory,
  initialOpenAppLock = false,
  onConsumeInitialOpenAppLock,
  onSelectTheme,
  onChangeSendMode,
  onUpdateSettings,
  onReloadSettings,
  onRefreshSnapshot,
  onUpdateProfile,
  onOpenAvatarCrop,
  onPreviewAvatar,
  onResetAvatar,
  onToggleRelay,
  onRefreshDiscovery,
  multiDeviceEventTick = 0,
  onNotify,
}: SettingsPaneProps) {
  const [category, setCategory] = useState<SettingsCategory>(
    initialCategory ?? "account",
  );

  useEffect(() => {
    if (!initialCategory) return;
    setCategory(initialCategory);
    onConsumeInitialCategory?.();
  }, [initialCategory, onConsumeInitialCategory]);

  // Modals
  const [devicesModalOpen, setDevicesModalOpen] = useState(false);
  const [appLockModalOpen, setAppLockModalOpen] = useState(false);
  const [storageBackupModalOpen, setStorageBackupModalOpen] = useState(false);
  const [storageLocationModalOpen, setStorageLocationModalOpen] = useState(false);
  const [autoReplyModalOpen, setAutoReplyModalOpen] = useState(false);

  // Cross-tab preserved state
  const [multiDeviceRefreshTick, setMultiDeviceRefreshTick] = useState(0);
  const [diagReport, setDiagReport] =
    useState<NetworkDiagnosticReportDto | null>(null);

  useEffect(() => {
    if (initialOpenAppLock) {
      setCategory("account");
      setAppLockModalOpen(true);
      onConsumeInitialOpenAppLock?.();
    }
  }, [initialOpenAppLock, onConsumeInitialOpenAppLock]);

  const renderContent = () => {
    switch (category) {
      case "account":
        return (
          <div className="space-y-8">
            <ProfileSettingsSection
              selfProfile={selfProfile}
              appLock={appLock}
              appSettings={appSettings}
              onUpdateProfile={onUpdateProfile}
              onOpenAvatarCrop={onOpenAvatarCrop}
              onPreviewAvatar={onPreviewAvatar}
              onResetAvatar={onResetAvatar}
              onOpenDevicesModal={() => setDevicesModalOpen(true)}
              onOpenAppLockModal={() => setAppLockModalOpen(true)}
              onNotify={onNotify}
            />
            <StorageSettingsSection
              appSettings={appSettings}
              onUpdateSettings={onUpdateSettings}
              onOpenStorageBackupModal={() => setStorageBackupModalOpen(true)}
              onOpenStorageLocationModal={() =>
                setStorageLocationModalOpen(true)
              }
              onNotify={onNotify}
            />
            <MultiDeviceSettingsSection
              refreshTick={multiDeviceEventTick + multiDeviceRefreshTick}
              onOpenDevicesModal={() => setDevicesModalOpen(true)}
              onNotify={onNotify}
            />
          </div>
        );

      case "general":
        return (
          <AppearanceSettingsSection
            isDark={isDark}
            appSettings={appSettings}
            conversations={conversations}
            themeMode={themeMode}
            sendMode={sendMode}
            onSelectTheme={onSelectTheme}
            onChangeSendMode={onChangeSendMode}
            onUpdateSettings={onUpdateSettings}
            onNotify={onNotify}
          />
        );

      case "network":
        return (
          <NetworkSettingsSection
            appSettings={appSettings}
            networkStatus={networkStatus}
            diagReport={diagReport}
            onSetDiagReport={setDiagReport}
            onUpdateSettings={onUpdateSettings}
            onToggleRelay={onToggleRelay}
            onRefreshDiscovery={onRefreshDiscovery}
            onNotify={onNotify}
          />
        );

      case "notifications":
        return (
          <NotificationSettingsSection
            appSettings={appSettings}
            onUpdateSettings={onUpdateSettings}
            onOpenAutoReplyModal={() => setAutoReplyModalOpen(true)}
            onNotify={onNotify}
          />
        );

      case "shortcuts":
        return (
          <ShortcutsSettingsSection
            appSettings={appSettings}
            onUpdateSettings={onUpdateSettings}
            onNotify={onNotify}
          />
        );

      case "about":
        return (
          <AboutSettingsSection
            selfProfile={selfProfile}
            networkStatus={networkStatus}
            updateStatus={updateStatus}
            onCheckUpdates={onCheckUpdates}
            onDownloadUpdate={onDownloadUpdate}
            onCancelUpdateDownload={onCancelUpdateDownload}
            onApplyUpdate={onApplyUpdate}
            onImportRelease={onImportRelease}
            onClearSharedRelease={onClearSharedRelease}
            onNotify={onNotify}
          />
        );
    }
  };

  const modals = (
    <Suspense fallback={null}>
      {devicesModalOpen ? (
        <DevicesAndPairingModal
          hasMasterUserKey={selfProfile.has_master_user_key}
          onRefreshSnapshot={onRefreshSnapshot}
          onClose={() => {
            setDevicesModalOpen(false);
            setMultiDeviceRefreshTick((t) => t + 1);
          }}
          onNotify={onNotify}
        />
      ) : null}

      {appLockModalOpen ? (
        <AppLockManageModal
          appLock={appLock}
          settings={appSettings}
          onUpdateSettings={onUpdateSettings}
          onRefreshSnapshot={onRefreshSnapshot}
          onClose={() => setAppLockModalOpen(false)}
          onNotify={onNotify}
        />
      ) : null}

      {storageBackupModalOpen ? (
        <StorageAndBackupModal
          conversations={conversations}
          onRefreshSnapshot={onRefreshSnapshot}
          onClose={() => setStorageBackupModalOpen(false)}
          onNotify={onNotify}
        />
      ) : null}

      {storageLocationModalOpen ? (
        <StorageLocationModal
          settings={appSettings}
          onReloadSettings={onReloadSettings}
          onClose={() => setStorageLocationModalOpen(false)}
          onNotify={onNotify}
        />
      ) : null}

      {autoReplyModalOpen ? (
        <AutoReplyModal
          settings={appSettings}
          onUpdateSettings={onUpdateSettings}
          onClose={() => setAutoReplyModalOpen(false)}
          onNotify={onNotify}
        />
      ) : null}
    </Suspense>
  );

  const activeCategoryLabel =
    CATEGORIES.find((item) => item.id === category)?.label ?? "设置";

  if (isCompact) {
    return (
      <div className="flex h-full min-w-0 flex-1 flex-col overflow-hidden bg-[var(--lm-canvas-bg)]">
        <header className="shrink-0 border-b border-[var(--lm-divider)] bg-[var(--lm-sidebar-bg)]">
          <div className="flex h-12 items-center px-4">
            <h1 className="truncate text-sm font-semibold text-[var(--lm-text-primary)] select-none">
              设置 · {activeCategoryLabel}
            </h1>
          </div>
          <div className="flex flex-wrap items-center gap-1.5 px-3 pb-2.5">
            {CATEGORIES.map((item) => {
              const active = category === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => setCategory(item.id)}
                  className={`inline-flex h-7 shrink-0 items-center rounded-md px-2.5 text-xs font-medium whitespace-nowrap transition ${
                    active
                      ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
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
        {modals}
      </div>
    );
  }

  return (
    <div className="flex h-full min-w-0 flex-1 overflow-hidden">
      {/* WeChat-style clean left category menu */}
      <aside className="flex h-full w-60 shrink-0 flex-col border-r border-[var(--lm-divider)] bg-[var(--lm-sidebar-bg)]">
        <div className="flex h-12 shrink-0 items-center border-b border-[var(--lm-divider)] px-5">
          <h1 className="text-sm font-semibold text-[var(--lm-text-primary)] select-none">
            设置
          </h1>
        </div>

        <nav className="flex-1 space-y-0.5 p-2" aria-label="设置分类">
          {CATEGORIES.map((item) => {
            const Icon = item.icon;
            const active = category === item.id;
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => setCategory(item.id)}
                className={`flex h-9 w-full items-center gap-2.5 rounded-lg px-3 text-left text-[13px] font-medium transition ${
                  active
                    ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                    : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-surface)] hover:text-[var(--lm-text-primary)]"
                }`}
              >
                <Icon
                  size={16}
                  strokeWidth={1.75}
                  className={
                    active
                      ? "text-[var(--lm-brand-text)]"
                      : "text-[var(--lm-text-secondary)]"
                  }
                />
                <span className="truncate">{item.label}</span>
                {item.id === "about" && updateStatus?.available_update ? (
                  <span
                    aria-hidden="true"
                    className="ml-auto h-2 w-2 shrink-0 rounded-full bg-[var(--lm-brand)]"
                  />
                ) : null}
              </button>
            );
          })}
        </nav>
      </aside>

      {/* Clean white WeChat-style settings detail area */}
      <div className="flex min-w-0 flex-1 flex-col overflow-hidden bg-[var(--lm-canvas-bg)]">
        <header className="flex h-12 shrink-0 items-center border-b border-[var(--lm-divider)] bg-[var(--lm-sidebar-bg)] px-8">
          <span className="truncate text-sm font-semibold text-[var(--lm-text-primary)] select-none">
            {activeCategoryLabel}
          </span>
        </header>

        <main className="min-w-0 flex-1 overflow-y-auto px-8 py-7">
          <div className="mx-auto max-w-xl">{renderContent()}</div>
        </main>
      </div>
      {modals}
    </div>
  );
}
