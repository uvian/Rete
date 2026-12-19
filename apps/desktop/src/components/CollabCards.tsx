import { useEffect, useState } from "react";
import {
  BarChart3,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  ClipboardCheck,
  Clock,
  ListOrdered,
  Lock,
  Plus,
  Send,
  Trash2,
  Users,
  X,
} from "lucide-react";
import { formatShortTime } from "../lib/format";
import type {
  AckNoticeCardDto,
  PollCardDto,
  PollMode,
} from "../types/limes";

// ---------------------------------------------------------------------------
// 1. Strong-Ack Notification Card (带“收到”回执的通知卡片)
// ---------------------------------------------------------------------------

interface AckNoticeCardProps {
  msgId: string;
  body: string;
  card: AckNoticeCardDto;
  isSelf: boolean;
  onConfirm: (msgId: string) => Promise<void>;
}

export function AckNoticeCard({
  msgId,
  body,
  card,
  isSelf,
  onConfirm,
}: AckNoticeCardProps) {
  const [busy, setBusy] = useState(false);
  const [detailOpen, setDetailOpen] = useState(false);

  const handleAck = async () => {
    if (busy || card.my_acked) return;
    setBusy(true);
    try {
      await onConfirm(msgId);
    } finally {
      setBusy(false);
    }
  };

  const allConfirmed =
    card.total_target_count > 0 &&
    card.confirmed_count >= card.total_target_count;

  return (
    <div className="w-full min-w-0 max-w-full overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] text-left shadow-2xs sm:w-[320px]">
      {/* Header */}
      <div className="flex items-center justify-between gap-2 border-b border-[var(--lm-border-subtle)] bg-[var(--lm-brand-soft)]/70 px-3.5 py-2">
        <div className="flex min-w-0 items-center gap-1.5">
          <ClipboardCheck
            size={14}
            strokeWidth={1.75}
            className="shrink-0 text-[var(--lm-brand)]"
          />
          <span className="truncate text-[11.5px] font-semibold text-[var(--lm-brand)]">
            {card.title ? `确认通知 · ${card.title}` : "需要确认的通知"}
          </span>
        </div>
        {allConfirmed ? (
          <span className="shrink-0 rounded-full bg-[#E8F7E6] px-2 py-0.5 text-[10px] font-medium text-[#1D7F14] dark:bg-[#1E3B22] dark:text-[#6CD368]">
            全员已确认
          </span>
        ) : null}
      </div>

      {/* Body */}
      <div className="px-3.5 py-2.5 text-[length:var(--lm-chat-font-size)] leading-relaxed whitespace-pre-wrap [overflow-wrap:anywhere] text-[var(--lm-text-primary)]">
        {body}
      </div>

      {/* Footer Actions & Receipt Progress */}
      <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--lm-border-subtle)] bg-[var(--lm-surface)]/55 px-3.5 py-2">
        <button
          type="button"
          onClick={() => setDetailOpen((v) => !v)}
          className="inline-flex items-center gap-1 rounded-md px-1.5 py-1 text-[11px] font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
        >
          <Users size={12} strokeWidth={1.75} />
          <span className="tabular-nums">
            已确认 {card.confirmed_count}
            {card.total_target_count > 0 ? `/${card.total_target_count}` : ""}
          </span>
          {detailOpen ? (
            <ChevronUp size={12} strokeWidth={1.75} />
          ) : (
            <ChevronDown size={12} strokeWidth={1.75} />
          )}
        </button>

        {!isSelf ? (
          card.my_acked ? (
            <span className="inline-flex h-7 items-center gap-1 rounded-md bg-[#E8F7E6] px-2.5 text-[11.5px] font-medium text-[#1D7F14] dark:bg-[#1E3B22] dark:text-[#6CD368]">
              <CheckCircle2 size={13} strokeWidth={1.75} />
              已确认收到
            </span>
          ) : (
            <button
              type="button"
              disabled={busy}
              onClick={() => void handleAck()}
              className="inline-flex h-7 items-center gap-1 rounded-md bg-[var(--lm-brand)] px-3 text-[11.5px] font-medium text-white transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
            >
              <Check size={13} strokeWidth={2} />
              {busy ? "确认中..." : "已收到"}
            </button>
          )
        ) : (
          <span className="text-[11px] text-[var(--lm-text-muted)]">
            {card.unconfirmed_members.length === 0 && card.total_target_count > 0
              ? "已全部确认"
              : `待确认 ${card.unconfirmed_members.length} 人`}
          </span>
        )}
      </div>

      {/* Expandable Confirmed / Unconfirmed Member Breakdown */}
      {detailOpen ? (
        <div className="space-y-2 border-t border-[var(--lm-border-subtle)] bg-[var(--lm-canvas-subtle)] px-3.5 py-2.5 text-[11px]">
          <div>
            <div className="mb-1 flex items-center gap-1 font-medium text-[#1D7F14] dark:text-[#6CD368]">
              <CheckCircle2 size={11} strokeWidth={2} />
              已确认（{card.confirmed_members.length}）
            </div>
            {card.confirmed_members.length === 0 ? (
              <p className="text-[var(--lm-text-muted)]">暂无人确认</p>
            ) : (
              <div className="flex flex-wrap gap-1">
                {card.confirmed_members.map((m) => (
                  <span
                    key={m.user_id}
                    className="inline-flex items-center gap-1 rounded bg-[var(--lm-surface-elevated)] px-1.5 py-0.5 text-[10.5px] text-[var(--lm-text-primary)] ring-1 ring-[var(--lm-border-subtle)]"
                  >
                    <span>{m.display_name}</span>
                    {m.acked_at ? (
                      <span className="text-[9.5px] text-[var(--lm-text-muted)] tabular-nums">
                        {formatShortTime(m.acked_at)}
                      </span>
                    ) : null}
                  </span>
                ))}
              </div>
            )}
          </div>

          {card.unconfirmed_members.length > 0 ? (
            <div>
              <div className="mb-1 flex items-center gap-1 font-medium text-[var(--lm-text-muted)]">
                <Clock size={11} strokeWidth={1.75} />
                待确认（{card.unconfirmed_members.length}）
              </div>
              <div className="flex flex-wrap gap-1">
                {card.unconfirmed_members.map((m) => (
                  <span
                    key={m.user_id}
                    className="rounded bg-[var(--lm-surface)] px-1.5 py-0.5 text-[10.5px] text-[var(--lm-text-secondary)]"
                  >
                    {m.display_name}
                  </span>
                ))}
              </div>
            </div>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}

// ---------------------------------------------------------------------------
// 2. Poll & Jielong Card (极简投票 / 接龙卡片)
// ---------------------------------------------------------------------------

interface PollJielongCardProps {
  msgId: string;
  card: PollCardDto;
  onVote: (msgId: string, optionIds: string[]) => Promise<void>;
  onSubmitJielong: (msgId: string, text: string) => Promise<void>;
  onClosePoll: (msgId: string) => Promise<void>;
}

export function PollJielongCard({
  msgId,
  card,
  onVote,
  onSubmitJielong,
  onClosePoll,
}: PollJielongCardProps) {
  const [selectedMulti, setSelectedMulti] = useState<string[]>(
    card.my_vote_option_ids,
  );
  const [jielongDraft, setJielongDraft] = useState(card.my_jielong_text);
  const [busy, setBusy] = useState(false);
  const [showVoters, setShowVoters] = useState(false);

  useEffect(() => {
    setSelectedMulti(card.my_vote_option_ids);
  }, [card.my_vote_option_ids]);

  useEffect(() => {
    setJielongDraft(card.my_jielong_text);
  }, [card.my_jielong_text]);

  const totalVotes = card.options.reduce((acc, o) => acc + o.vote_count, 0);

  const handleOptionClick = async (optId: string) => {
    if (card.closed || busy) return;
    if (card.mode === "single") {
      const alreadyMine =
        card.my_vote_option_ids.length === 1 &&
        card.my_vote_option_ids[0] === optId;
      const next = alreadyMine ? [] : [optId];
      setBusy(true);
      try {
        await onVote(msgId, next);
      } finally {
        setBusy(false);
      }
      return;
    }
    setSelectedMulti((prev) =>
      prev.includes(optId) ? prev.filter((id) => id !== optId) : [...prev, optId],
    );
  };

  const multiDirty =
    card.mode === "multi" &&
    (selectedMulti.length !== card.my_vote_option_ids.length ||
      selectedMulti.some((id) => !card.my_vote_option_ids.includes(id)));

  const handleSubmitMulti = async () => {
    if (card.closed || busy) return;
    setBusy(true);
    try {
      await onVote(msgId, selectedMulti);
    } finally {
      setBusy(false);
    }
  };

  const handleJielongSave = async () => {
    if (card.closed || busy) return;
    const clean = jielongDraft.trim();
    if (!clean) return;
    setBusy(true);
    try {
      await onSubmitJielong(msgId, clean);
    } finally {
      setBusy(false);
    }
  };

  const handleJielongWithdraw = async () => {
    if (card.closed || busy) return;
    setBusy(true);
    try {
      await onSubmitJielong(msgId, "");
      setJielongDraft("");
    } finally {
      setBusy(false);
    }
  };

  const handleClose = async () => {
    if (!card.can_close || busy) return;
    setBusy(true);
    try {
      await onClosePoll(msgId);
    } finally {
      setBusy(false);
    }
  };

  const modeLabel =
    card.mode === "jielong"
      ? "接龙"
      : card.mode === "multi"
        ? "多选投票"
        : "单选投票";

  return (
    <div className="w-full min-w-0 max-w-full overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] text-left shadow-2xs sm:w-[340px]">
      {/* Header */}
      <div className="flex items-center justify-between gap-2 border-b border-[var(--lm-border-subtle)] bg-[var(--lm-surface)]/70 px-3.5 py-2">
        <div className="flex min-w-0 items-center gap-1.5">
          {card.mode === "jielong" ? (
            <ListOrdered
              size={14}
              strokeWidth={1.75}
              className="shrink-0 text-[var(--lm-brand)]"
            />
          ) : (
            <BarChart3
              size={14}
              strokeWidth={1.75}
              className="shrink-0 text-[var(--lm-brand)]"
            />
          )}
          <span className="rounded bg-[var(--lm-brand-soft)] px-1.5 py-0.5 text-[10.5px] font-medium text-[var(--lm-brand)]">
            {modeLabel}
          </span>
        </div>
        {card.closed ? (
          <span className="inline-flex shrink-0 items-center gap-1 rounded-full bg-[var(--lm-surface)] px-2 py-0.5 text-[10px] font-medium text-[var(--lm-text-muted)]">
            <Lock size={10} strokeWidth={1.75} />
            已截止
          </span>
        ) : (
          <span className="shrink-0 text-[10.5px] text-[var(--lm-text-muted)]">
            进行中
          </span>
        )}
      </div>

      {/* Title & Description */}
      <div className="px-3.5 pt-2.5 pb-2">
        <h4 className="text-[13.5px] font-semibold leading-snug [overflow-wrap:anywhere] text-[var(--lm-text-primary)]">
          {card.title}
        </h4>
        {card.description ? (
          <p className="mt-1 text-[11.5px] leading-relaxed whitespace-pre-wrap [overflow-wrap:anywhere] text-[var(--lm-text-secondary)]">
            {card.description}
          </p>
        ) : null}
      </div>

      {/* Body: Poll Options OR Jielong List */}
      {card.mode === "jielong" ? (
        <div className="space-y-2 px-3.5 pb-3">
          {card.jielong_entries.length === 0 ? (
            <div className="rounded-lg border border-dashed border-[var(--lm-border)] px-3 py-3 text-center text-[11.5px] text-[var(--lm-text-muted)]">
              暂无接龙记录，快来填写第一条
            </div>
          ) : (
            <div className="max-h-52 space-y-1 overflow-y-auto pr-0.5">
              {card.jielong_entries.map((entry, idx) => (
                <div
                  key={entry.user_id}
                  className={`flex min-w-0 items-start gap-2 rounded-md px-2.5 py-1.5 text-xs ${
                    entry.is_mine
                      ? "bg-[var(--lm-brand-soft)]/70"
                      : "bg-[var(--lm-surface)]"
                  }`}
                >
                  <span className="mt-0.5 w-4 shrink-0 text-[11px] font-semibold text-[var(--lm-brand)] tabular-nums">
                    {idx + 1}.
                  </span>
                  <div className="min-w-0 flex-1">
                    <span className="font-medium text-[var(--lm-text-primary)]">
                      {entry.display_name}
                    </span>
                    <span className="mx-1 text-[var(--lm-text-muted)]">·</span>
                    <span className="[overflow-wrap:anywhere] text-[var(--lm-text-secondary)]">
                      {entry.text}
                    </span>
                  </div>
                </div>
              ))}
            </div>
          )}

          {!card.closed ? (
            <div className="space-y-1.5 pt-1">
              <div className="flex items-center gap-1.5">
                <input
                  value={jielongDraft}
                  onChange={(e) => setJielongDraft(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      void handleJielongSave();
                    }
                  }}
                  maxLength={200}
                  placeholder="填写接龙内容（如姓名/备注）..."
                  className="h-8 min-w-0 flex-1 rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-2.5 text-xs text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:border-[var(--lm-brand)] focus:outline-none"
                />
                <button
                  type="button"
                  disabled={busy || !jielongDraft.trim()}
                  onClick={() => void handleJielongSave()}
                  className="inline-flex h-8 shrink-0 items-center gap-1 rounded-md bg-[var(--lm-brand)] px-2.5 text-xs font-medium text-white transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-40"
                >
                  <Send size={12} strokeWidth={1.75} />
                  {card.my_jielong_text ? "更新" : "接龙"}
                </button>
              </div>
              {card.my_jielong_text ? (
                <div className="flex justify-end">
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => void handleJielongWithdraw()}
                    className="text-[11px] text-[var(--lm-text-muted)] hover:text-[#D83931]"
                  >
                    退出我的接龙
                  </button>
                </div>
              ) : null}
            </div>
          ) : null}
        </div>
      ) : (
        <div className="space-y-1.5 px-3.5 pb-3">
          {card.options.map((opt) => {
            const pct =
              totalVotes > 0 ? Math.round((opt.vote_count / totalVotes) * 100) : 0;
            const isChecked =
              card.mode === "multi"
                ? selectedMulti.includes(opt.id)
                : opt.voted_by_me;

            return (
              <div key={opt.id} className="min-w-0">
                <button
                  type="button"
                  disabled={card.closed || busy}
                  onClick={() => void handleOptionClick(opt.id)}
                  className={`relative flex w-full min-w-0 items-center justify-between gap-2 overflow-hidden rounded-lg border px-2.5 py-2 text-left transition ${
                    isChecked
                      ? "border-[var(--lm-brand)] bg-[var(--lm-brand-soft)]/50"
                      : "border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] hover:border-[var(--lm-brand)]/45"
                  } ${card.closed ? "cursor-default" : ""}`}
                >
                  {/* Progress bar fill */}
                  <div
                    className="pointer-events-none absolute inset-y-0 left-0 bg-[var(--lm-brand)]/12 transition-all duration-300"
                    style={{ width: `${pct}%` }}
                  />
                  <div className="relative z-10 flex min-w-0 flex-1 items-center gap-2">
                    <span
                      className={`inline-flex h-4 w-4 shrink-0 items-center justify-center border ${
                        card.mode === "single" ? "rounded-full" : "rounded"
                      } ${
                        isChecked
                          ? "border-[var(--lm-brand)] bg-[var(--lm-brand)] text-white"
                          : "border-[var(--lm-border)] bg-[var(--lm-surface-elevated)]"
                      }`}
                    >
                      {isChecked ? <Check size={10} strokeWidth={2.5} /> : null}
                    </span>
                    <span className="min-w-0 flex-1 text-xs leading-snug [overflow-wrap:anywhere] text-[var(--lm-text-primary)]">
                      {opt.label}
                    </span>
                  </div>
                  <div className="relative z-10 flex shrink-0 items-center gap-1.5 text-[11px] tabular-nums">
                    <span className="font-medium text-[var(--lm-text-primary)]">
                      {opt.vote_count} 票
                    </span>
                    <span className="text-[10px] text-[var(--lm-text-muted)]">
                      {pct}%
                    </span>
                  </div>
                </button>
                {showVoters && opt.voter_names.length > 0 ? (
                  <div className="mt-1 px-1 text-[10.5px] text-[var(--lm-text-muted)]">
                    {opt.voter_names.join("、")}
                  </div>
                ) : null}
              </div>
            );
          })}

          {card.mode === "multi" && !card.closed && multiDirty ? (
            <div className="pt-1">
              <button
                type="button"
                disabled={busy}
                onClick={() => void handleSubmitMulti()}
                className="inline-flex h-8 w-full items-center justify-center gap-1.5 rounded-md bg-[var(--lm-brand)] text-xs font-medium text-white transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
              >
                <Check size={13} strokeWidth={2} />
                {busy ? "提交中..." : "提交所选投票"}
              </button>
            </div>
          ) : null}
        </div>
      )}

      {/* Footer */}
      <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 border-t border-[var(--lm-border-subtle)] bg-[var(--lm-surface)]/55 px-3.5 py-2 text-[11px]">
        <div className="flex flex-wrap items-center gap-2 text-[var(--lm-text-muted)]">
          <span className="inline-flex shrink-0 items-center gap-1 whitespace-nowrap tabular-nums">
            <Users size={12} strokeWidth={1.75} />
            {card.total_participants} 人参与
          </span>
          {card.mode !== "jielong" && totalVotes > 0 ? (
            <button
              type="button"
              onClick={() => setShowVoters((v) => !v)}
              className="shrink-0 whitespace-nowrap text-[var(--lm-brand)] hover:underline"
            >
              {showVoters ? "收起名单" : "查看名单"}
            </button>
          ) : null}
        </div>

        {card.can_close ? (
          <button
            type="button"
            disabled={busy}
            onClick={() => void handleClose()}
            className="shrink-0 whitespace-nowrap text-[11px] font-medium text-[var(--lm-text-secondary)] transition hover:text-[#D83931]"
          >
            {card.mode === "jielong" ? "结束接龙" : "截止投票"}
          </button>
        ) : null}
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// 3. Create Poll / Jielong Modal (发起投票或接龙弹窗)
// ---------------------------------------------------------------------------

interface CreatePollModalProps {
  targetTitle: string;
  onClose: () => void;
  onSubmit: (payload: {
    mode: PollMode;
    title: string;
    description: string;
    options: string[];
  }) => Promise<void>;
}

export function CreatePollModal({
  targetTitle,
  onClose,
  onSubmit,
}: CreatePollModalProps) {
  const [mode, setMode] = useState<PollMode>("single");
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [options, setOptions] = useState<string[]>(["", ""]);
  const [submitting, setSubmitting] = useState(false);

  const validOptions = options.map((s) => s.trim()).filter(Boolean);
  const canSubmit =
    title.trim().length > 0 &&
    (mode === "jielong" || validOptions.length >= 2) &&
    !submitting;

  const handleConfirm = async () => {
    if (!canSubmit) return;
    setSubmitting(true);
    try {
      await onSubmit({
        mode,
        title: title.trim(),
        description: description.trim(),
        options: mode === "jielong" ? [] : validOptions,
      });
      onClose();
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4"
      onClick={onClose}
    >
      <div
        className="flex max-h-[86vh] w-full max-w-md flex-col overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex h-13 shrink-0 items-center justify-between border-b border-[var(--lm-border)] px-5">
          <div className="flex min-w-0 items-center gap-2">
            <BarChart3
              size={16}
              strokeWidth={1.75}
              className="shrink-0 text-[var(--lm-brand)]"
            />
            <h2 className="truncate text-sm font-semibold text-[var(--lm-text-primary)]">
              发起投票 / 接龙
            </h2>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
            aria-label="关闭"
          >
            <X size={16} strokeWidth={1.75} />
          </button>
        </div>

        <div className="flex-1 space-y-4 overflow-y-auto p-5">
          {/* Mode selector */}
          <div className="grid grid-cols-3 gap-1 rounded-lg bg-[var(--lm-surface)] p-1">
            {(
              [
                { id: "single", label: "单选投票" },
                { id: "multi", label: "多选投票" },
                { id: "jielong", label: "轻量接龙" },
              ] as const
            ).map((item) => (
              <button
                key={item.id}
                type="button"
                onClick={() => setMode(item.id)}
                className={`h-8 rounded-md text-xs font-medium transition ${
                  mode === item.id
                    ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-text-primary)] shadow-2xs"
                    : "text-[var(--lm-text-secondary)] hover:text-[var(--lm-text-primary)]"
                }`}
              >
                {item.label}
              </button>
            ))}
          </div>

          <div>
            <label className="mb-1.5 block text-xs font-medium text-[var(--lm-text-secondary)]">
              {mode === "jielong" ? "接龙主题" : "投票主题"}
            </label>
            <input
              value={title}
              onChange={(e) => setTitle(e.target.value)}
              maxLength={120}
              placeholder={
                mode === "jielong"
                  ? "例如：本周五加班晚餐统计 / 参会名单接龙"
                  : "例如：施工图会审会议时间投票"
              }
              className="h-9 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-3 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
              autoFocus
            />
          </div>

          <div>
            <label className="mb-1.5 block text-xs font-medium text-[var(--lm-text-secondary)]">
              补充说明（可选）
            </label>
            <textarea
              value={description}
              onChange={(e) => setDescription(e.target.value)}
              rows={2}
              maxLength={300}
              placeholder="补充截止时间或填写格式要求..."
              className="w-full resize-none rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] p-2.5 text-xs leading-relaxed text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
            />
          </div>

          {mode !== "jielong" ? (
            <div>
              <div className="mb-1.5 flex items-center justify-between">
                <label className="text-xs font-medium text-[var(--lm-text-secondary)]">
                  投票选项（至少 2 项）
                </label>
                <span className="text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                  {options.length}/20
                </span>
              </div>
              <div className="space-y-2">
                {options.map((opt, idx) => (
                  <div key={idx} className="flex items-center gap-1.5">
                    <span className="w-5 text-center text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                      {idx + 1}.
                    </span>
                    <input
                      value={opt}
                      onChange={(e) =>
                        setOptions((prev) =>
                          prev.map((v, i) => (i === idx ? e.target.value : v)),
                        )
                      }
                      maxLength={80}
                      placeholder={`选项 ${idx + 1}`}
                      className="h-8 min-w-0 flex-1 rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-2.5 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
                    />
                    {options.length > 2 ? (
                      <button
                        type="button"
                        onClick={() =>
                          setOptions((prev) => prev.filter((_, i) => i !== idx))
                        }
                        className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-md text-[var(--lm-text-muted)] hover:bg-[var(--lm-hover)] hover:text-[#D83931]"
                        aria-label="删除选项"
                      >
                        <Trash2 size={13} strokeWidth={1.75} />
                      </button>
                    ) : null}
                  </div>
                ))}
              </div>
              {options.length < 20 ? (
                <button
                  type="button"
                  onClick={() => setOptions((prev) => [...prev, ""])}
                  className="mt-2 inline-flex h-7 items-center gap-1 rounded-md px-2 text-xs font-medium text-[var(--lm-brand)] hover:bg-[var(--lm-brand-soft)]"
                >
                  <Plus size={13} strokeWidth={2} />
                  添加选项
                </button>
              ) : null}
            </div>
          ) : (
            <p className="rounded-lg bg-[var(--lm-surface)] px-3 py-2.5 text-[11.5px] leading-relaxed text-[var(--lm-text-secondary)]">
              发布后，群内同事可直接在消息卡片下方填写自己的条目并实时同步，支持随时修改或退出。
            </p>
          )}
        </div>

        <div className="flex h-13 shrink-0 items-center justify-between border-t border-[var(--lm-border)] px-5">
          <span className="truncate text-[11px] text-[var(--lm-text-muted)]">
            发往「{targetTitle}」
          </span>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={onClose}
              className="inline-flex h-8 items-center rounded-md border border-[var(--lm-border)] px-3.5 text-xs text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
            >
              取消
            </button>
            <button
              type="button"
              disabled={!canSubmit}
              onClick={() => void handleConfirm()}
              className="inline-flex h-8 items-center gap-1.5 rounded-md bg-[var(--lm-brand)] px-4 text-xs font-medium text-white transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-40"
            >
              <Send size={12} strokeWidth={1.75} />
              {submitting ? "发布中..." : "立即发布"}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
