import { useEffect, useState } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { isTauriRuntime, limesApi } from "../../lib/ipc";
import type { DroppedItemInfoDto } from "../../types/limes";

export function useChatDragDrop({
  convId,
  onDropItems,
  onNotify,
}: {
  convId: string | null;
  onDropItems: (items: DroppedItemInfoDto[]) => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}) {
  const [isDragging, setIsDragging] = useState(false);

  useEffect(() => {
    if (!isTauriRuntime() || !convId) return;
    let active = true;
    let unlisten: (() => void) | null = null;

    void getCurrentWebview()
      .onDragDropEvent((event) => {
        if (!active) return;
        const payload = event.payload;
        if (payload.type === "enter" || payload.type === "over") {
          setIsDragging(true);
        } else if (payload.type === "leave") {
          setIsDragging(false);
        } else if (payload.type === "drop") {
          setIsDragging(false);
          if (payload.paths.length > 0) {
            void limesApi
              .inspectDroppedPaths(payload.paths)
              .then((items) => {
                if (active && items.length > 0) {
                  onDropItems(items);
                }
              })
              .catch((err) => {
                if (active) {
                  onNotify(`读取拖放文件信息失败：${String(err)}`, "error");
                }
              });
          }
        }
      })
      .then((fn) => {
        if (!active) {
          fn();
          return;
        }
        unlisten = fn;
      })
      .catch((err) => {
        console.warn("Failed to attach drag-drop listener:", err);
      });

    return () => {
      active = false;
      setIsDragging(false);
      unlisten?.();
    };
  }, [convId, onDropItems, onNotify]);

  return { isDragging, setIsDragging };
}
