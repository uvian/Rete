import { useEffect, useRef, useState } from "react";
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
  const [fullSrcMap, setFullSrcMap] = useState<Record<string, string>>({});
  const requestedKeysRef = useRef<Set<string>>(new Set());
  const [localOcrTarget, setLocalOcrTarget] = useState<OcrTargetRequest | null>(
    null,
  );

  const current = items[index];
  const currentPath = current?.localPath ?? "";
  const currentCasHash = current?.casHash ?? "";
  const cacheKey = currentCasHash ? `cas:${currentCasHash}` : currentPath;
  const activeSrc =
    (cacheKey ? fullSrcMap[cacheKey] : undefined) || current?.src || "";

  useEffect(() => {
    setScale(1);
    setRotation(0);
  }, [index]);

  useEffect(() => {
    if (!cacheKey || !isTauriRuntime()) return;
    if (requestedKeysRef.current.has(cacheKey)) return;
    requestedKeysRef.current.add(cacheKey);
    let active = true;
    const loader = currentCasHash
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
      });
    return () => {
      active = false;
    };
  }, [cacheKey, currentCasHash, currentPath]);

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
        setScale((s) => Math.max(0.25, Number((s - 0.25).toFixed(2))));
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

  return (
    <div
      className="fixed inset-0 z-50 flex flex-col bg-black/88 backdrop-blur-xs"
      onClick={onClose}
    >
      {/* Top toolbar */}
      <div
        className="flex h-13 shrink-0 items-center justify-between gap-2 border-b border-white/10 bg-[#18191C]/95 px-3 text-[#E8EAED] sm:px-4"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex min-w-0 flex-1 items-center gap-2 sm:gap-3">
          <span className="truncate text-sm font-medium">{current.fileName}</span>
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
              onClick={() =>
                setScale((s) => Math.max(0.25, Number((s - 0.25).toFixed(2))))
              }
              className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-300 hover:bg-slate-800 hover:text-white"
              aria-label="缩小"
            >
              <ZoomOut size={16} strokeWidth={1.75} />
            </button>
          </Tooltip>
          <Tooltip label="放大" shortcut="+" side="bottom">
            <button
              type="button"
              onClick={() =>
                setScale((s) => Math.min(4, Number((s + 0.25).toFixed(2))))
              }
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
            }}
            className="inline-flex h-8 items-center justify-center rounded-lg px-2 text-xs text-slate-300 hover:bg-slate-800 hover:text-white"
          >
            1:1
          </button>

          <div className="mx-1 h-4 w-px bg-slate-700" />

          <Tooltip label="逆时针旋转 90°" side="bottom">
            <button
              type="button"
              onClick={() => setRotation((r) => (r - 90 + 360) % 360)}
              className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-300 hover:bg-slate-800 hover:text-white"
              aria-label="逆时针旋转"
            >
              <RotateCcw size={16} strokeWidth={1.75} />
            </button>
          </Tooltip>
          <Tooltip label="顺时针旋转 90°" side="bottom">
            <button
              type="button"
              onClick={() => setRotation((r) => (r + 90) % 360)}
              className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-300 hover:bg-slate-800 hover:text-white"
              aria-label="顺时针旋转"
            >
              <RotateCw size={16} strokeWidth={1.75} />
            </button>
          </Tooltip>

          <div className="mx-1 h-4 w-px bg-slate-700" />

          <Tooltip label="一键复制图片" side="bottom">
            <button
              type="button"
              onClick={() => void handleCopy()}
              className="inline-flex h-8 items-center gap-1.5 rounded-lg px-2.5 text-xs font-medium text-slate-200 hover:bg-slate-800"
            >
              <Copy size={15} strokeWidth={1.75} />
              复制
            </button>
          </Tooltip>
          {current.localPath ? (
            <Tooltip label="另存为本地文件" side="bottom">
              <button
                type="button"
                onClick={() => void handleSaveAs()}
                className="inline-flex h-8 items-center gap-1.5 rounded-lg px-2.5 text-xs font-medium text-slate-200 hover:bg-slate-800"
              >
                <Download size={15} strokeWidth={1.75} />
                另存为
              </button>
            </Tooltip>
          ) : null}
          {current.localPath && onRevealFile ? (
            <Tooltip label="在文件夹中显示" side="bottom">
              <button
                type="button"
                onClick={() => void onRevealFile(current.localPath)}
                className="inline-flex h-8 items-center gap-1.5 rounded-lg px-2.5 text-xs font-medium text-slate-200 hover:bg-slate-800"
              >
                <FolderSearch size={15} strokeWidth={1.75} />
                定位文件
              </button>
            </Tooltip>
          ) : null}

          <div className="mx-1 h-4 w-px bg-slate-700" />

          <Tooltip label="将图片钉在桌面置顶（滚轮缩放 / Ctrl+滚轮透明度）" side="bottom">
            <button
              type="button"
              onClick={() => void handlePinToScreen()}
              className="inline-flex h-8 items-center gap-1 rounded-lg px-2 text-xs font-medium text-slate-200 hover:bg-slate-800 hover:text-white"
            >
              <Pin size={14} strokeWidth={1.75} />
              贴图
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
            >
              <ScanText size={14} strokeWidth={1.75} />
              识别文字
            </button>
          </Tooltip>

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
          setScale((s) =>
            Math.max(0.25, Math.min(4, Number((s + delta).toFixed(2)))),
          );
        }}
        onClick={(e) => e.stopPropagation()}
      >
        {index > 0 ? (
          <button
            type="button"
            onClick={() => setIndex((i) => i - 1)}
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
            style={{
              transform: `scale(${scale}) rotate(${rotation}deg)`,
            }}
            className="max-h-full max-w-full rounded-lg object-contain shadow-2xl transition-transform duration-150 select-none"
          />
        ) : (
          <div className="rounded-lg bg-slate-900/75 px-4 py-2.5 text-xs text-slate-300">
            正在加载原图...
          </div>
        )}

        {index < items.length - 1 ? (
          <button
            type="button"
            onClick={() => setIndex((i) => i + 1)}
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
