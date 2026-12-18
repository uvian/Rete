import { useEffect, useMemo, useState } from "react";
import {
  Calendar,
  ChevronLeft,
  ChevronRight,
  ExternalLink,
  FileText,
  FolderSearch,
  Image as ImageIcon,
  LocateFixed,
  X,
} from "lucide-react";
import { formatBytes, formatShortTime } from "../lib/format";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import type { ConversationMediaItemDto, MessageDto } from "../types/limes";

export type ChatDrawerTab = "images" | "files" | "calendar";

interface ChatDrawerProps {
  convId: string;
  messages: MessageDto[];
  initialTab?: ChatDrawerTab;
  onClose: () => void;
  onJumpToMessageId: (msgId: string) => void;
  onJumpToDate: (year: number, month: number, day: number) => Promise<void>;
  onOpenImagePath: (localPath: string, fileName: string) => void;
  onOpenFile: (path: string) => Promise<void>;
  onRevealFile: (path: string) => Promise<void>;
}

const WEEKDAYS = ["一", "二", "三", "四", "五", "六", "日"];

function buildMonthCells(year: number, month: number): Array<number | null> {
  const firstDow = new Date(year, month - 1, 1).getDay(); // 0=Sun..6=Sat
  const offset = firstDow === 0 ? 6 : firstDow - 1; // Mon=0..Sun=6
  const daysInMonth = new Date(year, month, 0).getDate();
  const cells: Array<number | null> = [];
  for (let i = 0; i < offset; i += 1) cells.push(null);
  for (let d = 1; d <= daysInMonth; d += 1) cells.push(d);
  while (cells.length % 7 !== 0) cells.push(null);
  return cells;
}

/**
 * Chat Right Drawer providing 「图片 / 文件 / 日历日期跳转」 views without crowding the chat header.
 */
export function ChatDrawer({
  convId,
  messages,
  initialTab = "calendar",
  onClose,
  onJumpToMessageId,
  onJumpToDate,
  onOpenImagePath,
  onOpenFile,
  onRevealFile,
}: ChatDrawerProps) {
  const [tab, setTab] = useState<ChatDrawerTab>(initialTab);
  const [mediaItems, setMediaItems] = useState<ConversationMediaItemDto[]>([]);
  const [loadingMedia, setLoadingMedia] = useState(false);
  const [thumbs, setThumbs] = useState<Record<string, string>>({});

  const now = useMemo(() => new Date(), []);
  const [calYear, setCalYear] = useState(now.getFullYear());
  const [calMonth, setCalMonth] = useState(now.getMonth() + 1);
  const [activeDays, setActiveDays] = useState<Set<number>>(new Set());
  const [loadingCal, setLoadingCal] = useState(false);
  const [jumpingDay, setJumpingDay] = useState<number | null>(null);

  useEffect(() => {
    setTab(initialTab);
  }, [initialTab]);

  // Load files & images for current conversation
  useEffect(() => {
    if (tab === "calendar") return;
    if (!isTauriRuntime()) {
      const derived: ConversationMediaItemDto[] = [];
      for (const m of messages) {
        for (const ft of m.transfers) {
          derived.push({
            transfer_id: ft.transfer_id,
            msg_id: ft.msg_id,
            direction: ft.direction,
            sender_name: m.sender_name,
            file_name: ft.file_name,
            rel_path: ft.rel_path,
            total_size: ft.total_size,
            local_path: ft.local_path,
            state: ft.state,
            is_image: ft.is_image,
            created_at: m.created_at,
          });
        }
      }
      setMediaItems(derived);
      return;
    }

    let active = true;
    setLoadingMedia(true);
    void limesApi
      .listConversationMedia(convId, 200)
      .then((list) => {
        if (active) setMediaItems(list);
      })
      .catch(() => {
        if (active) setMediaItems([]);
      })
      .finally(() => {
        if (active) setLoadingMedia(false);
      });
    return () => {
      active = false;
    };
  }, [convId, tab, messages]);

  // Load image thumbnails lazily
  useEffect(() => {
    if (!isTauriRuntime() || tab !== "images") return;
    for (const item of mediaItems) {
      if (
        item.is_image &&
        item.local_path &&
        (item.state === "done" || item.direction === "send") &&
        !thumbs[item.local_path]
      ) {
        const path = item.local_path;
        void limesApi
          .readImagePreview(path)
          .then((dataUrl) => {
            setThumbs((prev) => ({ ...prev, [path]: dataUrl }));
          })
          .catch(() => {});
      }
    }
  }, [mediaItems, tab, thumbs]);

  // Load active calendar dates for `(calYear, calMonth)`
  useEffect(() => {
    if (tab !== "calendar") return;
    if (!isTauriRuntime()) {
      const days = new Set<number>();
      for (const m of messages) {
        const dt = new Date(m.created_at);
        if (dt.getFullYear() === calYear && dt.getMonth() + 1 === calMonth) {
          days.add(dt.getDate());
        }
      }
      setActiveDays(days);
      return;
    }

    let active = true;
    setLoadingCal(true);
    void limesApi
      .listActiveDatesInMonth(convId, calYear, calMonth)
      .then((days) => {
        if (active) setActiveDays(new Set(days));
      })
      .catch(() => {
        if (active) setActiveDays(new Set());
      })
      .finally(() => {
        if (active) setLoadingCal(false);
      });
    return () => {
      active = false;
    };
  }, [convId, calYear, calMonth, tab, messages]);

  const images = useMemo(
    () => mediaItems.filter((i) => i.is_image),
    [mediaItems],
  );
  const files = useMemo(
    () => mediaItems.filter((i) => !i.is_image),
    [mediaItems],
  );
  const monthCells = useMemo(
    () => buildMonthCells(calYear, calMonth),
    [calYear, calMonth],
  );

  const goPrevMonth = () => {
    if (calMonth === 1) {
      setCalYear((y) => y - 1);
      setCalMonth(12);
    } else {
      setCalMonth((m) => m - 1);
    }
  };

  const goNextMonth = () => {
    if (calMonth === 12) {
      setCalYear((y) => y + 1);
      setCalMonth(1);
    } else {
      setCalMonth((m) => m + 1);
    }
  };

  const handleSelectDay = async (day: number) => {
    setJumpingDay(day);
    try {
      await onJumpToDate(calYear, calMonth, day);
    } finally {
      setJumpingDay(null);
    }
  };

  const isToday = (day: number) =>
    calYear === now.getFullYear() &&
    calMonth === now.getMonth() + 1 &&
    day === now.getDate();

  return (
    <aside className="flex h-full w-76 shrink-0 flex-col border-l border-[var(--lm-border)] bg-[var(--lm-sidebar-bg)] max-md:absolute max-md:top-0 max-md:right-0 max-md:z-30 max-md:shadow-2xl">
      {/* Drawer Header */}
      <div className="flex h-13 shrink-0 items-center justify-between border-b border-[var(--lm-border)] px-3.5">
        <div className="flex items-center gap-1 rounded-lg bg-[var(--lm-surface)] p-0.5 text-xs">
          {(
            [
              { id: "calendar", label: "日历", icon: Calendar },
              { id: "images", label: "图片", icon: ImageIcon },
              { id: "files", label: "文件", icon: FileText },
            ] as const
          ).map((item) => {
            const Icon = item.icon;
            const active = tab === item.id;
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => setTab(item.id)}
                className={`inline-flex h-7 items-center gap-1 rounded-md px-2.5 text-xs font-medium transition ${
                  active
                    ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-brand)] shadow-2xs"
                    : "text-[var(--lm-text-secondary)] hover:text-[var(--lm-text-primary)]"
                }`}
              >
                <Icon size={13} strokeWidth={1.75} />
                {item.label}
              </button>
            );
          })}
        </div>

        <button
          type="button"
          onClick={onClose}
          className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
          aria-label="关闭右侧抽屉"
        >
          <X size={15} strokeWidth={1.75} />
        </button>
      </div>

      {/* Drawer Content */}
      <div className="flex-1 overflow-y-auto p-3.5">
        {tab === "calendar" ? (
          <div className="space-y-4">
            <div className="flex items-center justify-between">
              <button
                type="button"
                onClick={goPrevMonth}
                className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                aria-label="上个月"
              >
                <ChevronLeft size={15} strokeWidth={1.75} />
              </button>
              <div className="text-xs font-semibold text-[var(--lm-text-primary)] tabular-nums">
                {calYear} 年 {String(calMonth).padStart(2, "0")} 月
              </div>
              <button
                type="button"
                onClick={goNextMonth}
                className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                aria-label="下个月"
              >
                <ChevronRight size={15} strokeWidth={1.75} />
              </button>
            </div>

            <div className="grid grid-cols-7 gap-1 text-center text-[11px] font-medium text-[var(--lm-text-muted)]">
              {WEEKDAYS.map((w) => (
                <div key={w} className="py-1">
                  {w}
                </div>
              ))}
            </div>

            <div className="grid grid-cols-7 gap-1">
              {monthCells.map((day, idx) => {
                if (day === null) {
                  return <div key={`empty-${idx}`} className="h-9" />;
                }
                const hasMsg = activeDays.has(day);
                const today = isToday(day);
                const busy = jumpingDay === day;
                return (
                  <button
                    key={day}
                    type="button"
                    disabled={!hasMsg || busy}
                    onClick={() => void handleSelectDay(day)}
                    className={`relative flex h-9 flex-col items-center justify-center rounded-lg text-xs tabular-nums transition ${
                      hasMsg
                        ? "bg-[var(--lm-brand-soft)] font-medium text-[var(--lm-brand)] hover:bg-[var(--lm-brand)] hover:text-white"
                        : "text-[var(--lm-text-muted)] opacity-55"
                    } ${today ? "ring-1 ring-[var(--lm-brand)]" : ""}`}
                    title={
                      hasMsg
                        ? `点击跳转至 ${calYear}-${String(calMonth).padStart(2, "0")}-${String(day).padStart(2, "0")} 首条消息`
                        : "当天无消息记录"
                    }
                  >
                    <span>{day}</span>
                    {hasMsg ? (
                      <span className="mt-0.5 h-1 w-1 rounded-full bg-current" />
                    ) : null}
                  </button>
                );
              })}
            </div>

            <div className="rounded-lg bg-[var(--lm-surface)] p-3 text-[11px] leading-relaxed text-[var(--lm-text-secondary)]">
              {loadingCal ? (
                <span>正在检索本月活跃日期...</span>
              ) : activeDays.size > 0 ? (
                <span>
                  本月共有{" "}
                  <strong className="font-semibold text-[var(--lm-text-primary)] tabular-nums">
                    {activeDays.size}
                  </strong>{" "}
                  天包含聊天记录，点击高亮日期可一键跳转至当日首条消息。
                </span>
              ) : (
                <span>本月暂无聊天记录，可切换其他月份查看。</span>
              )}
            </div>
          </div>
        ) : tab === "images" ? (
          loadingMedia ? (
            <div className="py-12 text-center text-xs text-[var(--lm-text-muted)]">
              正在加载会话图片...
            </div>
          ) : images.length === 0 ? (
            <div className="py-12 text-center text-xs text-[var(--lm-text-muted)]">
              当前会话暂无图片记录
            </div>
          ) : (
            <div className="grid grid-cols-3 gap-2">
              {images.map((item) => {
                const src = item.local_path ? thumbs[item.local_path] : undefined;
                return (
                  <div
                    key={item.transfer_id}
                    className="group relative aspect-square overflow-hidden rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)]"
                  >
                    <button
                      type="button"
                      onClick={() => {
                        if (item.local_path) {
                          onOpenImagePath(item.local_path, item.file_name);
                        } else {
                          onJumpToMessageId(item.msg_id);
                        }
                      }}
                      className="flex h-full w-full items-center justify-center focus:outline-none"
                      title={item.file_name}
                    >
                      {src ? (
                        <img
                          src={src}
                          alt={item.file_name}
                          className="h-full w-full object-cover transition group-hover:scale-105"
                        />
                      ) : (
                        <ImageIcon
                          size={20}
                          strokeWidth={1.5}
                          className="text-[var(--lm-text-muted)]"
                        />
                      )}
                    </button>
                    <button
                      type="button"
                      onClick={() => onJumpToMessageId(item.msg_id)}
                      className="absolute right-1 bottom-1 hidden h-6 w-6 items-center justify-center rounded bg-black/60 text-white group-hover:inline-flex"
                      title="定位到聊天位置"
                      aria-label="定位到聊天位置"
                    >
                      <LocateFixed size={12} strokeWidth={1.75} />
                    </button>
                  </div>
                );
              })}
            </div>
          )
        ) : loadingMedia ? (
          <div className="py-12 text-center text-xs text-[var(--lm-text-muted)]">
            正在加载会话文件...
          </div>
        ) : files.length === 0 ? (
          <div className="py-12 text-center text-xs text-[var(--lm-text-muted)]">
            当前会话暂无文件记录
          </div>
        ) : (
          <div className="space-y-2">
            {files.map((item) => (
              <div
                key={item.transfer_id}
                className="rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-2.5"
              >
                <div className="flex items-start gap-2">
                  <span className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-md bg-[var(--lm-brand-soft)] text-[var(--lm-brand)]">
                    <FileText size={15} strokeWidth={1.75} />
                  </span>
                  <div className="min-w-0 flex-1">
                    <div className="truncate text-xs font-medium text-[var(--lm-text-primary)]">
                      {item.file_name}
                    </div>
                    <div className="mt-0.5 flex items-center gap-1.5 text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                      <span>{formatBytes(item.total_size)}</span>
                      <span>·</span>
                      <span className="truncate">{item.sender_name}</span>
                      <span>·</span>
                      <span>{formatShortTime(item.created_at)}</span>
                    </div>
                  </div>
                </div>
                <div className="mt-2 flex items-center gap-1 border-t border-[var(--lm-border-subtle)] pt-1.5">
                  {item.local_path && item.state === "done" ? (
                    <>
                      <button
                        type="button"
                        onClick={() => void onOpenFile(item.local_path)}
                        className="inline-flex h-6 items-center gap-1 rounded px-2 text-[11px] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                      >
                        <ExternalLink size={11} strokeWidth={1.75} />
                        打开
                      </button>
                      <button
                        type="button"
                        onClick={() => void onRevealFile(item.local_path)}
                        className="inline-flex h-6 items-center gap-1 rounded px-2 text-[11px] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                      >
                        <FolderSearch size={11} strokeWidth={1.75} />
                        定位
                      </button>
                    </>
                  ) : null}
                  <button
                    type="button"
                    onClick={() => onJumpToMessageId(item.msg_id)}
                    className="ml-auto inline-flex h-6 items-center gap-1 rounded px-2 text-[11px] text-[var(--lm-brand)] hover:bg-[var(--lm-brand-soft)]"
                  >
                    <LocateFixed size={11} strokeWidth={1.75} />
                    查看消息
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
    </aside>
  );
}
