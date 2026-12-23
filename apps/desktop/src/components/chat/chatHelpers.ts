import { createElement } from "react";
import { isImageName, localDayKey } from "../../lib/format";
import type {
  MessageDto,
  ReplyPreviewDto,
  TransferDto,
} from "../../types/limes";

export { localDayKey };

export const COMPOSER_HEIGHT_STORAGE_KEY = "limes.desktop.composer_height";
export const GROUP_MERGE_WINDOW_MS = 2 * 60 * 1000;

export function getInitialComposerHeight(): number {
  try {
    const raw = localStorage.getItem(COMPOSER_HEIGHT_STORAGE_KEY);
    const parsed = Number(raw);
    if (Number.isFinite(parsed) && parsed >= 56 && parsed <= 300) {
      return Math.round(parsed);
    }
  } catch {
    // Ignore storage error
  }
  return 84;
}

export interface PendingPasteImage {
  fileName: string;
  previewUrl: string;
  bytes: number[];
  sizeBytes: number;
}

export type StreamItem =
  | { kind: "date"; key: string; label: string }
  | {
      kind: "message";
      key: string;
      msg: MessageDto;
      groupedWithPrev: boolean;
      groupedWithNext: boolean;
    };

export function estimateTextLines(text: string): number {
  if (!text) return 1;
  const paragraphs = text.split("\n");
  let lines = 0;
  for (const p of paragraphs) {
    let weighted = 0;
    for (let i = 0; i < p.length; i += 1) {
      weighted += p.charCodeAt(i) > 0xff ? 1.85 : 1;
    }
    lines += Math.max(1, Math.ceil(weighted / 36));
  }
  return Math.min(lines, 24);
}

export function estimateStreamItemSize(item: StreamItem | undefined): number {
  if (!item) return 72;
  if (item.kind === "date") return 36;
  const { msg, groupedWithPrev } = item;
  if (msg.status === "recalled" || msg.msg_type === "system") return 40;

  let height: number;
  const hasImageTransfer = msg.transfers.some(
    (ft) =>
      ft.state !== "pending_manual" &&
      (msg.msg_type === "image" || isImageName(ft.file_name)),
  );
  if (msg.burn_card) {
    height = msg.burn_card.burned ? 52 : msg.burn_card.is_image ? 220 : 108;
  } else if (msg.sticker) {
    height = 162;
  } else if (hasImageTransfer || msg.msg_type === "image") {
    height = 212;
  } else if (msg.ack_card || msg.poll_card || msg.raffle_card) {
    height = 160;
  } else if (
    msg.msg_type === "file" ||
    msg.msg_type === "folder" ||
    msg.transfers.length > 0
  ) {
    height = 104;
  } else {
    const base = groupedWithPrev ? 18 : 30;
    height = base + estimateTextLines(msg.content) * 22;
  }

  if (msg.reply_to_id) height += 44;
  if (msg.reactions.length > 0) height += 30;
  return height;
}

export function TelegramBubbleTail({
  isSelf,
  fill,
  stroke,
}: {
  isSelf: boolean;
  fill?: string;
  stroke?: string;
}) {
  const resolvedFill =
    fill ?? (isSelf ? "var(--lm-bubble-out)" : "var(--lm-bubble-in)");
  return createElement(
    "svg",
    {
      width: 9,
      height: 10,
      viewBox: "0 0 9 10",
      "aria-hidden": true,
      className: `pointer-events-none absolute top-0 z-[2] ${
        isSelf ? "-right-[8px] -scale-x-100" : "-left-[8px]"
      }`,
    },
    createElement("path", {
      d: "M9 0H1.4C0.35 0 0 0.9 0.7 1.65C4.2 4.1 6.8 6.8 8 10H9V0Z",
      fill: resolvedFill,
    }),
    stroke
      ? createElement("path", {
          d: "M9 0.5H1.4C0.45 0.5 0.25 1.15 0.75 1.68C4.15 4.05 6.72 6.72 7.95 9.85",
          fill: "none",
          stroke,
          strokeWidth: 1,
        })
      : null,
  );
}

export function getBubbleRadiusClass(
  isSelf: boolean,
  groupedWithPrev: boolean,
  groupedWithNext: boolean,
): string {
  if (!groupedWithPrev) {
    if (groupedWithNext) {
      return isSelf
        ? "rounded-xl rounded-tr-none rounded-br-[5px]"
        : "rounded-xl rounded-tl-none rounded-bl-[5px]";
    }
    return isSelf
      ? "rounded-xl rounded-tr-none"
      : "rounded-xl rounded-tl-none";
  }
  if (groupedWithNext) {
    return isSelf
      ? "rounded-xl rounded-r-[5px]"
      : "rounded-xl rounded-l-[5px]";
  }
  return isSelf
    ? "rounded-xl rounded-tr-[5px]"
    : "rounded-xl rounded-tl-[5px]";
}

export function parseFolderSummary(content: string): {
  folderName: string;
  totalFiles?: number;
  totalBytes?: number;
  localPath?: string;
} {
  try {
    const parsed = JSON.parse(content) as {
      folder_name?: string;
      total_files?: number;
      total_bytes?: number;
      local_path?: string;
    };
    if (parsed && typeof parsed.folder_name === "string") {
      return {
        folderName: parsed.folder_name,
        totalFiles: parsed.total_files,
        totalBytes: parsed.total_bytes,
        localPath:
          typeof parsed.local_path === "string" && parsed.local_path.trim()
            ? parsed.local_path.trim()
            : undefined,
      };
    }
  } catch {
    // Plain folder name fallback
  }
  return { folderName: content };
}

export function hasUsableLocalTransferPath(ft: TransferDto): boolean {
  return (
    Boolean(ft.local_path && ft.local_path.trim().length > 0) &&
    (ft.local_exists || ft.state === "done" || ft.direction === "send")
  );
}

export function stripTrailingPathSegments(rawPath: string, count: number): string {
  if (count <= 0) return rawPath;
  const trimmed = rawPath.replace(/[\\/]+$/, "");
  let current = trimmed;
  for (let i = 0; i < count; i += 1) {
    const idx = Math.max(current.lastIndexOf("\\"), current.lastIndexOf("/"));
    if (idx <= 0) return rawPath;
    // Preserve drive root like "D:\"
    if (idx === 2 && current[1] === ":") {
      return current.slice(0, 3);
    }
    current = current.slice(0, idx);
  }
  return current || rawPath;
}

export function resolveFolderRootFromTransfer(ft: TransferDto): string {
  const local = ft.local_path.trim();
  const relSegments = ft.rel_path
    .split(/[\\/]/)
    .map((s) => s.trim())
    .filter(Boolean);
  if (relSegments.length > 1) {
    return stripTrailingPathSegments(local, relSegments.length - 1);
  }
  return stripTrailingPathSegments(local, 1);
}

export interface ResolvedMessageMediaTarget {
  openPath: string | null;
  revealPath: string | null;
  lightboxId: string | null;
  imageTransfer: TransferDto | null;
  isFolder: boolean;
}

export function resolveMessageMediaTarget(
  msg: MessageDto,
  preferredTransferId?: string | null,
): ResolvedMessageMediaTarget {
  if (preferredTransferId) {
    const exact = msg.transfers.find(
      (ft) => ft.transfer_id === preferredTransferId && hasUsableLocalTransferPath(ft),
    );
    if (exact) {
      const isImg =
        exact.is_image ||
        msg.msg_type === "image" ||
        isImageName(exact.file_name);
      return {
        openPath: exact.local_path,
        revealPath: exact.local_path,
        lightboxId: isImg ? exact.transfer_id : null,
        imageTransfer: isImg ? exact : null,
        isFolder: false,
      };
    }
  }

  if (msg.sticker) {
    const casPath = msg.sticker.local_path?.trim() || null;
    return {
      openPath: null,
      revealPath: casPath,
      lightboxId: `sticker:${msg.msg_id}`,
      imageTransfer: null,
      isFolder: false,
    };
  }

  const usableTransfers = msg.transfers.filter(hasUsableLocalTransferPath);

  if (msg.msg_type === "folder") {
    const summary = parseFolderSummary(msg.content);
    if (summary.localPath) {
      return {
        openPath: summary.localPath,
        revealPath: summary.localPath,
        lightboxId: null,
        imageTransfer: null,
        isFolder: true,
      };
    }
    const firstFt = usableTransfers[0];
    if (firstFt) {
      const folderRoot = resolveFolderRootFromTransfer(firstFt);
      return {
        openPath: folderRoot,
        revealPath: folderRoot,
        lightboxId: null,
        imageTransfer: null,
        isFolder: true,
      };
    }
  }

  const firstImg = usableTransfers.find(
    (ft) =>
      ft.is_image || msg.msg_type === "image" || isImageName(ft.file_name),
  );
  if (firstImg) {
    return {
      openPath: firstImg.local_path,
      revealPath: firstImg.local_path,
      lightboxId: firstImg.transfer_id,
      imageTransfer: firstImg,
      isFolder: false,
    };
  }

  const firstFile = usableTransfers[0];
  if (firstFile) {
    return {
      openPath: firstFile.local_path,
      revealPath: firstFile.local_path,
      lightboxId: null,
      imageTransfer: null,
      isFolder: false,
    };
  }

  return {
    openPath: null,
    revealPath: null,
    lightboxId: null,
    imageTransfer: null,
    isFolder: false,
  };
}

export function buildReplyPreviewFromMessage(msg: MessageDto): ReplyPreviewDto {
  const isRecalled = msg.status === "recalled";
  if (isRecalled) {
    return {
      msg_id: msg.msg_id,
      sender_uid: msg.sender_uid,
      sender_name: msg.sender_name,
      msg_type: msg.msg_type,
      summary: "原消息已撤回",
      image_path: null,
      file_name: null,
      is_recalled: true,
      is_deleted: false,
    };
  }

  let summary = msg.content;
  let fileName: string | null = null;
  let imagePath: string | null = null;
  let resolvedType = msg.msg_type;

  if (msg.burn_card) {
    summary = msg.burn_card.burned
      ? "[阅后即焚消息已销毁]"
      : msg.burn_card.is_image
        ? "[阅后即焚图片]"
        : "[阅后即焚消息]";
  } else if (msg.sticker) {
    resolvedType = "image";
    summary = msg.sticker.name ? `[表情] ${msg.sticker.name}` : "[表情]";
  } else if (msg.ack_card) {
    summary = msg.ack_card.title
      ? `[确认通知] ${msg.ack_card.title}`
      : `[确认通知] ${msg.content.replace(/\s+/g, " ").trim()}`;
  } else if (msg.poll_card) {
    summary = `${msg.poll_card.mode === "jielong" ? "[接龙]" : "[投票]"} ${msg.poll_card.title}`;
  } else if (msg.raffle_card) {
    summary = `${msg.raffle_card.mode === "blind_box" ? "[盲盒抽签]" : "[互动抓阄]"} ${msg.raffle_card.title}`;
  } else if (msg.msg_type === "folder") {
    const info = parseFolderSummary(msg.content);
    fileName = info.folderName;
    summary =
      info.totalFiles !== undefined && info.totalFiles > 0
        ? `[文件夹] ${info.folderName} (${info.totalFiles} 项)`
        : `[文件夹] ${info.folderName}`;
  } else if (msg.msg_type === "image" || (msg.msg_type === "file" && isImageName(msg.content))) {
    resolvedType = "image";
    fileName = msg.content || null;
    summary = msg.content ? `[图片] ${msg.content}` : "[图片]";
  } else if (msg.msg_type === "file") {
    fileName = msg.content || null;
    summary = `[文件] ${msg.content}`;
  } else {
    summary = msg.content.replace(/\s+/g, " ").trim();
  }

  const imgTransfer = msg.transfers.find(
    (ft) =>
      ft.local_path &&
      (ft.is_image || msg.msg_type === "image" || isImageName(ft.file_name)) &&
      (ft.state === "done" || ft.direction === "send"),
  );
  if (imgTransfer) {
    imagePath = imgTransfer.local_path;
    resolvedType = "image";
    fileName = fileName ?? imgTransfer.file_name;
  }

  return {
    msg_id: msg.msg_id,
    sender_uid: msg.sender_uid,
    sender_name: msg.sender_name,
    msg_type: resolvedType,
    summary,
    image_path: imagePath,
    file_name: fileName,
    is_recalled: false,
    is_deleted: false,
  };
}
