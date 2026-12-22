import { useEffect, useRef, useState } from "react";
import { isTauriRuntime, limesApi } from "../../lib/ipc";
import type { ConversationDto } from "../../types/limes";

export function useChatWallpaper({
  conversation,
  globalWallpaper,
  convWallpaperOverride,
  onUpdateConvWallpaper,
  onNotify,
}: {
  conversation: ConversationDto | null;
  globalWallpaper: string;
  convWallpaperOverride: string | null;
  onUpdateConvWallpaper: (
    convId: string,
    wallpaperRef: string | null,
  ) => Promise<boolean>;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}) {
  const [wallpaperBusy, setWallpaperBusy] = useState(false);
  const [wallpaperDataCache, setWallpaperDataCache] = useState<
    Record<string, string>
  >({});
  const [failedWallpapers, setFailedWallpapers] = useState<
    Record<string, boolean>
  >({});
  const requestedWallpapersRef = useRef<Set<string>>(new Set());

  const effectiveWallpaper = convWallpaperOverride ?? globalWallpaper ?? "none";

  // Load local image wallpaper into memory cache when needed (runs even when no conversation is selected)
  useEffect(() => {
    if (!effectiveWallpaper.startsWith("image:")) return;
    if (wallpaperDataCache[effectiveWallpaper]) return;
    if (requestedWallpapersRef.current.has(effectiveWallpaper)) return;
    if (!isTauriRuntime()) return;

    requestedWallpapersRef.current.add(effectiveWallpaper);
    void limesApi
      .readChatWallpaper(effectiveWallpaper)
      .then((dataUrl) => {
        setWallpaperDataCache((prev) => ({
          ...prev,
          [effectiveWallpaper]: dataUrl,
        }));
      })
      .catch((err) => {
        console.warn("Failed to load chat wallpaper:", err);
        setFailedWallpapers((prev) => ({
          ...prev,
          [effectiveWallpaper]: true,
        }));
      });
  }, [effectiveWallpaper, wallpaperDataCache]);

  const handlePickConvWallpaperImage = async () => {
    if (!conversation || wallpaperBusy) return;
    if (!isTauriRuntime()) {
      onNotify("上传本地背景图片需在桌面客户端中运行");
      return;
    }
    setWallpaperBusy(true);
    try {
      const picked = await limesApi.pickImageFile("选择当前会话的背景图片");
      if (!picked) return;
      const wpRef = await limesApi.importChatWallpaper(picked);
      const ok = await onUpdateConvWallpaper(conversation.conv_id, wpRef);
      if (ok) {
        onNotify("已更新当前会话聊天背景");
      }
    } catch (err) {
      onNotify(`设置会话背景失败：${String(err)}`, "error");
    } finally {
      setWallpaperBusy(false);
    }
  };

  return {
    effectiveWallpaper,
    wallpaperBusy,
    wallpaperDataCache,
    failedWallpapers,
    handlePickConvWallpaperImage,
  };
}
