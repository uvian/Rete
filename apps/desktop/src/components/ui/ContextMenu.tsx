import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ComponentType,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";

export interface ContextMenuItem {
  id: string;
  label: string;
  icon: ComponentType<{ size?: number; strokeWidth?: number; className?: string }>;
  danger?: boolean;
  disabled?: boolean;
  shortcut?: string;
  onSelect: () => void;
}

export interface ContextMenuGroup {
  id: string;
  items: ContextMenuItem[];
}

interface ContextMenuProps {
  open: boolean;
  x: number;
  y: number;
  groups: ContextMenuGroup[];
  onClose: () => void;
  /** Reserved top slot (e.g., Fix-4 Telegram-style quick reaction capsule bar). */
  headerSlot?: ReactNode;
}

const VIEWPORT_MARGIN = 8;

/**
 * Telegram-style Portal context menu with 4-way viewport collision flipping and 8px clamping.
 * Renders directly onto `document.body` so it never clips inside `overflow-hidden` panes.
 */
export function ContextMenu({
  open,
  x,
  y,
  groups,
  onClose,
  headerSlot,
}: ContextMenuProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ left: number; top: number; ready: boolean }>({
    left: x,
    top: y,
    ready: false,
  });

  const nonEmptyGroups = groups.filter((g) => g.items.length > 0);

  useLayoutEffect(() => {
    if (!open) {
      setPos((prev) => (prev.ready ? { ...prev, ready: false } : prev));
      return;
    }

    const el = containerRef.current;
    if (!el) return;

    const rect = el.getBoundingClientRect();
    const vw = window.innerWidth;
    const vh = window.innerHeight;

    // 4-way collision flip: prefer right-down from cursor; flip left/up when overflowing.
    let left = x;
    if (left + rect.width > vw - VIEWPORT_MARGIN) {
      left = x - rect.width;
    }
    const maxLeft = Math.max(VIEWPORT_MARGIN, vw - rect.width - VIEWPORT_MARGIN);
    left = Math.min(Math.max(VIEWPORT_MARGIN, left), maxLeft);

    let top = y;
    if (top + rect.height > vh - VIEWPORT_MARGIN) {
      top = y - rect.height;
    }
    const maxTop = Math.max(VIEWPORT_MARGIN, vh - rect.height - VIEWPORT_MARGIN);
    top = Math.min(Math.max(VIEWPORT_MARGIN, top), maxTop);

    setPos({ left, top, ready: true });
  }, [open, x, y, nonEmptyGroups.length, headerSlot]);

  useEffect(() => {
    if (!open) return;

    const handlePointerDown = (e: MouseEvent) => {
      if (containerRef.current && !containerRef.current.contains(e.target as Node)) {
        onClose();
      }
    };
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        onClose();
      }
    };
    const handleDismiss = () => onClose();
    const handleScroll = (e: Event) => {
      if (
        containerRef.current &&
        e.target instanceof Node &&
        containerRef.current.contains(e.target)
      ) {
        return;
      }
      onClose();
    };

    window.addEventListener("mousedown", handlePointerDown, true);
    window.addEventListener("keydown", handleKeyDown);
    window.addEventListener("resize", handleDismiss);
    window.addEventListener("blur", handleDismiss);
    window.addEventListener("scroll", handleScroll, true);

    return () => {
      window.removeEventListener("mousedown", handlePointerDown, true);
      window.removeEventListener("keydown", handleKeyDown);
      window.removeEventListener("resize", handleDismiss);
      window.removeEventListener("blur", handleDismiss);
      window.removeEventListener("scroll", handleScroll, true);
    };
  }, [open, onClose]);

  if (!open || nonEmptyGroups.length === 0 || typeof document === "undefined") {
    return null;
  }

  return createPortal(
    <div
      ref={containerRef}
      role="menu"
      onContextMenu={(e) => e.preventDefault()}
      style={{
        position: "fixed",
        left: `${pos.left}px`,
        top: `${pos.top}px`,
        opacity: pos.ready ? 1 : 0,
        transform: pos.ready ? "scale(1)" : "scale(0.97)",
        maxHeight: `calc(100vh - ${VIEWPORT_MARGIN * 2}px)`,
      }}
      className="z-[9999] flex flex-col gap-1.5 transition-[opacity,transform] duration-100 ease-out select-none"
    >
      {/* Reserved mount slot for Fix-4 Telegram-style quick reaction pill bar */}
      {headerSlot ? <div className="shrink-0">{headerSlot}</div> : null}

      <div className="min-w-[180px] max-w-[240px] overflow-y-auto overscroll-contain rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-1.5 shadow-xl">
        {nonEmptyGroups.map((group, groupIdx) => (
          <div key={group.id}>
            {groupIdx > 0 ? (
              <div className="my-1 h-px bg-[var(--lm-border-subtle)]" />
            ) : null}
            <div className="space-y-0.5">
              {group.items.map((item) => {
                const Icon = item.icon;
                return (
                  <button
                    key={item.id}
                    type="button"
                    role="menuitem"
                    disabled={item.disabled}
                    onClick={() => {
                      if (item.disabled) return;
                      onClose();
                      item.onSelect();
                    }}
                    className={`flex h-8 w-full items-center justify-between gap-3 rounded-lg px-2.5 text-left text-[13px] transition-colors disabled:opacity-40 ${
                      item.danger
                        ? "text-[#D83931] hover:bg-[#FEECEB] dark:text-[#FF827D] dark:hover:bg-[#422325]"
                        : "text-[var(--lm-text-primary)] hover:bg-[var(--lm-hover)]"
                    }`}
                  >
                    <span className="flex min-w-0 items-center gap-2.5">
                      <Icon
                        size={16}
                        strokeWidth={1.75}
                        className={
                          item.danger
                            ? "shrink-0 text-[#D83931] dark:text-[#FF827D]"
                            : "shrink-0 text-[var(--lm-text-secondary)]"
                        }
                      />
                      <span className="truncate">{item.label}</span>
                    </span>
                    {item.shortcut ? (
                      <span className="shrink-0 text-[11px] text-[var(--lm-text-muted)]">
                        {item.shortcut}
                      </span>
                    ) : null}
                  </button>
                );
              })}
            </div>
          </div>
        ))}
      </div>
    </div>,
    document.body,
  );
}
