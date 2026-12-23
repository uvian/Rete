import { useEffect, useRef, useState } from "react";
import { Image as ImageIcon } from "lucide-react";
import { getCachedThumbnail, loadImageThumbnail } from "../../lib/imageThumbCache";

interface LazyThumbImageProps {
  localPath: string | null | undefined;
  alt: string;
  maxDim?: number;
  previewSrc?: string | null;
  className?: string;
  placeholderClassName?: string;
  imgClassName?: string;
  iconSize?: number;
  onLoaded?: (dataUrl: string) => void;
}

/**
 * Viewport-aware lazy thumbnail image backed by `IntersectionObserver`,
 * frontend bounded LRU cache, and backend disk/memory downscaled thumbnail cache.
 */
const THUMB_RETRY_DELAYS_MS = [250, 800] as const;

export function LazyThumbImage({
  localPath,
  alt,
  maxDim = 360,
  previewSrc = null,
  className = "",
  placeholderClassName = "",
  imgClassName = "h-full w-full object-cover",
  iconSize = 20,
  onLoaded,
}: LazyThumbImageProps) {
  const hostRef = useRef<HTMLDivElement>(null);
  const onLoadedRef = useRef(onLoaded);
  onLoadedRef.current = onLoaded;

  const [src, setSrc] = useState<string | null>(() => {
    if (previewSrc) return previewSrc;
    return getCachedThumbnail(localPath, maxDim);
  });
  const [failed, setFailed] = useState(false);
  const [visible, setVisible] = useState(false);
  const [retryAttempt, setRetryAttempt] = useState(0);

  useEffect(() => {
    setFailed(false);
    setRetryAttempt(0);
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
    let retryTimer: number | null = null;
    void loadImageThumbnail(localPath, maxDim).then((resolved) => {
      if (!active) return;
      if (resolved) {
        setSrc(resolved);
        setFailed(false);
      } else if (retryAttempt < THUMB_RETRY_DELAYS_MS.length) {
        // Delay retries to avoid permanent failure placeholders during atomic file rename.
        retryTimer = window.setTimeout(() => {
          if (active) {
            setRetryAttempt((n) => n + 1);
          }
        }, THUMB_RETRY_DELAYS_MS[retryAttempt]);
      } else {
        setFailed(true);
      }
    });
    return () => {
      active = false;
      if (retryTimer !== null) {
        window.clearTimeout(retryTimer);
      }
    };
  }, [visible, src, localPath, maxDim, retryAttempt]);

  const showImage = Boolean(src && !failed);
  const wrapperClass = showImage
    ? `overflow-hidden ${className}`.trim()
    : `flex items-center justify-center overflow-hidden ${className} ${placeholderClassName}`.trim();

  return (
    <div ref={hostRef} className={wrapperClass}>
      {showImage ? (
        <img
          src={src!}
          alt={alt}
          loading="lazy"
          decoding="async"
          draggable={false}
          onLoad={() => {
            if (src) onLoadedRef.current?.(src);
          }}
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
