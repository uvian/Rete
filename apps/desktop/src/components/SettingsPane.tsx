import { lazy, Suspense, useEffect, useRef, useState } from "react";
import {
  AlertCircle,
  AlertTriangle,
  AppWindow,
  ArrowUpCircle,
  Bell,
  BellOff,
  BellRing,
  Camera,
  Check,
  CheckCircle2,
  Download,
  FileCheck2,
  FileDown,
  Globe,
  Info,
  Keyboard,
  Lock,
  MessageSquare,
  Monitor,
  Moon,
  Network,
  RefreshCw,
  RotateCcw,
  Share2,
  ShieldCheck,
  SlidersHorizontal,
  Smartphone,
  Sun,
  Trash2,
  Upload,
  User,
  X,
} from "lucide-react";
import {
  ACCENT_PRESETS,
  DEFAULT_ACCENT_COLOR,
  DEFAULT_EMPTY_STATE_QUOTE,
  FONT_PRESETS,
  FONT_SIZE_OPTIONS,
  getWallpaperPresetStyle,
  isValidHexColor,
  WALLPAPER_PRESETS,
} from "../lib/appearance";
import { formatBytes, formatSpeed } from "../lib/format";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import type {
  AppLockStatusDto,
  AppSettingsDto,
  ConversationDto,
  ElevatedActionResultDto,
  MultiDeviceFileMode,
  MultiDeviceFilePolicyDto,
  MyDeviceDto,
  NetworkDiagnosticReportDto,
  NetworkProfileDto,
  NetworkStatusDto,
  NotifyStyle,
  SelfProfileDto,
  ShortcutStatusDto,
  ThemeMode,
  UpdateAppSettingsPatch,
  UpdateStatusDto,
} from "../types/limes";
import { Avatar } from "./ui/Avatar";
import { BrandLogo } from "./ui/BrandLogo";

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
  onResetAvatar: () => Promise<void>;
  onToggleRelay: (enabled: boolean) => Promise<void>;
  onRefreshDiscovery: () => Promise<void>;
  multiDeviceEventTick?: number;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

function sortOwnDevicesForPolicy(devices: MyDeviceDto[]): MyDeviceDto[] {
  return devices
    .filter((d) => !d.is_revoked)
    .slice()
    .sort((a, b) => {
      const rankA = a.device_type === "desktop" ? 0 : 1;
      const rankB = b.device_type === "desktop" ? 0 : 1;
      if (rankA !== rankB) return rankA - rankB;
      if (a.issued_at !== b.issued_at) return a.issued_at - b.issued_at;
      return a.device_id.localeCompare(b.device_id);
    });
}

function getAutoReceiveOverride(
  map: Record<string, boolean>,
  deviceId: string,
  fallback: boolean,
): boolean {
  const lower = deviceId.trim().toLowerCase();
  for (const [k, v] of Object.entries(map)) {
    if (k.trim().toLowerCase() === lower) {
      return v;
    }
  }
  return fallback;
}

function deleteDeviceOverride(
  map: Record<string, boolean>,
  deviceId: string,
): Record<string, boolean> {
  const lower = deviceId.trim().toLowerCase();
  const next: Record<string, boolean> = {};
  for (const [k, v] of Object.entries(map)) {
    if (k.trim().toLowerCase() !== lower) {
      next[k] = v;
    }
  }
  return next;
}

function buildPreviewMultiDeviceState(): {
  devices: MyDeviceDto[];
  policy: MultiDeviceFilePolicyDto;
} {
  const now = Date.now();
  const dev1 = "000000000000000000000000000000000000000000000000000000000000000a";
  const dev2 = "000000000000000000000000000000000000000000000000000000000000000b";
  const dev3 = "000000000000000000000000000000000000000000000000000000000000000c";
  return {
    devices: [
      {
        device_id: dev1,
        device_name: "WORKSTATION-01",
        device_type: "desktop",
        is_current: true,
        is_online: true,
        is_revoked: false,
        connection_kind: "direct",
        address: "192.168.10.12:47682",
        issued_at: now - 30 * 86400_000,
        last_seen_at: now,
      },
      {
        device_id: dev2,
        device_name: "HOME-LAPTOP",
        device_type: "desktop",
        is_current: false,
        is_online: true,
        is_revoked: false,
        connection_kind: "relayed",
        address: "192.168.20.18:47682",
        issued_at: now - 14 * 86400_000,
        last_seen_at: now - 120_000,
      },
      {
        device_id: dev3,
        device_name: "Pixel-Android",
        device_type: "android",
        is_current: false,
        is_online: false,
        is_revoked: false,
        connection_kind: "offline",
        address: null,
        issued_at: now - 5 * 86400_000,
        last_seen_at: now - 3600_000,
      },
    ],
    policy: {
      mode: "primary_device",
      primary_device_id: null,
      effective_primary_device_id: dev1,
      per_device_auto_receive: { [dev2]: true },
      updated_at_ms: now - 60_000,
    },
  };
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
        className={`inline-block h-4 w-4 rounded-full shadow-xs transition-transform ${
          checked
            ? "translate-x-[18px] bg-[var(--lm-brand-fg)]"
            : "translate-x-[2px] bg-white"
        }`}
      />
    </button>
  );
}

type ShortcutFieldId =
  | "quick_lock"
  | "show_main"
  | "screenshot"
  | "hide_screenshot";

function mapCodeToShortcutKey(code: string): string | null {
  if (/^Key[A-Z]$/.test(code)) {
    return code.slice(3);
  }
  if (/^Digit[0-9]$/.test(code)) {
    return code.slice(5);
  }
  if (/^F([1-9]|1[0-2])$/.test(code)) {
    return code;
  }
  if (/^Numpad[0-9]$/.test(code)) {
    return `Num${code.slice(6)}`;
  }
  switch (code) {
    case "NumpadMultiply":
      return "Num*";
    case "NumpadAdd":
      return "Num+";
    case "NumpadSubtract":
      return "Num-";
    case "NumpadDivide":
      return "Num/";
    case "NumpadDecimal":
      return "Num.";
    case "NumpadEnter":
    case "Enter":
      return "Enter";
    case "Backquote":
      return "`";
    case "Minus":
      return "-";
    case "Equal":
      return "=";
    case "BracketLeft":
      return "[";
    case "BracketRight":
      return "]";
    case "Backslash":
      return "\\";
    case "Semicolon":
      return ";";
    case "Quote":
      return "'";
    case "Comma":
      return ",";
    case "Period":
      return ".";
    case "Slash":
      return "/";
    case "PrintScreen":
      return "PrintScreen";
    case "Pause":
      return "Pause";
    case "Insert":
      return "Insert";
    case "Delete":
      return "Delete";
    case "Home":
      return "Home";
    case "End":
      return "End";
    case "PageUp":
      return "PageUp";
    case "PageDown":
      return "PageDown";
    case "ArrowLeft":
      return "Left";
    case "ArrowUp":
      return "Up";
    case "ArrowRight":
      return "Right";
    case "ArrowDown":
      return "Down";
    case "Space":
      return "Space";
    case "Tab":
      return "Tab";
    default:
      return null;
  }
}

const MODIFIER_TOKEN_RE = /^(ctrl|control|alt|shift|super|win|meta|cmd)$/i;
const STANDALONE_KEY_RE =
  /^(f([1-9]|1[0-2])|printscreen|prtsc|print|sysrq|snapshot|pause|break|pausebreak)$/i;

function isStandaloneShortcutKey(key: string): boolean {
  return STANDALONE_KEY_RE.test(key.trim());
}

/**
 * Mirrors backend `tokenize_shortcut_combo` so keys containing `+` (`Num+`, `Ctrl++`)
 * parse cleanly without breaking on naive `split("+")`.
 */
function tokenizeShortcutCombo(raw: string): string[] | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const parts: string[] = [];
  let start = 0;
  let i = 0;
  while (i < trimmed.length) {
    if (trimmed[i] === "+") {
      const seg = trimmed.slice(start, i).trim();
      const rest = trimmed.slice(i + 1).trim();
      if (!seg) {
        if (!rest) {
          parts.push("+");
          return parts;
        }
        return null;
      }
      const upper = seg.toUpperCase();
      if (upper === "NUM" || upper === "NUMPAD" || upper === "KP") {
        if (!rest) {
          parts.push(`${seg}+`);
          return parts;
        }
        return null;
      }
      parts.push(seg);
      i += 1;
      while (i < trimmed.length && /\s/.test(trimmed[i])) i += 1;
      if (i === trimmed.length) return parts;
      start = i;
      continue;
    }
    i += 1;
  }
  const tail = trimmed.slice(start).trim();
  if (tail) parts.push(tail);
  return parts;
}

function normalizeShortcutTokenForDedup(token: string): string {
  const low = token.toLowerCase();
  const map: Record<string, string> = {
    control: "ctrl",
    super: "win",
    meta: "win",
    cmd: "win",
    numpadmultiply: "num*",
    numpadadd: "num+",
    numpadsubtract: "num-",
    numpaddivide: "num/",
    numpaddecimal: "num.",
    backquote: "`",
    grave: "`",
    tilde: "`",
    "~": "`",
    minus: "-",
    underscore: "-",
    equal: "=",
    equals: "=",
    plus: "=",
    "+": "=",
    bracketleft: "[",
    bracketright: "]",
    backslash: "\\",
    semicolon: ";",
    quote: "'",
    apostrophe: "'",
    comma: ",",
    period: ".",
    slash: "/",
    prtsc: "printscreen",
    print: "printscreen",
    sysrq: "printscreen",
    snapshot: "printscreen",
    break: "pause",
    pausebreak: "pause",
    ins: "insert",
    del: "delete",
    pgup: "pageup",
    pgdn: "pagedown",
    arrowleft: "left",
    arrowup: "up",
    arrowright: "right",
    arrowdown: "down",
    return: "enter",
    escape: "esc",
  };
  if (low in map) return map[low];
  if (/^numpad[0-9]$/.test(low)) return `num${low.slice(6)}`;
  return low;
}

function isPureModifierCode(code: string): boolean {
  return (
    code === "ControlLeft" ||
    code === "ControlRight" ||
    code === "AltLeft" ||
    code === "AltRight" ||
    code === "ShiftLeft" ||
    code === "ShiftRight" ||
    code === "MetaLeft" ||
    code === "MetaRight"
  );
}

function collectModifierLabels(e: {
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
}): string[] {
  const mods: string[] = [];
  if (e.ctrlKey) mods.push("Ctrl");
  if (e.altKey) mods.push("Alt");
  if (e.shiftKey) mods.push("Shift");
  if (e.metaKey) mods.push("Win");
  return mods;
}

function renderShortcutStatusBadge(status?: ShortcutStatusDto) {
  if (!status) return null;
  if (status.registered) {
    return (
      <span className="rounded bg-[#E8F8E7] px-1.5 py-0.5 text-[10px] font-medium text-[#1D7F14] dark:bg-[#1D3521] dark:text-[#6CD368]">
        已注册生效
      </span>
    );
  }
  if (!status.shortcut.trim() || status.conflict_reason === "未启用") {
    return (
      <span className="rounded bg-[var(--lm-surface)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--lm-text-muted)]">
        未启用
      </span>
    );
  }
  return (
    <span className="min-w-0 rounded bg-[#FFF3E5] px-1.5 py-0.5 text-[10px] font-medium text-[#C86600] [overflow-wrap:anywhere] dark:bg-[#3F2E1A] dark:text-[#FFB156]">
      冲突：{status.conflict_reason}
    </span>
  );
}

interface ShortcutRecorderInputProps {
  id: ShortcutFieldId;
  value: string;
  placeholder: string;
  ariaLabel: string;
  recording: boolean;
  onStartRecording: (id: ShortcutFieldId) => void;
  onStopRecording: (id: ShortcutFieldId) => void;
  onChange: (next: string) => void;
}

function ShortcutRecorderInput({
  id,
  value,
  placeholder,
  ariaLabel,
  recording,
  onStartRecording,
  onStopRecording,
  onChange,
}: ShortcutRecorderInputProps) {
  const inputRef = useRef<HTMLInputElement | null>(null);
  const snapshotValueRef = useRef<string>(value);
  const committedInKeyDownRef = useRef(false);
  const [liveMods, setLiveMods] = useState<string[]>([]);
  const [hint, setHint] = useState<string | null>(null);

  useEffect(() => {
    if (!recording) {
      committedInKeyDownRef.current = false;
      setLiveMods([]);
      setHint(null);
      return;
    }
    const handleWindowBlur = () => {
      committedInKeyDownRef.current = false;
      onChange(snapshotValueRef.current);
      setLiveMods([]);
      setHint(null);
      onStopRecording(id);
      inputRef.current?.blur();
    };
    window.addEventListener("blur", handleWindowBlur);
    return () => window.removeEventListener("blur", handleWindowBlur);
  }, [id, onChange, onStopRecording, recording]);

  const handleFocus = () => {
    snapshotValueRef.current = value;
    committedInKeyDownRef.current = false;
    setLiveMods([]);
    setHint(null);
    onStartRecording(id);
  };

  const handleBlur = () => {
    committedInKeyDownRef.current = false;
    setLiveMods([]);
    setHint(null);
    onStopRecording(id);
  };

  const commitCombo = (mods: string[], mainKey: string) => {
    const combo = mods.length > 0 ? [...mods, mainKey].join("+") : mainKey;
    snapshotValueRef.current = combo;
    committedInKeyDownRef.current = true;
    onChange(combo);
    setLiveMods([]);
    setHint(null);
    onStopRecording(id);
    inputRef.current?.blur();
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (!recording) return;
    e.preventDefault();
    e.stopPropagation();
    e.nativeEvent.stopPropagation();

    if (e.code === "Escape" && !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) {
      committedInKeyDownRef.current = true;
      onChange(snapshotValueRef.current);
      setLiveMods([]);
      setHint(null);
      onStopRecording(id);
      inputRef.current?.blur();
      return;
    }

    if (
      (e.code === "Backspace" || e.code === "Delete") &&
      !e.ctrlKey &&
      !e.altKey &&
      !e.shiftKey &&
      !e.metaKey
    ) {
      committedInKeyDownRef.current = true;
      snapshotValueRef.current = "";
      onChange("");
      setLiveMods([]);
      setHint(null);
      onStopRecording(id);
      inputRef.current?.blur();
      return;
    }

    const mods = collectModifierLabels(e);
    if (isPureModifierCode(e.code)) {
      setLiveMods(mods);
      setHint(null);
      return;
    }

    const mainKey = mapCodeToShortcutKey(e.code);
    if (!mainKey) {
      setHint("暂不支持该按键，支持字母、数字、小键盘、标点、方向键及 F1-F12");
      return;
    }
    if (mods.length === 0 && !isStandaloneShortcutKey(mainKey)) {
      setLiveMods([]);
      setHint("常规按键需配合 Ctrl / Alt / Shift / Win，F1-F12 / PrintScreen / Pause 可单键绑定");
      return;
    }

    commitCombo(mods, mainKey);
  };

  const handleKeyUp = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (!recording) return;
    e.preventDefault();
    e.stopPropagation();
    // On Windows WebView2, PrintScreen is often delivered only on keyup.
    if (
      !committedInKeyDownRef.current &&
      (e.code === "PrintScreen" || e.key === "PrintScreen")
    ) {
      commitCombo(collectModifierLabels(e), "PrintScreen");
      return;
    }
    setLiveMods(collectModifierLabels(e));
  };

  const displayValue = recording
    ? liveMods.length > 0
      ? `${liveMods.join("+")}+…`
      : ""
    : value;
  const displayPlaceholder = recording ? "请按下组合键…" : value ? placeholder : "未启用（点击录制）";

  return (
    <div className="flex shrink-0 flex-col items-end gap-1">
      <div className="relative flex items-center" data-shortcut-recorder="true">
        <input
          ref={inputRef}
          type="text"
          readOnly
          data-shortcut-recorder="true"
          aria-label={ariaLabel}
          value={displayValue}
          placeholder={displayPlaceholder}
          onFocus={handleFocus}
          onBlur={handleBlur}
          onKeyDown={handleKeyDown}
          onKeyUp={handleKeyUp}
          className={`h-8 w-52 cursor-pointer rounded-md border bg-[var(--lm-canvas-bg)] pr-7 pl-2.5 text-center font-mono text-xs transition select-none focus:outline-none ${
            recording
              ? "border-[var(--lm-brand)] text-[var(--lm-brand-text)] ring-2 ring-[var(--lm-brand)]/20 placeholder:font-sans placeholder:text-[var(--lm-brand-text)]"
              : value
                ? "border-[var(--lm-border)] text-[var(--lm-text-primary)] hover:border-[var(--lm-brand)]/60"
                : "border-[var(--lm-border)] text-[var(--lm-text-muted)] placeholder:font-sans hover:border-[var(--lm-brand)]/60"
          }`}
        />
        {!recording && value ? (
          <button
            type="button"
            title="清空快捷键（停用）"
            aria-label={`清空${ariaLabel}`}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => {
              snapshotValueRef.current = "";
              onChange("");
              setHint(null);
            }}
            className="absolute right-1.5 inline-flex h-5 w-5 items-center justify-center rounded text-[var(--lm-text-muted)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
          >
            <X size={12} strokeWidth={1.75} />
          </button>
        ) : null}
      </div>
      {hint ? (
        <span className="text-[10.5px] text-[#C86600] dark:text-[#FFB156]">
          {hint}
        </span>
      ) : null}
    </div>
  );
}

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
  const [editingProfile, setEditingProfile] = useState(false);
  const [displayName, setDisplayName] = useState(selfProfile.display_name);
  const [department, setDepartment] = useState(selfProfile.department);
  const [statusText, setStatusText] = useState(selfProfile.status_text);
  const [offlineNotice, setOfflineNotice] = useState(selfProfile.offline_notice);
  const [savingProfile, setSavingProfile] = useState(false);
  const [resettingAvatar, setResettingAvatar] = useState(false);
  const [savingShortcuts, setSavingShortcuts] = useState(false);
  const [pickingReleaseFile, setPickingReleaseFile] = useState(false);
  const [wallpaperBusy, setWallpaperBusy] = useState(false);
  const [networkBusy, setNetworkBusy] = useState(false);

  // Modals
  const [devicesModalOpen, setDevicesModalOpen] = useState(false);
  const [appLockModalOpen, setAppLockModalOpen] = useState(false);
  const [storageBackupModalOpen, setStorageBackupModalOpen] = useState(false);
  const [storageLocationModalOpen, setStorageLocationModalOpen] = useState(false);
  const [autoReplyModalOpen, setAutoReplyModalOpen] = useState(false);

  // Multi-device file receiving policy state
  const [ownDevices, setOwnDevices] = useState<MyDeviceDto[]>([]);
  const [multiDevicePolicy, setMultiDevicePolicy] =
    useState<MultiDeviceFilePolicyDto | null>(null);
  const [multiDeviceLoading, setMultiDeviceLoading] = useState(false);
  const [multiDeviceSaving, setMultiDeviceSaving] = useState(false);

  // Network ID inline editor & diagnostics
  const [editingNetworkId, setEditingNetworkId] = useState(false);
  const [networkIdDraft, setNetworkIdDraft] = useState(appSettings.network_id);
  const [diagReport, setDiagReport] = useState<NetworkDiagnosticReportDto | null>(null);
  const [diagLoading, setDiagLoading] = useState(false);
  const [includePublicFw, setIncludePublicFw] = useState(false);
  const [fwBusy, setFwBusy] = useState(false);
  const [switchingProfileIdx, setSwitchingProfileIdx] = useState<number | null>(null);
  const [netActionResult, setNetActionResult] = useState<ElevatedActionResultDto | null>(null);

  // Auto-accept MB local draft synced from settings
  const [autoAcceptLimitInput, setAutoAcceptLimitInput] = useState(
    String(appSettings.desktop_auto_accept_max_mb),
  );

  // Global shortcuts live status & draft
  const [shortcutStatuses, setShortcutStatuses] = useState<ShortcutStatusDto[]>([]);
  const [lockShortcutDraft, setLockShortcutDraft] = useState(
    appSettings.shortcut_quick_lock,
  );
  const [showMainShortcutDraft, setShowMainShortcutDraft] = useState(
    appSettings.shortcut_show_main,
  );
  const [screenshotShortcutDraft, setScreenshotShortcutDraft] = useState(
    appSettings.shortcut_screenshot,
  );
  const [hideScreenshotShortcutDraft, setHideScreenshotShortcutDraft] =
    useState(appSettings.shortcut_hide_screenshot);
  const [recordingShortcutId, setRecordingShortcutId] =
    useState<ShortcutFieldId | null>(null);
  const [exportingDiag, setExportingDiag] = useState(false);

  // LAN signed auto-update UI state
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [updateActionBusy, setUpdateActionBusy] = useState(false);
  const [importPanelOpen, setImportPanelOpen] = useState(false);
  const [importPackagePath, setImportPackagePath] = useState("");
  const [importManifestPath, setImportManifestPath] = useState("");
  const [importingRelease, setImportingRelease] = useState(false);

  // About page 5-click "LO" tribute easter egg state
  const logoClickTimesRef = useRef<number[]>([]);
  const [showLoEasterEgg, setShowLoEasterEgg] = useState(false);

  useEffect(() => {
    if (category !== "about") {
      logoClickTimesRef.current = [];
      setShowLoEasterEgg(false);
    }
  }, [category]);

  const handleAboutLogoClick = () => {
    const now = Date.now();
    const recent = logoClickTimesRef.current.filter((t) => now - t <= 2000);
    recent.push(now);
    logoClickTimesRef.current = recent;
    if (recent.length >= 5) {
      logoClickTimesRef.current = [];
      setShowLoEasterEgg(true);
    }
  };

  // Appearance customization local drafts
  const [accentHexDraft, setAccentHexDraft] = useState(appSettings.accent_color);
  const [customFontDraft, setCustomFontDraft] = useState(() =>
    FONT_PRESETS.some((p) => p.id === appSettings.font_family)
      ? ""
      : appSettings.font_family,
  );
  const [wallpaperScopeConvId, setWallpaperScopeConvId] = useState<string>("__global__");
  const [wallpaperUploading, setWallpaperUploading] = useState(false);
  const [wallpaperPreviewUrl, setWallpaperPreviewUrl] = useState<string | null>(null);
  const [emptyQuoteDraft, setEmptyQuoteDraft] = useState(
    appSettings.empty_state_quote,
  );

  useEffect(() => {
    setDisplayName(selfProfile.display_name);
    setDepartment(selfProfile.department);
    setStatusText(selfProfile.status_text);
    setOfflineNotice(selfProfile.offline_notice);
  }, [selfProfile]);

  useEffect(() => {
    setNetworkIdDraft(appSettings.network_id);
    setAutoAcceptLimitInput(String(appSettings.desktop_auto_accept_max_mb));
    setLockShortcutDraft(appSettings.shortcut_quick_lock);
    setShowMainShortcutDraft(appSettings.shortcut_show_main);
    setScreenshotShortcutDraft(appSettings.shortcut_screenshot);
    setHideScreenshotShortcutDraft(appSettings.shortcut_hide_screenshot);
    setAccentHexDraft(appSettings.accent_color);
    setEmptyQuoteDraft(appSettings.empty_state_quote);
    if (FONT_PRESETS.some((p) => p.id === appSettings.font_family)) {
      setCustomFontDraft("");
    } else {
      setCustomFontDraft(appSettings.font_family);
    }
  }, [appSettings]);

  useEffect(() => {
    if (
      wallpaperScopeConvId !== "__global__" &&
      !conversations.some((c) => c.conv_id === wallpaperScopeConvId)
    ) {
      setWallpaperScopeConvId("__global__");
    }
  }, [conversations, wallpaperScopeConvId]);

  const activeWallpaperForPreview =
    wallpaperScopeConvId === "__global__"
      ? appSettings.chat_wallpaper
      : (appSettings.conv_wallpapers[wallpaperScopeConvId] ??
        appSettings.chat_wallpaper);

  useEffect(() => {
    if (!activeWallpaperForPreview.startsWith("image:")) {
      setWallpaperPreviewUrl(null);
      return;
    }
    if (!isTauriRuntime()) {
      setWallpaperPreviewUrl(null);
      return;
    }
    let active = true;
    void limesApi
      .readChatWallpaper(activeWallpaperForPreview)
      .then((url) => {
        if (active) setWallpaperPreviewUrl(url);
      })
      .catch(() => {
        if (active) setWallpaperPreviewUrl(null);
      });
    return () => {
      active = false;
    };
  }, [activeWallpaperForPreview]);

  useEffect(() => {
    if (initialOpenAppLock) {
      setCategory("account");
      setAppLockModalOpen(true);
      onConsumeInitialOpenAppLock?.();
    }
  }, [initialOpenAppLock, onConsumeInitialOpenAppLock]);

  const refreshShortcutStatus = async () => {
    if (!isTauriRuntime()) return;
    try {
      const list = await limesApi.getShortcutStatus();
      setShortcutStatuses(list);
    } catch {
      // Ignore
    }
  };

  useEffect(() => {
    if (category === "shortcuts") {
      void refreshShortcutStatus();
    } else {
      setRecordingShortcutId(null);
    }
  }, [
    category,
    appSettings.shortcut_quick_lock,
    appSettings.shortcut_show_main,
    appSettings.shortcut_screenshot,
    appSettings.shortcut_hide_screenshot,
  ]);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    const suspended = recordingShortcutId !== null;
    void limesApi.setHotkeysSuspended(suspended).catch(() => {
      // Ignore transient IPC errors
    });
  }, [recordingShortcutId]);

  useEffect(() => {
    return () => {
      if (isTauriRuntime()) {
        void limesApi.setHotkeysSuspended(false).catch(() => {
          // Ignore on teardown
        });
      }
    };
  }, []);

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
      setDiagReport({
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
      setDiagReport(report);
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

  const handleSaveShortcuts = async () => {
    if (savingShortcuts) return;
    const entries: Array<{ label: string; raw: string }> = [
      { label: "一键安全锁屏", raw: lockShortcutDraft.trim() },
      { label: "唤起 / 显示主窗口", raw: showMainShortcutDraft.trim() },
      { label: "屏幕截图", raw: screenshotShortcutDraft.trim() },
      { label: "隐藏主窗截图", raw: hideScreenshotShortcutDraft.trim() },
    ];
    const seen = new Map<string, string>();
    for (const item of entries) {
      if (!item.raw) {
        // Empty shortcut disables this global hotkey (supported by backend).
        continue;
      }
      const parts = tokenizeShortcutCombo(item.raw);
      if (!parts || parts.length === 0) {
        onNotify(`「${item.label}」快捷键格式无效：${item.raw}`, "error");
        return;
      }
      const modParts = parts.filter((p) => MODIFIER_TOKEN_RE.test(p));
      const mainParts = parts.filter((p) => !MODIFIER_TOKEN_RE.test(p));
      if (mainParts.length !== 1) {
        onNotify(
          `「${item.label}」快捷键格式无效，需指定且仅指定一个主键`,
          "error",
        );
        return;
      }
      const mainKey = mainParts[0];
      if (modParts.length === 0 && !isStandaloneShortcutKey(mainKey)) {
        onNotify(
          `「${item.label}」常规按键需包含 Ctrl/Alt/Shift/Win 修饰键（F1-F12 / PrintScreen / Pause 可单键绑定）`,
          "error",
        );
        return;
      }
      const normalized = [
        ...new Set(modParts.map(normalizeShortcutTokenForDedup)),
      ]
        .sort()
        .concat(normalizeShortcutTokenForDedup(mainKey))
        .join("+");
      const dup = seen.get(normalized);
      if (dup) {
        onNotify(`「${item.label}」与「${dup}」快捷键重复`, "error");
        return;
      }
      seen.set(normalized, item.label);
    }
    setSavingShortcuts(true);
    try {
      const ok = await onUpdateSettings({
        shortcut_quick_lock: entries[0].raw,
        shortcut_show_main: entries[1].raw,
        shortcut_screenshot: entries[2].raw,
        shortcut_hide_screenshot: entries[3].raw,
      });
      if (ok) {
        await refreshShortcutStatus();
        onNotify("全局快捷键已更新并生效");
      }
    } finally {
      setSavingShortcuts(false);
    }
  };

  const handleExportDiagnostics = async () => {
    if (exportingDiag) return;
    if (!isTauriRuntime()) {
      onNotify("诊断日志导出需在桌面客户端中运行");
      return;
    }
    setExportingDiag(true);
    try {
      const day = new Date().toISOString().slice(0, 10);
      const outPath = await limesApi.pickSaveWithFilter(
        `limes-diagnostics-${day}.zip`,
        "导出诊断日志",
        "ZIP 压缩包",
        ["zip"],
      );
      if (!outPath) return;
      const res = await limesApi.exportDiagnosticLogs(outPath);
      onNotify(`已导出诊断日志（共 ${res.files_included} 项）`);
    } catch (err) {
      onNotify(`导出诊断日志失败：${String(err)}`, "error");
    } finally {
      setExportingDiag(false);
    }
  };

  const handleSelectWallpaper = async (wpRef: string) => {
    if (wallpaperBusy) return;
    setWallpaperBusy(true);
    try {
      if (wallpaperScopeConvId === "__global__") {
        await onUpdateSettings({ chat_wallpaper: wpRef });
      } else {
        const nextMap = {
          ...appSettings.conv_wallpapers,
          [wallpaperScopeConvId]: wpRef,
        };
        await onUpdateSettings({ conv_wallpapers: nextMap });
      }
    } finally {
      setWallpaperBusy(false);
    }
  };

  const handleClearConvWallpaperOverride = async (convId: string) => {
    if (wallpaperBusy) return;
    setWallpaperBusy(true);
    try {
      const nextMap = { ...appSettings.conv_wallpapers };
      delete nextMap[convId];
      await onUpdateSettings({ conv_wallpapers: nextMap });
    } finally {
      setWallpaperBusy(false);
    }
  };

  const handleUploadWallpaper = async () => {
    if (!isTauriRuntime()) {
      onNotify("上传本地背景图片需在桌面客户端中运行");
      return;
    }
    setWallpaperUploading(true);
    try {
      const picked = await limesApi.pickImageFile("选择聊天背景图片");
      if (!picked) return;
      const wpRef = await limesApi.importChatWallpaper(picked);
      await handleSelectWallpaper(wpRef);
      onNotify(
        wallpaperScopeConvId === "__global__"
          ? "已更新全局聊天背景"
          : "已更新该会话的独立背景",
      );
    } catch (err) {
      onNotify(`导入背景图片失败：${String(err)}`, "error");
    } finally {
      setWallpaperUploading(false);
    }
  };

  const loadMultiDeviceSection = async () => {
    if (!isTauriRuntime()) {
      setOwnDevices((prev) => {
        if (prev.length > 0) return prev;
        return buildPreviewMultiDeviceState().devices;
      });
      setMultiDevicePolicy((prev) => prev ?? buildPreviewMultiDeviceState().policy);
      return;
    }
    setMultiDeviceLoading(true);
    try {
      const [devices, policy] = await Promise.all([
        limesApi.listMyDevices(),
        limesApi.getMultiDeviceFilePolicy(),
      ]);
      setOwnDevices(devices);
      setMultiDevicePolicy(policy);
    } catch (err) {
      onNotify(`获取多设备文件接收策略失败：${String(err)}`, "error");
    } finally {
      setMultiDeviceLoading(false);
    }
  };

  useEffect(() => {
    if (category !== "account") return;
    void loadMultiDeviceSection();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [category, multiDeviceEventTick]);

  const activeOwnDevices = sortOwnDevicesForPolicy(ownDevices);
  const effectivePrimaryId =
    (multiDevicePolicy?.effective_primary_device_id &&
    activeOwnDevices.some(
      (d) =>
        d.device_id.toLowerCase() ===
        multiDevicePolicy.effective_primary_device_id?.toLowerCase(),
    )
      ? multiDevicePolicy.effective_primary_device_id
      : activeOwnDevices[0]?.device_id) ?? null;

  const persistMultiDevicePolicy = async (
    nextMode: MultiDeviceFileMode,
    nextPrimaryDeviceId: string | null,
    nextOverrides: Record<string, boolean>,
  ) => {
    if (multiDeviceSaving) return;
    if (!isTauriRuntime()) {
      const nextEffective =
        nextPrimaryDeviceId ?? activeOwnDevices[0]?.device_id ?? null;
      setMultiDevicePolicy({
        mode: nextMode,
        primary_device_id: nextPrimaryDeviceId,
        effective_primary_device_id: nextEffective,
        per_device_auto_receive: nextOverrides,
        updated_at_ms: Date.now(),
      });
      onNotify("已更新多设备文件接收策略");
      return;
    }
    setMultiDeviceSaving(true);
    try {
      const updated = await limesApi.updateMultiDeviceFilePolicy({
        mode: nextMode,
        primary_device_id: nextPrimaryDeviceId,
        per_device_auto_receive: nextOverrides,
      });
      setMultiDevicePolicy(updated);
      onNotify("已更新多设备文件接收策略");
    } catch (err) {
      onNotify(`保存多设备文件接收策略失败：${String(err)}`, "error");
    } finally {
      setMultiDeviceSaving(false);
    }
  };

  const handleChangeMultiDeviceMode = (nextMode: MultiDeviceFileMode) => {
    if (!multiDevicePolicy || multiDevicePolicy.mode === nextMode) return;
    void persistMultiDevicePolicy(
      nextMode,
      multiDevicePolicy.primary_device_id,
      multiDevicePolicy.per_device_auto_receive,
    );
  };

  const handleSelectPrimaryDevice = (targetDeviceId: string) => {
    if (!multiDevicePolicy) return;
    if (
      effectivePrimaryId &&
      effectivePrimaryId.toLowerCase() === targetDeviceId.toLowerCase()
    ) {
      return;
    }
    let nextOverrides = deleteDeviceOverride(
      multiDevicePolicy.per_device_auto_receive,
      targetDeviceId,
    );
    if (effectivePrimaryId) {
      nextOverrides = deleteDeviceOverride(nextOverrides, effectivePrimaryId);
    }
    void persistMultiDevicePolicy(
      "primary_device",
      targetDeviceId,
      nextOverrides,
    );
  };

  const handleToggleSecondaryAutoReceive = (
    deviceId: string,
    enabled: boolean,
  ) => {
    if (!multiDevicePolicy) return;
    const nextOverrides = {
      ...deleteDeviceOverride(
        multiDevicePolicy.per_device_auto_receive,
        deviceId,
      ),
      [deviceId]: enabled,
    };
    void persistMultiDevicePolicy(
      multiDevicePolicy.mode,
      multiDevicePolicy.primary_device_id,
      nextOverrides,
    );
  };

  const actionButtonClass =
    "inline-flex h-8 shrink-0 items-center justify-center rounded-md bg-[var(--lm-surface)] px-3.5 text-xs font-medium text-[var(--lm-text-primary)] transition hover:bg-[var(--lm-hover)] disabled:opacity-45";

  const renderContent = () => {
    switch (category) {
      case "account":
        return (
          <div className="space-y-8">
            {/* Section 1: 账号与安全 */}
            <section>
              <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
                账号与安全
              </h2>
              <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
                <div className="py-4">
                  <div className="flex flex-wrap items-center justify-between gap-3">
                    <div className="flex min-w-0 items-center gap-3">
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
                        className={actionButtonClass}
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
                          className={actionButtonClass}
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
                        className={actionButtonClass}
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
                          className={actionButtonClass}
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
                    onClick={() => setDevicesModalOpen(true)}
                    className={actionButtonClass}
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
                    onClick={() => setAppLockModalOpen(true)}
                    className={actionButtonClass}
                  >
                    {appLock.enabled ? "管理密码" : "设置"}
                  </button>
                </div>
              </div>
            </section>

            {/* Section 2: 存储与数据迁移 */}
            <section>
              <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
                存储与数据迁移
              </h2>
              <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      存储空间与记录备份
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      查看本地存储占用、清理缓存、备份与导出聊天记录
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={() => setStorageBackupModalOpen(true)}
                    className={actionButtonClass}
                  >
                    管理
                  </button>
                </div>

                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      文件接收目录与数据搬家
                    </div>
                    <p className="mt-0.5 truncate font-mono text-xs text-[var(--lm-text-muted)] select-all">
                      接收：{appSettings.effective_recv_dir}
                    </p>
                    <p className="mt-0.5 truncate font-mono text-[11px] text-[var(--lm-text-muted)] select-all">
                      数据：{appSettings.data_dir}
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={() => setStorageLocationModalOpen(true)}
                    className={actionButtonClass}
                  >
                    更改 / 搬家
                  </button>
                </div>

                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="flex flex-wrap items-center gap-1.5 text-[13.5px] text-[var(--lm-text-primary)]">
                      <span>自动接收小于</span>
                      <input
                        type="number"
                        min={1}
                        max={10240}
                        step={1}
                        value={autoAcceptLimitInput}
                        disabled={appSettings.desktop_auto_accept_all}
                        onChange={(e) => setAutoAcceptLimitInput(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") {
                            e.currentTarget.blur();
                          }
                        }}
                        onBlur={() => {
                          const v = Number(autoAcceptLimitInput);
                          if (Number.isInteger(v) && v >= 1 && v <= 10240) {
                            if (v !== appSettings.desktop_auto_accept_max_mb) {
                              void onUpdateSettings({
                                desktop_auto_accept_max_mb: v,
                              });
                            }
                          } else {
                            onNotify("请输入 1 至 10240 之间的整数", "error");
                            setAutoAcceptLimitInput(
                              String(appSettings.desktop_auto_accept_max_mb),
                            );
                          }
                        }}
                        aria-label="自动接收文件大小阈值（MB）"
                        className="h-7 w-16 [appearance:textfield] rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-1.5 text-center text-xs font-medium text-[var(--lm-text-primary)] tabular-nums focus:border-[var(--lm-brand)] focus:outline-none disabled:opacity-50 [&::-webkit-inner-spin-button]:appearance-none [&::-webkit-outer-spin-button]:appearance-none"
                      />
                      <span>MB 的文件</span>
                    </div>
                    <p className="mt-1 text-xs text-[var(--lm-text-muted)]">
                      {appSettings.desktop_auto_accept_all
                        ? "已开启「全部自动接收」（仍强制检查目标盘剩余空间保护）"
                        : "超过阈值的大文件或文件夹将先询问确认接收或另存为"}
                    </p>
                  </div>
                  <div className="flex shrink-0 items-center gap-2">
                    <span className="text-[11px] text-[var(--lm-text-muted)]">
                      全部自动
                    </span>
                    <Switch
                      checked={appSettings.desktop_auto_accept_all}
                      onChange={(next) =>
                        void onUpdateSettings({ desktop_auto_accept_all: next })
                      }
                      ariaLabel="全部自动接收文件开关"
                    />
                  </div>
                </div>
              </div>
            </section>

            {/* Section 3: 多设备文件接收 */}
            <section>
              <div className="mb-3 flex items-center justify-between gap-2">
                <h2 className="text-xs font-medium text-[var(--lm-text-secondary)]">
                  多设备文件接收
                </h2>
                {activeOwnDevices.length >= 3 ? (
                  <button
                    type="button"
                    disabled={multiDeviceLoading || multiDeviceSaving}
                    onClick={() => void loadMultiDeviceSection()}
                    className="inline-flex h-6 items-center gap-1 rounded px-2 text-[11px] text-[var(--lm-text-muted)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] disabled:opacity-45"
                    aria-label="刷新设备列表"
                  >
                    <RefreshCw
                      size={12}
                      strokeWidth={1.75}
                      className={multiDeviceLoading ? "animate-spin" : ""}
                    />
                    <span>刷新</span>
                  </button>
                ) : null}
              </div>

              <div className="border-t border-b border-[var(--lm-border-subtle)] py-4">
                {multiDeviceLoading && activeOwnDevices.length === 0 ? (
                  <p className="text-xs text-[var(--lm-text-muted)]">
                    正在读取账号设备与接收策略...
                  </p>
                ) : activeOwnDevices.length <= 2 ? (
                  <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-[var(--lm-border-subtle)] bg-[var(--lm-surface)]/65 px-3.5 py-3">
                    <div className="flex min-w-0 flex-1 items-start gap-2.5">
                      <Info
                        size={16}
                        strokeWidth={1.75}
                        className="mt-0.5 shrink-0 text-[var(--lm-text-muted)]"
                      />
                      <p className="text-xs leading-relaxed text-[var(--lm-text-secondary)]">
                        {`当前仅绑定 ${activeOwnDevices.length} 台设备，文件默认点对点直发；绑定 3 台及以上设备后可配置主设备与接收方式`}
                      </p>
                    </div>
                    <button
                      type="button"
                      onClick={() => setDevicesModalOpen(true)}
                      className={actionButtonClass}
                    >
                      管理设备
                    </button>
                  </div>
                ) : (
                  <div className="space-y-4">
                    <div
                      role="radiogroup"
                      aria-label="多设备文件接收模式"
                      className="grid grid-cols-1 gap-1 rounded-lg bg-[var(--lm-surface)] p-1 sm:grid-cols-2"
                    >
                      {(
                        [
                          {
                            id: "primary_device" as const,
                            label: "默认主设备接收",
                          },
                          {
                            id: "ask_all" as const,
                            label: "所有设备均询问接收",
                          },
                        ] as const
                      ).map((opt) => {
                        const selected =
                          (multiDevicePolicy?.mode ?? "primary_device") ===
                          opt.id;
                        return (
                          <button
                            key={opt.id}
                            type="button"
                            role="radio"
                            aria-checked={selected}
                            disabled={multiDeviceSaving}
                            onClick={() => handleChangeMultiDeviceMode(opt.id)}
                            className={`inline-flex h-8 items-center justify-center rounded-md px-3 text-xs font-medium transition disabled:opacity-50 ${
                              selected
                                ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-text-primary)] shadow-xs"
                                : "text-[var(--lm-text-secondary)] hover:text-[var(--lm-text-primary)]"
                            }`}
                          >
                            {opt.label}
                          </button>
                        );
                      })}
                    </div>

                    {(multiDevicePolicy?.mode ?? "primary_device") ===
                    "ask_all" ? (
                      <div className="flex items-start gap-2.5 rounded-lg border border-[var(--lm-border-subtle)] bg-[var(--lm-surface)]/50 px-3.5 py-3">
                        <Info
                          size={15}
                          strokeWidth={1.75}
                          className="mt-0.5 shrink-0 text-[var(--lm-text-muted)]"
                        />
                        <p className="text-xs leading-relaxed text-[var(--lm-text-secondary)]">
                          新文件到达时，所有在线设备都会收到确认提醒；任意一台设备点击接收或下载后，其余设备将自动关闭提醒。
                        </p>
                      </div>
                    ) : (
                      <div className="space-y-4">
                        <div>
                          <div className="mb-2 flex items-center justify-between gap-2">
                            <span className="text-xs font-medium text-[var(--lm-text-primary)]">
                              主设备
                            </span>
                            <span className="text-[11px] text-[var(--lm-text-muted)]">
                              默认选择首个加入的桌面端
                            </span>
                          </div>
                          <div className="space-y-1.5">
                            {activeOwnDevices.map((dev) => {
                              const isPrimary =
                                effectivePrimaryId !== null &&
                                dev.device_id.toLowerCase() ===
                                  effectivePrimaryId.toLowerCase();
                              const DeviceIcon =
                                dev.device_type === "android"
                                  ? Smartphone
                                  : Monitor;
                              return (
                                <button
                                  key={dev.device_id}
                                  type="button"
                                  disabled={multiDeviceSaving}
                                  onClick={() =>
                                    handleSelectPrimaryDevice(dev.device_id)
                                  }
                                  className={`flex w-full items-center justify-between gap-3 rounded-lg border px-3 py-2.5 text-left transition disabled:opacity-60 ${
                                    isPrimary
                                      ? "border-[var(--lm-brand)]/50 bg-[var(--lm-brand-soft)]/55"
                                      : "border-[var(--lm-border-subtle)] bg-[var(--lm-surface-elevated)] hover:bg-[var(--lm-hover)]/55"
                                  }`}
                                >
                                  <div className="flex min-w-0 flex-1 items-center gap-2.5">
                                    <span
                                      className={`inline-flex h-4 w-4 shrink-0 items-center justify-center rounded-full border transition ${
                                        isPrimary
                                          ? "border-[var(--lm-brand)]"
                                          : "border-[var(--lm-border)]"
                                      }`}
                                    >
                                      {isPrimary ? (
                                        <span className="h-2 w-2 rounded-full bg-[var(--lm-brand)]" />
                                      ) : null}
                                    </span>
                                    <DeviceIcon
                                      size={16}
                                      strokeWidth={1.75}
                                      className={`shrink-0 ${
                                        isPrimary
                                          ? "text-[var(--lm-brand-text)]"
                                          : "text-[var(--lm-text-secondary)]"
                                      }`}
                                    />
                                    <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5">
                                      <span className="truncate text-[13px] font-medium text-[var(--lm-text-primary)]">
                                        {dev.device_name}
                                      </span>
                                      {dev.is_current ? (
                                        <span className="shrink-0 rounded bg-[var(--lm-surface)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--lm-text-secondary)]">
                                          本机
                                        </span>
                                      ) : null}
                                      <span className="inline-flex shrink-0 items-center gap-1 text-[11px] text-[var(--lm-text-muted)]">
                                        <span
                                          className={`h-1.5 w-1.5 rounded-full ${
                                            dev.is_online
                                              ? "bg-[#2EA121]"
                                              : "bg-[#9AA0A6]"
                                          }`}
                                        />
                                        {dev.is_online ? "在线" : "离线"}
                                      </span>
                                    </div>
                                  </div>
                                  {isPrimary ? (
                                    <span className="shrink-0 whitespace-nowrap rounded bg-[var(--lm-brand-soft)] px-2 py-0.5 text-[10.5px] font-medium text-[var(--lm-brand-text)]">
                                      主设备
                                    </span>
                                  ) : null}
                                </button>
                              );
                            })}
                          </div>
                        </div>

                        <div className="border-t border-[var(--lm-border-subtle)] pt-4">
                          <div className="mb-2">
                            <div className="text-xs font-medium text-[var(--lm-text-primary)]">
                              副设备主动接收
                            </div>
                            <p className="mt-0.5 text-[11px] leading-relaxed text-[var(--lm-text-muted)]">
                              开启后小于阈值自动下载、超过阈值询问；关闭后仅同步记录并按需点击下载
                            </p>
                          </div>
                          <div className="divide-y divide-[var(--lm-border-subtle)] overflow-hidden rounded-lg border border-[var(--lm-border-subtle)] bg-[var(--lm-surface-elevated)]">
                            {activeOwnDevices
                              .filter(
                                (dev) =>
                                  !effectivePrimaryId ||
                                  dev.device_id.toLowerCase() !==
                                    effectivePrimaryId.toLowerCase(),
                              )
                              .map((dev) => {
                                const enabled = getAutoReceiveOverride(
                                  multiDevicePolicy?.per_device_auto_receive ??
                                    {},
                                  dev.device_id,
                                  false,
                                );
                                const DeviceIcon =
                                  dev.device_type === "android"
                                    ? Smartphone
                                    : Monitor;
                                return (
                                  <div
                                    key={dev.device_id}
                                    className="flex items-center justify-between gap-3 px-3 py-2.5"
                                  >
                                    <div className="flex min-w-0 flex-1 items-start gap-2.5">
                                      <DeviceIcon
                                        size={16}
                                        strokeWidth={1.75}
                                        className="mt-0.5 shrink-0 text-[var(--lm-text-secondary)]"
                                      />
                                      <div className="min-w-0">
                                        <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5">
                                          <span className="truncate text-[13px] text-[var(--lm-text-primary)]">
                                            {dev.device_name}
                                          </span>
                                          {dev.is_current ? (
                                            <span className="shrink-0 rounded bg-[var(--lm-surface)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--lm-text-secondary)]">
                                              本机
                                            </span>
                                          ) : null}
                                          <span className="inline-flex shrink-0 items-center gap-1 text-[11px] text-[var(--lm-text-muted)]">
                                            <span
                                              className={`h-1.5 w-1.5 rounded-full ${
                                                dev.is_online
                                                  ? "bg-[#2EA121]"
                                                  : "bg-[#9AA0A6]"
                                              }`}
                                            />
                                            {dev.is_online ? "在线" : "离线"}
                                          </span>
                                        </div>
                                        <p className="mt-0.5 text-[11px] text-[var(--lm-text-muted)]">
                                          允许主动接收文件 ·{" "}
                                          {enabled
                                            ? "小于阈值自动下载，超过阈值询问"
                                            : "仅同步记录，按需点击下载"}
                                        </p>
                                      </div>
                                    </div>
                                    <Switch
                                      checked={enabled}
                                      disabled={multiDeviceSaving}
                                      onChange={(next) =>
                                        handleToggleSecondaryAutoReceive(
                                          dev.device_id,
                                          next,
                                        )
                                      }
                                      ariaLabel={`允许 ${dev.device_name} 主动接收文件`}
                                    />
                                  </div>
                                );
                              })}
                          </div>
                        </div>
                      </div>
                    )}
                  </div>
                )}
              </div>
            </section>
          </div>
        );

      case "general": {
        const isPresetFont = FONT_PRESETS.some(
          (p) => p.id === appSettings.font_family,
        );
        const scopedHasOverride =
          wallpaperScopeConvId !== "__global__" &&
          wallpaperScopeConvId in appSettings.conv_wallpapers;
        const previewPresetStyle = getWallpaperPresetStyle(
          activeWallpaperForPreview,
          isDark,
        );
        const overrideEntries = Object.entries(appSettings.conv_wallpapers);

        return (
          <div className="space-y-8">
            <section>
              <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
                外观与个性化
              </h2>
              <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
                {/* Theme Mode */}
                <div className="flex flex-wrap items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      外观主题
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      切换界面浅色、深色或跟随系统外观
                    </p>
                  </div>
                  <div className="inline-flex max-w-full flex-wrap items-center gap-1 rounded-lg bg-[var(--lm-surface)] p-1">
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
                              ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-brand-text)] shadow-2xs"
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

                {/* Custom Accent Color */}
                <div className="space-y-3 py-4">
                  <div className="flex flex-wrap items-center justify-between gap-3">
                    <div className="min-w-0">
                      <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                        主题强调色
                      </div>
                      <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                        自定义按钮、选中态与本人发件气泡配色
                      </p>
                    </div>
                    <div className="flex items-center gap-2">
                      <label className="relative inline-flex h-7 w-7 cursor-pointer items-center justify-center overflow-hidden rounded-md border border-[var(--lm-border)]">
                        <input
                          type="color"
                          value={
                            isValidHexColor(appSettings.accent_color)
                              ? appSettings.accent_color
                              : DEFAULT_ACCENT_COLOR
                          }
                          onChange={(e) => {
                            const hex = e.target.value.toLowerCase();
                            setAccentHexDraft(hex);
                            void onUpdateSettings({ accent_color: hex });
                          }}
                          aria-label="自定义强调色取色器"
                          className="h-10 w-10 cursor-pointer border-0 bg-transparent p-0"
                        />
                      </label>
                      <input
                        value={accentHexDraft}
                        onChange={(e) => setAccentHexDraft(e.target.value)}
                        onBlur={() => {
                          const trimmed = accentHexDraft.trim().toLowerCase();
                          if (isValidHexColor(trimmed)) {
                            if (trimmed !== appSettings.accent_color) {
                              void onUpdateSettings({ accent_color: trimmed });
                            }
                          } else {
                            onNotify("请输入有效的 6 位颜色代码，如 #d94826", "error");
                            setAccentHexDraft(appSettings.accent_color);
                          }
                        }}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") {
                            const trimmed = accentHexDraft.trim().toLowerCase();
                            if (isValidHexColor(trimmed)) {
                              void onUpdateSettings({ accent_color: trimmed });
                            } else {
                              onNotify("请输入有效的 6 位颜色代码，如 #d94826", "error");
                              setAccentHexDraft(appSettings.accent_color);
                            }
                          }
                        }}
                        maxLength={7}
                        aria-label="强调色色值"
                        className="h-7 w-22 rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-2 font-mono text-xs text-[var(--lm-text-primary)] uppercase focus:border-[var(--lm-brand)] focus:outline-none"
                      />
                    </div>
                  </div>

                  <div className="flex flex-wrap items-center gap-2">
                    {ACCENT_PRESETS.map((preset) => {
                      const active =
                        appSettings.accent_color.toLowerCase() ===
                        preset.hex.toLowerCase();
                      return (
                        <button
                          key={preset.id}
                          type="button"
                          onClick={() => {
                            setAccentHexDraft(preset.hex);
                            void onUpdateSettings({ accent_color: preset.hex });
                          }}
                          className={`inline-flex h-8 items-center gap-2 rounded-lg border px-2.5 text-xs font-medium transition ${
                            active
                              ? "border-[var(--lm-brand)] bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                              : "border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-surface)] hover:text-[var(--lm-text-primary)]"
                          }`}
                        >
                          <span
                            style={{ backgroundColor: preset.hex }}
                            className="inline-flex h-3.5 w-3.5 items-center justify-center rounded-full text-white"
                          >
                            {active ? <Check size={9} strokeWidth={3} /> : null}
                          </span>
                          <span>{preset.label}</span>
                        </button>
                      );
                    })}
                  </div>
                </div>

                {/* Custom Font Family */}
                <div className="space-y-3 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      界面字体
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      选择常用办公字体，或输入本机已安装的字体名称
                    </p>
                  </div>

                  <div className="grid grid-cols-2 gap-2">
                    {FONT_PRESETS.map((font) => {
                      const active = appSettings.font_family === font.id;
                      return (
                        <button
                          key={font.id}
                          type="button"
                          onClick={() =>
                            void onUpdateSettings({ font_family: font.id })
                          }
                          className={`flex flex-col items-start rounded-lg border px-3 py-2 text-left transition ${
                            active
                              ? "border-[var(--lm-brand)] bg-[var(--lm-brand-soft)]"
                              : "border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] hover:bg-[var(--lm-surface)]"
                          }`}
                        >
                          <span
                            style={{ fontFamily: font.stack }}
                            className={`text-xs font-medium ${
                              active
                                ? "text-[var(--lm-brand-text)]"
                                : "text-[var(--lm-text-primary)]"
                            }`}
                          >
                            {font.label}
                          </span>
                          <span
                            style={{ fontFamily: font.stack }}
                            className="mt-0.5 text-[11px] text-[var(--lm-text-muted)]"
                          >
                            {font.sample}
                          </span>
                        </button>
                      );
                    })}
                  </div>

                  <div className="flex flex-wrap items-center gap-2">
                    <input
                      value={customFontDraft}
                      onChange={(e) => setCustomFontDraft(e.target.value)}
                      placeholder="输入本机字体名，如 HarmonyOS Sans SC、LXGW WenKai"
                      maxLength={80}
                      className="h-8 min-w-[160px] flex-1 rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-2.5 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
                    />
                    <button
                      type="button"
                      disabled={!customFontDraft.trim()}
                      onClick={() => {
                        const name = customFontDraft.trim();
                        if (name) {
                          void onUpdateSettings({ font_family: name });
                        }
                      }}
                      className={actionButtonClass}
                    >
                      应用字体
                    </button>
                    {!isPresetFont ? (
                      <button
                        type="button"
                        onClick={() => {
                          setCustomFontDraft("");
                          void onUpdateSettings({ font_family: "system" });
                        }}
                        className={actionButtonClass}
                      >
                        恢复默认
                      </button>
                    ) : null}
                  </div>
                </div>

                {/* Custom Font Size */}
                <div className="flex flex-wrap items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      聊天字号
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      实时调整聊天消息与输入框文字大小
                    </p>
                  </div>
                  <div className="inline-flex max-w-full flex-wrap items-center gap-1 rounded-lg bg-[var(--lm-surface)] p-1">
                    {FONT_SIZE_OPTIONS.map((opt) => {
                      const active = appSettings.font_size === opt.id;
                      return (
                        <button
                          key={opt.id}
                          type="button"
                          onClick={() =>
                            void onUpdateSettings({ font_size: opt.id })
                          }
                          className={`inline-flex h-7 items-center gap-1 rounded-md px-2.5 text-xs font-medium transition ${
                            active
                              ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-brand-text)] shadow-2xs"
                              : "text-[var(--lm-text-secondary)] hover:text-[var(--lm-text-primary)]"
                          }`}
                        >
                          <span>{opt.label}</span>
                          <span className="text-[10px] opacity-70 tabular-nums">
                            {opt.px}
                          </span>
                        </button>
                      );
                    })}
                  </div>
                </div>

                {/* Chat Wallpaper Customization */}
                <div className="space-y-3.5 py-4">
                  <div className="flex flex-wrap items-center justify-between gap-3">
                    <div className="min-w-0">
                      <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                        聊天背景
                      </div>
                      <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                        支持全局预设、本地图片上传，也可为单个会话单独设置背景
                      </p>
                    </div>
                    <select
                      value={wallpaperScopeConvId}
                      onChange={(e) => setWallpaperScopeConvId(e.target.value)}
                      aria-label="背景生效范围"
                      className="h-8 max-w-44 shrink-0 rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-2.5 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
                    >
                      <option value="__global__">全局默认背景</option>
                      {conversations.map((c) => (
                        <option key={c.conv_id} value={c.conv_id}>
                          会话：{c.title}
                        </option>
                      ))}
                    </select>
                  </div>

                  {/* Mini Live Preview */}
                  <div className="relative h-28 overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] p-3">
                    {activeWallpaperForPreview !== "none" ? (
                      <>
                        {wallpaperPreviewUrl ? (
                          <div
                            style={{
                              backgroundImage: `url("${wallpaperPreviewUrl}")`,
                              backgroundSize: "cover",
                              backgroundPosition: "center",
                              opacity: Math.max(
                                0.05,
                                appSettings.wallpaper_opacity / 100,
                              ),
                              filter:
                                appSettings.wallpaper_blur > 0
                                  ? `blur(${appSettings.wallpaper_blur}px)`
                                  : undefined,
                              transform:
                                appSettings.wallpaper_blur > 0
                                  ? "scale(1.06)"
                                  : undefined,
                            }}
                            className="pointer-events-none absolute inset-0"
                          />
                        ) : previewPresetStyle ? (
                          <div
                            style={{
                              ...previewPresetStyle,
                              opacity: Math.min(
                                1,
                                Math.max(
                                  0.2,
                                  (appSettings.wallpaper_opacity + 40) / 100,
                                ),
                              ),
                              filter:
                                appSettings.wallpaper_blur > 0
                                  ? `blur(${appSettings.wallpaper_blur}px)`
                                  : undefined,
                              transform:
                                appSettings.wallpaper_blur > 0
                                  ? "scale(1.04)"
                                  : undefined,
                            }}
                            className="pointer-events-none absolute inset-0"
                          />
                        ) : null}
                        {isDark && appSettings.wallpaper_dark_dim ? (
                          <div
                            className={`pointer-events-none absolute inset-0 ${
                              wallpaperPreviewUrl
                                ? "bg-[#0e1014]/55"
                                : "bg-[#0e1014]/25"
                            }`}
                          />
                        ) : null}
                      </>
                    ) : null}

                    <div className="relative z-10 flex h-full flex-col justify-center gap-2">
                      <div className="flex justify-start">
                        <span
                          style={{ fontSize: "var(--lm-chat-font-size)" }}
                          className="rounded-lg border border-black/[0.05] bg-[var(--lm-bubble-in)] px-3 py-1.5 text-[var(--lm-text-primary)] shadow-2xs dark:border-white/[0.08]"
                        >
                          下午三点在会议室核对图纸。
                        </span>
                      </div>
                      <div className="flex justify-end">
                        <span
                          style={{ fontSize: "var(--lm-chat-font-size)" }}
                          className="rounded-lg border border-black/[0.05] bg-[var(--lm-bubble-out)] px-3 py-1.5 text-[var(--lm-text-primary)] shadow-2xs dark:border-white/[0.08]"
                        >
                          好的，我整理好清单马上发你。
                        </span>
                      </div>
                    </div>
                  </div>

                  {/* Preset swatches */}
                  <div className="grid grid-cols-3 gap-2 sm:grid-cols-6">
                    {WALLPAPER_PRESETS.map((preset) => {
                      const active = activeWallpaperForPreview === preset.id;
                      return (
                        <button
                          key={preset.id}
                          type="button"
                          onClick={() => void handleSelectWallpaper(preset.id)}
                          className={`flex flex-col items-center gap-1 rounded-lg border p-1.5 transition ${
                            active
                              ? "border-[var(--lm-brand)] bg-[var(--lm-brand-soft)]"
                              : "border-[var(--lm-border)] hover:bg-[var(--lm-surface)]"
                          }`}
                        >
                          <span
                            style={
                              isDark ? preset.previewDark : preset.previewLight
                            }
                            className="h-9 w-full rounded border border-[var(--lm-border-subtle)]"
                          />
                          <span className="truncate text-[10px] text-[var(--lm-text-secondary)]">
                            {preset.label}
                          </span>
                        </button>
                      );
                    })}
                  </div>

                  {/* Upload + Per-conversation reset */}
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2">
                      <button
                        type="button"
                        disabled={wallpaperUploading}
                        onClick={() => void handleUploadWallpaper()}
                        className={`${actionButtonClass} gap-1.5`}
                      >
                        <Upload size={13} strokeWidth={1.75} />
                        {wallpaperUploading ? "导入中..." : "上传本地图片"}
                      </button>
                      {scopedHasOverride ? (
                        <button
                          type="button"
                          onClick={() =>
                            void handleClearConvWallpaperOverride(
                              wallpaperScopeConvId,
                            )
                          }
                          className={`${actionButtonClass} gap-1.5`}
                        >
                          <RotateCcw size={13} strokeWidth={1.75} />
                          恢复跟随全局
                        </button>
                      ) : null}
                    </div>
                    {activeWallpaperForPreview.startsWith("image:") ? (
                      <span className="text-[11px] text-[var(--lm-text-muted)]">
                        已使用本地背景图片
                      </span>
                    ) : null}
                  </div>

                  {/* Opacity, Blur & Dark Mode Scrim */}
                  <div className="grid grid-cols-1 gap-3 rounded-lg bg-[var(--lm-canvas-subtle)] p-3 sm:grid-cols-2">
                    <label className="block text-xs">
                      <div className="mb-1 flex items-center justify-between text-[var(--lm-text-secondary)]">
                        <span>背景透明度</span>
                        <span className="tabular-nums text-[var(--lm-text-muted)]">
                          {appSettings.wallpaper_opacity}%
                        </span>
                      </div>
                      <input
                        type="range"
                        min={10}
                        max={100}
                        step={5}
                        value={appSettings.wallpaper_opacity}
                        onChange={(e) =>
                          void onUpdateSettings({
                            wallpaper_opacity: Number(e.target.value),
                          })
                        }
                        className="w-full accent-[var(--lm-brand)]"
                      />
                    </label>

                    <label className="block text-xs">
                      <div className="mb-1 flex items-center justify-between text-[var(--lm-text-secondary)]">
                        <span>背景模糊度</span>
                        <span className="tabular-nums text-[var(--lm-text-muted)]">
                          {appSettings.wallpaper_blur}px
                        </span>
                      </div>
                      <input
                        type="range"
                        min={0}
                        max={20}
                        step={1}
                        value={appSettings.wallpaper_blur}
                        onChange={(e) =>
                          void onUpdateSettings({
                            wallpaper_blur: Number(e.target.value),
                          })
                        }
                        className="w-full accent-[var(--lm-brand)]"
                      />
                    </label>

                    <div className="flex items-center justify-between gap-3 sm:col-span-2">
                      <span className="text-xs text-[var(--lm-text-secondary)]">
                        深色模式下自动压暗背景，保持文字清晰可读
                      </span>
                      <Switch
                        checked={appSettings.wallpaper_dark_dim}
                        onChange={(next) =>
                          void onUpdateSettings({ wallpaper_dark_dim: next })
                        }
                        ariaLabel="深色模式自动压暗背景"
                      />
                    </div>
                  </div>

                  {overrideEntries.length > 0 ? (
                    <div className="flex flex-wrap items-center gap-1.5 text-[11px] text-[var(--lm-text-muted)]">
                      <span>已单独设置背景的会话：</span>
                      {overrideEntries.map(([cid]) => {
                        const title =
                          conversations.find((c) => c.conv_id === cid)?.title ??
                          cid;
                        return (
                          <button
                            key={cid}
                            type="button"
                            onClick={() =>
                              void handleClearConvWallpaperOverride(cid)
                            }
                            title="点击恢复跟随全局背景"
                            className="inline-flex items-center gap-1 rounded bg-[var(--lm-surface)] px-2 py-0.5 text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                          >
                            <span>{title}</span>
                            <span className="opacity-65">×</span>
                          </button>
                        );
                      })}
                    </div>
                  ) : null}
                </div>

                {/* Idle Canvas Minimalist Quote */}
                <div className="space-y-2.5 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      空白页寄语
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      未选中会话且未设置图片壁纸时居中展示，留空使用默认文案
                    </p>
                  </div>
                  <div className="flex flex-wrap items-center gap-2">
                    <input
                      type="text"
                      value={emptyQuoteDraft}
                      onChange={(e) => setEmptyQuoteDraft(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") {
                          e.currentTarget.blur();
                          const trimmed = emptyQuoteDraft.trim();
                          if (trimmed !== appSettings.empty_state_quote) {
                            void onUpdateSettings({
                              empty_state_quote: trimmed,
                            });
                          }
                        }
                      }}
                      placeholder={DEFAULT_EMPTY_STATE_QUOTE}
                      maxLength={160}
                      className="h-8 min-w-[200px] flex-1 rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-2.5 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
                    />
                    <button
                      type="button"
                      disabled={
                        emptyQuoteDraft.trim() === appSettings.empty_state_quote
                      }
                      onClick={() => {
                        const trimmed = emptyQuoteDraft.trim();
                        void onUpdateSettings({ empty_state_quote: trimmed });
                      }}
                      className={actionButtonClass}
                    >
                      保存
                    </button>
                    {appSettings.empty_state_quote ? (
                      <button
                        type="button"
                        onClick={() => {
                          setEmptyQuoteDraft("");
                          void onUpdateSettings({ empty_state_quote: "" });
                        }}
                        className={actionButtonClass}
                      >
                        恢复默认
                      </button>
                    ) : null}
                  </div>
                </div>
              </div>
            </section>

            <section>
              <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
                聊天与输入
              </h2>
              <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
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
                  <div className="inline-flex max-w-full flex-wrap items-center gap-1 rounded-lg bg-[var(--lm-surface)] p-1">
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
                              ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-brand-text)] shadow-2xs"
                              : "text-[var(--lm-text-secondary)] hover:text-[var(--lm-text-primary)]"
                          }`}
                        >
                          {opt.label}
                        </button>
                      );
                    })}
                  </div>
                </div>

                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      发送已读回执
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      关闭后，阅读同事发来的消息将不再向对方反馈「已读」标记
                    </p>
                  </div>
                  <Switch
                    checked={appSettings.send_read_receipts}
                    onChange={(next) =>
                      void onUpdateSettings({ send_read_receipts: next })
                    }
                    ariaLabel="发送已读回执"
                  />
                </div>
              </div>
            </section>

            <section>
              <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
                系统与启动
              </h2>
              <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      无操作自动切为「离开」
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      长时间未操作时自动切换为离开状态，恢复操作后切回在线
                    </p>
                  </div>
                  <select
                    value={appSettings.auto_away_minutes}
                    onChange={(e) =>
                      void onUpdateSettings({
                        auto_away_minutes: Number(e.target.value),
                      })
                    }
                    className="h-8 min-w-24 shrink-0 whitespace-nowrap rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-2.5 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
                  >
                    <option value={0}>关闭</option>
                    <option value={5}>5 分钟</option>
                    <option value={10}>10 分钟</option>
                    <option value={15}>15 分钟</option>
                    <option value={30}>30 分钟</option>
                  </select>
                </div>

                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      开机自动启动
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      登录系统后自动启动 Rete
                    </p>
                  </div>
                  <Switch
                    checked={appSettings.auto_start}
                    onChange={(next) =>
                      void onUpdateSettings({ auto_start: next })
                    }
                    ariaLabel="开机自动启动"
                  />
                </div>

                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      开机自启时静默隐藏至系统托盘
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      启动后在系统托盘后台运行，不弹出主窗口
                    </p>
                  </div>
                  <Switch
                    checked={appSettings.silent_start_to_tray}
                    disabled={!appSettings.auto_start}
                    onChange={(next) =>
                      void onUpdateSettings({ silent_start_to_tray: next })
                    }
                    ariaLabel="静默启动到托盘"
                  />
                </div>

                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      关闭主窗口时
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      最小化到系统托盘并释放界面内存，后台继续收发消息
                    </p>
                  </div>
                  <span className="shrink-0 rounded-md bg-[var(--lm-surface)] px-2.5 py-1 text-xs text-[var(--lm-text-secondary)]">
                    最小化到托盘
                  </span>
                </div>
              </div>
            </section>
          </div>
        );
      }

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
                    className={`${actionButtonClass} gap-1.5`}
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
                      className={actionButtonClass}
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
                  className={`${actionButtonClass} gap-1.5`}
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

      case "notifications": {
        const effectiveStyle: NotifyStyle = !appSettings.desktop_notify
          ? "silent"
          : appSettings.notify_style;

        const styleOptions: Array<{
          id: NotifyStyle;
          label: string;
          badge?: string;
          desc: string;
          icon: typeof Bell;
        }> = [
          {
            id: "popup",
            label: "桌面通知卡片",
            badge: "默认",
            desc: "右下角弹出紧凑消息卡片，支持点击直达会话与自动淡出",
            icon: MessageSquare,
          },
          {
            id: "taskbar_only",
            label: "仅任务栏闪烁",
            badge: "隐私推荐",
            desc: "不弹桌面浮窗，仅高亮闪烁任务栏图标，点击窗口自动停止",
            icon: AppWindow,
          },
          {
            id: "tray_only",
            label: "仅托盘图标闪烁",
            badge: "极简隐私",
            desc: "不弹窗、不闪任务栏，仅在系统托盘轻微闪烁提示未读",
            icon: Bell,
          },
          {
            id: "silent",
            label: "静默模式",
            desc: "关闭桌面视觉提醒，仅保留应用内未读红点",
            icon: BellOff,
          },
        ];

        return (
          <div className="space-y-8">
            <section>
              <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
                消息提醒与防窥屏
              </h2>
              <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
                <div className="space-y-3 py-4">
                  <div className="flex flex-wrap items-center justify-between gap-3">
                    <div className="min-w-0">
                      <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                        新消息提醒方式
                      </div>
                      <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                        当前停留在对应会话时不重复打扰；忙碌或勿扰状态下自动降级提醒
                      </p>
                    </div>
                    <button
                      type="button"
                      disabled={effectiveStyle === "silent"}
                      onClick={() => {
                        if (isTauriRuntime()) {
                          void limesApi
                            .previewDesktopNotification(effectiveStyle)
                            .catch((e) => onNotify(String(e), "error"));
                        } else {
                          onNotify("桌面通知预览需在客户端中运行");
                        }
                      }}
                      className={`${actionButtonClass} gap-1.5`}
                    >
                      <Bell size={13} strokeWidth={1.75} />
                      测试提醒
                    </button>
                  </div>

                  <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                    {styleOptions.map((opt) => {
                      const Icon = opt.icon;
                      const active = effectiveStyle === opt.id;
                      return (
                        <button
                          key={opt.id}
                          type="button"
                          onClick={() =>
                            void onUpdateSettings({
                              notify_style: opt.id,
                              desktop_notify: opt.id !== "silent",
                            })
                          }
                          className={`flex items-start gap-2.5 rounded-lg border p-3 text-left transition ${
                            active
                              ? "border-[var(--lm-brand)] bg-[var(--lm-brand-soft)]"
                              : "border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] hover:bg-[var(--lm-surface)]"
                          }`}
                        >
                          <span
                            className={`mt-0.5 inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-md ${
                              active
                                ? "bg-[var(--lm-brand)] text-[var(--lm-brand-fg)]"
                                : "bg-[var(--lm-surface)] text-[var(--lm-text-secondary)]"
                            }`}
                          >
                            <Icon size={15} strokeWidth={1.75} />
                          </span>
                          <div className="min-w-0 flex-1">
                            <div className="flex items-center gap-1.5">
                              <span
                                className={`text-xs font-medium ${
                                  active
                                    ? "text-[var(--lm-brand-text)]"
                                    : "text-[var(--lm-text-primary)]"
                                }`}
                              >
                                {opt.label}
                              </span>
                              {opt.badge ? (
                                <span
                                  className={`rounded px-1.5 py-0 text-[10px] leading-4 font-medium ${
                                    active
                                      ? "bg-[var(--lm-brand)]/15 text-[var(--lm-brand-text)]"
                                      : "bg-[var(--lm-surface)] text-[var(--lm-text-muted)]"
                                  }`}
                                >
                                  {opt.badge}
                                </span>
                              ) : null}
                            </div>
                            <p className="mt-1 text-[11px] leading-relaxed text-[var(--lm-text-muted)]">
                              {opt.desc}
                            </p>
                          </div>
                        </button>
                      );
                    })}
                  </div>
                </div>

                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      新消息与提醒提示音
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      未开启免打扰的会话收到消息或紧急提醒时播放提示音
                    </p>
                  </div>
                  <Switch
                    checked={appSettings.notify_sound}
                    onChange={(next) =>
                      void onUpdateSettings({ notify_sound: next })
                    }
                    ariaLabel="新消息提示音"
                  />
                </div>

                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      防窥屏：隐藏弹窗消息正文
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      锁屏或开启防窥屏时，通知卡片仅提示发件人与新消息，不展示正文内容
                    </p>
                  </div>
                  <Switch
                    checked={appSettings.hide_preview}
                    onChange={(next) =>
                      void onUpdateSettings({ hide_preview: next })
                    }
                    ariaLabel="隐藏通知消息正文"
                  />
                </div>
              </div>
            </section>

            <section>
              <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
                紧急提醒与自动回复
              </h2>
              <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      允许接收震动强提醒弹窗
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      主窗口收起至系统托盘时也能弹出置顶提醒卡片
                    </p>
                  </div>
                  <Switch
                    checked={appSettings.allow_nudge}
                    onChange={(next) =>
                      void onUpdateSettings({ allow_nudge: next })
                    }
                    ariaLabel="允许接收震动强提醒弹窗"
                  />
                </div>

                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      忙碌 / 勿扰时自动静默降级
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      投屏汇报或开启勿扰时，拦截置顶弹窗与响铃避免打扰
                    </p>
                  </div>
                  <Switch
                    checked={appSettings.nudge_silence_when_busy}
                    disabled={!appSettings.allow_nudge}
                    onChange={(next) =>
                      void onUpdateSettings({ nudge_silence_when_busy: next })
                    }
                    ariaLabel="忙碌或勿扰静默降级"
                  />
                </div>

                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                      提醒卡片微抖动与效果预览
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      控制置顶提醒卡片弹出时的轻微抖动动效
                    </p>
                  </div>
                  <div className="flex shrink-0 items-center gap-3">
                    <button
                      type="button"
                      disabled={!appSettings.allow_nudge}
                      onClick={() => {
                        if (isTauriRuntime()) {
                          void limesApi.previewNudgePopup().catch((e) => onNotify(String(e), "error"));
                        } else {
                          onNotify("震动置顶卡片预览需在桌面端运行");
                        }
                      }}
                      className={`${actionButtonClass} gap-1`}
                    >
                      <BellRing size={13} strokeWidth={1.75} />
                      预览卡片
                    </button>
                    <Switch
                      checked={appSettings.nudge_shake}
                      disabled={!appSettings.allow_nudge}
                      onChange={(next) =>
                        void onUpdateSettings({ nudge_shake: next })
                      }
                      ariaLabel="提醒卡片微抖动"
                    />
                  </div>
                </div>

                <div className="flex items-center justify-between gap-4 py-4">
                  <div className="min-w-0">
                    <div className="flex items-center gap-2 text-[13.5px] text-[var(--lm-text-primary)]">
                      <span>离开 / 忙碌自动回复</span>
                      {appSettings.auto_reply_enabled ? (
                        <span className="rounded bg-[var(--lm-brand-soft)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--lm-brand-text)]">
                          已开启
                        </span>
                      ) : null}
                    </div>
                    <p className="mt-0.5 truncate text-xs text-[var(--lm-text-muted)]">
                      {appSettings.auto_reply_enabled && appSettings.auto_reply_message
                        ? appSettings.auto_reply_message
                        : "处于「离开」「忙碌」或「勿扰」时自动向来信同事回复说明"}
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={() => setAutoReplyModalOpen(true)}
                    className={actionButtonClass}
                  >
                    设置
                  </button>
                </div>
              </div>
            </section>
          </div>
        );
      }

      case "shortcuts": {
        const statusById = new Map(shortcutStatuses.map((s) => [s.id, s]));
        const lockStatus = statusById.get("quick_lock");
        const showStatus = statusById.get("show_main_window");
        const screenshotStatus = statusById.get("screenshot");
        const hideScreenshotStatus = statusById.get("hide_screenshot");

        const localRows = [
          { label: "全局搜索（联系人、群聊、消息与文件）", keys: "Ctrl + K / Ctrl + F" },
          { label: "选择并发送文件", keys: "Ctrl + O" },
          { label: "切换到消息 / 通讯录 / 传输 / 工作台 / 设置", keys: "Alt + 1 ~ 5" },
        ];

        return (
          <div className="space-y-8">
            <section>
              <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
                全局快捷键
              </h2>
              <div className="space-y-3 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-canvas-subtle)] p-4 text-xs">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <div className="min-w-0">
                    <div className="flex flex-wrap items-center gap-2 text-[13px] font-medium text-[var(--lm-text-primary)]">
                      <span>一键安全锁屏</span>
                      {renderShortcutStatusBadge(lockStatus)}
                    </div>
                  </div>
                  <ShortcutRecorderInput
                    id="quick_lock"
                    value={lockShortcutDraft}
                    placeholder="Ctrl+Alt+Shift+L"
                    ariaLabel="一键安全锁屏快捷键"
                    recording={recordingShortcutId === "quick_lock"}
                    onStartRecording={(id) => setRecordingShortcutId(id)}
                    onStopRecording={(id) =>
                      setRecordingShortcutId((prev) => (prev === id ? null : prev))
                    }
                    onChange={setLockShortcutDraft}
                  />
                </div>

                <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--lm-border-subtle)] pt-3">
                  <div className="min-w-0">
                    <div className="flex flex-wrap items-center gap-2 text-[13px] font-medium text-[var(--lm-text-primary)]">
                      <span>唤起 / 显示主窗口</span>
                      {renderShortcutStatusBadge(showStatus)}
                    </div>
                  </div>
                  <ShortcutRecorderInput
                    id="show_main"
                    value={showMainShortcutDraft}
                    placeholder="Ctrl+Alt+W"
                    ariaLabel="唤起主窗口快捷键"
                    recording={recordingShortcutId === "show_main"}
                    onStartRecording={(id) => setRecordingShortcutId(id)}
                    onStopRecording={(id) =>
                      setRecordingShortcutId((prev) => (prev === id ? null : prev))
                    }
                    onChange={setShowMainShortcutDraft}
                  />
                </div>

                <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--lm-border-subtle)] pt-3">
                  <div className="min-w-0">
                    <div className="flex flex-wrap items-center gap-2 text-[13px] font-medium text-[var(--lm-text-primary)]">
                      <span>屏幕截图</span>
                      {renderShortcutStatusBadge(screenshotStatus)}
                    </div>
                  </div>
                  <ShortcutRecorderInput
                    id="screenshot"
                    value={screenshotShortcutDraft}
                    placeholder="Ctrl+Alt+A"
                    ariaLabel="屏幕截图快捷键"
                    recording={recordingShortcutId === "screenshot"}
                    onStartRecording={(id) => setRecordingShortcutId(id)}
                    onStopRecording={(id) =>
                      setRecordingShortcutId((prev) => (prev === id ? null : prev))
                    }
                    onChange={setScreenshotShortcutDraft}
                  />
                </div>

                <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--lm-border-subtle)] pt-3">
                  <div className="min-w-0">
                    <div className="flex flex-wrap items-center gap-2 text-[13px] font-medium text-[var(--lm-text-primary)]">
                      <span>隐藏主窗截图</span>
                      {renderShortcutStatusBadge(hideScreenshotStatus)}
                    </div>
                  </div>
                  <ShortcutRecorderInput
                    id="hide_screenshot"
                    value={hideScreenshotShortcutDraft}
                    placeholder="Ctrl+Alt+Shift+A"
                    ariaLabel="隐藏主窗截图快捷键"
                    recording={recordingShortcutId === "hide_screenshot"}
                    onStartRecording={(id) => setRecordingShortcutId(id)}
                    onStopRecording={(id) =>
                      setRecordingShortcutId((prev) => (prev === id ? null : prev))
                    }
                    onChange={setHideScreenshotShortcutDraft}
                  />
                </div>

                <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--lm-border-subtle)] pt-3">
                  <span className="text-[11px] text-[var(--lm-text-muted)]">
                    点击录制框按下组合键 · Esc 取消 · Backspace 清空停用
                  </span>
                  <button
                    type="button"
                    disabled={savingShortcuts}
                    onClick={() => void handleSaveShortcuts()}
                    className="inline-flex h-8 items-center rounded-md bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
                  >
                    {savingShortcuts ? "保存中..." : "保存并生效"}
                  </button>
                </div>
              </div>
            </section>

            <section>
              <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
                应用内快捷键
              </h2>
              <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
                {localRows.map((row) => (
                  <div
                    key={row.label}
                    className="flex items-center justify-between gap-4 py-3.5"
                  >
                    <span className="text-[13.5px] text-[var(--lm-text-primary)]">
                      {row.label}
                    </span>
                    <kbd className="shrink-0 rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-2.5 py-1 font-mono text-[11px] text-[var(--lm-text-secondary)]">
                      {row.keys}
                    </kbd>
                  </div>
                ))}
              </div>
            </section>
          </div>
        );
      }

      case "about": {
        const currentVer = updateStatus?.current_version ?? "0.1.1";
        const available = updateStatus?.available_update ?? null;
        const shared = updateStatus?.shared_release ?? null;
        const phase = updateStatus?.download_phase ?? "idle";
        const dlBytes = updateStatus?.downloaded_bytes ?? 0;
        const totalBytes =
          updateStatus?.total_bytes || available?.file_size || 0;
        const dlPercent =
          totalBytes > 0
            ? Math.min(100, Math.round((dlBytes / totalBytes) * 100))
            : 0;

        const handleCheckClick = async () => {
          setCheckingUpdate(true);
          try {
            await onCheckUpdates();
          } finally {
            setCheckingUpdate(false);
          }
        };

        const handleDownloadClick = async () => {
          setUpdateActionBusy(true);
          try {
            await onDownloadUpdate();
          } finally {
            setUpdateActionBusy(false);
          }
        };

        const handleApplyClick = async () => {
          setUpdateActionBusy(true);
          try {
            await onApplyUpdate();
          } finally {
            setUpdateActionBusy(false);
          }
        };

        const handlePickInstaller = async () => {
          if (pickingReleaseFile) return;
          if (!isTauriRuntime()) {
            onNotify("选择安装包需在桌面客户端中运行");
            return;
          }
          setPickingReleaseFile(true);
          try {
            const picked = await limesApi.pickUpdateInstallerFile();
            if (picked) setImportPackagePath(picked);
          } catch (err) {
            onNotify(`选择安装包失败：${String(err)}`, "error");
          } finally {
            setPickingReleaseFile(false);
          }
        };

        const handlePickManifest = async () => {
          if (pickingReleaseFile) return;
          if (!isTauriRuntime()) {
            onNotify("选择更新清单需在桌面客户端中运行");
            return;
          }
          setPickingReleaseFile(true);
          try {
            const picked = await limesApi.pickUpdateManifestFile();
            if (picked) setImportManifestPath(picked);
          } catch (err) {
            onNotify(`选择更新清单失败：${String(err)}`, "error");
          } finally {
            setPickingReleaseFile(false);
          }
        };

        const handleSubmitImport = async () => {
          const pkg = importPackagePath.trim();
          const mf = importManifestPath.trim();
          if (!pkg || !mf) {
            onNotify("请先选择安装包与对应的更新清单文件", "error");
            return;
          }
          if (!/\.(exe|msi)$/i.test(pkg)) {
            onNotify("安装包文件须为 .exe 或 .msi 格式", "error");
            return;
          }
          if (!/\.json$/i.test(mf)) {
            onNotify("更新清单文件须为 .json 格式", "error");
            return;
          }
          setImportingRelease(true);
          try {
            const ok = await onImportRelease(pkg, mf);
            if (ok) {
              setImportPanelOpen(false);
              setImportPackagePath("");
              setImportManifestPath("");
            }
          } finally {
            setImportingRelease(false);
          }
        };

        return (
          <div className="space-y-8">
            <section className="flex flex-wrap items-center justify-between gap-4 border-b border-[var(--lm-border-subtle)] pb-6">
              <div className="flex min-w-0 items-center gap-4">
                <button
                  type="button"
                  onClick={handleAboutLogoClick}
                  aria-label="Rete"
                  className="inline-flex shrink-0 items-center justify-center rounded-2xl transition-transform active:scale-[0.95] focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--lm-brand)]/40"
                >
                  <BrandLogo size="lg" />
                </button>
                <div className="min-w-0">
                  <div className="flex items-center gap-2">
                    <h2 className="text-base font-semibold text-[var(--lm-text-primary)]">
                      Rete
                    </h2>
                    <span className="rounded bg-[var(--lm-surface)] px-1.5 py-0.5 font-mono text-[11px] text-[var(--lm-text-secondary)]">
                      v{currentVer}
                    </span>
                  </div>
                  <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                    局域网即时通讯客户端
                  </p>
                </div>
              </div>
              <button
                type="button"
                disabled={checkingUpdate}
                onClick={() => void handleCheckClick()}
                className={`${actionButtonClass} gap-1.5`}
              >
                <RefreshCw
                  size={13}
                  strokeWidth={1.75}
                  className={checkingUpdate ? "animate-spin" : ""}
                />
                {checkingUpdate ? "检查中..." : "检查更新"}
              </button>
            </section>

            {/* Section 1: 局域网软件更新 */}
            <section>
              <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
                软件更新
              </h2>

              {available ? (
                <div className="space-y-3 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-canvas-subtle)] p-4">
                  <div className="flex flex-wrap items-start justify-between gap-3">
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-2">
                        <ArrowUpCircle
                          size={16}
                          strokeWidth={1.75}
                          className="shrink-0 text-[var(--lm-brand-text)]"
                        />
                        <span className="text-sm font-semibold text-[var(--lm-text-primary)]">
                          发现新版本 v{available.version}
                        </span>
                        <span className="inline-flex items-center gap-1 rounded bg-[#E8F8E7] px-1.5 py-0.5 text-[10px] font-medium text-[#1D7F14] dark:bg-[#1D3521] dark:text-[#6CD368]">
                          <ShieldCheck size={11} strokeWidth={1.75} />
                          已通过安全校验
                        </span>
                      </div>
                      <p className="mt-1 min-w-0 [overflow-wrap:anywhere] text-xs text-[var(--lm-text-muted)]">
                        {available.file_name} · {formatBytes(available.file_size)}
                        {updateStatus && updateStatus.available_seeder_count > 0
                          ? ` · 局域网内 ${updateStatus.available_seeder_count} 台设备可获取`
                          : ""}
                      </p>
                    </div>

                    {phase === "ready_to_install" ? (
                      <button
                        type="button"
                        disabled={updateActionBusy}
                        onClick={() => void handleApplyClick()}
                        className="inline-flex h-8 shrink-0 items-center gap-1.5 rounded-md bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
                      >
                        <RotateCcw size={13} strokeWidth={1.75} />
                        {updateActionBusy ? "准备重启..." : "立即重启更新"}
                      </button>
                    ) : phase === "downloading" || phase === "verifying" ? (
                      <button
                        type="button"
                        disabled={updateActionBusy}
                        onClick={() => {
                          if (updateActionBusy) return;
                          setUpdateActionBusy(true);
                          void onCancelUpdateDownload().finally(() =>
                            setUpdateActionBusy(false),
                          );
                        }}
                        className={actionButtonClass}
                      >
                        暂停
                      </button>
                    ) : (
                      <button
                        type="button"
                        disabled={updateActionBusy}
                        onClick={() => void handleDownloadClick()}
                        className="inline-flex h-8 shrink-0 items-center gap-1.5 rounded-md bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
                      >
                        <Download size={13} strokeWidth={1.75} />
                        {phase === "failed" ? "重试获取" : "获取更新"}
                      </button>
                    )}
                  </div>

                  {available.changelog.trim() ? (
                    <div className="rounded-md bg-[var(--lm-surface-elevated)] px-3 py-2.5 text-xs leading-relaxed whitespace-pre-wrap text-[var(--lm-text-secondary)] [overflow-wrap:anywhere]">
                      {available.changelog}
                    </div>
                  ) : null}

                  {phase === "downloading" || phase === "verifying" ? (
                    <div className="space-y-1.5">
                      <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-[var(--lm-text-secondary)] tabular-nums">
                        <span>
                          {phase === "verifying"
                            ? "下载完成，正在进行安全校验..."
                            : "正在从局域网获取安装包..."}
                        </span>
                        <span>
                          {formatBytes(dlBytes)} / {formatBytes(totalBytes)} ({dlPercent}%)
                        </span>
                      </div>
                      <div className="h-1.5 w-full overflow-hidden rounded-full bg-[var(--lm-surface)]">
                        <div
                          style={{
                            width: `${phase === "verifying" ? 100 : dlPercent}%`,
                          }}
                          className="h-full rounded-full bg-[var(--lm-brand)] transition-all duration-150"
                        />
                      </div>
                    </div>
                  ) : null}

                  {phase === "ready_to_install" ? (
                    <div className="flex items-center gap-2 rounded-md bg-[#E8F8E7]/70 px-3 py-2 text-xs text-[#1D7F14] dark:bg-[#1D3521]/70 dark:text-[#6CD368]">
                      <CheckCircle2 size={14} strokeWidth={1.75} className="shrink-0" />
                      <span>
                        安装包已就绪并通过安全校验。点击「立即重启更新」前将自动保存本地数据，再启动安装程序。
                      </span>
                    </div>
                  ) : null}

                  {phase === "failed" && updateStatus?.last_error ? (
                    <div className="flex items-start gap-2 rounded-md bg-[#FDECEC] px-3 py-2 text-xs text-[#D83931] dark:bg-[#3A1E20] dark:text-[#FF827D]">
                      <AlertCircle size={14} strokeWidth={1.75} className="mt-0.5 shrink-0" />
                      <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">
                        {updateStatus.last_error}
                      </span>
                    </div>
                  ) : null}
                </div>
              ) : (
                <div className="flex items-center justify-between gap-4 rounded-lg border border-[var(--lm-border-subtle)] bg-[var(--lm-canvas-subtle)] px-4 py-3.5 text-xs">
                  <div className="flex min-w-0 items-center gap-2 text-[var(--lm-text-secondary)]">
                    <CheckCircle2
                      size={15}
                      strokeWidth={1.75}
                      className="shrink-0 text-[#2EA121]"
                    />
                    <span>当前已是局域网内最新版本（v{currentVer}）</span>
                  </div>
                </div>
              )}
            </section>

            {/* Section 2: 局域网内部分发安装包 */}
            <section>
              <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
                局域网版本分发
              </h2>
              <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
                <div className="py-4">
                  <div className="flex flex-wrap items-center justify-between gap-3">
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-2 text-[13.5px] text-[var(--lm-text-primary)]">
                        <span>分享已校验的新版本安装包</span>
                        {shared ? (
                          <span className="inline-flex items-center gap-1 rounded bg-[var(--lm-brand-soft)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--lm-brand-text)]">
                            <Share2 size={10} strokeWidth={1.75} />
                            正在分享 v{shared.version}
                          </span>
                        ) : null}
                      </div>
                      <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                        导入新版本安装包与配套更新清单，通过安全校验后自动向在线同事推送更新提示
                      </p>
                    </div>
                    <div className="flex shrink-0 items-center gap-2">
                      {shared ? (
                        <button
                          type="button"
                          disabled={updateActionBusy}
                          onClick={() => {
                            if (updateActionBusy) return;
                            setUpdateActionBusy(true);
                            void onClearSharedRelease().finally(() =>
                              setUpdateActionBusy(false),
                            );
                          }}
                          className={`${actionButtonClass} gap-1.5 text-[#D83931] dark:text-[#FF827D]`}
                        >
                          <Trash2 size={13} strokeWidth={1.75} />
                          停止分享
                        </button>
                      ) : null}
                      <button
                        type="button"
                        onClick={() => setImportPanelOpen((v) => !v)}
                        className={`${actionButtonClass} gap-1.5`}
                      >
                        <Upload size={13} strokeWidth={1.75} />
                        {importPanelOpen ? "收起" : "导入安装包"}
                      </button>
                    </div>
                  </div>

                  {shared ? (
                    <div className="mt-3 flex flex-wrap items-center justify-between gap-2 rounded-md bg-[var(--lm-canvas-subtle)] px-3 py-2 text-xs text-[var(--lm-text-secondary)]">
                      <div className="flex min-w-0 items-center gap-2">
                        <FileCheck2
                          size={14}
                          strokeWidth={1.75}
                          className="shrink-0 text-[#2EA121]"
                        />
                        <span className="truncate font-medium text-[var(--lm-text-primary)]">
                          {shared.file_name}
                        </span>
                        <span className="shrink-0 text-[11px] text-[var(--lm-text-muted)]">
                          {formatBytes(shared.file_size)}
                        </span>
                      </div>
                      <span className="shrink-0 text-[11px] text-[#1D7F14] dark:text-[#6CD368]">
                        已通过安全校验
                      </span>
                    </div>
                  ) : null}

                  {importPanelOpen ? (
                    <div className="mt-3 space-y-3 rounded-lg bg-[var(--lm-canvas-subtle)] p-4">
                      <div className="space-y-2">
                        <div className="flex items-center justify-between gap-2">
                          <span className="text-xs text-[var(--lm-text-secondary)]">
                            1. 新版本安装包（.exe / .msi）
                          </span>
                          <button
                            type="button"
                            onClick={() => void handlePickInstaller()}
                            className={actionButtonClass}
                          >
                            选择安装包
                          </button>
                        </div>
                        <input
                          value={importPackagePath}
                          onChange={(e) => setImportPackagePath(e.target.value)}
                          placeholder="选择本地安装包路径"
                          className="h-8 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-2.5 font-mono text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
                        />
                      </div>

                      <div className="space-y-2">
                        <div className="flex items-center justify-between gap-2">
                          <span className="text-xs text-[var(--lm-text-secondary)]">
                            2. 配套更新清单（.limes-release.json）
                          </span>
                          <button
                            type="button"
                            onClick={() => void handlePickManifest()}
                            className={actionButtonClass}
                          >
                            选择清单
                          </button>
                        </div>
                        <input
                          value={importManifestPath}
                          onChange={(e) => setImportManifestPath(e.target.value)}
                          placeholder="选择对应的更新清单文件路径"
                          className="h-8 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-2.5 font-mono text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
                        />
                      </div>

                      <div className="flex flex-wrap items-center justify-between gap-3 pt-1">
                        <span className="text-[11px] text-[var(--lm-text-muted)]">
                          仅通过安全校验的官方安装包允许在局域网内分发
                        </span>
                        <button
                          type="button"
                          disabled={
                            importingRelease ||
                            !importPackagePath.trim() ||
                            !importManifestPath.trim()
                          }
                          onClick={() => void handleSubmitImport()}
                          className="inline-flex h-8 shrink-0 items-center justify-center rounded-md bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
                        >
                          {importingRelease ? "校验中..." : "校验并开启分享"}
                        </button>
                      </div>
                    </div>
                  ) : null}
                </div>
              </div>
            </section>

            {/* Section 3: 设备与诊断 */}
            <section>
              <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
                设备与诊断
              </h2>
              <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)] text-[13px]">
                <div className="flex items-center justify-between gap-4 py-3.5">
                  <span className="text-[var(--lm-text-secondary)]">
                    当前版本
                  </span>
                  <span className="font-mono text-xs text-[var(--lm-text-primary)]">
                    {currentVer}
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
                <div className="flex flex-wrap items-center justify-between gap-2 py-3.5">
                  <span className="text-[var(--lm-text-secondary)]">
                    通信地址
                  </span>
                  <span className="min-w-0 break-all text-right font-mono text-xs text-[var(--lm-text-primary)]">
                    {networkStatus.quic_addr}
                  </span>
                </div>
                <div className="flex items-center justify-between gap-4 py-3.5">
                  <div className="min-w-0">
                    <div className="text-[var(--lm-text-primary)]">
                      诊断日志
                    </div>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      导出网络状态与运行日志，用于排查连接问题
                    </p>
                  </div>
                  <button
                    type="button"
                    disabled={exportingDiag}
                    onClick={() => void handleExportDiagnostics()}
                    className={`${actionButtonClass} gap-1.5`}
                  >
                    <FileDown size={13} strokeWidth={1.75} />
                    {exportingDiag ? "导出中..." : "导出诊断日志"}
                  </button>
                </div>
              </div>
            </section>

            {/* Minimalist Tribute Quote (1969 ARPANET) */}
            <footer className="pt-4 pb-6">
              <figure
                className="mx-auto max-w-md"
                style={{
                  fontFamily:
                    'Georgia, "Kaiti SC", "STKaiti", "KaiTi", "Songti SC", serif',
                }}
              >
                <blockquote className="text-center text-[13.5px] leading-7 text-[var(--lm-text-secondary)] italic">
                  “1969 年，加州大学洛杉矶分校与斯坦福研究院通过电话专线实现了第一次计算机通讯。这是现代互联网的开端。”
                </blockquote>
                <figcaption className="mt-3 text-right text-[12px] tracking-wide text-[var(--lm-text-muted)] italic">
                  Rete · by Z
                </figcaption>
              </figure>
              {showLoEasterEgg ? (
                <p
                  className="animate-lm-fade-in mt-5 text-center text-[12px] tracking-wide text-[var(--lm-text-muted)] italic"
                  style={{
                    fontFamily:
                      'Georgia, "Kaiti SC", "STKaiti", "KaiTi", "Songti SC", serif',
                  }}
                >
                  1969.10.29 · &ldquo;LO&rdquo; — 致敬每一次纯粹的连接
                </p>
              ) : null}
            </footer>
          </div>
        );
      }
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
            void loadMultiDeviceSection();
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
