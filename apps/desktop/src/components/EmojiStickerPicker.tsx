import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type RefObject,
} from "react";
import { createPortal } from "react-dom";
import {
  ArrowLeft,
  ArrowRight,
  ArrowUpDown,
  Briefcase,
  Check,
  Coffee,
  Hand,
  Heart,
  ImagePlus,
  Search,
  Smile,
  Sticker,
  Trash2,
  X,
} from "lucide-react";
import { useCasMediaSrc } from "../lib/casMediaCache";
import {
  EMOJI_CATEGORIES,
  EMOJI_LIST,
  loadRecentEmojis,
  recordRecentEmoji,
  searchOfflineEmojis,
  type EmojiCategoryId,
} from "../lib/emojiData";
import type { CustomStickerDto } from "../types/limes";
import { EmojiGlyph } from "./ui/EmojiGlyph";

interface EmojiStickerPickerProps {
  open: boolean;
  anchorRef: RefObject<HTMLElement | null>;
  stickers: CustomStickerDto[];
  uploadingSticker?: boolean;
  onClose: () => void;
  onSelectEmoji: (emoji: string) => void;
  onSelectSticker: (sticker: CustomStickerDto) => void;
  onUploadSticker: () => Promise<void>;
  onDeleteSticker: (stickerId: string) => Promise<void>;
  onReorderStickers: (orderedIds: string[]) => Promise<void>;
}

const VIEWPORT_MARGIN = 8;

const CATEGORY_ICONS: Record<EmojiCategoryId, typeof Smile> = {
  smileys: Smile,
  gestures: Hand,
  office: Briefcase,
  symbols: Heart,
  nature: Coffee,
};

function StickerTile({
  sticker,
  manageMode,
  busy,
  isFirst,
  isLast,
  onSelect,
  onMoveLeft,
  onMoveRight,
  onDelete,
}: {
  sticker: CustomStickerDto;
  manageMode: boolean;
  busy: boolean;
  isFirst: boolean;
  isLast: boolean;
  onSelect: () => void;
  onMoveLeft: () => void;
  onMoveRight: () => void;
  onDelete: () => void;
}) {
  const src = useCasMediaSrc(sticker.cas_hash);

  return (
    <div className="group relative flex aspect-square items-center justify-center overflow-hidden rounded-lg border border-transparent bg-[var(--lm-surface)]/70 p-1.5 transition hover:border-[var(--lm-border)] hover:bg-[var(--lm-hover)]">
      <button
        type="button"
        disabled={manageMode}
        onClick={onSelect}
        title={sticker.name || "自定义表情"}
        className="flex h-full w-full items-center justify-center focus:outline-none disabled:cursor-default"
      >
        {src ? (
          <img
            src={src}
            alt={sticker.name || "自定义表情"}
            draggable={false}
            className="max-h-full max-w-full rounded object-contain"
          />
        ) : (
          <span className="h-7 w-7 animate-pulse rounded bg-[var(--lm-border-subtle)]" />
        )}
      </button>

      {manageMode ? (
        <div className="absolute inset-0 flex flex-col items-center justify-between bg-black/45 p-1 backdrop-blur-[1px]">
          <div className="flex w-full justify-end">
            <button
              type="button"
              disabled={busy}
              onClick={onDelete}
              title="删除表情"
              className="inline-flex h-5 w-5 items-center justify-center rounded-full bg-[#D83931] text-white shadow-xs transition hover:bg-[#B82C25] disabled:opacity-45"
            >
              <Trash2 size={11} strokeWidth={2} />
            </button>
          </div>
          <div className="flex items-center gap-1">
            <button
              type="button"
              disabled={busy || isFirst}
              onClick={onMoveLeft}
              title="前移"
              className="inline-flex h-5 w-5 items-center justify-center rounded bg-white/90 text-[#1F2329] shadow-xs transition hover:bg-white disabled:opacity-35"
            >
              <ArrowLeft size={11} strokeWidth={2} />
            </button>
            <button
              type="button"
              disabled={busy || isLast}
              onClick={onMoveRight}
              title="后移"
              className="inline-flex h-5 w-5 items-center justify-center rounded bg-white/90 text-[#1F2329] shadow-xs transition hover:bg-white disabled:opacity-35"
            >
              <ArrowRight size={11} strokeWidth={2} />
            </button>
          </div>
        </div>
      ) : null}
    </div>
  );
}

/**
 * Dual-tab offline Emoji & Custom Sticker picker rendered via Portal with viewport clamping.
 * - Emoji tab: Chinese keyword search, "近期使用" section separated by a light gray thin divider,
 *   and categorized full Unicode emoji grid.
 * - Custom Sticker tab: pinned CAS PNG/JPG/WebP/GIF upload, reorder, delete, and one-click send.
 */
export function EmojiStickerPicker({
  open,
  anchorRef,
  stickers,
  uploadingSticker = false,
  onClose,
  onSelectEmoji,
  onSelectSticker,
  onUploadSticker,
  onDeleteSticker,
  onReorderStickers,
}: EmojiStickerPickerProps) {
  const panelRef = useRef<HTMLDivElement>(null);
  const [activeTab, setActiveTab] = useState<"emoji" | "stickers">("emoji");
  const [searchQuery, setSearchQuery] = useState("");
  const [activeCategory, setActiveCategory] =
    useState<EmojiCategoryId>("smileys");
  const [recentEmojis, setRecentEmojis] = useState<string[]>(() =>
    loadRecentEmojis(),
  );
  const [manageMode, setManageMode] = useState(false);
  const [stickerBusy, setStickerBusy] = useState(false);
  const [pos, setPos] = useState<{ left: number; top: number; ready: boolean }>({
    left: 0,
    top: 0,
    ready: false,
  });

  useEffect(() => {
    if (open) {
      setRecentEmojis(loadRecentEmojis());
    } else {
      setManageMode(false);
      setSearchQuery("");
    }
  }, [open]);

  useLayoutEffect(() => {
    if (!open) {
      setPos((p) => (p.ready ? { ...p, ready: false } : p));
      return;
    }

    const updatePosition = () => {
      const anchor = anchorRef.current;
      const panel = panelRef.current;
      if (!anchor || !panel) return;

      const aRect = anchor.getBoundingClientRect();
      const pRect = panel.getBoundingClientRect();
      const vw = window.innerWidth;
      const vh = window.innerHeight;

      let left = aRect.left;
      const maxLeft = Math.max(
        VIEWPORT_MARGIN,
        vw - pRect.width - VIEWPORT_MARGIN,
      );
      left = Math.min(Math.max(VIEWPORT_MARGIN, left), maxLeft);

      // Prefer opening above the composer toolbar; flip below if insufficient top space.
      let top = aRect.top - pRect.height - 8;
      if (top < VIEWPORT_MARGIN) {
        top = aRect.bottom + 8;
      }
      const maxTop = Math.max(
        VIEWPORT_MARGIN,
        vh - pRect.height - VIEWPORT_MARGIN,
      );
      top = Math.min(Math.max(VIEWPORT_MARGIN, top), maxTop);

      setPos({ left, top, ready: true });
    };

    updatePosition();
    window.addEventListener("resize", updatePosition);
    return () => window.removeEventListener("resize", updatePosition);
  }, [open, anchorRef, activeTab]);

  useEffect(() => {
    if (!open) return;

    const handleOutside = (e: MouseEvent) => {
      const target = e.target as Node;
      if (panelRef.current?.contains(target)) return;
      if (anchorRef.current?.contains(target)) return;
      onClose();
    };
    const handleKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        onClose();
      }
    };

    window.addEventListener("mousedown", handleOutside, true);
    window.addEventListener("keydown", handleKey, true);
    return () => {
      window.removeEventListener("mousedown", handleOutside, true);
      window.removeEventListener("keydown", handleKey, true);
    };
  }, [open, anchorRef, onClose]);

  const filteredEmojis = useMemo(() => {
    if (searchQuery.trim()) {
      return searchOfflineEmojis(searchQuery);
    }
    return EMOJI_LIST.filter((e) => e.category === activeCategory);
  }, [searchQuery, activeCategory]);

  const handlePickEmoji = (char: string) => {
    setRecentEmojis(recordRecentEmoji(char));
    onSelectEmoji(char);
  };

  const handleMoveSticker = async (index: number, delta: -1 | 1) => {
    if (stickerBusy) return;
    const nextIdx = index + delta;
    if (nextIdx < 0 || nextIdx >= stickers.length) return;
    const ids = stickers.map((s) => s.sticker_id);
    const [moved] = ids.splice(index, 1);
    ids.splice(nextIdx, 0, moved);
    setStickerBusy(true);
    try {
      await onReorderStickers(ids);
    } finally {
      setStickerBusy(false);
    }
  };

  const handleDeleteSticker = async (stickerId: string) => {
    if (stickerBusy) return;
    setStickerBusy(true);
    try {
      await onDeleteSticker(stickerId);
    } finally {
      setStickerBusy(false);
    }
  };

  if (!open || typeof document === "undefined") return null;

  return createPortal(
    <div
      ref={panelRef}
      style={{
        position: "fixed",
        left: `${pos.left}px`,
        top: `${pos.top}px`,
        opacity: pos.ready ? 1 : 0,
        transform: pos.ready ? "translateY(0)" : "translateY(4px)",
      }}
      className="z-[9995] flex h-[368px] w-[348px] max-w-[calc(100vw-16px)] flex-col overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] shadow-2xl transition-[opacity,transform] duration-100 ease-out select-none"
    >
      {/* Dual Tab Header */}
      <div className="flex h-10 shrink-0 items-center justify-between border-b border-[var(--lm-border-subtle)] px-2.5">
        <div className="flex items-center gap-1">
          <button
            type="button"
            onClick={() => setActiveTab("emoji")}
            className={`inline-flex h-7 items-center gap-1.5 rounded-md px-2.5 text-xs font-medium transition ${
              activeTab === "emoji"
                ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
            }`}
          >
            <Smile size={14} strokeWidth={1.75} />
            Emoji
          </button>
          <button
            type="button"
            onClick={() => setActiveTab("stickers")}
            className={`inline-flex h-7 items-center gap-1.5 rounded-md px-2.5 text-xs font-medium transition ${
              activeTab === "stickers"
                ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
            }`}
          >
            <Sticker size={14} strokeWidth={1.75} />
            自定义表情
            {stickers.length > 0 ? (
              <span className="text-[10px] opacity-75 tabular-nums">
                {stickers.length}
              </span>
            ) : null}
          </button>
        </div>

        <button
          type="button"
          onClick={onClose}
          className="inline-flex h-6 w-6 items-center justify-center rounded-md text-[var(--lm-text-muted)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
          aria-label="关闭表情面板"
        >
          <X size={14} strokeWidth={1.75} />
        </button>
      </div>

      {activeTab === "emoji" ? (
        <div className="flex min-h-0 flex-1 flex-col">
          {/* Offline Chinese Keyword Search */}
          <div className="shrink-0 px-2.5 pt-2.5 pb-1.5">
            <div className="relative flex items-center">
              <Search
                size={13}
                strokeWidth={1.75}
                className="pointer-events-none absolute left-2.5 text-[var(--lm-text-muted)]"
              />
              <input
                value={searchQuery}
                onChange={(e) => setSearchQuery(e.target.value)}
                placeholder="搜索表情（如：赞、收到、开心、加油）"
                className="h-8 w-full rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] pr-7 pl-8 text-xs text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
              />
              {searchQuery ? (
                <button
                  type="button"
                  onClick={() => setSearchQuery("")}
                  className="absolute right-2 text-[var(--lm-text-muted)] hover:text-[var(--lm-text-primary)]"
                  aria-label="清空搜索"
                >
                  <X size={12} strokeWidth={1.75} />
                </button>
              ) : null}
            </div>
          </div>

          {/* Scrollable Emoji Area */}
          <div className="min-h-0 flex-1 overflow-y-auto px-2.5 pb-2">
            {!searchQuery.trim() && recentEmojis.length > 0 ? (
              <div className="pt-1">
                <div className="mb-1.5 text-[11px] font-medium text-[var(--lm-text-muted)]">
                  近期使用
                </div>
                <div className="grid grid-cols-8 gap-0.5">
                  {recentEmojis.map((char) => (
                    <button
                      key={`recent-${char}`}
                      type="button"
                      onClick={() => handlePickEmoji(char)}
                      aria-label={char}
                      className="flex h-9 w-full items-center justify-center rounded-md transition hover:scale-110 hover:bg-[var(--lm-hover)]"
                    >
                      <EmojiGlyph emoji={char} size={22} />
                    </button>
                  ))}
                </div>
                {/* Explicit light gray thin divider separating recent emojis from all emojis */}
                <div className="my-2.5 h-px bg-[#E5E6EB] dark:bg-[#353740]" />
              </div>
            ) : null}

            <div className="mb-1.5 text-[11px] font-medium text-[var(--lm-text-muted)]">
              {searchQuery.trim()
                ? `搜索结果 (${filteredEmojis.length})`
                : EMOJI_CATEGORIES.find((c) => c.id === activeCategory)?.label}
            </div>

            {filteredEmojis.length === 0 ? (
              <div className="flex h-32 flex-col items-center justify-center text-xs text-[var(--lm-text-muted)]">
                未找到匹配的表情
              </div>
            ) : (
              <div className="grid grid-cols-8 gap-0.5">
                {filteredEmojis.map((entry) => (
                  <button
                    key={`${entry.category}-${entry.char}-${entry.name}`}
                    type="button"
                    title={entry.name}
                    aria-label={entry.name}
                    onClick={() => handlePickEmoji(entry.char)}
                    className="flex h-9 w-full items-center justify-center rounded-md transition hover:scale-110 hover:bg-[var(--lm-hover)]"
                  >
                    <EmojiGlyph emoji={entry.char} size={22} />
                  </button>
                ))}
              </div>
            )}
          </div>

          {/* Bottom Category Bar */}
          {!searchQuery.trim() ? (
            <div className="flex h-9 shrink-0 items-center justify-around border-t border-[var(--lm-border-subtle)] bg-[var(--lm-surface)]/55 px-2">
              {EMOJI_CATEGORIES.map((cat) => {
                const Icon = CATEGORY_ICONS[cat.id];
                const active = activeCategory === cat.id;
                return (
                  <button
                    key={cat.id}
                    type="button"
                    onClick={() => setActiveCategory(cat.id)}
                    className={`inline-flex h-7 items-center gap-1 rounded-md px-2 text-[11px] font-medium transition ${
                      active
                        ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                        : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                    }`}
                  >
                    <Icon size={13} strokeWidth={1.75} />
                    <span>{cat.label}</span>
                  </button>
                );
              })}
            </div>
          ) : null}
        </div>
      ) : (
        <div className="flex min-h-0 flex-1 flex-col">
          {/* Custom Sticker Toolbar */}
          <div className="flex shrink-0 items-center justify-between gap-2 border-b border-[var(--lm-border-subtle)] px-2.5 py-2">
            <button
              type="button"
              disabled={uploadingSticker}
              onClick={() => void onUploadSticker()}
              className="inline-flex h-7 items-center gap-1.5 rounded-md bg-[var(--lm-brand)] px-2.5 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-50"
            >
              <ImagePlus size={13} strokeWidth={1.75} />
              {uploadingSticker ? "添加中..." : "添加表情"}
            </button>

            {stickers.length > 0 ? (
              <button
                type="button"
                onClick={() => setManageMode((v) => !v)}
                className={`inline-flex h-7 items-center gap-1 rounded-md border px-2 text-xs font-medium transition ${
                  manageMode
                    ? "border-[var(--lm-brand)] bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                    : "border-[var(--lm-border)] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                }`}
              >
                {manageMode ? (
                  <>
                    <Check size={12} strokeWidth={2} />
                    完成管理
                  </>
                ) : (
                  <>
                    <ArrowUpDown size={12} strokeWidth={1.75} />
                    排序与删除
                  </>
                )}
              </button>
            ) : null}
          </div>

          <div className="min-h-0 flex-1 overflow-y-auto p-2.5">
            {stickers.length === 0 ? (
              <div className="flex h-full flex-col items-center justify-center px-6 text-center">
                <Sticker
                  size={28}
                  strokeWidth={1.5}
                  className="mb-2 text-[var(--lm-text-muted)] opacity-55"
                />
                <p className="text-xs font-medium text-[var(--lm-text-secondary)]">
                  暂无自定义表情
                </p>
                <p className="mt-1 text-[11px] leading-relaxed text-[var(--lm-text-muted)]">
                  支持添加本地 PNG、JPG、WebP 或 GIF 动图，也可右键聊天中的图片一键保存到表情库
                </p>
              </div>
            ) : (
              <div className="grid grid-cols-4 gap-2">
                {stickers.map((st, idx) => (
                  <StickerTile
                    key={st.sticker_id}
                    sticker={st}
                    manageMode={manageMode}
                    busy={stickerBusy}
                    isFirst={idx === 0}
                    isLast={idx === stickers.length - 1}
                    onSelect={() => {
                      onSelectSticker(st);
                      onClose();
                    }}
                    onMoveLeft={() => void handleMoveSticker(idx, -1)}
                    onMoveRight={() => void handleMoveSticker(idx, 1)}
                    onDelete={() => void handleDeleteSticker(st.sticker_id)}
                  />
                ))}
              </div>
            )}
          </div>
        </div>
      )}
    </div>,
    document.body,
  );
}
