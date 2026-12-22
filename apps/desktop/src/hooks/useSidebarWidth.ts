import { createElement, useCallback, useEffect, useRef, useState } from "react";

export const SIDEBAR_WIDTH_STORAGE_KEY = "limes.desktop.sidebar_width";
export const DEFAULT_SIDEBAR_WIDTH = 280;
export const MIN_SIDEBAR_WIDTH = 220;
export const MAX_SIDEBAR_WIDTH = 420;
const NAV_RAIL_WIDTH = 64;
const MIN_DETAIL_WIDTH = 360;

export function getInitialSidebarWidth(): number {
  try {
    const raw = localStorage.getItem(SIDEBAR_WIDTH_STORAGE_KEY);
    const parsed = Number(raw);
    if (
      Number.isFinite(parsed) &&
      parsed >= MIN_SIDEBAR_WIDTH &&
      parsed <= MAX_SIDEBAR_WIDTH
    ) {
      return Math.round(parsed);
    }
  } catch {
    // Ignore storage restriction
  }
  return DEFAULT_SIDEBAR_WIDTH;
}

export function useWindowWidth(): number {
  const [width, setWidth] = useState<number>(() =>
    typeof window !== "undefined" ? window.innerWidth : 1200,
  );
  useEffect(() => {
    const onResize = () => setWidth(window.innerWidth);
    onResize();
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);
  return width;
}

export function clampSidebarWidth(raw: number, viewportWidth: number): number {
  const maxForViewport = Math.max(
    MIN_SIDEBAR_WIDTH,
    viewportWidth - NAV_RAIL_WIDTH - MIN_DETAIL_WIDTH,
  );
  return Math.round(
    Math.min(Math.max(raw, MIN_SIDEBAR_WIDTH), MAX_SIDEBAR_WIDTH, maxForViewport),
  );
}

export function useSidebarWidth() {
  const windowWidth = useWindowWidth();
  const [sidebarWidth, setSidebarWidth] = useState<number>(
    getInitialSidebarWidth,
  );
  const effectiveSidebarWidth = clampSidebarWidth(sidebarWidth, windowWidth);
  const persistSidebarWidth = useCallback((nextWidth: number) => {
    const clamped = Math.round(
      Math.min(Math.max(nextWidth, MIN_SIDEBAR_WIDTH), MAX_SIDEBAR_WIDTH),
    );
    setSidebarWidth(clamped);
    try {
      localStorage.setItem(SIDEBAR_WIDTH_STORAGE_KEY, String(clamped));
    } catch {
      // Ignore storage restriction
    }
  }, []);

  return {
    sidebarWidth,
    setSidebarWidth,
    effectiveSidebarWidth,
    persistSidebarWidth,
    windowWidth,
  };
}

export function SidebarResizeHandle({
  width,
  onResize,
  onCommit,
  onReset,
}: {
  width: number;
  onResize: (nextWidth: number) => void;
  onCommit: (finalWidth: number) => void;
  onReset: () => void;
}) {
  const [dragging, setDragging] = useState(false);
  const cleanupRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    return () => {
      cleanupRef.current?.();
      cleanupRef.current = null;
    };
  }, []);

  return createElement(
    "div",
    {
      role: "separator",
      "aria-orientation": "vertical",
      "aria-label": "调整列表栏宽度",
      "aria-valuemin": MIN_SIDEBAR_WIDTH,
      "aria-valuemax": MAX_SIDEBAR_WIDTH,
      "aria-valuenow": width,
      title: "拖拽调整宽度，双击恢复默认 280px",
      onDoubleClick: (e: React.MouseEvent<HTMLDivElement>) => {
        e.preventDefault();
        onReset();
      },
      onPointerDown: (e: React.PointerEvent<HTMLDivElement>) => {
        if (e.button !== 0) return;
        e.preventDefault();
        const target = e.currentTarget;
        const pointerId = e.pointerId;
        const startX = e.clientX;
        const startWidth = width;
        let latest = startWidth;
        const prevUserSelect = document.body.style.userSelect;
        const prevCursor = document.body.style.cursor;
        document.body.style.userSelect = "none";
        document.body.style.cursor = "col-resize";
        setDragging(true);
        try {
          target.setPointerCapture(pointerId);
        } catch {
          // Ignore environments that do not support pointer capture
        }

        const finish = () => {
          window.removeEventListener("pointermove", onMove);
          window.removeEventListener("pointerup", onUp);
          window.removeEventListener("pointercancel", onUp);
          document.body.style.userSelect = prevUserSelect;
          document.body.style.cursor = prevCursor;
          setDragging(false);
          cleanupRef.current = null;
          try {
            if (target.hasPointerCapture(pointerId)) {
              target.releasePointerCapture(pointerId);
            }
          } catch {
            // Ignore
          }
          onCommit(latest);
        };

        const onMove = (ev: PointerEvent) => {
          latest = clampSidebarWidth(
            startWidth + (ev.clientX - startX),
            window.innerWidth,
          );
          onResize(latest);
        };

        const onUp = () => finish();

        cleanupRef.current = () => {
          window.removeEventListener("pointermove", onMove);
          window.removeEventListener("pointerup", onUp);
          window.removeEventListener("pointercancel", onUp);
          document.body.style.userSelect = prevUserSelect;
          document.body.style.cursor = prevCursor;
        };

        window.addEventListener("pointermove", onMove);
        window.addEventListener("pointerup", onUp);
        window.addEventListener("pointercancel", onUp);
      },
      className: "group/resize relative z-30 w-0 shrink-0 select-none",
    },
    createElement("div", {
      className:
        "absolute inset-y-0 -left-[4px] w-[8px] cursor-col-resize touch-none",
    }),
    createElement("span", {
      "aria-hidden": true,
      className: `pointer-events-none absolute inset-y-0 -left-[1px] w-[2px] transition-colors duration-100 ${
        dragging
          ? "bg-[var(--lm-brand)]/70"
          : "bg-transparent group-hover/resize:bg-[var(--lm-brand)]/45"
      }`,
    }),
  );
}
