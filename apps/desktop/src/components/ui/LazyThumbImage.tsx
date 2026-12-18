import { useEffect, useRef, useState } from "react";
import { Image as ImageIcon } from "lucide-react";
import { getCachedThumbnail, loadImageThumbnail } from "../../lib/imageThumbCache";

interface LazyThumbImageProps {
  localPath: string | null | undefined;
  alt: string;
  maxDim?: number;
  previewSrc?: string | null;
  className?: string;
  imgClassName?: string;
  iconSize?: number;
  onLoaded?: (dataUrl: string) => void;
}

/**
 * Viewport-aware lazy thumbnail image backed by `IntersectionObserver`,
 * frontend bounded LRU cache, and backend disk/memory downscaled thumbnail cache.
 */
export function LazyThumbImage({
  localPath,
  alt,
  maxDim = 360,
  previewSrc = null,
  className = "",
  imgClassName = "h-full w-full object-cover",
  iconSize = 20,
  onLoaded,
}: LazyThumbImageProps) {
  const hostRef = useRef<HTMLDivElement>(null);
  const [src, setSrc] = useState<string | null>(() => {
    if (previewSrc) return previewSrc;
    return getCachedThumbnail(localPath, maxDim);
  });
  const [failed, setFailed] = useState(false);
  const [visible, setVisible] = useState(false);

  useEffect(() => {
    setFailed(false);
    if (previewSrc) {
      setSrc(previewSrc);
      return;
    }
    const hit = getCachedThumbnail(localPath, maxDim);
    setSrc(hit);
  }, [localPath, maxDim, previewSrc]);

  useEffect(() => {
    if (src || !localPath) return;
    const node = hostRef.current;
    if (!node) return;

    if (typeof IntersectionObserver === "undefined") {
      setVisible(true);
      return;
    }

    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          setVisible(true);
          observer.disconnect();
        }
      },
      { rootMargin: "160px" },
    );
    observer.observe(node);
    return () => observer.disconnect();
  }, [localPath, src]);

  useEffect(() => {
    if (!visible || src || !localPath) return;
    let active = true;
    void loadImageThumbnail(localPath, maxDim).then((resolved) => {
      if (!active) return;
      if (resolved) {
        setSrc(resolved);
        onLoaded?.(resolved);
      } else {
        setFailed(true);
      }
    });
    return () => {
      active = false;
    };
  }, [visible, src, localPath, maxDim, onLoaded]);

  return (
    <div
      ref={hostRef}
      className={`flex items-center justify-center overflow-hidden ${className}`}
    >
      {src && !failed ? (
        <img
          src={src}
          alt={alt}
          loading="lazy"
          decoding="async"
          draggable={false}
          onError={() => setFailed(true)}
          className={imgClassName}
        />
      ) : (
        <ImageIcon
          size={iconSize}
          strokeWidth={1.5}
          className="text-[var(--lm-text-muted)]"
        />
      )}
    </div>
  );
}
