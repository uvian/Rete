import {
  useEffect,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
} from "react";
import {
  ChevronLeft,
  ChevronRight,
  Copy,
  Download,
  FolderSearch,
  Pin,
  RotateCcw,
  RotateCw,
  ScanText,
  X,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import { OcrResultModal, type OcrTargetRequest } from "./OcrResultModal";
import { Tooltip } from "./ui/Tooltip";

export interface LightboxImageItem {
  id: string;
  fileName: string;
  localPath: string;
  casHash?: string;
  burnMsgId?: string;
  expiresAtMs?: number | null;
  src?: string;
}

interface ImageLightboxProps {
  items: LightboxImageItem[];
  initialIndex: number;
  onClose: () => void;
  onRevealFile?: (path: string) => Promise<void>;
  onRequestOcr?: (target: OcrTargetRequest) => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

export function ImageLightbox({
  items,
  initialIndex,
  onClose,
  onRevealFile,
  onRequestOcr,
  onNotify,
}: ImageLightboxProps) {
  const [index, setIndex] = useState(
    Math.max(0, Math.min(initialIndex, items.length - 1)),
  );
  const [scale, setScale] = useState(1);
  const [rotation, setRotation] = useState(0);
  const [offset, setOffset] = useState({ x: 0, y: 0 });
  const [isDragging, setIsDragging] = useState(false);
  const [fullSrcMap, setFullSrcMap] = useState<Record<string, string>>({});
  const requestedKeysRef = useRef<Set<string>>(new Set());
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
  const [localOcrTarget, setLocalOcrTarget] = useState<OcrTargetRequest | null>(
    null,
  );

  useEffect(() => {
    return () => {
      if (suppressResetTimerRef.current !== null) {
        window.clearTimeout(suppressResetTimerRef.current);
      }
    };
  }, []);

  const current = items[index];
  const currentPath = current?.localPath ?? "";
  const currentCasHash = current?.casHash ?? "";
  const currentBurnMsgId = current?.burnMsgId ?? "";
  const isBurnItem = Boolean(currentBurnMsgId);
  const cacheKey = currentBurnMsgId
    ? `burn:${currentBurnMsgId}`
    : currentCasHash
      ? `cas:${currentCasHash}`
      : currentPath;
  const activeSrc =
    (cacheKey ? fullSrcMap[cacheKey] : undefined) || current?.src || "";

  const applyScale = (next: number) => {
    const clamped = Math.max(0.25, Math.min(4, Number(next.toFixed(2))));
    setScale(clamped);
    if (clamped <= 1) {
      setOffset({ x: 0, y: 0 });
    }
  };

  useEffect(() => {
    setScale(1);
    setRotation(0);
    setOffset({ x: 0, y: 0 });
    setIsDragging(false);
    dragRef.current.active = false;
  }, [index]);

  useEffect(() => {
    if (!cacheKey || !isTauriRuntime()) return;
    if (requestedKeysRef.current.has(cacheKey)) return;
    requestedKeysRef.current.add(cacheKey);
    let active = true;
    const loader = currentBurnMsgId
      ? limesApi.readBurnImage(currentBurnMsgId)
      : currentCasHash
        ? limesApi.readCasMediaByHash(currentCasHash)
        : currentPath
          ? limesApi.readImagePreview(currentPath)
          : Promise.resolve(null);
    void loader
      .then((dataUrl) => {
        if (active && dataUrl) {
          setFullSrcMap((prev) => ({ ...prev, [cacheKey]: dataUrl }));
        }
      })
      .catch(() => {
        requestedKeysRef.current.delete(cacheKey);
        if (active && currentBurnMsgId) {
          onClose();
        }
      });
    return () => {
      active = false;
    };
  }, [cacheKey, currentBurnMsgId, currentCasHash, currentPath, onClose]);

  useEffect(() => {
    const exp = current?.expiresAtMs;
    if (!currentBurnMsgId || !exp) return;
    const rem = exp - Date.now();
    if (rem <= 0) {
      onClose();
      return;
    }
    const timer = window.setTimeout(() => {
      onClose();
    }, rem);
    return () => window.clearTimeout(timer);
  }, [currentBurnMsgId, current?.expiresAtMs, onClose]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (localOcrTarget) return;
      if (e.key === "Escape") onClose();
      if (e.key === "ArrowLeft" && index > 0) setIndex((i) => i - 1);
      if (e.key === "ArrowRight" && index < items.length - 1)
        setIndex((i) => i + 1);
      if (e.key === "+" || e.key === "=")
        setScale((s) => Math.min(4, Number((s + 0.25).toFixed(2))));
      if (e.key === "-")
        setScale((s) => {
          const next = Math.max(0.25, Number((s - 0.25).toFixed(2)));
          if (next <= 1) setOffset({ x: 0, y: 0 });
          return next;
        });
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [index, items.length, localOcrTarget, onClose]);

  if (!current) return null;

  const handleCopy = async () => {
    if (isTauriRuntime() && (current.localPath || current.casHash)) {
      try {
        await limesApi.copyImageToClipboard({
          path: current.localPath || null,
          casHash: current.casHash || null,
        });
        onNotify("图片已复制到剪贴板");
        return;
      } catch (err) {
        onNotify(`复制图片失败：${String(err)}`, "error");
        return;
      }
    }
    if (!activeSrc) {
      onNotify("图片尚未加载完成，请稍候再试", "error");
      return;
    }
    try {
      const resp = await fetch(activeSrc);
      const blob = await resp.blob();
      if (typeof ClipboardItem !== "undefined" && navigator.clipboard?.write) {
        await navigator.clipboard.write([
          new ClipboardItem({ [blob.type || "image/png"]: blob }),
        ]);
        onNotify("图片已复制到系统剪贴板");
      } else {
        onNotify("当前环境不支持直接写入图片剪贴板", "error");
      }
    } catch (err) {
      onNotify(`复制图片失败：${String(err)}`, "error");
    }
  };

  const handlePinToScreen = async () => {
    if (!isTauriRuntime()) {
      onNotify("桌面贴图需在 Windows 桌面端运行");
      return;
    }
    try {
      await limesApi.pinImageToScreen({
        path: current.localPath || null,
        casHash: current.casHash || null,
      });
      onNotify("已贴图到桌面（支持拖拽、滚轮缩放、Ctrl+滚轮调透明度）");
    } catch (err) {
      onNotify(`创建贴图失败：${String(err)}`, "error");
    }
  };

  const handleSaveAs = async () => {
    try {
      const dest = await limesApi.pickSavePath(current.fileName);
      if (!dest) return;
      await limesApi.saveImageCopy(current.localPath, dest);
      onNotify("图片已另存为本地文件");
    } catch (err) {
      onNotify(`另存为失败：${String(err)}`, "error");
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

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="图片查看器"
      className="fixed inset-0 z-50 flex flex-col bg-black/88 backdrop-blur-xs"
      onClick={handleBackdropClick}
    >
      {/* Top toolbar */}
      <div
        className="flex h-13 shrink-0 items-center justify-between gap-2 border-b border-white/10 bg-[#18191C]/95 px-3 text-[#E8EAED] sm:px-4"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex min-w-0 flex-1 items-center gap-2 overflow-hidden sm:gap-3">
          <span className="min-w-0 truncate text-sm font-medium">{current.fileName}</span>
          <span className="shrink-0 rounded bg-slate-800 px-2 py-0.5 text-xs text-slate-400 tabular-nums">
            {index + 1} / {items.length}
          </span>
          <span className="hidden shrink-0 text-xs text-slate-400 tabular-nums sm:inline">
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
              setRotation(0);
              setOffset({ x: 0, y: 0 });
            }}
            className="inline-flex h-8 items-center justify-center rounded-lg px-2 text-xs text-slate-300 hover:bg-slate-800 hover:text-white"
          >
            1:1
          </button>

          <div className="mx-1 h-4 w-px bg-slate-700" />

          <Tooltip label="逆时针旋转 90°" side="bottom">
            <button
              type="button"
              onClick={() => {
                setRotation((r) => (r - 90 + 360) % 360);
                setOffset({ x: 0, y: 0 });
              }}
              className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-300 hover:bg-slate-800 hover:text-white"
              aria-label="逆时针旋转"
            >
              <RotateCcw size={16} strokeWidth={1.75} />
            </button>
          </Tooltip>
          <Tooltip label="顺时针旋转 90°" side="bottom">
            <button
              type="button"
              onClick={() => {
                setRotation((r) => (r + 90) % 360);
                setOffset({ x: 0, y: 0 });
              }}
              className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-300 hover:bg-slate-800 hover:text-white"
              aria-label="顺时针旋转"
            >
              <RotateCw size={16} strokeWidth={1.75} />
            </button>
          </Tooltip>

          {!isBurnItem ? (
            <>
              <div className="mx-1 h-4 w-px bg-slate-700" />

              <Tooltip label="一键复制图片" side="bottom">
                <button
                  type="button"
                  onClick={() => void handleCopy()}
                  className="inline-flex h-8 items-center gap-1.5 rounded-lg px-2 text-xs font-medium text-slate-200 hover:bg-slate-800 lg:px-2.5"
                  aria-label="复制图片"
                >
                  <Copy size={15} strokeWidth={1.75} />
                  <span className="hidden lg:inline">复制</span>
                </button>
              </Tooltip>
              {current.localPath ? (
                <Tooltip label="另存为本地文件" side="bottom">
                  <button
                    type="button"
                    onClick={() => void handleSaveAs()}
                    className="inline-flex h-8 items-center gap-1.5 rounded-lg px-2 text-xs font-medium text-slate-200 hover:bg-slate-800 lg:px-2.5"
                    aria-label="另存为"
                  >
                    <Download size={15} strokeWidth={1.75} />
                    <span className="hidden lg:inline">另存为</span>
                  </button>
                </Tooltip>
              ) : null}
              {current.localPath && onRevealFile ? (
                <Tooltip label="在文件夹中显示" side="bottom">
                  <button
                    type="button"
                    onClick={() => void onRevealFile(current.localPath)}
                    className="inline-flex h-8 items-center gap-1.5 rounded-lg px-2 text-xs font-medium text-slate-200 hover:bg-slate-800 lg:px-2.5"
                    aria-label="定位文件"
                  >
                    <FolderSearch size={15} strokeWidth={1.75} />
                    <span className="hidden lg:inline">定位文件</span>
                  </button>
                </Tooltip>
              ) : null}

              <div className="mx-1 h-4 w-px bg-slate-700" />

              <Tooltip label="将图片钉在桌面置顶（滚轮缩放 / Ctrl+滚轮透明度）" side="bottom">
                <button
                  type="button"
                  onClick={() => void handlePinToScreen()}
                  className="inline-flex h-8 items-center gap-1 rounded-lg px-2 text-xs font-medium text-slate-200 hover:bg-slate-800 hover:text-white"
                  aria-label="贴图"
                >
                  <Pin size={14} strokeWidth={1.75} />
                  <span className="hidden lg:inline">贴图</span>
                </button>
              </Tooltip>
              <Tooltip label="识别图片中的文字" side="bottom">
                <button
                  type="button"
                  onClick={() => {
                    const req: OcrTargetRequest = current.casHash
                      ? {
                          fileName: current.fileName,
                          casHash: current.casHash,
                          previewSrc: activeSrc || null,
                        }
                      : {
                          fileName: current.fileName,
                          localPath: current.localPath,
                          previewSrc: activeSrc || null,
                        };
                    if (onRequestOcr) {
                      onRequestOcr(req);
                    } else {
                      setLocalOcrTarget(req);
                    }
                  }}
                  className="inline-flex h-8 items-center gap-1 rounded-lg px-2 text-xs font-medium text-slate-200 hover:bg-slate-800 hover:text-white"
                  aria-label="识别文字"
                >
                  <ScanText size={14} strokeWidth={1.75} />
                  <span className="hidden lg:inline">识别文字</span>
                </button>
              </Tooltip>
            </>
          ) : (
            <span className="ml-2 rounded-full bg-amber-500/20 px-2.5 py-0.5 text-[11px] font-medium text-amber-300">
              阅后即焚 · 禁止导出
            </span>
          )}

          <div className="mx-1 h-4 w-px bg-slate-700" />

          <Tooltip label="关闭查看器" shortcut="Esc" side="bottom">
            <button
              type="button"
              onClick={onClose}
              className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-300 hover:bg-rose-500/20 hover:text-rose-300"
              aria-label="关闭大图查看器"
            >
              <X size={18} strokeWidth={1.75} />
            </button>
          </Tooltip>
        </div>
      </div>

      {/* Image stage */}
      <div
        className="relative flex flex-1 items-center justify-center overflow-hidden p-8"
        onWheel={(e) => {
          e.preventDefault();
          const delta = e.deltaY < 0 ? 0.15 : -0.15;
          applyScale(scale + delta);
        }}
      >
        {index > 0 ? (
          <button
            type="button"
            onClick={(e) => {
              e.stopPropagation();
              setIndex((i) => i - 1);
            }}
            className="absolute left-5 z-10 inline-flex h-10 w-10 items-center justify-center rounded-full bg-slate-900/80 text-white shadow-lg ring-1 ring-slate-700 transition hover:bg-slate-800"
            aria-label="上一张"
          >
            <ChevronLeft size={20} strokeWidth={1.75} />
          </button>
        ) : null}

        {activeSrc ? (
          <img
            src={activeSrc}
            alt={current.fileName}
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
              transform: `translate3d(${offset.x}px, ${offset.y}px, 0) scale(${scale}) rotate(${rotation}deg)`,
            }}
            className={`max-h-full max-w-full rounded-lg object-contain shadow-2xl select-none ${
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
            正在加载原图...
          </div>
        )}

        {index < items.length - 1 ? (
          <button
            type="button"
            onClick={(e) => {
              e.stopPropagation();
              setIndex((i) => i + 1);
            }}
            className="absolute right-5 z-10 inline-flex h-10 w-10 items-center justify-center rounded-full bg-slate-900/80 text-white shadow-lg ring-1 ring-slate-700 transition hover:bg-slate-800"
            aria-label="下一张"
          >
            <ChevronRight size={20} strokeWidth={1.75} />
          </button>
        ) : null}
      </div>

      <OcrResultModal
        target={localOcrTarget}
        onClose={() => setLocalOcrTarget(null)}
        onNotify={onNotify}
      />
    </div>
  );
}
