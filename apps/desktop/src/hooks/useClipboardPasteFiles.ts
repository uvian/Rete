import { useEffect, useRef } from "react";
import { isTauriRuntime, limesApi } from "../lib/ipc";

export interface ExtractedClipboardImage {
  blob: File;
  fileName: string;
}

export const MAX_PASTE_IMAGE_BYTES = 25 * 1024 * 1024;

export function isEditableElement(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable) return true;
  if (target instanceof HTMLTextAreaElement) {
    return !target.readOnly && !target.disabled;
  }
  if (target instanceof HTMLSelectElement) {
    return !target.disabled;
  }
  if (target instanceof HTMLInputElement) {
    if (target.readOnly || target.disabled) return false;
    const nonTextTypes = new Set([
      "button",
      "checkbox",
      "color",
      "file",
      "hidden",
      "image",
      "radio",
      "range",
      "reset",
      "submit",
    ]);
    return !nonTextTypes.has(target.type.toLowerCase());
  }
  return false;
}

export function hasOpenModalDialog(): boolean {
  if (typeof document === "undefined") return false;
  return Boolean(document.querySelector('[role="dialog"][aria-modal="true"]'));
}

export function hasClipboardTextData(
  data: DataTransfer | null | undefined,
): boolean {
  if (!data) return false;
  return (
    data.getData("text/plain").length > 0 ||
    data.getData("text/uri-list").length > 0
  );
}

export function extractClipboardImage(
  data: DataTransfer | null | undefined,
): ExtractedClipboardImage | null {
  const items = data?.items;
  if (!items) return null;
  for (let i = 0; i < items.length; i += 1) {
    const item = items[i];
    if (item.kind === "file" && item.type.startsWith("image/")) {
      const blob = item.getAsFile();
      if (!blob) return null;
      const rawSub = item.type.split("/")[1]?.toLowerCase() ?? "png";
      const ext =
        rawSub === "jpeg"
          ? "jpg"
          : rawSub.includes("svg")
            ? "svg"
            : rawSub.replace(/[^a-z0-9]/g, "") || "png";
      const fileName = `screenshot_${new Date()
        .toISOString()
        .replace(/[:.]/g, "-")
        .slice(0, 19)}.${ext}`;
      return { blob, fileName };
    }
  }
  return null;
}

export function isNoClipboardImageError(err: unknown): boolean {
  const msg = String(err);
  return msg.includes("没有可用的图片") || msg.includes("暂不支持读取系统剪贴板图片");
}

/**
 * Listens for `paste` events and `Ctrl+V` fallback (for WebView2 cases where copying files or
 * folders from Windows Explorer suppresses the DOM `paste` event on non-editable targets).
 *
 * Guarantees plain-text pasting inside editable inputs is never intercepted.
 */
export function useClipboardPasteFiles({
  enabled,
  ignoreOpenModals = true,
  preferFilePathsFirst = true,
  allowEditableKeydownFallback = false,
  onPasteImage,
  onPastePaths,
  onTryNativeImageFallback,
}: {
  enabled: boolean;
  ignoreOpenModals?: boolean;
  preferFilePathsFirst?: boolean;
  allowEditableKeydownFallback?: boolean;
  onPasteImage?: (image: ExtractedClipboardImage) => Promise<void> | void;
  onPastePaths: (paths: string[]) => Promise<void> | void;
  onTryNativeImageFallback?: () => Promise<void> | void;
}) {
  const callbacksRef = useRef({
    onPasteImage,
    onPastePaths,
    onTryNativeImageFallback,
  });
  callbacksRef.current = {
    onPasteImage,
    onPastePaths,
    onTryNativeImageFallback,
  };

  useEffect(() => {
    if (!enabled) return;
    let disposed = false;
    let keydownSeq = 0;
    let pasteSeenForSeq = true;
    let fallbackTimer: number | null = null;
    let handling = false;

    const clearTimer = () => {
      if (fallbackTimer !== null) {
        window.clearTimeout(fallbackTimer);
        fallbackTimer = null;
      }
    };

    const canHandleNow = () => !ignoreOpenModals || !hasOpenModalDialog();

    const onPasteCapture = (e: ClipboardEvent) => {
      pasteSeenForSeq = true;
      clearTimer();
      if (!canHandleNow() || handling) return;

      const editable = isEditableElement(e.target);
      const hasText = hasClipboardTextData(e.clipboardData);

      // Inside editable text boxes with text payload, never intercept native text paste.
      if (editable && hasText) return;
      // When a dedicated editable paste handler owns textboxes (e.g. ChatPane composer),
      // skip window-level handling on editable targets here.
      if (editable && allowEditableKeydownFallback) return;

      const image = extractClipboardImage(e.clipboardData);

      // Synchronously prevent default only when we are certain this paste carries non-text image
      // payload on a surface that should consume it.
      if (image && !hasText && !preferFilePathsFirst) {
        e.preventDefault();
      } else if (image && !hasText && editable) {
        e.preventDefault();
      }

      if (hasText && editable) return;

      const run = async () => {
        handling = true;
        try {
          if (preferFilePathsFirst && isTauriRuntime()) {
            const paths = await limesApi.readClipboardFilePaths();
            if (disposed || !canHandleNow()) return;
            if (paths.length > 0) {
              await callbacksRef.current.onPastePaths(paths);
              return;
            }
          }

          if (image && callbacksRef.current.onPasteImage) {
            await callbacksRef.current.onPasteImage(image);
            return;
          }

          if (hasText) return;

          if (!preferFilePathsFirst && isTauriRuntime()) {
            const paths = await limesApi.readClipboardFilePaths();
            if (disposed || !canHandleNow()) return;
            if (paths.length > 0) {
              await callbacksRef.current.onPastePaths(paths);
              return;
            }
          }

          if (
            isTauriRuntime() &&
            !editable &&
            callbacksRef.current.onTryNativeImageFallback
          ) {
            await callbacksRef.current.onTryNativeImageFallback();
          }
        } catch {
          // Individual callbacks surface user-facing errors.
        } finally {
          handling = false;
        }
      };

      void run();
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.repeat || !isTauriRuntime()) return;
      if (
        !(e.ctrlKey || e.metaKey) ||
        e.shiftKey ||
        e.altKey ||
        e.key.toLowerCase() !== "v"
      ) {
        return;
      }
      if (!canHandleNow()) return;

      const editable = isEditableElement(e.target);
      if (editable && !allowEditableKeydownFallback) return;

      const seq = ++keydownSeq;
      pasteSeenForSeq = false;
      clearTimer();

      fallbackTimer = window.setTimeout(() => {
        fallbackTimer = null;
        if (disposed || pasteSeenForSeq || keydownSeq !== seq || handling) {
          return;
        }
        if (!canHandleNow()) return;

        handling = true;
        void (async () => {
          try {
            const paths = await limesApi.readClipboardFilePaths();
            if (disposed || !canHandleNow()) return;
            if (paths.length > 0) {
              await callbacksRef.current.onPastePaths(paths);
              return;
            }
            if (!editable && callbacksRef.current.onTryNativeImageFallback) {
              await callbacksRef.current.onTryNativeImageFallback();
            }
          } catch {
            // Silent when clipboard does not hold files/images.
          } finally {
            handling = false;
          }
        })();
      }, 90);
    };

    window.addEventListener("paste", onPasteCapture, true);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      disposed = true;
      clearTimer();
      window.removeEventListener("paste", onPasteCapture, true);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [
    enabled,
    ignoreOpenModals,
    preferFilePathsFirst,
    allowEditableKeydownFallback,
  ]);
}
