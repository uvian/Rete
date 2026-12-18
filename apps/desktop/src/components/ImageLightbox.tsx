import { useEffect, useState } from "react";
import {
  ChevronLeft,
  ChevronRight,
  Copy,
  Download,
  Pin,
  RotateCcw,
  RotateCw,
  ScanText,
  X,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import { limesApi } from "../lib/ipc";
import { Tooltip } from "./ui/Tooltip";

export interface LightboxImageItem {
  id: string;
  fileName: string;
  localPath: string;
  src: string;
}

interface ImageLightboxProps {
  items: LightboxImageItem[];
  initialIndex: number;
  onClose: () => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

export function ImageLightbox({
  items,
  initialIndex,
  onClose,
  onNotify,
}: ImageLightboxProps) {
  const [index, setIndex] = useState(
    Math.max(0, Math.min(initialIndex, items.length - 1)),
  );
  const [scale, setScale] = useState(1);
  const [rotation, setRotation] = useState(0);

  const current = items[index];

  useEffect(() => {
    setScale(1);
    setRotation(0);
  }, [index]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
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
  }, [index, items.length, onClose]);

  if (!current) return null;

  const handleCopy = async () => {
    try {
      const resp = await fetch(current.src);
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
      className="fixed inset-0 z-50 flex flex-col bg-slate-950/90 backdrop-blur-xs"
      onClick={onClose}
    >
      {/* Top toolbar */}
      <div
        className="flex h-14 shrink-0 items-center justify-between border-b border-slate-800/90 bg-slate-900/90 px-4 text-slate-200"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex min-w-0 items-center gap-3">
          <span className="truncate text-sm font-medium">{current.fileName}</span>
          <span className="shrink-0 rounded bg-slate-800 px-2 py-0.5 text-xs text-slate-400 tabular-nums">
            {index + 1} / {items.length}
          </span>
          <span className="shrink-0 text-xs text-slate-400 tabular-nums">
            {Math.round(scale * 100)}%
          </span>
        </div>

        <div className="flex items-center gap-1">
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

          <div className="mx-1 h-4 w-px bg-slate-700" />

          <Tooltip label="屏幕贴图 (Session 7B 预留)" side="bottom">
            <button
              type="button"
              onClick={() =>
                onNotify("原生 Win32 屏幕贴图将在 Session 7B 上线")
              }
              className="inline-flex h-8 items-center gap-1 rounded-lg px-2 text-xs text-slate-400 hover:bg-slate-800 hover:text-slate-200"
            >
              <Pin size={14} strokeWidth={1.75} />
              贴图
            </button>
          </Tooltip>
          <Tooltip label="离线 OCR 识别文字 (Session 7A 预留)" side="bottom">
            <button
              type="button"
              onClick={() =>
                onNotify("离线 PP-OCRv4 文字识别将在 Session 7A 上线")
              }
              className="inline-flex h-8 items-center gap-1 rounded-lg px-2 text-xs text-slate-400 hover:bg-slate-800 hover:text-slate-200"
            >
              <ScanText size={14} strokeWidth={1.75} />
              OCR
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

        <img
          src={current.src}
          alt={current.fileName}
          draggable={false}
          style={{
            transform: `scale(${scale}) rotate(${rotation}deg)`,
          }}
          className="max-h-full max-w-full rounded-lg object-contain shadow-2xl transition-transform duration-150 select-none"
        />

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
    </div>
  );
}
