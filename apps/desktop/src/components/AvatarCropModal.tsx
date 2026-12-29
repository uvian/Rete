import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type ChangeEvent,
  type PointerEvent as ReactPointerEvent,
  type WheelEvent as ReactWheelEvent,
} from "react";
import { RotateCcw, Upload, X, ZoomIn, ZoomOut } from "lucide-react";

interface AvatarCropModalProps {
  displayName: string;
  title?: string;
  onConfirm: (bytes: number[], previewDataUrl: string) => Promise<void>;
  onClose: () => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

const VIEWPORT_SIZE = 240;
const EXPORT_SIZE = 512;
const MAX_AVATAR_OUTPUT_BYTES = 260 * 1024;

function clamp(v: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, v));
}

async function canvasToBlob(
  canvas: HTMLCanvasElement,
  mime: string,
  quality?: number,
): Promise<Blob | null> {
  return new Promise((resolve) => {
    canvas.toBlob((blob) => resolve(blob), mime, quality);
  });
}

function blobToDataUrl(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result ?? ""));
    reader.onerror = () => reject(new Error("读取头像预览失败"));
    reader.readAsDataURL(blob);
  });
}

/**
 * Pure offline `<canvas>` square avatar cropper & compressor.
 * Produces compact 512x512 WebP/PNG bytes suitable for LAN `ProfileSync`.
 */
export function AvatarCropModal({
  displayName,
  title = "更换个人头像",
  onConfirm,
  onClose,
  onNotify,
}: AvatarCropModalProps) {
  const fileInputRef = useRef<HTMLInputElement>(null);
  const [imageUrl, setImageUrl] = useState<string | null>(null);
  const [imgEl, setImgEl] = useState<HTMLImageElement | null>(null);
  const [naturalSize, setNaturalSize] = useState<{ w: number; h: number } | null>(
    null,
  );
  const [zoom, setZoom] = useState(1);
  const [offset, setOffset] = useState({ x: 0, y: 0 });
  const [saving, setSaving] = useState(false);

  const dragRef = useRef<{
    active: boolean;
    startX: number;
    startY: number;
    originX: number;
    originY: number;
  }>({ active: false, startX: 0, startY: 0, originX: 0, originY: 0 });

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !saving) onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose, saving]);

  useEffect(() => {
    return () => {
      if (imageUrl) URL.revokeObjectURL(imageUrl);
    };
  }, [imageUrl]);

  const baseScale = naturalSize
    ? VIEWPORT_SIZE / Math.min(naturalSize.w, naturalSize.h)
    : 1;

  const clampOffset = useCallback(
    (x: number, y: number, z: number) => {
      if (!naturalSize) return { x: 0, y: 0 };
      const drawnW = naturalSize.w * baseScale * z;
      const drawnH = naturalSize.h * baseScale * z;
      const maxX = Math.max(0, (drawnW - VIEWPORT_SIZE) / 2);
      const maxY = Math.max(0, (drawnH - VIEWPORT_SIZE) / 2);
      return {
        x: clamp(x, -maxX, maxX),
        y: clamp(y, -maxY, maxY),
      };
    },
    [naturalSize, baseScale],
  );

  const handleFileChange = (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    if (!file.type.startsWith("image/")) {
      onNotify("请选择 PNG、JPG、WebP 等常见图片文件", "error");
      return;
    }
    if (file.size > 20 * 1024 * 1024) {
      onNotify("原图超过 20 MB，请选择较小的图片", "error");
      return;
    }

    const url = URL.createObjectURL(file);
    const img = new Image();
    img.onload = () => {
      setImageUrl((prev) => {
        if (prev) URL.revokeObjectURL(prev);
        return url;
      });
      setImgEl(img);
      setNaturalSize({ w: img.naturalWidth, h: img.naturalHeight });
      setZoom(1);
      setOffset({ x: 0, y: 0 });
    };
    img.onerror = () => {
      URL.revokeObjectURL(url);
      onNotify("无法读取该图片，请换一张尝试", "error");
    };
    img.src = url;
  };

  const handleZoomChange = (nextZoom: number) => {
    const clampedZ = clamp(nextZoom, 1, 3.5);
    setZoom(clampedZ);
    setOffset((prev) => clampOffset(prev.x, prev.y, clampedZ));
  };

  const handlePointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (!naturalSize) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    dragRef.current = {
      active: true,
      startX: e.clientX,
      startY: e.clientY,
      originX: offset.x,
      originY: offset.y,
    };
  };

  const handlePointerMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (!dragRef.current.active) return;
    const dx = e.clientX - dragRef.current.startX;
    const dy = e.clientY - dragRef.current.startY;
    setOffset(
      clampOffset(dragRef.current.originX + dx, dragRef.current.originY + dy, zoom),
    );
  };

  const handlePointerUp = () => {
    dragRef.current.active = false;
  };

  const handleWheel = (e: ReactWheelEvent<HTMLDivElement>) => {
    if (!naturalSize) return;
    e.preventDefault();
    const delta = e.deltaY < 0 ? 0.12 : -0.12;
    handleZoomChange(zoom + delta);
  };

  const handleSave = async () => {
    if (!imgEl || !naturalSize) return;
    setSaving(true);
    try {
      const canvas = document.createElement("canvas");
      canvas.width = EXPORT_SIZE;
      canvas.height = EXPORT_SIZE;
      const ctx = canvas.getContext("2d");
      if (!ctx) throw new Error("浏览器画布不可用");

      ctx.imageSmoothingEnabled = true;
      ctx.imageSmoothingQuality = "high";

      const scale = baseScale * zoom;
      const ratio = EXPORT_SIZE / VIEWPORT_SIZE;
      const drawnW = naturalSize.w * scale * ratio;
      const drawnH = naturalSize.h * scale * ratio;
      const drawX = (EXPORT_SIZE - drawnW) / 2 + offset.x * ratio;
      const drawY = (EXPORT_SIZE - drawnH) / 2 + offset.y * ratio;

      ctx.clearRect(0, 0, EXPORT_SIZE, EXPORT_SIZE);
      ctx.drawImage(imgEl, drawX, drawY, drawnW, drawnH);

      // Prefer compact WebP (typically 10-35 KB); gracefully fall back to PNG.
      let blob = await canvasToBlob(canvas, "image/webp", 0.86);
      if (blob && blob.size > MAX_AVATAR_OUTPUT_BYTES) {
        blob = await canvasToBlob(canvas, "image/webp", 0.72);
      }
      if (!blob || blob.type !== "image/webp") {
        blob = await canvasToBlob(canvas, "image/png");
      }
      if (!blob) throw new Error("导出头像失败");

      const arrBuf = await blob.arrayBuffer();
      const bytes = Array.from(new Uint8Array(arrBuf));
      const previewUrl = await blobToDataUrl(blob);

      await onConfirm(bytes, previewUrl);
      onClose();
    } catch (err) {
      onNotify(`保存头像失败：${String(err)}`, "error");
    } finally {
      setSaving(false);
    }
  };

  const previewTransformStyle =
    naturalSize !== null
      ? {
          width: `${naturalSize.w * baseScale * zoom}px`,
          height: `${naturalSize.h * baseScale * zoom}px`,
          transform: `translate(${offset.x}px, ${offset.y}px)`,
        }
      : undefined;

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/45 p-4"
      onClick={() => {
        if (!saving) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={title}
        className="w-full max-w-md overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        <input
          ref={fileInputRef}
          type="file"
          accept="image/png,image/jpeg,image/webp,image/gif,image/bmp"
          onChange={handleFileChange}
          className="hidden"
        />

        {/* Header */}
        <div className="flex h-12 items-center justify-between border-b border-[var(--lm-border)] px-4">
          <h2 className="text-sm font-semibold text-[var(--lm-text-primary)]">
            {title}
          </h2>
          <button
            type="button"
            disabled={saving}
            onClick={onClose}
            className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] disabled:opacity-40"
            aria-label="关闭"
          >
            <X size={15} strokeWidth={1.75} />
          </button>
        </div>

        {/* Body */}
        <div className="space-y-4 p-5">
          {!imageUrl || !naturalSize ? (
            <button
              type="button"
              onClick={() => fileInputRef.current?.click()}
              className="flex h-60 w-full flex-col items-center justify-center gap-2.5 rounded-xl border border-dashed border-[var(--lm-border)] bg-[var(--lm-canvas-subtle)] text-center transition hover:border-[var(--lm-brand)] hover:bg-[var(--lm-brand-soft)]/35"
            >
              <span className="inline-flex h-11 w-11 items-center justify-center rounded-full bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]">
                <Upload size={20} strokeWidth={1.75} />
              </span>
              <div className="space-y-0.5">
                <div className="text-xs font-medium text-[var(--lm-text-primary)]">
                  点击选择本地图片
                </div>
                <div className="text-[11px] text-[var(--lm-text-muted)]">
                  支持 PNG、JPG、WebP 等格式，保存后将自动裁剪为 512×512
                </div>
              </div>
            </button>
          ) : (
            <div className="flex flex-col items-center gap-4">
              {/* Square interactive crop viewport with circular guide */}
              <div
                onPointerDown={handlePointerDown}
                onPointerMove={handlePointerMove}
                onPointerUp={handlePointerUp}
                onPointerCancel={handlePointerUp}
                onWheel={handleWheel}
                style={{ width: VIEWPORT_SIZE, height: VIEWPORT_SIZE }}
                className="relative flex cursor-grab touch-none items-center justify-center overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[#111318] select-none active:cursor-grabbing"
              >
                <img
                  src={imageUrl}
                  alt={displayName}
                  draggable={false}
                  style={previewTransformStyle}
                  className="pointer-events-none max-w-none shrink-0 select-none"
                />
                {/* Circular vignette mask outside the avatar circle */}
                <div
                  className="pointer-events-none absolute inset-0"
                  style={{
                    background:
                      "radial-gradient(circle 112px at 50% 50%, transparent 111px, rgba(0, 0, 0, 0.48) 112px)",
                  }}
                />
                <div className="pointer-events-none absolute h-[224px] w-[224px] rounded-full border border-white/75" />
              </div>

              {/* Zoom & Reset Controls */}
              <div className="flex w-full items-center gap-2.5">
                <button
                  type="button"
                  onClick={() => handleZoomChange(zoom - 0.15)}
                  className="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  aria-label="缩小"
                >
                  <ZoomOut size={15} strokeWidth={1.75} />
                </button>
                <input
                  type="range"
                  min={1}
                  max={3.5}
                  step={0.02}
                  value={zoom}
                  onChange={(e) => handleZoomChange(Number(e.target.value))}
                  aria-label="缩放比例"
                  className="h-1.5 flex-1 cursor-pointer accent-[var(--lm-brand)]"
                />
                <button
                  type="button"
                  onClick={() => handleZoomChange(zoom + 0.15)}
                  className="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  aria-label="放大"
                >
                  <ZoomIn size={15} strokeWidth={1.75} />
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setZoom(1);
                    setOffset({ x: 0, y: 0 });
                  }}
                  className="inline-flex h-7 items-center gap-1 rounded-md px-2 text-[11px] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                >
                  <RotateCcw size={12} strokeWidth={1.75} />
                  重置
                </button>
              </div>

              <div className="flex w-full items-center justify-between text-[11px] text-[var(--lm-text-muted)]">
                <span>拖动图片调整位置，滚轮或滑块缩放</span>
                <button
                  type="button"
                  onClick={() => fileInputRef.current?.click()}
                  className="font-medium text-[var(--lm-brand-text)] hover:underline"
                >
                  重新选择图片
                </button>
              </div>
            </div>
          )}
        </div>

        {/* Footer */}
        <div className="flex h-13 items-center justify-end gap-2 border-t border-[var(--lm-border)] px-5">
          <button
            type="button"
            disabled={saving}
            onClick={onClose}
            className="inline-flex h-8 items-center justify-center rounded-md border border-[var(--lm-border)] px-3.5 text-xs text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] disabled:opacity-40"
          >
            取消
          </button>
          <button
            type="button"
            disabled={!imgEl || saving}
            onClick={() => void handleSave()}
            className="inline-flex h-8 items-center justify-center rounded-md bg-[var(--lm-brand)] px-4 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
          >
            {saving ? "保存中..." : "保存头像"}
          </button>
        </div>
      </div>
    </div>
  );
}
