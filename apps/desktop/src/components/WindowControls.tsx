import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Copy, Minus, Square, X } from "lucide-react";
import { isTauriRuntime } from "../lib/ipc";
import { Tooltip } from "./ui/Tooltip";

interface WindowControlsProps {
  className?: string;
}

/**
 * Custom frameless OS caption buttons residing in the dedicated 32px top window strip,
 * completely separated from in-app content headers and toolbars.
 * Tracks `isMaximized` live via Tauri `onResized`, and gracefully degrades in browser preview.
 */
export function WindowControls({ className = "" }: WindowControlsProps) {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    let active = true;
    let unlisten: (() => void) | null = null;
    const win = getCurrentWindow();

    const syncMaximized = () => {
      void win
        .isMaximized()
        .then((val) => {
          if (active) setMaximized(val);
        })
        .catch(() => {
          // Ignore transient window teardown errors
        });
    };

    syncMaximized();
    void win
      .onResized(() => {
        syncMaximized();
      })
      .then((fn) => {
        if (!active) {
          fn();
          return;
        }
        unlisten = fn;
      })
      .catch(() => {
        // Ignore in non-Tauri environments
      });

    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  const handleMinimize = () => {
    if (!isTauriRuntime()) return;
    void getCurrentWindow()
      .minimize()
      .catch(() => {});
  };

  const handleToggleMaximize = () => {
    if (!isTauriRuntime()) {
      setMaximized((v) => !v);
      return;
    }
    const win = getCurrentWindow();
    void win
      .toggleMaximize()
      .then(() => win.isMaximized())
      .then((val) => setMaximized(val))
      .catch(() => {});
  };

  const handleCloseToTray = () => {
    if (!isTauriRuntime()) return;
    void getCurrentWindow()
      .close()
      .catch(() => {});
  };

  return (
    <div
      className={`flex h-full shrink-0 items-stretch select-none ${className}`}
      onDoubleClick={(e) => e.stopPropagation()}
    >
      <Tooltip label="最小化" side="bottom" className="h-full">
        <button
          type="button"
          onClick={handleMinimize}
          aria-label="最小化"
          className="inline-flex h-full w-11 items-center justify-center text-[var(--lm-text-secondary)] transition-colors hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] focus:outline-none"
        >
          <Minus size={14} strokeWidth={1.75} />
        </button>
      </Tooltip>

      <Tooltip
        label={maximized ? "还原窗口" : "最大化"}
        side="bottom"
        className="h-full"
      >
        <button
          type="button"
          onClick={handleToggleMaximize}
          aria-label={maximized ? "还原窗口" : "最大化"}
          className="inline-flex h-full w-11 items-center justify-center text-[var(--lm-text-secondary)] transition-colors hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] focus:outline-none"
        >
          {maximized ? (
            <Copy size={11.5} strokeWidth={1.75} className="-scale-x-100" />
          ) : (
            <Square size={11.5} strokeWidth={1.75} />
          )}
        </button>
      </Tooltip>

      <Tooltip label="关闭到托盘" side="bottom" className="h-full">
        <button
          type="button"
          onClick={handleCloseToTray}
          aria-label="关闭到托盘"
          className="inline-flex h-full w-11 items-center justify-center text-[var(--lm-text-secondary)] transition-colors hover:bg-[#E81123] hover:text-white focus:outline-none"
        >
          <X size={14} strokeWidth={1.75} />
        </button>
      </Tooltip>
    </div>
  );
}
