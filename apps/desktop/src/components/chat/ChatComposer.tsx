import {
  useEffect,
  useRef,
  useState,
  type ClipboardEvent,
  type KeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  type RefObject,
} from "react";
import {
  BarChart3,
  Bell,
  BookMarked,
  Check,
  ClipboardCheck,
  Dices,
  FileText,
  Flame,
  Folder,
  FolderUp,
  Image as ImageIcon,
  Paperclip,
  Scissors,
  Send,
  Smile,
  X,
} from "lucide-react";
import type { ConversationDto, MessageDto, PeerDto } from "../../types/limes";
import { PasteImageModal } from "../Modals";
import { AnchoredPopover } from "../ui/AnchoredPopover";
import { EmojiText } from "../ui/EmojiGlyph";
import { LazyThumbImage } from "../ui/LazyThumbImage";
import { Tooltip } from "../ui/Tooltip";
import {
  buildReplyPreviewFromMessage,
  type PendingPasteImage,
} from "./chatHelpers";
import {
  BURN_TTL_MAX_SECS,
  BURN_TTL_MIN_SECS,
  BURN_TTL_OPTIONS,
  formatBurnTtl,
} from "./BurnMessageCard";
import type { MentionCandidate } from "./mentionHelpers";
import { MentionPopover } from "./MentionPopover";

interface ChatComposerProps {
  conversation: ConversationDto;
  peer: PeerDto | null;
  inputText: string;
  replyTo: MessageDto | null;
  ackMode: boolean;
  ackTitle: string;
  burnMode: boolean;
  burnTtlSecs: number;
  sending: boolean;
  composerHeight: number;
  resizingComposer: boolean;
  textareaRef: RefObject<HTMLTextAreaElement | null>;
  emojiBtnRef: RefObject<HTMLButtonElement | null>;
  phraseBtnRef: RefObject<HTMLButtonElement | null>;
  nudgeBtnRef: RefObject<HTMLButtonElement | null>;
  emojiPickerOpen: boolean;
  phrasePopoverOpen: boolean;
  nudgePopoverOpen: boolean;
  nudgeText: string;
  nudgeBusy: boolean;
  pendingPaste: PendingPasteImage | null;
  mentionOpen: boolean;
  mentionCandidates: MentionCandidate[];
  mentionActiveIndex: number;
  onMentionHoverIndex: (index: number) => void;
  onSelectMention: (candidate: MentionCandidate) => void;
  onUpdateMentionFromCaret: (text: string, caret: number | null) => void;
  onCancelPaste: () => void;
  onConfirmPaste: (payload: PendingPasteImage) => Promise<void>;
  onComposerResizeStart: (e: ReactPointerEvent<HTMLDivElement>) => void;
  onInputChange: (next: string, caret?: number | null) => void;
  onInputKeyDown: (e: KeyboardEvent<HTMLTextAreaElement>) => void;
  onPaste: (e: ClipboardEvent<HTMLTextAreaElement>) => Promise<void>;
  onSubmit: () => Promise<void>;
  onCancelReply: () => void;
  onToggleEmojiPicker: () => void;
  onTogglePhrasePopover: () => void;
  onPickFiles: () => Promise<void>;
  onPickFolder: () => Promise<void>;
  onToggleNudgePopover: () => void;
  onCloseNudgePopover: () => void;
  onNudgeTextChange: (next: string) => void;
  onSendNudge: () => Promise<void>;
  onOpenCreatePoll: () => void;
  onOpenCreateRaffle: () => void;
  onToggleAckMode: () => void;
  onAckTitleChange: (next: string) => void;
  onExitAckMode: () => void;
  onToggleBurnMode: () => void;
  onBurnTtlChange: (secs: number) => void;
  onExitBurnMode: () => void;
  onStartScreenshot: (hideMain: boolean) => void;
  onNotify?: (message: string, tone?: "info" | "error") => void;
}

export function ChatComposer({
  conversation,
  peer,
  inputText,
  replyTo,
  ackMode,
  ackTitle,
  burnMode,
  burnTtlSecs,
  sending,
  composerHeight,
  resizingComposer,
  textareaRef,
  emojiBtnRef,
  phraseBtnRef,
  nudgeBtnRef,
  emojiPickerOpen,
  phrasePopoverOpen,
  nudgePopoverOpen,
  nudgeText,
  nudgeBusy,
  pendingPaste,
  mentionOpen,
  mentionCandidates,
  mentionActiveIndex,
  onMentionHoverIndex,
  onSelectMention,
  onUpdateMentionFromCaret,
  onCancelPaste,
  onConfirmPaste,
  onComposerResizeStart,
  onInputChange,
  onInputKeyDown,
  onPaste,
  onSubmit,
  onCancelReply,
  onToggleEmojiPicker,
  onTogglePhrasePopover,
  onPickFiles,
  onPickFolder,
  onToggleNudgePopover,
  onCloseNudgePopover,
  onNudgeTextChange,
  onSendNudge,
  onOpenCreatePoll,
  onOpenCreateRaffle,
  onToggleAckMode,
  onAckTitleChange,
  onExitAckMode,
  onToggleBurnMode,
  onBurnTtlChange,
  onExitBurnMode,
  onStartScreenshot,
  onNotify,
}: ChatComposerProps) {
  const [customBurnOpen, setCustomBurnOpen] = useState(false);
  const [customBurnDraft, setCustomBurnDraft] = useState("");
  const customBurnInputRef = useRef<HTMLInputElement | null>(null);
  const cancelCustomBurnRef = useRef(false);
  const isCustomBurnTtl = !BURN_TTL_OPTIONS.some(
    (opt) => opt.secs === burnTtlSecs,
  );

  useEffect(() => {
    if (!burnMode || conversation.conv_type !== "dm") {
      setCustomBurnOpen(false);
    }
  }, [burnMode, conversation.conv_type]);

  useEffect(() => {
    if (customBurnOpen) {
      customBurnInputRef.current?.focus();
      customBurnInputRef.current?.select();
    }
  }, [customBurnOpen]);

  const commitCustomBurnTtl = () => {
    if (cancelCustomBurnRef.current) {
      cancelCustomBurnRef.current = false;
      return;
    }
    const trimmed = customBurnDraft.trim();
    if (!/^\d+$/.test(trimmed)) {
      onNotify?.(
        `自定义时长需为 ${BURN_TTL_MIN_SECS}–${BURN_TTL_MAX_SECS} 秒之间的整数`,
        "info",
      );
      setCustomBurnOpen(false);
      return;
    }
    const parsed = Number.parseInt(trimmed, 10);
    if (
      !Number.isFinite(parsed) ||
      parsed < BURN_TTL_MIN_SECS ||
      parsed > BURN_TTL_MAX_SECS
    ) {
      onNotify?.(
        `自定义时长需为 ${BURN_TTL_MIN_SECS}–${BURN_TTL_MAX_SECS} 秒之间的整数`,
        "info",
      );
      setCustomBurnOpen(false);
      return;
    }
    onBurnTtlChange(parsed);
    setCustomBurnOpen(false);
  };

  return (
    <>
      {/* Resizable Borderless Full-Bleed Composer */}
      <footer className="relative z-20 shrink-0 border-t border-[var(--lm-divider)] bg-[var(--lm-canvas-bg)]">
        <MentionPopover
          open={mentionOpen}
          candidates={mentionCandidates}
          activeIndex={mentionActiveIndex}
          onHoverIndex={onMentionHoverIndex}
          onSelect={onSelectMention}
        />

        {/* Draggable Top Resize Handle */}
        <div
          role="separator"
          aria-orientation="horizontal"
          aria-label="拖拽调整输入框高度"
          onPointerDown={onComposerResizeStart}
          className={`group absolute -top-1 right-0 left-0 z-30 flex h-2.5 cursor-row-resize items-center justify-center select-none ${
            resizingComposer ? "bg-[var(--lm-brand)]/15" : ""
          }`}
        >
          <span
            className={`h-0.5 w-10 rounded-full transition ${
              resizingComposer
                ? "bg-[var(--lm-brand)]"
                : "bg-transparent group-hover:bg-[var(--lm-brand)]/60"
            }`}
          />
        </div>

        {replyTo && !(burnMode && conversation.conv_type === "dm") ? (() => {
          const composerReply = buildReplyPreviewFromMessage(replyTo);
          return (
            <div className="flex items-center justify-between gap-2.5 border-b border-[var(--lm-border-subtle)] bg-[var(--lm-canvas-subtle)] px-4 py-2 text-xs">
              <div className="flex min-w-0 flex-1 items-center gap-2 border-l-2 border-[var(--lm-brand)] pl-2.5">
                {composerReply.image_path ? (
                  <LazyThumbImage
                    localPath={composerReply.image_path}
                    alt={composerReply.file_name ?? "图片"}
                    maxDim={96}
                    iconSize={13}
                    className="h-7 w-7 shrink-0 rounded bg-[var(--lm-surface)]"
                    imgClassName="h-full w-full object-cover"
                  />
                ) : composerReply.msg_type === "image" ? (
                  <span className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]">
                    <ImageIcon size={13} strokeWidth={1.75} />
                  </span>
                ) : composerReply.msg_type === "folder" ? (
                  <span className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded bg-[#FFF3E5] text-[#E37318] dark:bg-[#3F2E1A] dark:text-[#FFB156]">
                    <Folder size={13} strokeWidth={1.75} />
                  </span>
                ) : composerReply.msg_type === "file" ? (
                  <span className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]">
                    <FileText size={13} strokeWidth={1.75} />
                  </span>
                ) : null}

                <div className="min-w-0 flex-1">
                  <div className="truncate text-[11px] font-medium text-[var(--lm-brand-text)]">
                    回复 {composerReply.sender_name}
                  </div>
                  <div className="truncate text-[11px] text-[var(--lm-text-secondary)]">
                    <EmojiText text={composerReply.summary} />
                  </div>
                </div>
              </div>
              <button
                type="button"
                onClick={onCancelReply}
                className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded text-[var(--lm-text-muted)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                aria-label="取消引用"
              >
                <X size={14} strokeWidth={1.75} />
              </button>
            </div>
          );
        })() : null}

        {/* Composer icon strip */}
        <div className="flex h-9 items-center justify-between px-3">
          <div className="flex min-w-0 items-center gap-0.5 overflow-x-auto no-scrollbar">
            <Tooltip
              label="表情与自定义表情"
              side="top"
              disabled={emojiPickerOpen}
            >
              <button
                ref={emojiBtnRef}
                type="button"
                onClick={onToggleEmojiPicker}
                className={`inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-md transition ${
                  emojiPickerOpen
                    ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                    : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                }`}
                aria-label="表情与自定义表情"
              >
                <Smile size={16} strokeWidth={1.75} />
              </button>
            </Tooltip>

            <Tooltip
              label="常用短语"
              side="top"
              disabled={phrasePopoverOpen}
            >
              <button
                ref={phraseBtnRef}
                type="button"
                onClick={onTogglePhrasePopover}
                className={`inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-md transition ${
                  phrasePopoverOpen
                    ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                    : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                }`}
                aria-label="常用短语"
              >
                <BookMarked size={16} strokeWidth={1.75} />
              </button>
            </Tooltip>

            <Tooltip label="发送文件" shortcut="Ctrl+O" side="top">
              <button
                type="button"
                onClick={() => void onPickFiles()}
                className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                aria-label="发送文件"
              >
                <Paperclip size={16} strokeWidth={1.75} />
              </button>
            </Tooltip>

            <Tooltip label="发送文件夹" side="top">
              <button
                type="button"
                onClick={() => void onPickFolder()}
                className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                aria-label="发送文件夹"
              >
                <FolderUp size={16} strokeWidth={1.75} />
              </button>
            </Tooltip>

            <div className="mx-1 h-3.5 w-px bg-[var(--lm-border)]" />

            <div className="relative shrink-0">
              <Tooltip
                label="发送震动提醒"
                side="top"
                disabled={nudgePopoverOpen}
              >
                <button
                  ref={nudgeBtnRef}
                  type="button"
                  onClick={onToggleNudgePopover}
                  className={`inline-flex h-7 w-7 items-center justify-center rounded-md transition ${
                    nudgePopoverOpen
                      ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                      : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  }`}
                  aria-label="发送震动提醒"
                >
                  <Bell size={16} strokeWidth={1.75} />
                </button>
              </Tooltip>

              <AnchoredPopover
                open={nudgePopoverOpen && peer !== null}
                anchorRef={nudgeBtnRef}
                onClose={onCloseNudgePopover}
                side="top"
                align="start"
                ariaLabel="发送震动提醒"
                className="w-72 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-3 shadow-xl"
              >
                <div className="mb-1.5 flex items-center justify-between gap-2">
                  <span className="min-w-0 truncate text-xs font-semibold text-[var(--lm-text-primary)]">
                    震动提醒 · {conversation.title}
                  </span>
                  <button
                    type="button"
                    onClick={onCloseNudgePopover}
                    className="shrink-0 text-[var(--lm-text-muted)] hover:text-[var(--lm-text-primary)]"
                    aria-label="关闭"
                  >
                    <X size={13} strokeWidth={1.75} />
                  </button>
                </div>
                <p className="mb-2 text-[11px] text-[var(--lm-text-muted)]">
                  对方在后台时也会弹出提醒卡片（15 秒内不重复提醒，忙碌或勿扰时静默）。
                </p>
                <textarea
                  value={nudgeText}
                  onChange={(e) => onNudgeTextChange(e.target.value)}
                  rows={2}
                  maxLength={200}
                  autoFocus
                  placeholder="可选：输入提醒内容（留空则发送默认提醒）..."
                  className="w-full resize-none rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] p-2 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
                />
                <div className="mt-2 flex items-center justify-between">
                  <span className="text-[10px] text-[var(--lm-text-muted)] tabular-nums">
                    {nudgeText.length}/200
                  </span>
                  <button
                    type="button"
                    disabled={nudgeBusy}
                    onClick={() => void onSendNudge()}
                    className="inline-flex h-7 items-center gap-1 rounded-md bg-[var(--lm-brand)] px-3 text-xs font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
                  >
                    <Send size={12} strokeWidth={1.75} />
                    {nudgeBusy ? "发送中..." : "立即提醒"}
                  </button>
                </div>
              </AnchoredPopover>
            </div>

            <Tooltip label="发起投票或接龙" side="top">
              <button
                type="button"
                onClick={onOpenCreatePoll}
                className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                aria-label="发起投票或接龙"
              >
                <BarChart3 size={16} strokeWidth={1.75} />
              </button>
            </Tooltip>

            {conversation.conv_type === "group" ? (
              <Tooltip label="发起群互动抓阄 / 盲盒抽签" side="top">
                <button
                  type="button"
                  onClick={onOpenCreateRaffle}
                  className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  aria-label="发起群互动抓阄"
                >
                  <Dices size={16} strokeWidth={1.75} />
                </button>
              </Tooltip>
            ) : null}

            <Tooltip
              label={
                ackMode
                  ? "取消「需要确认」通知模式"
                  : "切换「需要确认」模式（接收方点击“已收到”回执）"
              }
              side="top"
            >
              <button
                type="button"
                onClick={onToggleAckMode}
                className={`inline-flex h-7 items-center gap-1 rounded-md px-2 text-[11px] font-medium transition ${
                  ackMode
                    ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                    : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                }`}
                aria-label="需要确认模式"
              >
                <ClipboardCheck size={15} strokeWidth={1.75} />
                <span className="hidden sm:inline">需确认</span>
              </button>
            </Tooltip>

            {conversation.conv_type === "dm" ? (
              <Tooltip label="阅后即焚" side="top">
                <button
                  type="button"
                  onClick={onToggleBurnMode}
                  className={`inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-md transition ${
                    burnMode
                      ? "bg-amber-500/15 text-amber-600 dark:bg-amber-400/20 dark:text-amber-300"
                      : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  }`}
                  aria-label="阅后即焚"
                >
                  <Flame size={16} strokeWidth={1.75} />
                </button>
              </Tooltip>
            ) : null}

            <Tooltip
              label="屏幕截图（Shift+点击隐藏主窗）"
              shortcut="Ctrl+Alt+A"
              side="top"
            >
              <button
                type="button"
                onClick={(e) => onStartScreenshot(e.shiftKey)}
                onContextMenu={(e) => {
                  e.preventDefault();
                  onStartScreenshot(true);
                }}
                className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                aria-label="屏幕截图"
              >
                <Scissors size={16} strokeWidth={1.75} />
              </button>
            </Tooltip>
          </div>
        </div>

        {/* Optional Single-Chat Burn-After-Reading Mode Strip */}
        {burnMode && conversation.conv_type === "dm" ? (
          <div className="flex flex-wrap items-center gap-2 border-y border-amber-500/20 bg-amber-50/90 px-4 py-1.5 text-xs dark:border-amber-400/20 dark:bg-amber-950/35">
            <span className="inline-flex shrink-0 items-center gap-1 font-medium text-amber-700 dark:text-amber-300">
              <Flame size={13} strokeWidth={1.75} />
              阅后即焚已开启 · 查看后 {formatBurnTtl(burnTtlSecs)} 销毁
            </span>
            <div className="flex flex-wrap items-center gap-1">
              {BURN_TTL_OPTIONS.map((opt) => (
                <button
                  key={opt.secs}
                  type="button"
                  onMouseDown={(e) => {
                    if (customBurnOpen) e.preventDefault();
                  }}
                  onClick={() => {
                    cancelCustomBurnRef.current = true;
                    setCustomBurnOpen(false);
                    onBurnTtlChange(opt.secs);
                  }}
                  className={`inline-flex h-5 items-center rounded-full px-2 text-[11px] font-medium transition ${
                    burnTtlSecs === opt.secs
                      ? "bg-amber-500 text-white shadow-2xs dark:bg-amber-400 dark:text-amber-950"
                      : "bg-amber-500/10 text-amber-800 hover:bg-amber-500/20 dark:bg-amber-400/10 dark:text-amber-200 dark:hover:bg-amber-400/20"
                  }`}
                >
                  {opt.label}
                </button>
              ))}
              {customBurnOpen ? (
                <div className="inline-flex h-5 items-center gap-1 rounded-full border border-amber-500/45 bg-[var(--lm-canvas-bg)] pr-0.5 pl-2 dark:border-amber-400/45">
                  <input
                    ref={customBurnInputRef}
                    type="number"
                    inputMode="numeric"
                    min={BURN_TTL_MIN_SECS}
                    max={BURN_TTL_MAX_SECS}
                    step={1}
                    value={customBurnDraft}
                    onChange={(e) => setCustomBurnDraft(e.target.value)}
                    onBlur={commitCustomBurnTtl}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        e.preventDefault();
                        e.currentTarget.blur();
                      } else if (e.key === "Escape") {
                        e.preventDefault();
                        cancelCustomBurnRef.current = true;
                        setCustomBurnOpen(false);
                      }
                    }}
                    aria-label="自定义销毁秒数（3–3600）"
                    placeholder="3-3600"
                    className="w-12 bg-transparent text-[11px] font-medium text-[var(--lm-text-primary)] tabular-nums placeholder:text-[var(--lm-text-muted)] focus:outline-none [appearance:textfield] [&::-webkit-inner-spin-button]:appearance-none [&::-webkit-outer-spin-button]:appearance-none"
                  />
                  <span className="text-[10.5px] text-[var(--lm-text-muted)]">
                    秒
                  </span>
                  <button
                    type="button"
                    onMouseDown={(e) => e.preventDefault()}
                    onClick={commitCustomBurnTtl}
                    aria-label="确认自定义时长"
                    className="inline-flex h-4 w-4 shrink-0 items-center justify-center rounded-full bg-amber-500 text-white hover:bg-amber-600 dark:bg-amber-400 dark:text-amber-950"
                  >
                    <Check size={10} strokeWidth={2.25} />
                  </button>
                </div>
              ) : (
                <button
                  type="button"
                  onClick={() => {
                    cancelCustomBurnRef.current = false;
                    setCustomBurnDraft(String(burnTtlSecs));
                    setCustomBurnOpen(true);
                  }}
                  className={`inline-flex h-5 items-center rounded-full px-2 text-[11px] font-medium transition ${
                    isCustomBurnTtl
                      ? "bg-amber-500 text-white shadow-2xs dark:bg-amber-400 dark:text-amber-950"
                      : "border border-amber-500/30 bg-amber-500/5 text-amber-800 hover:bg-amber-500/15 dark:border-amber-400/30 dark:bg-amber-400/5 dark:text-amber-200 dark:hover:bg-amber-400/15"
                  }`}
                >
                  {isCustomBurnTtl
                    ? `自定义 · ${formatBurnTtl(burnTtlSecs)}`
                    : "自定义"}
                </button>
              )}
            </div>
            <button
              type="button"
              onMouseDown={(e) => {
                if (customBurnOpen) e.preventDefault();
              }}
              onClick={() => {
                cancelCustomBurnRef.current = true;
                setCustomBurnOpen(false);
                onExitBurnMode();
              }}
              className="ml-auto inline-flex h-5 w-5 shrink-0 items-center justify-center rounded text-amber-700/75 hover:bg-amber-500/15 hover:text-amber-900 dark:text-amber-300/75 dark:hover:bg-amber-400/15 dark:hover:text-amber-100"
              aria-label="关闭阅后即焚模式"
            >
              <X size={12} strokeWidth={1.75} />
            </button>
          </div>
        ) : null}

        {/* Optional Strong-Ack Mode Strip */}
        {ackMode ? (
          <div className="flex flex-wrap items-center gap-2 border-y border-[var(--lm-border-subtle)] bg-[var(--lm-brand-soft)]/55 px-4 py-1.5 text-xs">
            <span className="inline-flex shrink-0 items-center gap-1 font-medium text-[var(--lm-brand-text)]">
              <ClipboardCheck size={13} strokeWidth={1.75} />
              确认通知
            </span>
            <input
              value={ackTitle}
              onChange={(e) => onAckTitleChange(e.target.value)}
              maxLength={80}
              placeholder="可选：输入通知标题（如：图纸提交节点）"
              className="h-6 min-w-[140px] flex-1 rounded bg-[var(--lm-canvas-bg)]/90 px-2 text-[11.5px] text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:ring-1 focus:ring-[var(--lm-brand)] focus:outline-none"
            />
            <button
              type="button"
              onClick={onExitAckMode}
              className="inline-flex h-5 w-5 shrink-0 items-center justify-center rounded text-[var(--lm-text-muted)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              aria-label="退出确认通知模式"
            >
              <X size={12} strokeWidth={1.75} />
            </button>
          </div>
        ) : null}

        {/* Borderless transparent textarea with resizable height */}
        <div className="px-4">
          <textarea
            ref={textareaRef}
            value={inputText}
            onChange={(e) =>
              onInputChange(e.target.value, e.target.selectionStart)
            }
            onClick={(e) => {
              const el = e.currentTarget;
              if (el.selectionStart === el.selectionEnd) {
                onUpdateMentionFromCaret(el.value, el.selectionStart);
              }
            }}
            onKeyUp={(e) => {
              if (
                mentionOpen &&
                (e.key === "ArrowUp" ||
                  e.key === "ArrowDown" ||
                  e.key === "Enter" ||
                  e.key === "Tab" ||
                  e.key === "Escape")
              ) {
                return;
              }
              const el = e.currentTarget;
              if (el.selectionStart === el.selectionEnd) {
                onUpdateMentionFromCaret(el.value, el.selectionStart);
              }
            }}
            onKeyDown={onInputKeyDown}
            onPaste={(e) => void onPaste(e)}
            style={{
              height: `${composerHeight}px`,
              fontSize: "var(--lm-chat-font-size)",
            }}
            placeholder={
              burnMode && conversation.conv_type === "dm"
                ? `输入阅后即焚消息（查看后 ${formatBurnTtl(burnTtlSecs)} 销毁）...`
                : ackMode
                  ? `输入需要「${conversation.title}」确认收到的通知正文...`
                  : `发送给 ${conversation.title}...`
            }
            className="w-full resize-none border-0 bg-transparent p-0 leading-relaxed text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:outline-none"
          />
        </div>

        {/* Quiet footer bar */}
        <div className="flex h-10 items-center justify-end px-4 pb-1">
          <button
            type="button"
            disabled={sending || !inputText.trim()}
            onClick={() => void onSubmit()}
            className={`inline-flex h-7 shrink-0 items-center justify-center whitespace-nowrap rounded-md px-4 text-xs font-medium transition ${
              burnMode && conversation.conv_type === "dm"
                ? "bg-amber-600 text-white hover:bg-amber-700 disabled:bg-amber-500/20 disabled:text-amber-900/75 dark:bg-amber-400 dark:text-amber-950 dark:hover:bg-amber-300 dark:disabled:bg-amber-400/20 dark:disabled:text-amber-200/80"
                : "bg-[var(--lm-brand)] text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-40"
            }`}
          >
            {burnMode && conversation.conv_type === "dm"
              ? "焚烧发送"
              : ackMode
                ? "发送确认通知"
                : "发送"}
          </button>
        </div>
      </footer>

      {pendingPaste ? (
        <PasteImageModal
          targetTitle={conversation.title}
          previewUrl={pendingPaste.previewUrl}
          fileName={pendingPaste.fileName}
          sizeBytes={pendingPaste.sizeBytes}
          onCancel={onCancelPaste}
          onConfirm={() => onConfirmPaste(pendingPaste)}
        />
      ) : null}
    </>
  );
}
