import { useEffect, useState } from "react";
import { Check, Monitor, Moon, RotateCcw, Sun, Upload } from "lucide-react";
import {
  ACCENT_PRESETS,
  DEFAULT_ACCENT_COLOR,
  DEFAULT_EMPTY_STATE_QUOTE,
  FONT_PRESETS,
  FONT_SIZE_OPTIONS,
  getWallpaperPresetStyle,
  isValidHexColor,
  WALLPAPER_PRESETS,
} from "../../lib/appearance";
import { isTauriRuntime, limesApi } from "../../lib/ipc";
import type {
  AppSettingsDto,
  ConversationDto,
  ThemeMode,
  UpdateAppSettingsPatch,
} from "../../types/limes";
import { ACTION_BUTTON_CLASS, Switch } from "./settingsShared";

interface AppearanceSettingsSectionProps {
  isDark: boolean;
  appSettings: AppSettingsDto;
  conversations: ConversationDto[];
  themeMode: ThemeMode;
  sendMode: "enter" | "ctrl_enter";
  onSelectTheme: (mode: ThemeMode) => void;
  onChangeSendMode: (mode: "enter" | "ctrl_enter") => void;
  onUpdateSettings: (patch: UpdateAppSettingsPatch) => Promise<boolean>;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

export function AppearanceSettingsSection({
  isDark,
  appSettings,
  conversations,
  themeMode,
  sendMode,
  onSelectTheme,
  onChangeSendMode,
  onUpdateSettings,
  onNotify,
}: AppearanceSettingsSectionProps) {
  const [wallpaperBusy, setWallpaperBusy] = useState(false);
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
    setAccentHexDraft(appSettings.accent_color);
    setEmptyQuoteDraft(appSettings.empty_state_quote);
    if (FONT_PRESETS.some((p) => p.id === appSettings.font_family)) {
      setCustomFontDraft("");
    } else {
      setCustomFontDraft(appSettings.font_family);
    }
  }, [
    appSettings.accent_color,
    appSettings.empty_state_quote,
    appSettings.font_family,
  ]);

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
                className={ACTION_BUTTON_CLASS}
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
                  className={ACTION_BUTTON_CLASS}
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
                  className={`${ACTION_BUTTON_CLASS} gap-1.5`}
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
                    className={`${ACTION_BUTTON_CLASS} gap-1.5`}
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
                    conversations.find((c) => c.conv_id === cid)?.title ?? cid;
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
                className={ACTION_BUTTON_CLASS}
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
                  className={ACTION_BUTTON_CLASS}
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
