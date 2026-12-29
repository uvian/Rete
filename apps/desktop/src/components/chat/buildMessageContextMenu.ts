import {
  AtSign,
  BookmarkPlus,
  Copy,
  CornerUpLeft,
  ExternalLink,
  Eye,
  FolderSearch,
  Forward,
  RotateCw,
  ScanText,
  Trash2,
  Undo2,
} from "lucide-react";
import { getCachedThumbnail } from "../../lib/imageThumbCache";
import { isTauriRuntime, limesApi } from "../../lib/ipc";
import type { ConversationDto, MessageDto } from "../../types/limes";
import type { LightboxImageItem } from "../ImageLightbox";
import type { OcrTargetRequest } from "../OcrResultModal";
import type { ContextMenuGroup } from "../ui/ContextMenu";
import { resolveMessageMediaTarget } from "./chatHelpers";

export interface MessageContextMenuState {
  msgId: string;
  transferId: string | null;
  x: number;
  y: number;
  selectedText: string;
}

export function buildMessageContextMenuGroups({
  conversation,
  contextMenuMsg,
  msgContextMenu,
  selfUserId,
  conversationImages,
  onReply,
  onMentionMember,
  onNotify,
  onOpenForward,
  onSetOcrTarget,
  onSaveMessageAsSticker,
  onOpenLightbox,
  onOpenFile,
  onRevealFile,
  onRetryMessage,
  onRecallMessage,
  onDeleteMessage,
}: {
  conversation: ConversationDto | null;
  contextMenuMsg: MessageDto | null;
  msgContextMenu: MessageContextMenuState | null;
  selfUserId: string;
  conversationImages: LightboxImageItem[];
  onReply: (convId: string, msg: MessageDto) => void;
  onMentionMember?: (userId: string, displayName: string) => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
  onOpenForward: (msg: MessageDto) => void;
  onSetOcrTarget: (target: OcrTargetRequest) => void;
  onSaveMessageAsSticker: (payload: {
    casHash?: string | null;
    localPath?: string | null;
    name?: string | null;
  }) => Promise<void>;
  onOpenLightbox: (index: number) => void;
  onOpenFile: (path: string) => Promise<void>;
  onRevealFile: (path: string) => Promise<void>;
  onRetryMessage: (msgId: string) => Promise<void>;
  onRecallMessage: (msgId: string) => Promise<void>;
  onDeleteMessage: (msgId: string) => Promise<void>;
}): ContextMenuGroup[] {
  if (!conversation || !contextMenuMsg || !msgContextMenu) return [];
  const msg = contextMenuMsg;
  const isSelf = msg.sender_uid === selfUserId;
  // Burn-after-reading messages strictly prohibit reply, copy, forward, save-as, OCR, or reveal.
  if (msg.burn_card) {
    const groups: ContextMenuGroup[] = [];
    if (isSelf && !msg.burn_card.burned && msg.status !== "recalled") {
      groups.push({
        id: "msg-lifecycle",
        items: [
          {
            id: "recall",
            label: "撤回",
            icon: Undo2,
            onSelect: () => void onRecallMessage(msg.msg_id),
          },
        ],
      });
    }
    groups.push({
      id: "msg-danger",
      items: [
        {
          id: "delete",
          label: "删除",
          icon: Trash2,
          danger: true,
          onSelect: () => void onDeleteMessage(msg.msg_id),
        },
      ],
    });
    return groups;
  }
  const hasSelection = msgContextMenu.selectedText.length > 0;
  const mediaTarget = resolveMessageMediaTarget(
    msg,
    msgContextMenu.transferId,
  );
  const doneImageTransfer = mediaTarget.imageTransfer;
  const lightboxIdx = mediaTarget.lightboxId
    ? conversationImages.findIndex((it) => it.id === mediaTarget.lightboxId)
    : -1;

  const primaryItems: ContextMenuGroup["items"] = [];
  if (msg.status !== "recalled" && msg.msg_type !== "system") {
    primaryItems.push({
      id: "reply",
      label: "引用回复",
      icon: CornerUpLeft,
      onSelect: () => onReply(conversation.conv_id, msg),
    });
    if (
      conversation.conv_type === "group" &&
      !isSelf &&
      onMentionMember &&
      msg.sender_uid
    ) {
      primaryItems.push({
        id: "mention-sender",
        label: "提及 TA",
        icon: AtSign,
        onSelect: () => onMentionMember(msg.sender_uid, msg.sender_name),
      });
    }
  }

  if (hasSelection) {
    const textToCopy = msgContextMenu.selectedText;
    primaryItems.push({
      id: "copy-selection",
      label: "复制选中文字",
      icon: Copy,
      onSelect: () => {
        void (async () => {
          try {
            if (isTauriRuntime()) {
              await limesApi.copyPlainText(textToCopy);
            } else {
              await navigator.clipboard.writeText(textToCopy);
            }
            onNotify("已复制选中内容");
          } catch (err) {
            onNotify(`复制失败：${String(err)}`, "error");
          }
        })();
      },
    });
  }

  if (
    (msg.msg_type === "text" || msg.msg_type === "system") &&
    msg.status !== "recalled"
  ) {
    primaryItems.push({
      id: "copy-full",
      label: hasSelection ? "复制整条消息" : "复制",
      icon: Copy,
      onSelect: () => {
        void (async () => {
          try {
            if (isTauriRuntime()) {
              await limesApi.copyPlainText(msg.content);
            } else {
              await navigator.clipboard.writeText(msg.content);
            }
            onNotify("已复制");
          } catch (err) {
            onNotify(`复制失败：${String(err)}`, "error");
          }
        })();
      },
    });
  }

  if (msg.status !== "recalled" && msg.msg_type !== "system") {
    primaryItems.push({
      id: "forward",
      label: "转发",
      icon: Forward,
      onSelect: () => onOpenForward(msg),
    });
  }

  if (msg.status !== "recalled" && (msg.sticker || doneImageTransfer)) {
    primaryItems.push(
      {
        id: "ocr-image",
        label: "识别文字",
        icon: ScanText,
        onSelect: () => {
          if (msg.sticker) {
            onSetOcrTarget({
              fileName: msg.sticker.name || "图片表情",
              casHash: msg.sticker.cas_hash,
            });
          } else if (doneImageTransfer) {
            onSetOcrTarget({
              fileName: doneImageTransfer.file_name,
              localPath: doneImageTransfer.local_path,
              previewSrc:
                getCachedThumbnail(doneImageTransfer.local_path, 480) ?? null,
            });
          }
        },
      },
      {
        id: "save-to-stickers",
        label: "保存到表情库",
        icon: BookmarkPlus,
        onSelect: () => {
          if (msg.sticker) {
            void onSaveMessageAsSticker({
              casHash: msg.sticker.cas_hash,
              name: msg.sticker.name || null,
            });
          } else if (doneImageTransfer) {
            void onSaveMessageAsSticker({
              localPath: doneImageTransfer.local_path,
              name: doneImageTransfer.file_name.replace(/\.[^.]+$/, ""),
            });
          }
        },
      },
    );
  }

  if (msg.status !== "recalled") {
    if (lightboxIdx >= 0) {
      primaryItems.push({
        id: "view-original-image",
        label: "查看原图",
        icon: Eye,
        onSelect: () => onOpenLightbox(lightboxIdx),
      });
    }
    if (mediaTarget.openPath) {
      const targetOpen = mediaTarget.openPath;
      primaryItems.push({
        id: "open-file",
        label: mediaTarget.isFolder ? "打开文件夹" : "打开文件",
        icon: ExternalLink,
        onSelect: () => void onOpenFile(targetOpen),
      });
    }
    if (mediaTarget.revealPath) {
      const targetReveal = mediaTarget.revealPath;
      primaryItems.push({
        id: "reveal-file",
        label: "在文件夹中显示",
        icon: FolderSearch,
        onSelect: () => void onRevealFile(targetReveal),
      });
    }
  }

  const lifecycleItems: ContextMenuGroup["items"] = [];
  if (isSelf && (msg.status === "failed" || msg.status === "sent")) {
    lifecycleItems.push({
      id: "retry",
      label: "重新发送",
      icon: RotateCw,
      onSelect: () => void onRetryMessage(msg.msg_id),
    });
  }
  if (isSelf && msg.status !== "recalled" && msg.msg_type !== "system") {
    lifecycleItems.push({
      id: "recall",
      label: "撤回",
      icon: Undo2,
      onSelect: () => void onRecallMessage(msg.msg_id),
    });
  }

  const groups: ContextMenuGroup[] = [];
  if (primaryItems.length > 0) {
    groups.push({ id: "msg-primary", items: primaryItems });
  }
  if (lifecycleItems.length > 0) {
    groups.push({ id: "msg-lifecycle", items: lifecycleItems });
  }
  groups.push({
    id: "msg-danger",
    items: [
      {
        id: "delete",
        label: "删除",
        icon: Trash2,
        danger: true,
        onSelect: () => void onDeleteMessage(msg.msg_id),
      },
    ],
  });
  return groups;
}
