import { useEffect, useRef, useState, type ReactNode } from "react";
import { Eye, Flame, Loader2 } from "lucide-react";
import { isTauriRuntime, limesApi } from "../../lib/ipc";
import type { BurnCardDto, MessageDto } from "../../types/limes";
import { EmojiText } from "../ui/EmojiGlyph";
import { TelegramBubbleTail } from "./chatHelpers";

export const BURN_TTL_MIN_SECS = 3;
export const BURN_TTL_MAX_SECS = 3600;

export const BURN_TTL_OPTIONS: ReadonlyArray<{
  secs: number;
  label: string;
}> = [
  { secs: 3, label: "3秒" },
  { secs: 5, label: "5秒" },
  { secs: 10, label: "10秒" },
  { secs: 30, label: "30秒" },
  { secs: 60, label: "1分钟" },
  { secs: 300, label: "5分钟" },
];

export function formatBurnTtl(secs: number): string {
  if (secs >= 60) {
    const mins = Math.floor(secs / 60);
    const rem = secs % 60;
    return rem === 0 ? `${mins}分钟` : `${mins}分${rem}秒`;
  }
  return `${secs}秒`;
}

export function formatBurnCountdown(remainingMs: number): string {
  const totalSecs = Math.max(0, Math.ceil(remainingMs / 1000));
  if (totalSecs >= 60) {
    const m = Math.floor(totalSecs / 60);
    const s = totalSecs % 60;
    return `${m}:${String(s).padStart(2, "0")}`;
  }
  return `${totalSecs}s`;
}

function useBurnRemainingMs(burn: BurnCardDto): number | null {
  const compute = () => {
    if (burn.burned) return 0;
    if (burn.expires_at_ms === null) return null;
    return Math.max(0, burn.expires_at_ms - Date.now());
  };

  const [remainingMs, setRemainingMs] = useState<number | null>(compute);

  useEffect(() => {
    const next = compute();
    setRemainingMs(next);
    if (burn.burned || burn.expires_at_ms === null) {
      return;
    }
    const timer = window.setInterval(() => {
      const rem = Math.max(0, (burn.expires_at_ms ?? 0) - Date.now());
      setRemainingMs(rem);
      if (rem <= 0) {
        window.clearInterval(timer);
      }
    }, 250);
    return () => window.clearInterval(timer);
  }, [burn.burned, burn.expires_at_ms]);

  return remainingMs;
}

interface BurnMessageCardProps {
  msg: MessageDto;
  burn: BurnCardDto;
  isSelf: boolean;
  showTail: boolean;
  radiusClass: string;
  metaFooter?: ReactNode;
  onRevealBurn: (msgId: string) => Promise<void>;
  onOpenBurnLightbox: (msgId: string) => void;
  onMediaLoaded: (msgId: string) => void;
}

export function BurnMessageCard({
  msg,
  burn,
  isSelf,
  showTail,
  radiusClass,
  metaFooter,
  onRevealBurn,
  onOpenBurnLightbox,
  onMediaLoaded,
}: BurnMessageCardProps) {
  const [revealing, setRevealing] = useState(false);
  const [imageSrc, setImageSrc] = useState<string | null>(null);
  const [imageErr, setImageErr] = useState<string | null>(null);
  const remainingMs = useBurnRemainingMs(burn);

  const isDestroyed = burn.burned || (remainingMs !== null && remainingMs <= 0);
  const isRevealed = burn.revealed_at_ms !== null && !isDestroyed;
  const isSenderWaiting = isSelf && burn.revealed_at_ms === null && !isDestroyed;
  const isReceiverLocked = !isSelf && burn.revealed_at_ms === null && !isDestroyed;
  const shouldLoadImage =
    burn.is_image && !isDestroyed && (isSelf || burn.revealed_at_ms !== null);

  // Fetch decrypted image strictly into ephemeral component state (never cached in RAM/disk).
  useEffect(() => {
    if (!shouldLoadImage) {
      setImageSrc(null);
      setImageErr(null);
      return;
    }
    if (!isTauriRuntime()) {
      return;
    }
    let active = true;
    void limesApi
      .readBurnImage(msg.msg_id)
      .then((dataUrl) => {
        if (active) {
          setImageSrc(dataUrl);
          setImageErr(null);
        }
      })
      .catch((err) => {
        if (active) {
          setImageSrc(null);
          setImageErr(String(err));
        }
      });
    return () => {
      active = false;
    };
  }, [shouldLoadImage, msg.msg_id, burn.revealed_at_ms]);

  // Immediately clear ephemeral image src and re-measure virtualized row height once destroyed.
  const prevDestroyedRef = useRef(isDestroyed);
  useEffect(() => {
    if (isDestroyed && imageSrc) {
      setImageSrc(null);
    }
    if (!prevDestroyedRef.current && isDestroyed) {
      onMediaLoaded(msg.msg_id);
    }
    prevDestroyedRef.current = isDestroyed;
  }, [isDestroyed, imageSrc, msg.msg_id, onMediaLoaded]);

  if (isDestroyed) {
    return (
      <div
        className={`inline-flex max-w-full items-center gap-1.5 rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface)]/95 px-3 py-2 text-xs text-[var(--lm-text-secondary)] select-none ${
          isSelf ? "justify-end" : "justify-start"
        }`}
      >
        <Flame
          size={13}
          strokeWidth={1.75}
          className="shrink-0 opacity-80"
        />
        <span>该阅后即焚消息已销毁</span>
      </div>
    );
  }

  if (isReceiverLocked) {
    const ttlLabel = formatBurnTtl(burn.ttl_secs);
    const kindLabel = burn.is_image ? "阅后即焚图片" : "阅后即焚消息";
    return (
      <button
        type="button"
        disabled={revealing}
        onClick={() => {
          if (revealing) return;
          setRevealing(true);
          void onRevealBurn(msg.msg_id).finally(() => setRevealing(false));
        }}
        className="group/burn relative flex w-full min-w-[216px] max-w-[300px] items-center gap-2.5 overflow-hidden rounded-xl border border-amber-500/30 bg-amber-50/75 px-3.5 py-2.5 text-left shadow-2xs backdrop-blur-xs transition hover:border-amber-500/50 hover:bg-amber-50/95 focus:outline-none focus-visible:ring-2 focus-visible:ring-amber-500/40 disabled:opacity-70 dark:border-amber-400/25 dark:bg-amber-950/35 dark:hover:border-amber-400/45 dark:hover:bg-amber-950/50"
      >
        <span className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-amber-500/15 text-amber-600 dark:bg-amber-400/15 dark:text-amber-300">
          {revealing ? (
            <Loader2 size={16} strokeWidth={1.75} className="animate-spin" />
          ) : (
            <Flame size={16} strokeWidth={1.75} />
          )}
        </span>
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-1 text-[12.5px] font-medium text-[var(--lm-text-primary)]">
            <span>{kindLabel}</span>
          </div>
          <div className="mt-0.5 flex items-center gap-1 text-[11px] text-amber-700/90 dark:text-amber-300/90">
            <Eye size={11} strokeWidth={1.75} className="shrink-0" />
            <span className="truncate">
              点击查看（{ttlLabel}后销毁）
            </span>
          </div>
        </div>
      </button>
    );
  }

  const totalMs = Math.max(1000, burn.ttl_secs * 1000);
  const progressPct =
    isRevealed && remainingMs !== null
      ? Math.max(0, Math.min(100, (remainingMs / totalMs) * 100))
      : 100;

  return (
    <div className="relative min-w-0 max-w-full">
      {showTail ? (
        <TelegramBubbleTail
          isSelf={isSelf}
          fill={isSelf ? "var(--lm-bubble-out)" : "var(--lm-bubble-in)"}
        />
      ) : null}
      <div
        className={`relative min-w-0 max-w-full overflow-hidden border border-amber-500/30 shadow-2xs dark:border-amber-400/25 ${radiusClass} ${
          isSelf ? "bg-[var(--lm-bubble-out)]" : "bg-[var(--lm-bubble-in)]"
        }`}
      >
        {/* Content area */}
        {burn.is_image ? (
          <div
            onCopy={(e) => e.preventDefault()}
            onDragStart={(e) => e.preventDefault()}
            className="p-1.5 select-none"
          >
            {imageSrc ? (
              <button
                type="button"
                onClick={() => onOpenBurnLightbox(msg.msg_id)}
                className="block w-fit max-w-full overflow-hidden rounded-lg focus:outline-none focus-visible:ring-2 focus-visible:ring-amber-500/50"
                aria-label="查看阅后即焚图片"
              >
                <img
                  src={imageSrc}
                  alt="阅后即焚图片"
                  draggable={false}
                  onLoad={() => onMediaLoaded(msg.msg_id)}
                  className="block max-h-[240px] max-w-[260px] rounded-lg object-cover select-none"
                />
              </button>
            ) : (
              <div className="flex h-28 w-44 items-center justify-center rounded-lg bg-[var(--lm-surface)] text-[11px] text-[var(--lm-text-muted)]">
                {imageErr ? "图片已销毁或无法加载" : "正在解密图片..."}
              </div>
            )}
          </div>
        ) : (
          <div
            onCopy={(e) => e.preventDefault()}
            onDragStart={(e) => e.preventDefault()}
            style={{ fontSize: "var(--lm-chat-font-size)" }}
            className="px-3.5 pt-[8px] pb-[6px] leading-[1.55] whitespace-pre-wrap [overflow-wrap:anywhere] text-[var(--lm-text-primary)] select-none [&_img]:select-none"
          >
            <EmojiText text={msg.content} selectable={false} />
          </div>
        )}

        {/* Restrained burn status footer */}
        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-amber-500/15 bg-amber-500/[0.06] px-3 py-1 dark:border-amber-400/15 dark:bg-amber-400/[0.06]">
          {isSenderWaiting ? (
            <span className="inline-flex items-center gap-1 text-[10.5px] font-medium text-amber-700 dark:text-amber-300">
              <Flame size={11} strokeWidth={1.75} />
              <span>阅后即焚 · 待查看（{formatBurnTtl(burn.ttl_secs)}）</span>
            </span>
          ) : (
            <span className="inline-flex items-center gap-1 rounded-full bg-amber-500/15 px-1.5 py-0.5 text-[10.5px] font-semibold text-amber-700 tabular-nums dark:bg-amber-400/20 dark:text-amber-300">
              <Flame size={10} strokeWidth={2} />
              <span>{formatBurnCountdown(remainingMs ?? 0)}</span>
            </span>
          )}
          {metaFooter ? <div className="ml-auto shrink-0">{metaFooter}</div> : null}
        </div>

        {/* Smooth slim countdown bar */}
        {isRevealed ? (
          <div className="h-[2px] w-full bg-amber-500/15">
            <div
              className="h-full bg-amber-500 transition-[width] duration-200 ease-linear dark:bg-amber-400"
              style={{ width: `${progressPct}%` }}
            />
          </div>
        ) : null}
      </div>
    </div>
  );
}
