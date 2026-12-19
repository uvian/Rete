import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
  type RefObject,
} from "react";
import { createPortal } from "react-dom";

interface AnchoredPopoverProps {
  open: boolean;
  anchorRef: RefObject<HTMLElement | null>;
  onClose: () => void;
  side?: "top" | "bottom" | "right" | "left";
  align?: "start" | "end" | "center";
  offset?: number;
  zIndexClass?: string;
  className?: string;
  ariaLabel?: string;
  children: ReactNode;
}

const VIEWPORT_MARGIN = 8;

/**
 * Portal-rendered popover with 4-way viewport collision flipping & 8px clamping,
 * outside-click dismissal, and Escape closing. Prevents clipping inside `overflow-hidden` panes.
 */
export function AnchoredPopover({
  open,
  anchorRef,
  onClose,
  side = "bottom",
  align = "start",
  offset = 8,
  zIndexClass = "z-[9995]",
  className = "",
  ariaLabel,
  children,
}: AnchoredPopoverProps) {
  const panelRef = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ left: number; top: number; ready: boolean }>({
    left: 0,
    top: 0,
    ready: false,
  });

  useLayoutEffect(() => {
    if (!open) {
      setPos((prev) => (prev.ready ? { ...prev, ready: false } : prev));
      return;
    }

    const update = () => {
      const anchor = anchorRef.current;
      const panel = panelRef.current;
      if (!anchor || !panel) return;

      const a = anchor.getBoundingClientRect();
      const p = panel.getBoundingClientRect();
      const vw = window.innerWidth;
      const vh = window.innerHeight;

      let resolvedSide = side;
      if (
        side === "top" &&
        a.top - offset - p.height < VIEWPORT_MARGIN &&
        a.bottom + offset + p.height <= vh - VIEWPORT_MARGIN
      ) {
        resolvedSide = "bottom";
      } else if (
        side === "bottom" &&
        a.bottom + offset + p.height > vh - VIEWPORT_MARGIN &&
        a.top - offset - p.height >= VIEWPORT_MARGIN
      ) {
        resolvedSide = "top";
      } else if (
        side === "right" &&
        a.right + offset + p.width > vw - VIEWPORT_MARGIN &&
        a.left - offset - p.width >= VIEWPORT_MARGIN
      ) {
        resolvedSide = "left";
      } else if (
        side === "left" &&
        a.left - offset - p.width < VIEWPORT_MARGIN &&
        a.right + offset + p.width <= vw - VIEWPORT_MARGIN
      ) {
        resolvedSide = "right";
      }

      let left = 0;
      let top = 0;

      if (resolvedSide === "top" || resolvedSide === "bottom") {
        top =
          resolvedSide === "top"
            ? a.top - p.height - offset
            : a.bottom + offset;
        if (align === "start") left = a.left;
        else if (align === "end") left = a.right - p.width;
        else left = a.left + a.width / 2 - p.width / 2;
      } else {
        left =
          resolvedSide === "right"
            ? a.right + offset
            : a.left - p.width - offset;
        if (align === "start") top = a.top;
        else if (align === "end") top = a.bottom - p.height;
        else top = a.top + a.height / 2 - p.height / 2;
      }

      const maxLeft = Math.max(VIEWPORT_MARGIN, vw - p.width - VIEWPORT_MARGIN);
      const maxTop = Math.max(VIEWPORT_MARGIN, vh - p.height - VIEWPORT_MARGIN);
      left = Math.min(Math.max(VIEWPORT_MARGIN, left), maxLeft);
      top = Math.min(Math.max(VIEWPORT_MARGIN, top), maxTop);

      setPos({ left, top, ready: true });
    };

    update();
    const raf = window.requestAnimationFrame(update);
    const onScroll = (e: Event) => {
      if (
        panelRef.current &&
        e.target instanceof Node &&
        panelRef.current.contains(e.target)
      ) {
        return;
      }
      update();
    };
    window.addEventListener("resize", update);
    window.addEventListener("scroll", onScroll, true);
    return () => {
      window.cancelAnimationFrame(raf);
      window.removeEventListener("resize", update);
      window.removeEventListener("scroll", onScroll, true);
    };
  }, [open, anchorRef, side, align, offset]);

  useEffect(() => {
    if (!open) return;
    const onOutside = (e: MouseEvent) => {
      const target = e.target as Node;
      if (panelRef.current?.contains(target)) return;
      if (anchorRef.current?.contains(target)) return;
      onClose();
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("mousedown", onOutside, true);
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      window.removeEventListener("mousedown", onOutside, true);
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, [open, anchorRef, onClose]);

  if (!open || typeof document === "undefined") return null;

  return createPortal(
    <div
      ref={panelRef}
      role="dialog"
      aria-label={ariaLabel}
      style={{
        position: "fixed",
        left: `${pos.left}px`,
        top: `${pos.top}px`,
        opacity: pos.ready ? 1 : 0,
        maxWidth: `calc(100vw - ${VIEWPORT_MARGIN * 2}px)`,
        maxHeight: `calc(100vh - ${VIEWPORT_MARGIN * 2}px)`,
      }}
      className={`${zIndexClass} overflow-y-auto overscroll-contain transition-opacity duration-75 ${className}`}
    >
      {children}
    </div>,
    document.body,
  );
}
