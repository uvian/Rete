import { useCallback, useRef } from "react";
import { useDropZone } from "../../contexts/DropZoneContext";
import { isTauriRuntime, limesApi } from "../../lib/ipc";
import type { DroppedItemInfoDto } from "../../types/limes";

export function useChatDragDrop({
  convId,
  disabled = false,
  onDropItems,
  onNotify,
}: {
  convId: string | null;
  disabled?: boolean;
  onDropItems: (items: DroppedItemInfoDto[]) => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}) {
  const convIdRef = useRef<string | null>(convId);
  convIdRef.current = convId;

  const handleDropPaths = useCallback(
    (paths: string[]) => {
      const targetConvId = convIdRef.current;
      if (!targetConvId || paths.length === 0) return;
      void limesApi
        .inspectDroppedPaths(paths)
        .then((items) => {
          if (convIdRef.current === targetConvId && items.length > 0) {
            onDropItems(items);
          }
        })
        .catch((err) => {
          if (convIdRef.current === targetConvId) {
            onNotify(`读取拖放文件信息失败：${String(err)}`, "error");
          }
        });
    },
    [onDropItems, onNotify],
  );

  const { isDragging, setIsDragging } = useDropZone({
    id: "chat-pane",
    priority: 50,
    enabled: isTauriRuntime() && Boolean(convId) && !disabled,
    onDropPaths: handleDropPaths,
  });

  return { isDragging, setIsDragging };
}
