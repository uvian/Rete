import { useEffect, type RefObject } from "react";
import type { NavTab } from "../types/limes";
import type { UnifiedSearchTab } from "../components/UnifiedSearchModal";

export function useGlobalAppShortcuts({
  isLockedRef,
  activeTabRef,
  activeConvIdRef,
  handleSelectNavTab,
  onOpenSearch,
}: {
  isLockedRef: RefObject<boolean>;
  activeTabRef: RefObject<NavTab>;
  activeConvIdRef: RefObject<string | null>;
  handleSelectNavTab: (tab: NavTab) => void;
  onOpenSearch: (state: { scope: "current" | "all"; tab: UnifiedSearchTab }) => void;
}) {
  useEffect(() => {
    const isRecorderTarget = (target: EventTarget | null) =>
      target instanceof Element &&
      Boolean(target.closest('[data-shortcut-recorder="true"]'));

    const onCaptureKeyDown = (e: KeyboardEvent) => {
      // Let the Settings shortcut recorder capture any key combo first.
      if (isRecorderTarget(e.target)) return;

      const ctrlOrMeta = e.ctrlKey || e.metaKey;
      const code = e.code;
      const keyLower = e.key.toLowerCase();

      // Release builds disable DevTools shortcuts (F12, Ctrl+Shift+I/J/C).
      if (import.meta.env.PROD) {
        if (
          code === "F12" ||
          e.key === "F12" ||
          (ctrlOrMeta &&
            e.shiftKey &&
            !e.altKey &&
            (code === "KeyI" ||
              code === "KeyJ" ||
              code === "KeyC" ||
              keyLower === "i" ||
              keyLower === "j" ||
              keyLower === "c"))
        ) {
          e.preventDefault();
          e.stopPropagation();
          return;
        }
      }

      // Suppress WebView2 browser default hotkeys (print, save, reload, view source,
      // downloads, browser find, caret browsing, history back/forward) while keeping
      // text editing (Ctrl+C/V/X/A/Z/Y) and app shortcuts (Ctrl+K/F/O) intact.
      const isFunctionBrowserKey =
        code === "F3" ||
        code === "F5" ||
        code === "F7" ||
        e.key === "F3" ||
        e.key === "F5" ||
        e.key === "F7";
      const isCtrlBrowserKey =
        ctrlOrMeta &&
        !e.altKey &&
        (code === "KeyP" ||
          code === "KeyS" ||
          code === "KeyR" ||
          code === "KeyU" ||
          code === "KeyJ" ||
          code === "KeyG" ||
          keyLower === "p" ||
          keyLower === "s" ||
          keyLower === "r" ||
          keyLower === "u" ||
          keyLower === "j" ||
          keyLower === "g");
      const isAltNavKey =
        e.altKey &&
        !ctrlOrMeta &&
        (code === "ArrowLeft" ||
          code === "ArrowRight" ||
          e.key === "ArrowLeft" ||
          e.key === "ArrowRight");

      if (isFunctionBrowserKey || isCtrlBrowserKey || isAltNavKey) {
        e.preventDefault();
        e.stopPropagation();
      }
    };

    const onContextMenu = (e: MouseEvent) => {
      if (import.meta.env.PROD) {
        e.preventDefault();
      }
    };

    window.addEventListener("keydown", onCaptureKeyDown, { capture: true });
    window.addEventListener("contextmenu", onContextMenu);
    return () => {
      window.removeEventListener("keydown", onCaptureKeyDown, {
        capture: true,
      });
      window.removeEventListener("contextmenu", onContextMenu);
    };
  }, []);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (isLockedRef.current) return;
      if (
        e.target instanceof Element &&
        e.target.closest('[data-shortcut-recorder="true"]')
      ) {
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        onOpenSearch({ scope: "all", tab: "all" });
      } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f") {
        e.preventDefault();
        onOpenSearch({
          scope:
            activeTabRef.current === "messages" && activeConvIdRef.current
              ? "current"
              : "all",
          tab: "all",
        });
      } else if (e.altKey && e.key === "1") {
        handleSelectNavTab("messages");
      } else if (e.altKey && e.key === "2") {
        handleSelectNavTab("contacts");
      } else if (e.altKey && e.key === "3") {
        handleSelectNavTab("transfers");
      } else if (e.altKey && e.key === "4") {
        handleSelectNavTab("tools");
      } else if (e.altKey && e.key === "5") {
        handleSelectNavTab("settings");
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [activeConvIdRef, activeTabRef, handleSelectNavTab, isLockedRef, onOpenSearch]);
}
