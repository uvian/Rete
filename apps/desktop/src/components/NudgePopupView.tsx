import { useEffect, useState } from "react";
import { BellRing, ExternalLink, Shield, X } from "lucide-react";
import { formatShortTime } from "../lib/format";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import type { ActiveNudgeDto } from "../types/limes";
import { Avatar } from "./ui/Avatar";

function applyPopupTheme(mode?: string) {
  const prefersDark =
    window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? false;
  const isDark = mode === "dark" || (mode !== "light" && prefersDark);
  document.documentElement.classList.toggle("dark", isDark);
}

/**
 * Lightweight always-on-top Nudge reminder card rendered inside the dedicated `nudge`
 * Tauri window (`index.html?view=nudge`), even when the main WebView2 is torn down to tray.
 */
export function NudgePopupView() {
  const [nudge, setNudge] = useState<ActiveNudgeDto | null>(null);
  const [shakeTick, setShakeTick] = useState(0);

  useEffect(() => {
    applyPopupTheme();
    if (!isTauriRuntime()) {
      setNudge({
        nudge_id: "preview",
        conv_id: "self",
        sender_uid: "u1",
        sender_name: "张建国",
        message: "王工，地下室配筋图审批急需签字请看下电脑。",
        masked: false,
        sent_at_ms: Date.now(),
        shake: true,
        sound: false,
      });
      return;
    }

    let active = true;
    let unlisten: (() => void) | null = null;

    void limesApi
      .getAppSettings()
      .then((s) => {
        if (active) applyPopupTheme(s.theme_mode);
      })
      .catch(() => {});

    void limesApi
      .getActiveNudge()
      .then((item) => {
        if (active && item) {
          setNudge(item);
          if (item.shake) setShakeTick((n) => n + 1);
        }
      })
      .catch(() => {});

    void limesApi
      .subscribeNudgeUpdated((item) => {
        if (!active) return;
        setNudge(item);
        if (item.shake) setShakeTick((n) => n + 1);
      })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});

    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  const handleOpen = async () => {
    if (!nudge) return;
    if (isTauriRuntime()) {
      await limesApi.nudgeOpenConversation(nudge.conv_id);
    }
  };

  const handleDismiss = async () => {
    if (isTauriRuntime()) {
      await limesApi.dismissNudgePopup();
    }
  };

  if (!nudge) {
    return (
      <div className="flex h-screen w-screen items-center justify-center bg-[var(--lm-surface-elevated)] text-xs text-[var(--lm-text-muted)]">
        正在加载提醒...
      </div>
    );
  }

  return (
    <div
      key={shakeTick}
      className={`flex h-screen w-screen flex-col justify-between overflow-hidden border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] text-[var(--lm-text-primary)] select-none ${
        nudge.shake ? "animate-lm-nudge-shake" : ""
      }`}
    >
      {/* Subtle top office alert accent strip */}
      <div className="h-1 w-full shrink-0 bg-[var(--lm-brand)]" />

      <div className="flex flex-1 flex-col justify-between px-4 py-3">
        {/* Header */}
        <div className="flex items-center justify-between gap-2">
          <div className="flex min-w-0 items-center gap-2">
            <span className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-md bg-[var(--lm-brand-soft)] text-[var(--lm-brand)]">
              <BellRing size={14} strokeWidth={1.75} />
            </span>
            <span className="text-xs font-semibold text-[var(--lm-text-primary)]">
              紧急震动提醒
            </span>
            <span className="text-[11px] text-[var(--lm-text-muted)] tabular-nums">
              {formatShortTime(nudge.sent_at_ms)}
            </span>
          </div>

          <button
            type="button"
            onClick={() => void handleDismiss()}
            className="inline-flex h-6 w-6 items-center justify-center rounded text-[var(--lm-text-muted)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
            aria-label="关闭提醒"
          >
            <X size={14} strokeWidth={1.75} />
          </button>
        </div>

        {/* Sender & Message Body */}
        <div className="my-2 flex items-start gap-2.5">
          <Avatar name={nudge.sender_name} size="sm" />
          <div className="min-w-0 flex-1">
            <div className="truncate text-xs font-medium text-[var(--lm-text-primary)]">
              {nudge.sender_name}
            </div>
            <p className="mt-1 line-clamp-3 text-xs leading-relaxed text-[var(--lm-text-secondary)]">
              {nudge.masked ? (
                <span className="inline-flex items-center gap-1 text-[var(--lm-text-muted)]">
                  <Shield size={12} strokeWidth={1.75} className="shrink-0" />
                  {nudge.message}
                </span>
              ) : (
                nudge.message
              )}
            </p>
          </div>
        </div>

        {/* Actions: exactly 1 Primary CTA + 1 Quiet Secondary CTA */}
        <div className="flex items-center justify-end gap-2 pt-1">
          <button
            type="button"
            onClick={() => void handleDismiss()}
            className="inline-flex h-8 items-center justify-center rounded-md border border-[var(--lm-border)] px-3 text-xs font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
          >
            知道了
          </button>
          <button
            type="button"
            onClick={() => void handleOpen()}
            className="inline-flex h-8 items-center justify-center gap-1.5 rounded-md bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-white transition hover:bg-[var(--lm-brand-hover)]"
          >
            <ExternalLink size={13} strokeWidth={1.75} />
            立即查看
          </button>
        </div>
      </div>
    </div>
  );
}
