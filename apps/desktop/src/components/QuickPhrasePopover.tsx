import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type RefObject,
} from "react";
import { createPortal } from "react-dom";
import { BookMarked, ExternalLink, Search, X } from "lucide-react";
import type { QuickPhraseDto } from "../types/limes";

interface QuickPhrasePopoverProps {
  open: boolean;
  anchorRef: RefObject<HTMLElement | null>;
  phrases: QuickPhraseDto[];
  onClose: () => void;
  onSelect: (phrase: QuickPhraseDto) => void;
  onOpenManage: () => void;
}

const POPOVER_W = 336;
const POPOVER_H = 340;
const EDGE_MARGIN = 8;

export function QuickPhrasePopover({
  open,
  anchorRef,
  phrases,
  onClose,
  onSelect,
  onOpenManage,
}: QuickPhrasePopoverProps) {
  const panelRef = useRef<HTMLDivElement>(null);
  const [query, setQuery] = useState("");
  const [selectedCat, setSelectedCat] = useState<string>("全部");
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);

  useEffect(() => {
    if (!open) {
      setQuery("");
      setSelectedCat("全部");
    }
  }, [open]);

  const categories = useMemo(() => {
    const set = new Set<string>();
    for (const p of phrases) {
      if (p.category) set.add(p.category);
    }
    return ["全部", ...Array.from(set).sort()];
  }, [phrases]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return phrases.filter((p) => {
      if (selectedCat !== "全部" && p.category !== selectedCat) return false;
      if (!q) return true;
      return (
        p.title.toLowerCase().includes(q) ||
        p.content.toLowerCase().includes(q) ||
        p.category.toLowerCase().includes(q)
      );
    });
  }, [phrases, selectedCat, query]);

  useLayoutEffect(() => {
    if (!open || !anchorRef.current) {
      setPos(null);
      return;
    }
    const update = () => {
      const anchor = anchorRef.current;
      if (!anchor) return;
      const rect = anchor.getBoundingClientRect();
      const vw = window.innerWidth;
      const vh = window.innerHeight;
      const width = Math.min(POPOVER_W, vw - EDGE_MARGIN * 2);
      const height = Math.min(POPOVER_H, vh - EDGE_MARGIN * 2);

      let left = rect.left;
      if (left + width > vw - EDGE_MARGIN) {
        left = vw - EDGE_MARGIN - width;
      }
      left = Math.max(EDGE_MARGIN, left);

      // Prefer opening above composer button; flip below if insufficient top space.
      let top = rect.top - height - 8;
      if (top < EDGE_MARGIN) {
        top = Math.min(rect.bottom + 8, vh - EDGE_MARGIN - height);
      }
      top = Math.max(EDGE_MARGIN, top);
      setPos({ left, top });
    };
    update();
    window.addEventListener("resize", update);
    return () => window.removeEventListener("resize", update);
  }, [open, anchorRef]);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (e: MouseEvent) => {
      const target = e.target as Node;
      if (
        panelRef.current?.contains(target) ||
        anchorRef.current?.contains(target)
      ) {
        return;
      }
      onClose();
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("mousedown", onPointerDown);
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      window.removeEventListener("mousedown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, [open, anchorRef, onClose]);

  if (!open || !pos) return null;

  return createPortal(
    <div
      ref={panelRef}
      style={{
        left: `${pos.left}px`,
        top: `${pos.top}px`,
        width: `${Math.min(POPOVER_W, window.innerWidth - EDGE_MARGIN * 2)}px`,
        height: `${Math.min(POPOVER_H, window.innerHeight - EDGE_MARGIN * 2)}px`,
      }}
      className="fixed z-50 flex flex-col overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] shadow-xl"
    >
      {/* Header + Search */}
      <div className="shrink-0 space-y-2 border-b border-[var(--lm-border-subtle)] p-2.5">
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-1.5 text-xs font-semibold text-[var(--lm-text-primary)]">
            <BookMarked
              size={14}
              strokeWidth={1.75}
              className="text-[var(--lm-brand-text)]"
            />
            常用短语
          </div>
          <button
            type="button"
            onClick={onClose}
            className="inline-flex h-6 w-6 items-center justify-center rounded text-[var(--lm-text-muted)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
            aria-label="关闭"
          >
            <X size={13} strokeWidth={1.75} />
          </button>
        </div>

        <div className="relative">
          <Search
            size={13}
            strokeWidth={1.75}
            className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-[var(--lm-text-muted)]"
          />
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="搜索短语标题或正文..."
            className="h-7 w-full rounded-md bg-[var(--lm-surface)] pr-2.5 pl-7 text-xs text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:ring-1 focus:ring-[var(--lm-brand)] focus:outline-none"
            autoFocus
          />
        </div>

        {categories.length > 2 ? (
          <div className="flex items-center gap-1 overflow-x-auto pb-0.5">
            {categories.map((cat) => (
              <button
                key={cat}
                type="button"
                onClick={() => setSelectedCat(cat)}
                className={`shrink-0 rounded-full px-2 py-0.5 text-[11px] font-medium transition ${
                  selectedCat === cat
                    ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                    : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                }`}
              >
                {cat}
              </button>
            ))}
          </div>
        ) : null}
      </div>

      {/* Phrase List */}
      <div className="flex-1 space-y-1 overflow-y-auto p-2">
        {filtered.length === 0 ? (
          <div className="flex h-full flex-col items-center justify-center gap-2 px-4 text-center">
            <p className="text-xs text-[var(--lm-text-muted)]">
              {phrases.length === 0
                ? "还没有保存常用短语"
                : "没有匹配的短语"}
            </p>
            <button
              type="button"
              onClick={() => {
                onClose();
                onOpenManage();
              }}
              className="inline-flex h-7 items-center gap-1 rounded-md bg-[var(--lm-brand-soft)] px-2.5 text-[11.5px] font-medium text-[var(--lm-brand-text)] hover:bg-[var(--lm-brand)] hover:text-[var(--lm-brand-fg)]"
            >
              前往工作台添加
            </button>
          </div>
        ) : (
          filtered.map((item) => (
            <button
              key={item.phrase_id}
              type="button"
              onClick={() => {
                onSelect(item);
                onClose();
              }}
              className="flex w-full min-w-0 flex-col gap-0.5 rounded-lg border border-transparent px-2.5 py-2 text-left transition hover:border-[var(--lm-border)] hover:bg-[var(--lm-surface)]"
            >
              <div className="flex min-w-0 items-center justify-between gap-2">
                <span className="truncate text-xs font-medium text-[var(--lm-text-primary)]">
                  {item.title || item.content.slice(0, 20)}
                </span>
                <span className="shrink-0 rounded bg-[var(--lm-surface)] px-1.5 py-0.5 text-[10px] text-[var(--lm-text-muted)]">
                  {item.category}
                </span>
              </div>
              <p className="line-clamp-2 text-[11px] leading-relaxed [overflow-wrap:anywhere] text-[var(--lm-text-secondary)]">
                {item.content}
              </p>
            </button>
          ))
        )}
      </div>

      {/* Footer */}
      <div className="flex h-9 shrink-0 items-center justify-between border-t border-[var(--lm-border-subtle)] bg-[var(--lm-surface)]/50 px-3">
        <span className="text-[10.5px] text-[var(--lm-text-muted)]">
          点击即可插入输入框
        </span>
        <button
          type="button"
          onClick={() => {
            onClose();
            onOpenManage();
          }}
          className="inline-flex items-center gap-1 text-[11px] font-medium text-[var(--lm-brand-text)] hover:underline"
        >
          <span>管理短语</span>
          <ExternalLink size={11} strokeWidth={1.75} />
        </button>
      </div>
    </div>,
    document.body,
  );
}
