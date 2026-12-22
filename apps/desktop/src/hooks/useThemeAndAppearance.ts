import { useCallback, useEffect, useRef, useState } from "react";
import {
  applyAppearanceToDocument,
  DEFAULT_ACCENT_COLOR,
  loadCachedAppearance,
  resolveIsDark,
} from "../lib/appearance";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import type {
  AppSettingsDto,
  ThemeMode,
  UpdateAppSettingsPatch,
} from "../types/limes";

export const THEME_STORAGE_KEY = "limes.desktop.theme";
export const SEND_MODE_STORAGE_KEY = "limes.desktop.send_mode";

export function getInitialTheme(): ThemeMode {
  try {
    const saved = localStorage.getItem(THEME_STORAGE_KEY);
    if (saved === "light" || saved === "dark" || saved === "system") {
      return saved;
    }
  } catch {
    // Ignore storage restriction
  }
  return "light";
}

export function getInitialSendMode(): "enter" | "ctrl_enter" {
  try {
    const saved = localStorage.getItem(SEND_MODE_STORAGE_KEY);
    if (saved === "enter" || saved === "ctrl_enter") return saved;
  } catch {
    // Ignore storage restriction
  }
  return "enter";
}

export function buildDefaultSettings(dataDir = "D:\\LimesData"): AppSettingsDto {
  const cached = loadCachedAppearance();
  const validSize =
    cached.font_size === "compact" ||
    cached.font_size === "standard" ||
    cached.font_size === "comfortable" ||
    cached.font_size === "large"
      ? cached.font_size
      : "standard";

  return {
    data_dir: dataDir,
    effective_recv_dir: `${dataDir}\\RecvFiles`,
    custom_recv_dir: null,
    desktop_auto_accept_max_mb: 200,
    desktop_auto_accept_all: false,
    disk_free_reserve_mb: 512,
    theme_mode: "light",
    send_mode: "enter",
    auto_start: false,
    silent_start_to_tray: true,
    auto_away_minutes: 10,
    tz_offset_minutes: 480,
    desktop_notify: true,
    notify_style: "popup",
    notify_sound: true,
    hide_preview: false,
    allow_nudge: true,
    nudge_sound: true,
    nudge_shake: true,
    nudge_silence_when_busy: true,
    auto_reply_enabled: false,
    auto_reply_message: "",
    auto_reply_trigger_away: true,
    auto_reply_trigger_busy: true,
    auto_reply_trigger_dnd: true,
    auto_reply_cooldown_secs: 600,
    auto_lock_minutes: 15,
    lock_on_startup: true,
    send_read_receipts: true,
    network_id: "",
    relay_enabled: true,
    shortcut_quick_lock: "Ctrl+Alt+Shift+L",
    shortcut_show_main: "Ctrl+Alt+W",
    shortcut_screenshot: "Ctrl+Alt+A",
    shortcut_hide_screenshot: "Ctrl+Alt+Shift+A",
    accent_color: cached.accent_color || DEFAULT_ACCENT_COLOR,
    font_family: cached.font_family || "system",
    font_size: validSize,
    chat_wallpaper: "none",
    conv_wallpapers: {},
    wallpaper_opacity: 40,
    wallpaper_blur: 0,
    wallpaper_dark_dim: true,
    empty_state_quote: "",
  };
}

export function useThemeAndAppearance(
  notify: (message: string, tone?: "info" | "error") => void,
) {
  const [themeMode, setThemeMode] = useState<ThemeMode>(getInitialTheme);
  const [isDark, setIsDark] = useState<boolean>(() =>
    resolveIsDark(getInitialTheme()),
  );
  const [sendMode, setSendMode] = useState<"enter" | "ctrl_enter">(
    getInitialSendMode,
  );
  const [appSettings, setAppSettings] = useState<AppSettingsDto>(() =>
    buildDefaultSettings(),
  );
  const appSettingsRef = useRef<AppSettingsDto>(appSettings);
  appSettingsRef.current = appSettings;
  const themeModeRef = useRef<ThemeMode>(themeMode);
  themeModeRef.current = themeMode;
  const sendModeRef = useRef<"enter" | "ctrl_enter">(sendMode);
  sendModeRef.current = sendMode;

  useEffect(() => {
    const sync = () => {
      const dark = applyAppearanceToDocument(themeMode, {
        accent_color: appSettings.accent_color,
        font_family: appSettings.font_family,
        font_size: appSettings.font_size,
      });
      setIsDark(dark);
    };
    sync();
    try {
      localStorage.setItem(THEME_STORAGE_KEY, themeMode);
    } catch {
      // Ignore
    }
    if (themeMode !== "system") return;
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    mq.addEventListener("change", sync);
    return () => mq.removeEventListener("change", sync);
  }, [
    themeMode,
    appSettings.accent_color,
    appSettings.font_family,
    appSettings.font_size,
  ]);

  const loadAppSettings = useCallback(async () => {
    if (!isTauriRuntime()) return;
    try {
      const cfg = await limesApi.getAppSettings();
      setAppSettings(cfg);
      if (
        cfg.theme_mode === "light" ||
        cfg.theme_mode === "dark" ||
        cfg.theme_mode === "system"
      ) {
        setThemeMode(cfg.theme_mode);
      }
      if (cfg.send_mode === "enter" || cfg.send_mode === "ctrl_enter") {
        setSendMode(cfg.send_mode);
        try {
          localStorage.setItem(SEND_MODE_STORAGE_KEY, cfg.send_mode);
        } catch {
          // Ignore storage error
        }
      }
    } catch (err) {
      console.warn("Failed to load app settings:", err);
    }
  }, []);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    let active = true;
    let unlisten: (() => void) | null = null;
    void limesApi
      .subscribeSettingsUpdated((cfg) => {
        if (!active) return;
        setAppSettings(cfg);
        if (
          cfg.theme_mode === "light" ||
          cfg.theme_mode === "dark" ||
          cfg.theme_mode === "system"
        ) {
          setThemeMode(cfg.theme_mode);
        }
        if (cfg.send_mode === "enter" || cfg.send_mode === "ctrl_enter") {
          setSendMode(cfg.send_mode);
          try {
            localStorage.setItem(SEND_MODE_STORAGE_KEY, cfg.send_mode);
          } catch {
            // Ignore storage error
          }
        }
      })
      .then((fn) => {
        if (!active) {
          fn();
          return;
        }
        unlisten = fn;
      })
      .catch((err) => {
        console.warn("Failed to subscribe settings updates:", err);
      });
    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  const handleUpdateSettings = useCallback(
    async (patch: UpdateAppSettingsPatch): Promise<boolean> => {
      if (!isTauriRuntime()) {
        setAppSettings((prev) => ({ ...prev, ...patch }));
        return true;
      }
      try {
        const updated = await limesApi.updateAppSettings(patch);
        setAppSettings(updated);
        return true;
      } catch (err) {
        notify(`保存设置失败：${String(err)}`, "error");
        return false;
      }
    },
    [notify],
  );

  const handleSelectTheme = useCallback(
    (mode: ThemeMode) => {
      const prevMode = themeModeRef.current;
      setThemeMode(mode);
      void handleUpdateSettings({ theme_mode: mode }).then((ok) => {
        if (!ok) setThemeMode(prevMode);
      });
    },
    [handleUpdateSettings],
  );

  const cycleTheme = useCallback(() => {
    const prevMode = themeModeRef.current;
    const next: ThemeMode =
      prevMode === "light" ? "dark" : prevMode === "dark" ? "system" : "light";
    setThemeMode(next);
    void handleUpdateSettings({ theme_mode: next }).then((ok) => {
      if (!ok) setThemeMode(prevMode);
    });
  }, [handleUpdateSettings]);

  const handleChangeSendMode = useCallback(
    (mode: "enter" | "ctrl_enter") => {
      const prevMode = sendModeRef.current;
      setSendMode(mode);
      try {
        localStorage.setItem(SEND_MODE_STORAGE_KEY, mode);
      } catch {
        // Ignore storage error
      }
      void handleUpdateSettings({ send_mode: mode }).then((ok) => {
        if (!ok) {
          setSendMode(prevMode);
          try {
            localStorage.setItem(SEND_MODE_STORAGE_KEY, prevMode);
          } catch {
            // Ignore storage error
          }
        }
      });
    },
    [handleUpdateSettings],
  );

  const handleUpdateConvWallpaper = useCallback(
    async (convId: string, wallpaperRef: string | null): Promise<boolean> => {
      const nextMap = { ...appSettings.conv_wallpapers };
      if (wallpaperRef === null) {
        delete nextMap[convId];
      } else {
        nextMap[convId] = wallpaperRef;
      }
      return handleUpdateSettings({ conv_wallpapers: nextMap });
    },
    [appSettings.conv_wallpapers, handleUpdateSettings],
  );

  return {
    themeMode,
    isDark,
    sendMode,
    appSettings,
    appSettingsRef,
    loadAppSettings,
    handleUpdateSettings,
    handleSelectTheme,
    cycleTheme,
    handleChangeSendMode,
    handleUpdateConvWallpaper,
  };
}
