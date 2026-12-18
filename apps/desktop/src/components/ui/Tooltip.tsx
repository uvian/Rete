import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";

interface TooltipProps {
  label: string;
  shortcut?: string;
  side?: "top" | "bottom" | "right" | "left";
  disabled?: boolean;
  className?: string;
  children: ReactNode;
}

const GAP = 7;
const VIEWPORT_MARGIN = 8;

export function Tooltip({
  label,
  shortcut,
  side = "top",
  disabled = false,
  className = "",
  children,
}: TooltipProps) {
  const triggerRef = useRef<HTMLSpanElement>(null);
  const tipRef = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  const [pos, setPos] = useState<{ left: number; top: number; ready: boolean }>({
    left: 0,
    top: 0,
    ready: false,
  });

  const hide = useCallback(() => {
    setOpen(false);
    setPos((prev) => (prev.ready ? { ...prev, ready: false } : prev));
  }, []);

  const computePosition = useCallback(() => {
    const trigger = triggerRef.current;
    const tip = tipRef.current;
    if (!trigger || !tip) return;

    const tr = trigger.getBoundingClientRect();
    const tp = tip.getBoundingClientRect();
    const vw = window.innerWidth;
    const vh = window.innerHeight;

    let resolvedSide = side;
    if (
      side === "top" &&
      tr.top - GAP - tp.height < VIEWPORT_MARGIN &&
      tr.bottom + GAP + tp.height <= vh - VIEWPORT_MARGIN
    ) {
      resolvedSide = "bottom";
    } else if (
      side === "bottom" &&
      tr.bottom + GAP + tp.height > vh - VIEWPORT_MARGIN &&
      tr.top - GAP - tp.height >= VIEWPORT_MARGIN
    ) {
      resolvedSide = "top";
    } else if (
      side === "right" &&
      tr.right + GAP + tp.width > vw - VIEWPORT_MARGIN &&
      tr.left - GAP - tp.width >= VIEWPORT_MARGIN
    ) {
      resolvedSide = "left";
    } else if (
      side === "left" &&
      tr.left - GAP - tp.width < VIEWPORT_MARGIN &&
      tr.right + GAP + tp.width <= vw - VIEWPORT_MARGIN
    ) {
      resolvedSide = "right";
    }

    let left = 0;
    let top = 0;

    switch (resolvedSide) {
      case "top":
        left = tr.left + tr.width / 2 - tp.width / 2;
        top = tr.top - GAP - tp.height;
        break;
      case "bottom":
        left = tr.left + tr.width / 2 - tp.width / 2;
        top = tr.bottom + GAP;
        break;
      case "right":
        left = tr.right + GAP;
        top = tr.top + tr.height / 2 - tp.height / 2;
        break;
      case "left":
        left = tr.left - GAP - tp.width;
        top = tr.top + tr.height / 2 - tp.height / 2;
        break;
    }

    const maxLeft = Math.max(VIEWPORT_MARGIN, vw - tp.width - VIEWPORT_MARGIN);
    const maxTop = Math.max(VIEWPORT_MARGIN, vh - tp.height - VIEWPORT_MARGIN);
    left = Math.min(Math.max(VIEWPORT_MARGIN, left), maxLeft);
    top = Math.min(Math.max(VIEWPORT_MARGIN, top), maxTop);

    setPos({ left, top, ready: true });
  }, [side]);

  useEffect(() => {
    if (disabled && open) {
      hide();
    }
  }, [disabled, open, hide]);

  useLayoutEffect(() => {
    if (!open) return;
    computePosition();
  }, [open, label, shortcut, computePosition]);

  useEffect(() => {
    if (!open) return;
    const onScrollOrResize = () => hide();
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") hide();
    };
    window.addEventListener("scroll", onScrollOrResize, true);
    window.addEventListener("resize", onScrollOrResize);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("scroll", onScrollOrResize, true);
      window.removeEventListener("resize", onScrollOrResize);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [open, hide]);

  return (
    <>
      <span
        ref={triggerRef}
        onMouseEnter={() => {
          if (!disabled) setOpen(true);
        }}
        onMouseLeave={hide}
        onFocus={() => {
          if (!disabled) setOpen(true);
        }}
        onBlur={hide}
        onMouseDown={hide}
        className={`relative inline-flex items-center justify-center ${className}`}
      >
        {children}
      </span>
      {open && !disabled && typeof document !== "undefined"
        ? createPortal(
            <div
              ref={tipRef}
              role="tooltip"
              style={{
                position: "fixed",
                left: `${pos.left}px`,
                top: `${pos.top}px`,
                opacity: pos.ready ? 1 : 0,
              }}
              className="pointer-events-none z-[9999] inline-flex items-center whitespace-nowrap rounded-md bg-[#1F2329] px-2 py-1 text-[11px] font-normal text-white shadow-lg dark:border dark:border-[#3A3D45] dark:bg-[#2B2D33]"
            >
              <span>{label}</span>
              {shortcut ? (
                <kbd className="ml-1.5 rounded bg-white/15 px-1 py-0 font-mono text-[10px] text-white/85">
                  {shortcut}
                </kbd>
              ) : null}
            </div>,
            document.body,
          )
        : null}
    </>
  );
}
