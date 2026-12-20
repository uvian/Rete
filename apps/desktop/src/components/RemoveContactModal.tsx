import { useEffect, useState } from "react";
import { AlertTriangle, Trash2, X } from "lucide-react";
import { peerLabel } from "../lib/format";
import { useEscapeClose } from "../lib/useEscapeClose";
import type { PeerDto } from "../types/limes";

interface RemoveContactModalProps {
  peer: PeerDto;
  onConfirm: (userId: string, deleteChatHistory: boolean) => Promise<void>;
  onClose: () => void;
}

export function RemoveContactModal({
  peer,
  onConfirm,
  onClose,
}: RemoveContactModalProps) {
  const [deleteChatHistory, setDeleteChatHistory] = useState(false);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    setDeleteChatHistory(false);
    setBusy(false);
  }, [peer.user_id]);

  useEscapeClose(true, onClose, !busy);

  const label = peerLabel(peer);

  const handleConfirm = async () => {
    if (busy) return;
    setBusy(true);
    try {
      await onConfirm(peer.user_id, deleteChatHistory);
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
        aria-labelledby="remove-contact-modal-title"
        className="flex w-full max-w-md flex-col overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] shadow-2xl"
      >
        <div className="flex items-center justify-between gap-3 border-b border-[var(--lm-border-subtle)] px-5 py-3.5">
          <div className="flex min-w-0 items-center gap-2.5">
            <span className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-[#FEECEB] text-[#D83931] dark:bg-[#422325] dark:text-[#FF827D]">
              <Trash2 size={16} strokeWidth={1.75} />
            </span>
            <h2
              id="remove-contact-modal-title"
              className="truncate text-sm font-semibold text-[var(--lm-text-primary)]"
            >
              移除联系人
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
            确定要将「<span className="font-semibold">{label}</span>」从本地通讯录移除吗？
          </p>

          {peer.is_online ? (
            <div className="flex items-start gap-2 rounded-lg bg-[#FFF7EB] px-3 py-2.5 text-xs leading-5 text-[#A85500] dark:bg-[#3A2B18] dark:text-[#FFBE73]">
              <AlertTriangle
                size={15}
                strokeWidth={1.75}
                className="mt-0.5 shrink-0"
              />
              <span>
                对方当前在线，移除后若再次收到局域网发现广播可能会重新出现，如需彻底免打扰请使用屏蔽。
              </span>
            </div>
          ) : null}

          <label className="flex cursor-pointer items-start gap-2.5 rounded-lg border border-[var(--lm-border-subtle)] bg-[var(--lm-surface)] px-3 py-2.5 transition hover:border-[var(--lm-border)]">
            <input
              type="checkbox"
              checked={deleteChatHistory}
              disabled={busy}
              onChange={(e) => setDeleteChatHistory(e.target.checked)}
              className="mt-0.5 h-4 w-4 shrink-0 rounded border-[var(--lm-border)] accent-[#D83931]"
            />
            <span className="min-w-0 flex-1">
              <span className="block text-xs font-medium text-[var(--lm-text-primary)]">
                同时删除与该联系人的聊天记录
              </span>
              <span className="mt-0.5 block text-[11px] text-[var(--lm-text-muted)]">
                勾选后将一并删除本地单聊会话、消息与草稿，且无法恢复
              </span>
            </span>
          </label>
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
            {busy ? "移除中..." : "确认移除"}
          </button>
        </div>
      </div>
    </div>
  );
}
