import { useCallback, useEffect, useRef, useState } from "react";
import { Shield, X } from "lucide-react";
import {
  applyAppearanceToDocument,
  DEFAULT_ACCENT_COLOR,
  loadCachedAppearance,
} from "../lib/appearance";
import { formatShortTime } from "../lib/format";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import type { DesktopNotificationDto, ThemeMode } from "../types/limes";
import { Avatar } from "./ui/Avatar";

function applyPopupTheme(
  mode: ThemeMode = "light",
  accentColor = DEFAULT_ACCENT_COLOR,
  fontFamily = "system",
  fontSize = "standard",
) {
  applyAppearanceToDocument(mode, {
    accent_color: accentColor,
    font_family: fontFamily,
    font_size: fontSize,
  });
}

/**
 * Compact theme-coordinated desktop notification card rendered inside the dedicated `notify`
 * Tauri window (`index.html?view=notify`). Never steals keyboard focus, pauses auto-dismiss on
 * hover, coalesces rapid messages cleanly, and destroys its WebView2 completely when dismissed.
 */
export function NotifyPopupView() {
  const [item, setItem] = useState<DesktopNotificationDto | null>(null);
  const [fadingOut, setFadingOut] = useState(false);
  const [hovered, setHovered] = useState(false);
  const [thumbFailed, setThumbFailed] = useState(false);
  const [updateTick, setUpdateTick] = useState(0);

  const dismissTimerRef = useRef<number | null>(null);
  const fadeTimerRef = useRef<number | null>(null);
  const activeItemIdRef = useRef<string | null>(null);
  const openingRef = useRef(false);
  const dismissingRef = useRef(false);

  const clearDismissTimer = useCallback(() => {
    if (dismissTimerRef.current !== null) {
      window.clearTimeout(dismissTimerRef.current);
      dismissTimerRef.current = null;
    }
  }, []);

  const clearFadeTimer = useCallback(() => {
    if (fadeTimerRef.current !== null) {
      window.clearTimeout(fadeTimerRef.current);
      fadeTimerRef.current = null;
    }
  }, []);

  const applyIncomingNotification = useCallback(
    (payload: DesktopNotificationDto) => {
      clearDismissTimer();
      clearFadeTimer();
      activeItemIdRef.current = payload.id;
      openingRef.current = false;
      dismissingRef.current = false;
      setFadingOut(false);
      setThumbFailed(false);
      setItem(payload);
      setUpdateTick((t) => t + 1);
    },
    [clearDismissTimer, clearFadeTimer],
  );

  const triggerDismiss = useCallback(() => {
    if (dismissingRef.current || openingRef.current) return;
    dismissingRef.current = true;
    const expectedId = activeItemIdRef.current;
    clearDismissTimer();
    clearFadeTimer();
    setFadingOut(true);
    fadeTimerRef.current = window.setTimeout(() => {
      fadeTimerRef.current = null;
      if (isTauriRuntime()) {
        void limesApi.dismissNotifyPopup(expectedId).catch(() => {});
      }
    }, 220);
  }, [clearDismissTimer, clearFadeTimer]);

  useEffect(() => {
    const cached = loadCachedAppearance();
    const savedTheme = (() => {
      try {
        const raw = localStorage.getItem("limes.desktop.theme");
        if (raw === "light" || raw === "dark" || raw === "system") return raw;
      } catch {
        // ignore
      }
      return "light" as ThemeMode;
    })();
    applyPopupTheme(
      savedTheme,
      cached.accent_color || DEFAULT_ACCENT_COLOR,
      cached.font_family || "system",
      cached.font_size || "standard",
    );

    if (!isTauriRuntime()) {
      applyIncomingNotification({
        id: "preview",
        conv_id: "self",
        conv_type: "dm",
        title: "张建国",
        sender_name: "张建国",
        avatar_hash: null,
        preview: "地下室配筋校审意见已整理好，请查收。",
        masked: false,
        is_file_offer: false,
        merged_count: 1,
        timestamp_ms: Date.now(),
        auto_dismiss_ms: 5000,
        thumb_data_url: null,
      });
      return;
    }

    let active = true;
    let unlistenNotify: (() => void) | null = null;
    let unlistenSettings: (() => void) | null = null;

    void limesApi
      .getAppSettings()
      .then((s) => {
        if (active) {
          applyPopupTheme(
            s.theme_mode,
            s.accent_color,
            s.font_family,
            s.font_size,
          );
        }
      })
      .catch(() => {});

    void limesApi
      .getActiveNotification()
      .then((payload) => {
        if (active && payload) {
          applyIncomingNotification(payload);
        }
      })
      .catch(() => {});

    void limesApi
      .subscribeNotifyUpdated((payload) => {
        if (!active) return;
        applyIncomingNotification(payload);
      })
      .then((fn) => {
        if (!active) {
          fn();
          return;
        }
        unlistenNotify = fn;
      })
      .catch(() => {});

    void limesApi
      .subscribeSettingsUpdated((s) => {
        if (!active) return;
        applyPopupTheme(
          s.theme_mode,
          s.accent_color,
          s.font_family,
          s.font_size,
        );
      })
      .then((fn) => {
        if (!active) {
          fn();
          return;
        }
        unlistenSettings = fn;
      })
      .catch(() => {});

    return () => {
      active = false;
      clearDismissTimer();
      clearFadeTimer();
      unlistenNotify?.();
      unlistenSettings?.();
    };
  }, [applyIncomingNotification, clearDismissTimer, clearFadeTimer]);

  // Reveal the hidden window after valid content is committed to DOM.
  // Race `requestAnimationFrame` with a 50ms timeout because Edge WebView2 on Windows
  // suspends rAF callbacks on `.visible(false)` windows.
  useEffect(() => {
    if (!item || fadingOut || !isTauriRuntime()) return;
    let cancelled = false;
    let revealed = false;
    const revealOnce = () => {
      if (cancelled || revealed) return;
      revealed = true;
      void limesApi.showNotifyPopupIfReady().catch(() => {});
    };
    const rafId = window.requestAnimationFrame(revealOnce);
    const fallbackTimer = window.setTimeout(revealOnce, 50);
    return () => {
      cancelled = true;
      window.cancelAnimationFrame(rafId);
      window.clearTimeout(fallbackTimer);
    };
  }, [item, fadingOut, updateTick]);

  // Self-destruct hidden empty popup if no active notification arrives within 1.5s.
  useEffect(() => {
    if (!isTauriRuntime() || item) return;
    const emptyTimer = window.setTimeout(() => {
      void limesApi.dismissNotifyPopup(null).catch(() => {});
    }, 1500);
    return () => window.clearTimeout(emptyTimer);
  }, [item]);

  // Auto-dismiss countdown manages ONLY `dismissTimerRef`, never canceling `fadeTimerRef`.
  useEffect(() => {
    clearDismissTimer();
    if (!item || hovered || fadingOut) {
      return;
    }
    const ms = Math.max(2500, item.auto_dismiss_ms || 5000);
    dismissTimerRef.current = window.setTimeout(() => {
      dismissTimerRef.current = null;
      triggerDismiss();
    }, ms);
    return () => clearDismissTimer();
  }, [item, hovered, fadingOut, updateTick, clearDismissTimer, triggerDismiss]);

  const handleOpen = () => {
    if (!item || openingRef.current) return;
    openingRef.current = true;
    clearDismissTimer();
    clearFadeTimer();
    if (isTauriRuntime()) {
      void limesApi.notifyOpenConversation(item.conv_id).catch(() => {
        openingRef.current = false;
      });
    }
  };

  if (!item) {
    return (
      <div className="h-screen w-screen bg-[var(--lm-surface-elevated)]" />
    );
  }

  const showThumb = Boolean(item.thumb_data_url && !item.masked && !thumbFailed);

  return (
    <div
      role="button"
      tabIndex={0}
      onClick={handleOpen}
      onKeyDown={(e) => {
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          handleOpen();
        }
      }}
      onMouseEnter={() => {
        setHovered(true);
        if (isTauriRuntime()) void limesApi.setNotifyHover(true).catch(() => {});
      }}
      onMouseLeave={() => {
        setHovered(false);
        if (isTauriRuntime())
          void limesApi.setNotifyHover(false).catch(() => {});
      }}
      className={`group relative flex h-screen w-screen cursor-pointer flex-col overflow-hidden border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] text-[var(--lm-text-primary)] transition-opacity duration-200 select-none ${
        fadingOut ? "opacity-0" : "opacity-100"
      }`}
    >
      {/* Subtle brand top accent line */}
      <div className="h-0.5 w-full shrink-0 bg-[var(--lm-brand)]" />

      <div className="flex flex-1 items-center gap-2.5 px-3.5 py-2">
        <Avatar
          name={item.title}
          avatarHash={item.avatar_hash}
          size="md"
          variant={item.conv_type === "group" ? "group" : "user"}
        />

        <div className="min-w-0 flex-1">
          <div className="flex items-center justify-between gap-2">
            <div className="flex min-w-0 items-center gap-1.5">
              <span className="truncate text-[13px] font-semibold text-[var(--lm-text-primary)]">
                {item.title}
              </span>
              {item.merged_count > 1 ? (
                <span className="shrink-0 rounded-full bg-[var(--lm-brand-soft)] px-1.5 py-0 text-[10px] leading-4 font-medium text-[var(--lm-brand-text)] tabular-nums">
                  {item.merged_count} 条
                </span>
              ) : null}
            </div>

            <div className="flex shrink-0 items-center gap-1">
              <span className="text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                {formatShortTime(item.timestamp_ms)}
              </span>
              {!showThumb ? (
                <button
                  type="button"
                  onClick={(e) => {
                    e.stopPropagation();
                    triggerDismiss();
                  }}
                  className="inline-flex h-5 w-5 items-center justify-center rounded text-[var(--lm-text-muted)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  aria-label="关闭通知"
                >
                  <X size={13} strokeWidth={1.75} />
                </button>
              ) : null}
            </div>
          </div>

          <p className="mt-1 truncate text-xs text-[var(--lm-text-secondary)]">
            {item.masked ? (
              <span className="inline-flex items-center gap-1 text-[var(--lm-text-muted)]">
                <Shield size={12} strokeWidth={1.75} className="shrink-0" />
                <span>{item.preview}</span>
              </span>
            ) : (
              item.preview
            )}
          </p>
        </div>

        {showThumb ? (
          <div className="flex shrink-0 items-center gap-1.5 self-stretch">
            <img
              src={item.thumb_data_url ?? undefined}
              alt=""
              draggable={false}
              onError={() => setThumbFailed(true)}
              className="h-10 w-10 shrink-0 rounded-md border border-[var(--lm-border)] object-cover"
            />
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                triggerDismiss();
              }}
              className="mt-0.5 inline-flex h-5 w-5 shrink-0 items-center justify-center self-start rounded text-[var(--lm-text-muted)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              aria-label="关闭通知"
            >
              <X size={13} strokeWidth={1.75} />
            </button>
          </div>
        ) : null}
      </div>
    </div>
  );
}
