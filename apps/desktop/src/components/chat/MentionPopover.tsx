import { Fragment, memo, useEffect, useMemo, useRef } from "react";
import { Users } from "lucide-react";
import { PRESENCE_META } from "../../lib/format";
import type { GroupDto, PeerDto } from "../../types/limes";
import { Avatar } from "../ui/Avatar";
import { EmojiText } from "../ui/EmojiGlyph";
import {
  splitTextWithMentions,
  type MentionCandidate,
} from "./mentionHelpers";

interface MentionPopoverProps {
  open: boolean;
  candidates: MentionCandidate[];
  activeIndex: number;
  onHoverIndex: (index: number) => void;
  onSelect: (candidate: MentionCandidate) => void;
}

/**
 * Floating `@` mention picker anchored directly above the group chat composer.
 * Follows the 4px/8px grid, light/dark surface tokens, and Lucide linear icons.
 */
export function MentionPopover({
  open,
  candidates,
  activeIndex,
  onHoverIndex,
  onSelect,
}: MentionPopoverProps) {
  const activeItemRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (!open) return;
    activeItemRef.current?.scrollIntoView({ block: "nearest" });
  }, [open, activeIndex, candidates.length]);

  if (!open) return null;

  return (
    <div
      role="listbox"
      aria-label="提及群成员"
      className="absolute bottom-full left-3 z-40 mb-2 w-72 max-w-[calc(100%-24px)] overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] shadow-xl"
    >
      <div className="flex h-8 items-center justify-between border-b border-[var(--lm-border-subtle)] px-3 text-[11px] font-medium text-[var(--lm-text-muted)]">
        <span>选择要 @ 的成员</span>
        <span className="tabular-nums">↑↓ 选择 · Enter 插入</span>
      </div>

      {candidates.length === 0 ? (
        <div className="px-3 py-4 text-center text-xs text-[var(--lm-text-muted)]">
          未找到匹配的群成员
        </div>
      ) : (
        <div className="max-h-60 space-y-0.5 overflow-y-auto p-1.5">
          {candidates.map((item, idx) => {
            const isActive = idx === activeIndex;
            if (item.kind === "all") {
              return (
                <button
                  key={item.key}
                  ref={isActive ? activeItemRef : undefined}
                  type="button"
                  role="option"
                  aria-selected={isActive}
                  onMouseDown={(e) => {
                    e.preventDefault();
                    onSelect(item);
                  }}
                  onMouseEnter={() => onHoverIndex(idx)}
                  className={`flex h-10 w-full items-center justify-between gap-2.5 rounded-lg px-2 text-left transition-colors ${
                    isActive
                      ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                      : "text-[var(--lm-text-primary)] hover:bg-[var(--lm-hover)]"
                  }`}
                >
                  <div className="flex min-w-0 items-center gap-2.5">
                    <span className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-[var(--lm-brand)] text-[var(--lm-brand-fg)]">
                      <Users size={15} strokeWidth={1.75} />
                    </span>
                    <div className="min-w-0">
                      <div className="truncate text-[13px] font-medium">
                        所有人
                      </div>
                      <div className="truncate text-[11px] text-[var(--lm-text-muted)]">
                        提醒群内全体成员
                      </div>
                    </div>
                  </div>
                  <span className="shrink-0 rounded bg-[var(--lm-surface)] px-1.5 py-0.5 text-[10.5px] font-medium text-[var(--lm-text-secondary)] tabular-nums">
                    {item.memberCount} 人
                  </span>
                </button>
              );
            }

            return (
              <button
                key={item.key}
                ref={isActive ? activeItemRef : undefined}
                type="button"
                role="option"
                aria-selected={isActive}
                onMouseDown={(e) => {
                  e.preventDefault();
                  onSelect(item);
                }}
                onMouseEnter={() => onHoverIndex(idx)}
                className={`flex h-10 w-full items-center justify-between gap-2.5 rounded-lg px-2 text-left transition-colors ${
                  isActive
                    ? "bg-[var(--lm-brand-soft)]"
                    : "hover:bg-[var(--lm-hover)]"
                }`}
              >
                <div className="flex min-w-0 flex-1 items-center gap-2.5">
                  <Avatar
                    name={item.displayName}
                    avatarHash={item.avatarHash}
                    size="sm"
                    online={item.online}
                    presence={item.presence}
                    showPresenceDot
                  />
                  <div className="min-w-0 flex-1">
                    <div className="flex min-w-0 items-center gap-1.5">
                      <span
                        className={`truncate text-[13px] font-medium ${
                          isActive
                            ? "text-[var(--lm-brand-text)]"
                            : "text-[var(--lm-text-primary)]"
                        }`}
                      >
                        {item.displayName}
                      </span>
                      {item.role === "owner" ? (
                        <span className="shrink-0 rounded bg-[var(--lm-brand-soft)] px-1 py-0 text-[10px] leading-4 font-medium text-[var(--lm-brand-text)]">
                          群主
                        </span>
                      ) : null}
                    </div>
                    {item.department ? (
                      <div className="truncate text-[11px] text-[var(--lm-text-muted)]">
                        {item.department}
                      </div>
                    ) : null}
                  </div>
                </div>
                <span className="shrink-0 text-[10.5px] text-[var(--lm-text-muted)]">
                  {item.online && item.presence !== "invisible"
                    ? PRESENCE_META[item.presence].label
                    : "离线"}
                </span>
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}

interface MentionEmojiTextProps {
  text: string;
  mentions: string[];
  mentionAll: boolean;
  selfUserId: string;
  selfDisplayName?: string;
  peersById: Map<string, PeerDto>;
  group: GroupDto | null;
}

/**
 * Renders chat text preserving offline `<EmojiText />` while highlighting `@所有人` and
 * structured `@成员` mentions with brand tokens.
 */
export const MentionEmojiText = memo(function MentionEmojiText({
  text,
  mentions,
  mentionAll,
  selfUserId,
  selfDisplayName = "",
  peersById,
  group,
}: MentionEmojiTextProps) {
  const segments = useMemo(
    () =>
      splitTextWithMentions(
        text,
        mentions,
        mentionAll,
        selfUserId,
        peersById,
        group,
        selfDisplayName,
      ),
    [text, mentions, mentionAll, selfUserId, peersById, group, selfDisplayName],
  );

  if (!segments) {
    return <EmojiText text={text} />;
  }

  return (
    <>
      {segments.map((seg, idx) =>
        seg.type === "mention" ? (
          <span
            key={`mt-${idx}`}
            className={
              seg.highlight === "self_or_all"
                ? "rounded bg-[var(--lm-brand-soft)] px-1 font-medium text-[var(--lm-brand-text)]"
                : "font-medium text-[var(--lm-brand-text)]"
            }
          >
            {seg.value}
          </span>
        ) : (
          <Fragment key={`tx-${idx}`}>
            <EmojiText text={seg.value} />
          </Fragment>
        ),
      )}
    </>
  );
});
