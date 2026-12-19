import { useEffect } from "react";

/**
 * Registers a capture-phase Escape listener to close a modal or dialog cleanly
 * while respecting busy/non-dismissible states.
 */
export function useEscapeClose(
  active: boolean,
  onClose: () => void,
  canClose = true,
): void {
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      if (!canClose) {
        e.preventDefault();
        e.stopPropagation();
        return;
      }
      e.preventDefault();
      e.stopPropagation();
      onClose();
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [active, onClose, canClose]);
}
