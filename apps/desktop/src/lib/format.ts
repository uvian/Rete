import type {
  PeerDto,
  TransferDto,
  TransferState,
  UiConnectionKind,
  UiPresence,
} from "../types/limes";

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let idx = 0;
  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024;
    idx += 1;
  }
  const digits = idx === 0 ? 0 : value >= 100 ? 0 : value >= 10 ? 1 : 2;
  return `${value.toFixed(digits)} ${units[idx]}`;
}

export function formatSpeed(bytesPerSec: number): string {
  if (!Number.isFinite(bytesPerSec) || bytesPerSec <= 0) return "0 MB/s";
  if (bytesPerSec < 1024 * 1024) {
    return `${(bytesPerSec / 1024).toFixed(bytesPerSec >= 100 * 1024 ? 0 : 1)} KB/s`;
  }
  return `${(bytesPerSec / (1024 * 1024)).toFixed(1)} MB/s`;
}

export function formatTimestamp(ms: number): string {
  if (!ms) return "";
  const date = new Date(ms);
  const now = new Date();
  const hh = String(date.getHours()).padStart(2, "0");
  const mm = String(date.getMinutes()).padStart(2, "0");

  const sameDay =
    date.getFullYear() === now.getFullYear() &&
    date.getMonth() === now.getMonth() &&
    date.getDate() === now.getDate();
  if (sameDay) {
    return `${hh}:${mm}`;
  }

  const yesterday = new Date(now);
  yesterday.setDate(now.getDate() - 1);
  const isYesterday =
    date.getFullYear() === yesterday.getFullYear() &&
    date.getMonth() === yesterday.getMonth() &&
    date.getDate() === yesterday.getDate();
  if (isYesterday) {
    return `昨天 ${hh}:${mm}`;
  }

  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  if (date.getFullYear() === now.getFullYear()) {
    return `${month}/${day}`;
  }
  return `${date.getFullYear()}/${month}/${day}`;
}

export function formatShortTime(ms: number): string {
  if (!ms) return "";
  const date = new Date(ms);
  return `${String(date.getHours()).padStart(2, "0")}:${String(
    date.getMinutes(),
  ).padStart(2, "0")}`;
}

export function localDayKey(ms: number): string {
  const d = new Date(ms);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(
    d.getDate(),
  ).padStart(2, "0")}`;
}

export function formatDateDivider(ms: number): string {
  if (!ms) return "";
  const date = new Date(ms);
  const now = new Date();

  const sameDay =
    date.getFullYear() === now.getFullYear() &&
    date.getMonth() === now.getMonth() &&
    date.getDate() === now.getDate();
  if (sameDay) return "今天";

  const yesterday = new Date(now);
  yesterday.setDate(now.getDate() - 1);
  const isYesterday =
    date.getFullYear() === yesterday.getFullYear() &&
    date.getMonth() === yesterday.getMonth() &&
    date.getDate() === yesterday.getDate();
  if (isYesterday) return "昨天";

  const year = date.getFullYear();
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `${year}年${month}月${day}日`;
}

export function peerLabel(peer: PeerDto): string {
  if (peer.remark.trim()) return peer.remark.trim();
  if (peer.display_name.trim()) return peer.display_name.trim();
  return peer.user_id.slice(0, 10);
}

export function initialsOf(name: string): string {
  const clean = name.trim();
  if (!clean) return "LM";
  // For Chinese names (2-4 chars), Feishu/DingTalk displays the last 2 characters cleanly
  if (/^[\u4e00-\u9fa5]{2,4}$/.test(clean)) {
    return clean.slice(-2);
  }
  const parts = clean.split(/\s+/);
  if (parts.length >= 2) {
    return `${parts[0][0] ?? ""}${parts[1][0] ?? ""}`.toUpperCase();
  }
  return clean.slice(0, 2).toUpperCase();
}

export const PRESENCE_META: Record<
  UiPresence,
  { label: string; dotClass: string; badgeClass: string }
> = {
  online: {
    label: "在线",
    dotClass: "bg-[#2EA121]",
    badgeClass:
      "bg-[#E8F7EA] text-[#1D7F14] dark:bg-[#1E3A24] dark:text-[#6CD368]",
  },
  busy: {
    label: "忙碌",
    dotClass: "bg-[#F54A45]",
    badgeClass:
      "bg-[#FEECEB] text-[#D83931] dark:bg-[#422325] dark:text-[#FF827D]",
  },
  away: {
    label: "离开",
    dotClass: "bg-[#FF8800]",
    badgeClass:
      "bg-[#FFF3E5] text-[#C86600] dark:bg-[#3F2E1A] dark:text-[#FFB156]",
  },
  do_not_disturb: {
    label: "勿扰",
    dotClass: "bg-[#D83931]",
    badgeClass:
      "bg-[#FEECEB] text-[#D83931] dark:bg-[#422325] dark:text-[#FF827D]",
  },
  invisible: {
    label: "隐身",
    dotClass: "bg-[#9AA0A6]",
    badgeClass:
      "bg-[#F2F3F5] text-[#646A73] dark:bg-[#2A2C32] dark:text-[#9AA0A6]",
  },
};

export const CONNECTION_META: Record<
  UiConnectionKind,
  { label: string; shortLabel: string; pillClass: string }
> = {
  direct: {
    label: "局域网直连",
    shortLabel: "直连",
    pillClass:
      "bg-[#E8F7EA] text-[#1D7F14] dark:bg-[#1E3A24] dark:text-[#6CD368]",
  },
  relayed: {
    label: "跨网段中继",
    shortLabel: "中继",
    pillClass:
      "bg-[#EBF1FF] text-[#245BDB] dark:bg-[#203354] dark:text-[#7AA3FF]",
  },
  offline: {
    label: "离线",
    shortLabel: "离线",
    pillClass:
      "bg-[#F2F3F5] text-[#8F959E] dark:bg-[#2A2C32] dark:text-[#8E949E]",
  },
};

export const TRANSFER_STATE_META: Record<
  TransferState,
  { label: string; badgeClass: string }
> = {
  pending_manual: {
    label: "待确认",
    badgeClass:
      "bg-[#FFF3E5] text-[#C86600] dark:bg-[#3F2E1A] dark:text-[#FFB156]",
  },
  queued: {
    label: "等待中",
    badgeClass:
      "bg-[#F2F3F5] text-[#646A73] dark:bg-[#2A2C32] dark:text-[#9AA0A6]",
  },
  transferring: {
    label: "传输中",
    badgeClass:
      "bg-[#EBF1FF] text-[#245BDB] dark:bg-[#203354] dark:text-[#7AA3FF]",
  },
  paused: {
    label: "已暂停",
    badgeClass:
      "bg-[#F2F3F5] text-[#646A73] dark:bg-[#2A2C32] dark:text-[#9AA0A6]",
  },
  done: {
    label: "已完成",
    badgeClass:
      "bg-[#E8F7EA] text-[#1D7F14] dark:bg-[#1E3A24] dark:text-[#6CD368]",
  },
  failed: {
    label: "失败",
    badgeClass:
      "bg-[#FEECEB] text-[#D83931] dark:bg-[#422325] dark:text-[#FF827D]",
  },
  canceled: {
    label: "已取消",
    badgeClass:
      "bg-[#F2F3F5] text-[#8F959E] dark:bg-[#2A2C32] dark:text-[#8E949E]",
  },
};

export const ON_DEMAND_TRANSFER_BADGE = {
  label: "按需下载",
  badgeClass:
    "bg-[#EBF1FF] text-[#245BDB] dark:bg-[#203354] dark:text-[#7AA3FF]",
};

export const MISSING_LOCAL_BADGE = {
  label: "本地已移除",
  badgeClass:
    "bg-[#F2F3F5] text-[#646A73] dark:bg-[#2A2C32] dark:text-[#9AA0A6]",
};

export type TransferCardKind =
  | "ask_offer"
  | "on_demand_sync"
  | "local_ready"
  | "redownload"
  | "other";

export function classifyTransferCard(
  ft: TransferDto,
  promptedIds?: ReadonlySet<string>,
  dismissedIds?: ReadonlySet<string>,
): TransferCardKind {
  const hasLocalPath = ft.local_path.trim().length > 0;
  if (ft.state === "done" && hasLocalPath && ft.local_exists) {
    return "local_ready";
  }
  if (ft.direction === "recv" && ft.state === "done" && !ft.local_exists) {
    return "redownload";
  }
  if (ft.direction === "recv" && ft.state === "pending_manual") {
    const isDismissed = Boolean(dismissedIds?.has(ft.transfer_id));
    const isPrompted = Boolean(promptedIds?.has(ft.transfer_id));
    return isPrompted || (!isDismissed && hasLocalPath)
      ? "ask_offer"
      : "on_demand_sync";
  }
  return "other";
}

export function isImageName(name: string): boolean {
  const lower = name.toLowerCase();
  return (
    lower.endsWith(".png") ||
    lower.endsWith(".jpg") ||
    lower.endsWith(".jpeg") ||
    lower.endsWith(".webp") ||
    lower.endsWith(".gif") ||
    lower.endsWith(".bmp")
  );
}
