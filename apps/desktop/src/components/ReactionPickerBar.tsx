import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { ChevronDown, ChevronUp, Search, X } from "lucide-react";
import {
  EMOJI_LIST,
  loadRecentEmojis,
  QUICK_REACTION_EMOJIS,
  recordRecentEmoji,
  searchOfflineEmojis,
} from "../lib/emojiData";
import { EmojiGlyph } from "./ui/EmojiGlyph";

interface QuickReactionCapsuleProps {
  reactedByMeEmojis: Set<string>;
  onPick: (emoji: string) => void;
  expanded: boolean;
  onToggleExpand: () => void;
}

/**
 * Telegram-style floating pill bar with 6 high-frequency quick reaction emojis + expand chevron.
 * Mounted both at the top of the message ContextMenu (`headerSlot`) and inside the hover quick-react popover.
 */
export function QuickReactionCapsule({
  reactedByMeEmojis,
  onPick,
  expanded,
  onToggleExpand,
}: QuickReactionCapsuleProps) {
  const [searchQuery, setSearchQuery] = useState("");
  const recent = useMemo(() => (expanded ? loadRecentEmojis() : []), [expanded]);

  const expandedList = useMemo(() => {
    if (searchQuery.trim()) {
      return searchOfflineEmojis(searchQuery).slice(0, 64);
    }
    return EMOJI_LIST.slice(0, 80);
  }, [searchQuery]);

  const handleSelect = (char: string) => {
    recordRecentEmoji(char);
    onPick(char);
  };

  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex items-center gap-0.5 rounded-full border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-1.5 py-1 shadow-lg">
        {QUICK_REACTION_EMOJIS.map((emoji) => {
          const active = reactedByMeEmojis.has(emoji);
          return (
            <button
              key={emoji}
              type="button"
              onClick={() => handleSelect(emoji)}
              className={`flex h-7 w-7 items-center justify-center rounded-full transition hover:scale-125 ${
                active
                  ? "bg-[var(--lm-brand-soft)] ring-1 ring-[var(--lm-brand)]/45"
                  : "hover:bg-[var(--lm-hover)]"
              }`}
              aria-label={`回应 ${emoji}`}
            >
              <EmojiGlyph emoji={emoji} size={18} />
            </button>
          );
        })}

        <button
          type="button"
          onClick={onToggleExpand}
          title={expanded ? "收起更多表情" : "展开更多表情"}
          className={`ml-0.5 flex h-7 w-7 items-center justify-center rounded-full text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] ${
            expanded ? "bg-[var(--lm-hover)] text-[var(--lm-brand-text)]" : ""
          }`}
          aria-label="展开更多表情评论"
        >
          {expanded ? (
            <ChevronUp size={15} strokeWidth={2} />
          ) : (
            <ChevronDown size={15} strokeWidth={2} />
          )}
        </button>
      </div>

      {expanded ? (
        <div className="w-[264px] max-w-[calc(100vw-24px)] rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-2 shadow-xl">
          <div className="relative mb-2 flex items-center">
            <Search
              size={12}
              strokeWidth={1.75}
              className="pointer-events-none absolute left-2 text-[var(--lm-text-muted)]"
            />
            <input
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              placeholder="搜索表情..."
              className="h-7 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] pr-6 pl-7 text-[11px] text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:border-[var(--lm-brand)] focus:outline-none"
            />
            {searchQuery ? (
              <button
                type="button"
                onClick={() => setSearchQuery("")}
                aria-label="清空搜索"
                className="absolute right-1.5 text-[var(--lm-text-muted)] hover:text-[var(--lm-text-primary)]"
              >
                <X size={11} strokeWidth={1.75} />
              </button>
            ) : null}
          </div>

          <div className="max-h-44 overflow-y-auto overscroll-contain">
            {!searchQuery.trim() && recent.length > 0 ? (
              <>
                <div className="mb-1 text-[10px] font-medium text-[var(--lm-text-muted)]">
                  近期使用
                </div>
                <div className="grid grid-cols-7 gap-0.5">
                  {recent.slice(0, 14).map((char) => (
                    <button
                      key={`qrec-${char}`}
                      type="button"
                      onClick={() => handleSelect(char)}
                      aria-label={`回应 ${char}`}
                      className={`flex h-7 w-full items-center justify-center rounded transition hover:scale-115 hover:bg-[var(--lm-hover)] ${
                        reactedByMeEmojis.has(char)
                          ? "bg-[var(--lm-brand-soft)]"
                          : ""
                      }`}
                    >
                      <EmojiGlyph emoji={char} size={18} />
                    </button>
                  ))}
                </div>
                <div className="my-1.5 h-px bg-[#E5E6EB] dark:bg-[#353740]" />
              </>
            ) : null}

            <div className="grid grid-cols-7 gap-0.5">
              {expandedList.map((entry) => (
                <button
                  key={`qall-${entry.char}-${entry.name}`}
                  type="button"
                  title={entry.name}
                  aria-label={entry.name}
                  onClick={() => handleSelect(entry.char)}
                  className={`flex h-7 w-full items-center justify-center rounded transition hover:scale-115 hover:bg-[var(--lm-hover)] ${
                    reactedByMeEmojis.has(entry.char)
                      ? "bg-[var(--lm-brand-soft)]"
                      : ""
                  }`}
                >
                  <EmojiGlyph emoji={entry.char} size={18} />
                </button>
              ))}
            </div>
          </div>
        </div>
      ) : null}
    </div>
  );
}

interface FloatingReactionPopoverProps {
  open: boolean;
  anchorRect: { left: number; top: number; right: number; bottom: number } | null;
  reactedByMeEmojis: Set<string>;
  onPick: (emoji: string) => void;
  onClose: () => void;
}

const MARGIN = 8;

/**
 * Portal-rendered floating quick-reaction popover anchored to the hover reaction trigger dot.
 */
export function FloatingReactionPopover({
  open,
  anchorRect,
  reactedByMeEmojis,
  onPick,
  onClose,
}: FloatingReactionPopoverProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const [expanded, setExpanded] = useState(false);
  const [pos, setPos] = useState<{ left: number; top: number; ready: boolean }>({
    left: 0,
    top: 0,
    ready: false,
  });

  useEffect(() => {
    if (!open) setExpanded(false);
  }, [open]);

  useLayoutEffect(() => {
    if (!open || !anchorRect) {
      setPos((p) => (p.ready ? { ...p, ready: false } : p));
      return;
    }
    const el = containerRef.current;
    if (!el) return;

    const rect = el.getBoundingClientRect();
    const vw = window.innerWidth;
    const vh = window.innerHeight;

    let left = anchorRect.left + (anchorRect.right - anchorRect.left) / 2 - rect.width / 2;
    left = Math.min(Math.max(MARGIN, left), Math.max(MARGIN, vw - rect.width - MARGIN));

    let top = anchorRect.top - rect.height - 6;
    if (top < MARGIN) {
      top = anchorRect.bottom + 6;
    }
    top = Math.min(Math.max(MARGIN, top), Math.max(MARGIN, vh - rect.height - MARGIN));

    setPos({ left, top, ready: true });
  }, [open, anchorRect, expanded]);

  useEffect(() => {
    if (!open) return;
    const onOutside = (e: MouseEvent) => {
      if (containerRef.current && !containerRef.current.contains(e.target as Node)) {
        onClose();
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    const onDismiss = () => onClose();
    const onScroll = (e: Event) => {
      if (
        containerRef.current &&
        e.target instanceof Node &&
        containerRef.current.contains(e.target)
      ) {
        return;
      }
      onClose();
    };

    window.addEventListener("mousedown", onOutside, true);
    window.addEventListener("keydown", onKey);
    window.addEventListener("resize", onDismiss);
    window.addEventListener("scroll", onScroll, true);
    return () => {
      window.removeEventListener("mousedown", onOutside, true);
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("resize", onDismiss);
      window.removeEventListener("scroll", onScroll, true);
    };
  }, [open, onClose]);

  if (!open || !anchorRect || typeof document === "undefined") return null;

  return createPortal(
    <div
      ref={containerRef}
      style={{
        position: "fixed",
        left: `${pos.left}px`,
        top: `${pos.top}px`,
        opacity: pos.ready ? 1 : 0,
        transform: pos.ready ? "scale(1)" : "scale(0.95)",
      }}
      className="z-[9998] transition-[opacity,transform] duration-100 ease-out select-none"
    >
      <QuickReactionCapsule
        reactedByMeEmojis={reactedByMeEmojis}
        expanded={expanded}
        onToggleExpand={() => setExpanded((v) => !v)}
        onPick={(emoji) => {
          onPick(emoji);
          onClose();
        }}
      />
    </div>,
    document.body,
  );
}
