import {
  useEffect,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { createPortal } from "react-dom";
import { Copy, X, ZoomIn, ZoomOut } from "lucide-react";
import { getCachedAvatar } from "../lib/avatarCache";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import { Tooltip } from "./ui/Tooltip";

export interface AvatarPreviewTarget {
  avatarHash: string;
  displayName: string;
  subtitle?: string | null;
}

interface AvatarPreviewModalProps {
  target: AvatarPreviewTarget | null;
  onClose: () => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

/**
 * Lightweight HD avatar preview overlay reading original CAS bytes via
 * `limesApi.readAvatarByHash`. Supports wheel/+/- zoom, double-click zoom,
 * drag-to-pan when zoomed, clipboard copy, and ESC/backdrop dismissal.
 */
export function AvatarPreviewModal({
  target,
  onClose,
  onNotify,
}: AvatarPreviewModalProps) {
  const [scale, setScale] = useState(1);
  const [offset, setOffset] = useState({ x: 0, y: 0 });
  const [isDragging, setIsDragging] = useState(false);
  const [src, setSrc] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);

  const dragRef = useRef<{
    active: boolean;
    moved: boolean;
    startX: number;
    startY: number;
    originX: number;
    originY: number;
  }>({ active: false, moved: false, startX: 0, startY: 0, originX: 0, originY: 0 });
  const suppressBackdropClickRef = useRef(false);
  const suppressResetTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (suppressResetTimerRef.current !== null) {
        window.clearTimeout(suppressResetTimerRef.current);
      }
    };
  }, []);

  const avatarHash = target?.avatarHash ?? "";

  useEffect(() => {
    setScale(1);
    setOffset({ x: 0, y: 0 });
    setIsDragging(false);
    dragRef.current.active = false;
  }, [avatarHash]);

  useEffect(() => {
    if (!avatarHash) {
      setSrc(null);
      setLoading(false);
      return;
    }

    const cached = getCachedAvatar(avatarHash);
    setSrc(cached ?? null);

    if (!isTauriRuntime()) {
      setLoading(false);
      return;
    }

    let active = true;
    setLoading(!cached);
    void limesApi
      .readAvatarByHash(avatarHash)
      .then((dataUrl) => {
        if (!active) return;
        const normalized =
          dataUrl && dataUrl.startsWith("data:") ? dataUrl : null;
        if (normalized) {
          setSrc(normalized);
        } else if (!cached) {
          setSrc(null);
        }
      })
      .catch(() => {
        if (active && !cached) setSrc(null);
      })
      .finally(() => {
        if (active) setLoading(false);
      });

    return () => {
      active = false;
    };
  }, [avatarHash]);

  const applyScale = (next: number) => {
    const clamped = Math.max(0.5, Math.min(4, Number(next.toFixed(2))));
    setScale(clamped);
    if (clamped <= 1) {
      setOffset({ x: 0, y: 0 });
    }
  };

  useEffect(() => {
    if (!target) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        onClose();
      } else if (e.key === "+" || e.key === "=") {
        applyScale(scale + 0.25);
      } else if (e.key === "-") {
        applyScale(scale - 0.25);
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [target, scale, onClose]);

  if (!target || typeof document === "undefined") return null;

  const handleCopy = async () => {
    if (isTauriRuntime() && target.avatarHash) {
      try {
        await limesApi.copyImageToClipboard({
          casHash: target.avatarHash,
        });
        onNotify("头像已复制到剪贴板");
        return;
      } catch (err) {
        onNotify(`复制头像失败：${String(err)}`, "error");
        return;
      }
    }
    if (!src) {
      onNotify("头像尚未加载完成，请稍候再试", "error");
      return;
    }
    try {
      const resp = await fetch(src);
      const blob = await resp.blob();
      if (typeof ClipboardItem !== "undefined" && navigator.clipboard?.write) {
        await navigator.clipboard.write([
          new ClipboardItem({ [blob.type || "image/png"]: blob }),
        ]);
        onNotify("头像已复制到剪贴板");
      } else {
        onNotify("当前环境不支持直接写入图片剪贴板", "error");
      }
    } catch (err) {
      onNotify(`复制头像失败：${String(err)}`, "error");
    }
  };

  const handleDoubleClick = () => {
    if (scale > 1.01) {
      setScale(1);
      setOffset({ x: 0, y: 0 });
    } else {
      setScale(2);
      setOffset({ x: 0, y: 0 });
    }
  };

  const handleBackdropClick = () => {
    if (suppressBackdropClickRef.current) {
      suppressBackdropClickRef.current = false;
      if (suppressResetTimerRef.current !== null) {
        window.clearTimeout(suppressResetTimerRef.current);
        suppressResetTimerRef.current = null;
      }
      return;
    }
    onClose();
  };

  const handlePointerDown = (e: ReactPointerEvent<HTMLImageElement>) => {
    if (e.button !== 0 || scale <= 1) return;
    e.preventDefault();
    e.stopPropagation();
    if (suppressResetTimerRef.current !== null) {
      window.clearTimeout(suppressResetTimerRef.current);
      suppressResetTimerRef.current = null;
    }
    suppressBackdropClickRef.current = false;
    e.currentTarget.setPointerCapture(e.pointerId);
    dragRef.current = {
      active: true,
      moved: false,
      startX: e.clientX,
      startY: e.clientY,
      originX: offset.x,
      originY: offset.y,
    };
    setIsDragging(true);
  };

  const handlePointerMove = (e: ReactPointerEvent<HTMLImageElement>) => {
    if (!dragRef.current.active) return;
    const dx = e.clientX - dragRef.current.startX;
    const dy = e.clientY - dragRef.current.startY;
    if (!dragRef.current.moved && Math.hypot(dx, dy) > 3) {
      dragRef.current.moved = true;
    }
    setOffset({
      x: dragRef.current.originX + dx,
      y: dragRef.current.originY + dy,
    });
  };

  const handlePointerUp = (e: ReactPointerEvent<HTMLImageElement>) => {
    if (!dragRef.current.active) return;
    const didDrag = dragRef.current.moved;
    dragRef.current.active = false;
    dragRef.current.moved = false;
    setIsDragging(false);
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    if (didDrag) {
      suppressBackdropClickRef.current = true;
      suppressResetTimerRef.current = window.setTimeout(() => {
        suppressBackdropClickRef.current = false;
        suppressResetTimerRef.current = null;
      }, 0);
    }
  };

  return createPortal(
    <div
      role="dialog"
      aria-modal="true"
      aria-label={`${target.displayName} 的高清头像`}
      className="fixed inset-0 z-[9998] flex flex-col bg-black/88 backdrop-blur-xs"
      onClick={handleBackdropClick}
    >
      {/* Top toolbar */}
      <div
        className="flex h-13 shrink-0 items-center justify-between gap-2 border-b border-white/10 bg-[#18191C]/95 px-3 text-[#E8EAED] sm:px-4"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex min-w-0 flex-1 items-center gap-2 sm:gap-3">
          <span className="truncate text-sm font-medium">
            {target.displayName}
          </span>
          {target.subtitle ? (
            <span className="hidden truncate rounded bg-white/10 px-2 py-0.5 text-[11px] text-slate-300 sm:inline">
              {target.subtitle}
            </span>
          ) : null}
          <span className="shrink-0 text-xs text-slate-400 tabular-nums">
            {Math.round(scale * 100)}%
          </span>
        </div>

        <div className="no-scrollbar flex shrink-0 items-center gap-0.5 overflow-x-auto sm:gap-1">
          <Tooltip label="缩小" shortcut="-" side="bottom">
            <button
              type="button"
              onClick={() => applyScale(scale - 0.25)}
              className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-300 hover:bg-slate-800 hover:text-white"
              aria-label="缩小"
            >
              <ZoomOut size={16} strokeWidth={1.75} />
            </button>
          </Tooltip>
          <Tooltip label="放大" shortcut="+" side="bottom">
            <button
              type="button"
              onClick={() => applyScale(scale + 0.25)}
              className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-300 hover:bg-slate-800 hover:text-white"
              aria-label="放大"
            >
              <ZoomIn size={16} strokeWidth={1.75} />
            </button>
          </Tooltip>
          <button
            type="button"
            onClick={() => {
              setScale(1);
              setOffset({ x: 0, y: 0 });
            }}
            className="inline-flex h-8 items-center justify-center rounded-lg px-2 text-xs text-slate-300 hover:bg-slate-800 hover:text-white"
          >
            1:1
          </button>

          <div className="mx-1 h-4 w-px bg-slate-700" />

          <Tooltip label="复制头像到剪贴板" side="bottom">
            <button
              type="button"
              onClick={() => void handleCopy()}
              className="inline-flex h-8 items-center gap-1.5 rounded-lg px-2.5 text-xs font-medium text-slate-200 hover:bg-slate-800"
            >
              <Copy size={15} strokeWidth={1.75} />
              复制
            </button>
          </Tooltip>

          <div className="mx-1 h-4 w-px bg-slate-700" />

          <Tooltip label="关闭预览" shortcut="Esc" side="bottom">
            <button
              type="button"
              onClick={onClose}
              className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-300 hover:bg-rose-500/20 hover:text-rose-300"
              aria-label="关闭头像预览"
            >
              <X size={18} strokeWidth={1.75} />
            </button>
          </Tooltip>
        </div>
      </div>

      {/* Stage (click empty backdrop to close) */}
      <div
        className="relative flex flex-1 items-center justify-center overflow-hidden p-8"
        onWheel={(e) => {
          e.preventDefault();
          const delta = e.deltaY < 0 ? 0.15 : -0.15;
          applyScale(scale + delta);
        }}
      >
        {src ? (
          <img
            src={src}
            alt={target.displayName}
            draggable={false}
            onClick={(e) => e.stopPropagation()}
            onDoubleClick={(e) => {
              e.stopPropagation();
              handleDoubleClick();
            }}
            onPointerDown={handlePointerDown}
            onPointerMove={handlePointerMove}
            onPointerUp={handlePointerUp}
            onPointerCancel={handlePointerUp}
            style={{
              transform: `translate3d(${offset.x}px, ${offset.y}px, 0) scale(${scale})`,
            }}
            className={`max-h-[min(76vh,512px)] max-w-[min(76vw,512px)] rounded-2xl object-contain shadow-2xl ring-1 ring-white/10 select-none ${
              isDragging
                ? "cursor-grabbing transition-none"
                : scale > 1
                  ? "cursor-grab transition-transform duration-150 ease-out"
                  : "cursor-zoom-in transition-transform duration-150 ease-out"
            }`}
          />
        ) : (
          <div
            onClick={(e) => e.stopPropagation()}
            className="rounded-lg bg-slate-900/75 px-4 py-2.5 text-xs text-slate-300"
          >
            {loading ? "正在加载高清头像..." : "未找到本地高清头像缓存"}
          </div>
        )}
      </div>
    </div>,
    document.body,
  );
}
