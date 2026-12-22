import { useEffect, useState } from "react";
import { Info, Trash2, X } from "lucide-react";
import { useEscapeClose } from "../lib/useEscapeClose";
import type { ConversationDto } from "../types/limes";

interface ClearConversationModalProps {
  conversation: ConversationDto;
  onConfirm: (conversation: ConversationDto) => Promise<void>;
  onClose: () => void;
}

export function ClearConversationModal({
  conversation,
  onConfirm,
  onClose,
}: ClearConversationModalProps) {
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    setBusy(false);
  }, [conversation.conv_id]);

  useEscapeClose(true, onClose, !busy);

  const handleConfirm = async () => {
    if (busy) return;
    setBusy(true);
    try {
      await onConfirm(conversation);
      onClose();
    } catch {
      // Error already surfaced via toast; keep modal open for retry or cancel.
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget && !busy) {
          onClose();
        }
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby="clear-conversation-modal-title"
        className="flex w-full max-w-md flex-col overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] shadow-2xl"
      >
        <div className="flex items-center justify-between gap-3 border-b border-[var(--lm-border-subtle)] px-5 py-3.5">
          <div className="flex min-w-0 items-center gap-2.5">
            <span className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-[#FEECEB] text-[#D83931] dark:bg-[#422325] dark:text-[#FF827D]">
              <Trash2 size={16} strokeWidth={1.75} />
            </span>
            <h2
              id="clear-conversation-modal-title"
              className="truncate text-sm font-semibold text-[var(--lm-text-primary)]"
            >
              清空聊天记录
            </h2>
          </div>

          <button
            type="button"
            disabled={busy}
            onClick={onClose}
            className="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-md text-[var(--lm-text-muted)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] disabled:opacity-45"
            aria-label="关闭弹窗"
          >
            <X size={16} strokeWidth={1.75} />
          </button>
        </div>

        <div className="space-y-3.5 px-5 py-4">
          <p className="text-[13px] leading-5 text-[var(--lm-text-primary)]">
            确定清空「<span className="font-semibold">{conversation.title}</span>」在本机的聊天记录吗？
          </p>

          <div className="flex items-start gap-2 rounded-lg border border-[var(--lm-border-subtle)] bg-[var(--lm-surface)] px-3 py-2.5 text-xs leading-5 text-[var(--lm-text-secondary)]">
            <Info
              size={15}
              strokeWidth={1.75}
              className="mt-0.5 shrink-0 text-[var(--lm-text-muted)]"
            />
            <span>
              将清空此会话在本机的聊天与传输记录，不会删除硬盘中已保存的文件，也不会退出群聊。
            </span>
          </div>
        </div>

        <div className="flex items-center justify-end gap-2 border-t border-[var(--lm-border-subtle)] px-5 py-3">
          <button
            type="button"
            disabled={busy}
            onClick={onClose}
            className="inline-flex h-8 shrink-0 items-center justify-center rounded-md border border-[var(--lm-border)] px-3.5 text-xs font-medium text-[var(--lm-text-primary)] transition hover:bg-[var(--lm-hover)] disabled:opacity-45"
          >
            取消
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={() => void handleConfirm()}
            className="inline-flex h-8 shrink-0 items-center justify-center gap-1.5 rounded-md bg-[#D83931] px-3.5 text-xs font-medium text-white transition hover:bg-[#B92B24] disabled:opacity-45"
          >
            <Trash2 size={14} strokeWidth={1.75} />
            {busy ? "清空中..." : "确认清空"}
          </button>
        </div>
      </div>
    </div>
  );
}
