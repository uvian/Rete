import {
  DEFAULT_EMPTY_STATE_QUOTE,
  getWallpaperPresetStyle,
} from "../../lib/appearance";
import { isTauriRuntime } from "../../lib/ipc";

export function ChatIdleView({
  globalWallpaper,
  wallpaperDataCache,
  failedWallpapers,
  isDark,
  wallpaperOpacity,
  wallpaperBlur,
  wallpaperDarkDim,
  emptyStateQuote,
}: {
  globalWallpaper: string;
  wallpaperDataCache: Record<string, string>;
  failedWallpapers: Record<string, boolean>;
  isDark: boolean;
  wallpaperOpacity: number;
  wallpaperBlur: number;
  wallpaperDarkDim: boolean;
  emptyStateQuote: string;
}) {
  const idleWallpaperRef = globalWallpaper || "none";
  const isCustomImageWallpaper = idleWallpaperRef.startsWith("image:");
  const idleWallpaperImageUrl = isCustomImageWallpaper
    ? (wallpaperDataCache[idleWallpaperRef] ?? null)
    : null;
  const idleWallpaperFailed =
    isCustomImageWallpaper && Boolean(failedWallpapers[idleWallpaperRef]);
  const idleWallpaperLoading =
    isCustomImageWallpaper &&
    !idleWallpaperImageUrl &&
    !idleWallpaperFailed &&
    isTauriRuntime();
  const idlePresetStyle = !isCustomImageWallpaper
    ? getWallpaperPresetStyle(idleWallpaperRef, isDark)
    : null;
  const resolvedQuote = emptyStateQuote.trim() || DEFAULT_EMPTY_STATE_QUOTE;

  return (
    <main className="relative flex min-w-0 flex-1 flex-col items-center justify-center overflow-hidden bg-[var(--lm-canvas-bg)] p-8">
      {idleWallpaperImageUrl ? (
        <div
          aria-hidden="true"
          className="pointer-events-none absolute inset-0 z-0 overflow-hidden"
        >
          <div
            style={{
              backgroundImage: `url("${idleWallpaperImageUrl}")`,
              backgroundSize: "cover",
              backgroundPosition: "center",
              opacity: Math.max(0.05, wallpaperOpacity / 100),
              filter:
                wallpaperBlur > 0 ? `blur(${wallpaperBlur}px)` : undefined,
              transform: wallpaperBlur > 0 ? "scale(1.06)" : undefined,
            }}
            className="absolute inset-0 transition-opacity duration-200"
          />
          {isDark && wallpaperDarkDim ? (
            <div className="absolute inset-0 bg-[#0e1014]/55" />
          ) : null}
        </div>
      ) : idlePresetStyle ? (
        <div
          aria-hidden="true"
          className="pointer-events-none absolute inset-0 z-0 overflow-hidden"
        >
          <div
            style={{
              ...idlePresetStyle,
              opacity: Math.min(1, Math.max(0.2, (wallpaperOpacity + 40) / 100)),
              filter:
                wallpaperBlur > 0 ? `blur(${wallpaperBlur}px)` : undefined,
              transform: wallpaperBlur > 0 ? "scale(1.04)" : undefined,
            }}
            className="absolute inset-0 transition-opacity duration-200"
          />
          {isDark && wallpaperDarkDim ? (
            <div className="absolute inset-0 bg-[#0e1014]/25" />
          ) : null}
        </div>
      ) : null}

      {!idleWallpaperImageUrl && !idleWallpaperLoading ? (
        <p
          className="relative z-10 max-w-md select-none px-4 text-center font-serif text-[15px] leading-relaxed tracking-[0.04em] text-[var(--lm-text-muted)]/85 italic dark:text-[var(--lm-text-secondary)]/65"
          style={{
            fontFamily:
              'Georgia, "Kaiti SC", "STKaiti", "KaiTi", "Songti SC", serif',
          }}
        >
          {resolvedQuote}
        </p>
      ) : null}
    </main>
  );
}

export function ChatActiveWallpaperLayer({
  hasActiveWallpaper,
  wallpaperImageUrl,
  wallpaperPresetStyle,
  wallpaperOpacity,
  wallpaperBlur,
  wallpaperDarkDim,
  isDark,
}: {
  hasActiveWallpaper: boolean;
  wallpaperImageUrl: string | null;
  wallpaperPresetStyle: ReturnType<typeof getWallpaperPresetStyle>;
  wallpaperOpacity: number;
  wallpaperBlur: number;
  wallpaperDarkDim: boolean;
  isDark: boolean;
}) {
  if (!hasActiveWallpaper) return null;

  return (
    <div
      aria-hidden="true"
      className="pointer-events-none absolute inset-0 z-0 overflow-hidden"
    >
      {wallpaperImageUrl ? (
        <div
          style={{
            backgroundImage: `url("${wallpaperImageUrl}")`,
            backgroundSize: "cover",
            backgroundPosition: "center",
            opacity: Math.max(0.05, wallpaperOpacity / 100),
            filter: wallpaperBlur > 0 ? `blur(${wallpaperBlur}px)` : undefined,
            transform: wallpaperBlur > 0 ? "scale(1.06)" : undefined,
          }}
          className="absolute inset-0 transition-opacity duration-200"
        />
      ) : wallpaperPresetStyle ? (
        <div
          style={{
            ...wallpaperPresetStyle,
            opacity: Math.min(1, Math.max(0.2, (wallpaperOpacity + 40) / 100)),
            filter: wallpaperBlur > 0 ? `blur(${wallpaperBlur}px)` : undefined,
            transform: wallpaperBlur > 0 ? "scale(1.04)" : undefined,
          }}
          className="absolute inset-0 transition-opacity duration-200"
        />
      ) : null}

      {isDark && wallpaperDarkDim ? (
        <div
          className={`absolute inset-0 ${
            wallpaperImageUrl ? "bg-[#0e1014]/55" : "bg-[#0e1014]/25"
          }`}
        />
      ) : null}
    </div>
  );
}
