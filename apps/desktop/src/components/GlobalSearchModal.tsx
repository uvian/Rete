import { useEffect, useMemo, useRef, useState } from "react";
import {
  FileText,
  Image as ImageIcon,
  MessageSquare,
  Search,
  Users,
  X,
} from "lucide-react";
import { formatBytes, formatShortTime, peerLabel } from "../lib/format";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import type {
  ConversationDto,
  GlobalSearchResultDto,
  GroupDto,
  MessageDto,
  PeerDto,
} from "../types/limes";
import { Avatar } from "./ui/Avatar";

interface GlobalSearchModalProps {
  conversations: ConversationDto[];
  peers: PeerDto[];
  groups: GroupDto[];
  messagesByConv: Record<string, MessageDto[]>;
  activeConvId: string | null;
  onJumpToConversation: (convId: string, targetMsgId?: string | null) => void;
  onClose: () => void;
}

type FilterTab = "all" | "messages" | "files" | "peers" | "groups";

function highlightText(text: string, query: string) {
  const q = query.trim();
  if (!q) return text;
  const idx = text.toLowerCase().indexOf(q.toLowerCase());
  if (idx < 0) return text;
  const start = Math.max(0, idx - 24);
  const prefix = start > 0 ? "..." : "";
  const slice = text.slice(start, idx + q.length + 60);
  const relIdx = idx - start;
  return (
    <>
      {prefix}
      {slice.slice(0, relIdx)}
      <mark className="rounded bg-[var(--lm-brand-soft)] px-0.5 font-medium text-[var(--lm-brand)]">
        {slice.slice(relIdx, relIdx + q.length)}
      </mark>
      {slice.slice(relIdx + q.length)}
    </>
  );
}

/**
 * Full-featured Ctrl+K / Ctrl+F Global Search Modal powered by `lm-storage`
 * CJK-aware FTS5 messages, peers/remarks/departments, groups, and file names.
 */
export function GlobalSearchModal({
  conversations,
  peers,
  groups,
  messagesByConv,
  activeConvId,
  onJumpToConversation,
  onClose,
}: GlobalSearchModalProps) {
  const [query, setQuery] = useState("");
  const [scope, setScope] = useState<"all" | "current">("all");
  const [tab, setTab] = useState<FilterTab>("all");
  const [loading, setLoading] = useState(false);
  const [result, setResult] = useState<GlobalSearchResultDto | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  const activeConv = useMemo(
    () => conversations.find((c) => c.conv_id === activeConvId) ?? null,
    [conversations, activeConvId],
  );

  useEffect(() => {
    inputRef.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  useEffect(() => {
    const trimmed = query.trim();
    if (!trimmed) {
      setResult(null);
      setLoading(false);
      return;
    }

    const timer = window.setTimeout(() => {
      const scopeConv = scope === "current" ? activeConvId : null;
      if (!isTauriRuntime()) {
        // Pure browser preview fallback
        const q = trimmed.toLowerCase();
        const matchedPeers = scopeConv
          ? []
          : peers
              .filter(
                (p) =>
                  !p.is_self &&
                  (peerLabel(p).toLowerCase().includes(q) ||
                    p.department.toLowerCase().includes(q)),
              )
              .map((p) => ({
                user_id: p.user_id,
                conv_id: `dm:${p.user_id}`,
                display_name: p.display_name,
                remark: p.remark,
                department: p.department,
                is_online: p.is_online,
                presence: p.presence,
              }));
        const matchedGroups = scopeConv
          ? []
          : groups
              .filter(
                (g) =>
                  g.name.toLowerCase().includes(q) ||
                  g.announcement.toLowerCase().includes(q),
              )
              .map((g) => ({
                group_id: g.group_id,
                conv_id: g.conv_id,
                title: g.name,
                announcement: g.announcement,
              }));
        const matchedMessages = Object.entries(messagesByConv)
          .filter(([cid]) => !scopeConv || cid === scopeConv)
          .flatMap(([cid, list]) =>
            list
              .filter((m) => m.content.toLowerCase().includes(q))
              .map((m) => ({
                msg_id: m.msg_id,
                conv_id: cid,
                conv_title:
                  conversations.find((c) => c.conv_id === cid)?.title ?? cid,
                sender_uid: m.sender_uid,
                sender_name: m.sender_name,
                msg_type: m.msg_type,
                content: m.content,
                created_at: m.created_at,
              })),
          );
        setResult({
          query: trimmed,
          peers: matchedPeers,
          groups: matchedGroups,
          messages: matchedMessages,
          files: [],
        });
        return;
      }

      setLoading(true);
      void limesApi
        .globalSearch(trimmed, scopeConv, 30)
        .then((res) => setResult(res))
        .catch(() => setResult(null))
        .finally(() => setLoading(false));
    }, 160);

    return () => window.clearTimeout(timer);
  }, [query, scope, activeConvId, peers, groups, messagesByConv, conversations]);

  const counts = useMemo(() => {
    if (!result) return { all: 0, messages: 0, files: 0, peers: 0, groups: 0 };
    const m = result.messages.length;
    const f = result.files.length;
    const p = result.peers.length;
    const g = result.groups.length;
    return { all: m + f + p + g, messages: m, files: f, peers: p, groups: g };
  }, [result]);

  const quickConvs = useMemo(() => conversations.slice(0, 8), [conversations]);

  const showPeers = tab === "all" || tab === "peers";
  const showGroups = tab === "all" || tab === "groups";
  const showMessages = tab === "all" || tab === "messages";
  const showFiles = tab === "all" || tab === "files";

  return (
    <div
      className="fixed inset-0 z-50 flex items-start justify-center bg-black/40 p-4 pt-16"
      onClick={onClose}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label="全局搜索"
        className="flex max-h-[76vh] w-full max-w-2xl flex-col overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        {/* Search Input Bar */}
        <div className="flex h-13 shrink-0 items-center gap-2.5 border-b border-[var(--lm-border)] px-4">
          <Search
            size={16}
            strokeWidth={1.75}
            className="shrink-0 text-[var(--lm-text-muted)]"
          />
          <input
            ref={inputRef}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="搜索联系人、备注、群聊、中文聊天记录或文件名..."
            className="flex-1 bg-transparent text-sm text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:outline-none"
          />
          {activeConv ? (
            <div className="inline-flex shrink-0 items-center gap-0.5 rounded-md bg-[var(--lm-surface)] p-0.5 text-[11px]">
              <button
                type="button"
                onClick={() => setScope("all")}
                className={`rounded px-2 py-0.5 font-medium transition ${
                  scope === "all"
                    ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-brand)] shadow-2xs"
                    : "text-[var(--lm-text-secondary)]"
                }`}
              >
                全部
              </button>
              <button
                type="button"
                onClick={() => setScope("current")}
                className={`max-w-28 truncate rounded px-2 py-0.5 font-medium transition ${
                  scope === "current"
                    ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-brand)] shadow-2xs"
                    : "text-[var(--lm-text-secondary)]"
                }`}
              >
                当前会话
              </button>
            </div>
          ) : null}
          {query ? (
            <button
              type="button"
              onClick={() => setQuery("")}
              className="inline-flex h-6 w-6 items-center justify-center rounded text-[var(--lm-text-muted)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              aria-label="清空"
            >
              <X size={14} strokeWidth={1.75} />
            </button>
          ) : null}
          <kbd className="hidden rounded border border-[var(--lm-border)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--lm-text-muted)] sm:inline">
            Esc
          </kbd>
        </div>

        {/* Category Filter Tabs when query is active */}
        {query.trim() ? (
          <div className="flex shrink-0 items-center gap-1 border-b border-[var(--lm-border-subtle)] px-4 py-2 text-xs">
            {(
              [
                { id: "all", label: `全部 (${counts.all})` },
                { id: "messages", label: `聊天记录 (${counts.messages})` },
                { id: "files", label: `文件 (${counts.files})` },
                { id: "peers", label: `联系人 (${counts.peers})` },
                { id: "groups", label: `群聊 (${counts.groups})` },
              ] as const
            ).map((item) => (
              <button
                key={item.id}
                type="button"
                onClick={() => setTab(item.id)}
                className={`inline-flex h-7 items-center rounded-md px-2.5 text-xs font-medium transition ${
                  tab === item.id
                    ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand)]"
                    : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-surface)] hover:text-[var(--lm-text-primary)]"
                }`}
              >
                {item.label}
              </button>
            ))}
          </div>
        ) : null}

        {/* Results Body */}
        <div className="flex-1 overflow-y-auto p-3">
          {!query.trim() ? (
            <div>
              <div className="mb-2 px-2 text-[11px] font-medium text-[var(--lm-text-muted)]">
                最近会话快速直达
              </div>
              <div className="space-y-0.5">
                {quickConvs.map((c) => (
                  <button
                    key={c.conv_id}
                    type="button"
                    onClick={() => {
                      onJumpToConversation(c.conv_id, null);
                      onClose();
                    }}
                    className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left transition hover:bg-[var(--lm-surface)]"
                  >
                    <Avatar
                      name={c.title}
                      size="sm"
                      variant={
                        c.conv_type === "self_chat"
                          ? "self"
                          : c.conv_type === "group"
                            ? "group"
                            : "user"
                      }
                    />
                    <div className="min-w-0 flex-1">
                      <div className="truncate text-xs font-medium text-[var(--lm-text-primary)]">
                        {c.title}
                      </div>
                      <div className="truncate text-[11px] text-[var(--lm-text-muted)]">
                        {c.last_msg_preview || "点击进入会话"}
                      </div>
                    </div>
                  </button>
                ))}
              </div>
            </div>
          ) : loading ? (
            <div className="py-12 text-center text-xs text-[var(--lm-text-muted)]">
              正在检索本地全文索引...
            </div>
          ) : !result || counts.all === 0 ? (
            <div className="py-12 text-center text-xs text-[var(--lm-text-muted)]">
              未找到与「{query.trim()}」匹配的联系人、聊天记录或文件
            </div>
          ) : (
            <div className="space-y-4">
              {/* Peers */}
              {showPeers && result.peers.length > 0 ? (
                <section>
                  <div className="mb-1.5 flex items-center gap-1.5 px-2 text-[11px] font-medium text-[var(--lm-text-muted)]">
                    <Users size={12} strokeWidth={1.75} />
                    联系人 ({result.peers.length})
                  </div>
                  <div className="space-y-0.5">
                    {result.peers.map((p) => (
                      <button
                        key={p.user_id}
                        type="button"
                        onClick={() => {
                          onJumpToConversation(p.conv_id, null);
                          onClose();
                        }}
                        className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left transition hover:bg-[var(--lm-surface)]"
                      >
                        <Avatar
                          name={p.remark || p.display_name}
                          size="sm"
                          online={p.is_online}
                          presence={p.presence}
                          showPresenceDot
                        />
                        <div className="min-w-0 flex-1">
                          <div className="truncate text-xs font-medium text-[var(--lm-text-primary)]">
                            {highlightText(p.remark || p.display_name, query)}
                            {p.remark ? (
                              <span className="ml-1.5 font-normal text-[var(--lm-text-muted)]">
                                ({highlightText(p.display_name, query)})
                              </span>
                            ) : null}
                          </div>
                          {p.department ? (
                            <div className="truncate text-[11px] text-[var(--lm-text-muted)]">
                              {highlightText(p.department, query)}
                            </div>
                          ) : null}
                        </div>
                      </button>
                    ))}
                  </div>
                </section>
              ) : null}

              {/* Groups */}
              {showGroups && result.groups.length > 0 ? (
                <section>
                  <div className="mb-1.5 flex items-center gap-1.5 px-2 text-[11px] font-medium text-[var(--lm-text-muted)]">
                    <Users size={12} strokeWidth={1.75} />
                    群聊 ({result.groups.length})
                  </div>
                  <div className="space-y-0.5">
                    {result.groups.map((g) => (
                      <button
                        key={g.group_id}
                        type="button"
                        onClick={() => {
                          onJumpToConversation(g.conv_id, null);
                          onClose();
                        }}
                        className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left transition hover:bg-[var(--lm-surface)]"
                      >
                        <Avatar name={g.title} size="sm" variant="group" />
                        <div className="min-w-0 flex-1">
                          <div className="truncate text-xs font-medium text-[var(--lm-text-primary)]">
                            {highlightText(g.title, query)}
                          </div>
                          {g.announcement ? (
                            <div className="truncate text-[11px] text-[var(--lm-text-muted)]">
                              群公告：{highlightText(g.announcement, query)}
                            </div>
                          ) : null}
                        </div>
                      </button>
                    ))}
                  </div>
                </section>
              ) : null}

              {/* Messages (FTS5) */}
              {showMessages && result.messages.length > 0 ? (
                <section>
                  <div className="mb-1.5 flex items-center gap-1.5 px-2 text-[11px] font-medium text-[var(--lm-text-muted)]">
                    <MessageSquare size={12} strokeWidth={1.75} />
                    聊天记录 ({result.messages.length})
                  </div>
                  <div className="space-y-0.5">
                    {result.messages.map((m) => (
                      <button
                        key={m.msg_id}
                        type="button"
                        onClick={() => {
                          onJumpToConversation(m.conv_id, m.msg_id);
                          onClose();
                        }}
                        className="flex w-full items-start gap-2.5 rounded-lg px-2.5 py-2 text-left transition hover:bg-[var(--lm-surface)]"
                      >
                        <Avatar name={m.sender_name} size="sm" />
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center justify-between gap-2 text-[11px]">
                            <span className="truncate font-medium text-[var(--lm-text-primary)]">
                              {m.conv_title}
                              <span className="ml-1.5 font-normal text-[var(--lm-text-muted)]">
                                · {m.sender_name}
                              </span>
                            </span>
                            <span className="shrink-0 text-[var(--lm-text-muted)] tabular-nums">
                              {formatShortTime(m.created_at)}
                            </span>
                          </div>
                          <div className="mt-0.5 line-clamp-2 text-xs text-[var(--lm-text-secondary)]">
                            {highlightText(m.content, query)}
                          </div>
                        </div>
                      </button>
                    ))}
                  </div>
                </section>
              ) : null}

              {/* Files */}
              {showFiles && result.files.length > 0 ? (
                <section>
                  <div className="mb-1.5 flex items-center gap-1.5 px-2 text-[11px] font-medium text-[var(--lm-text-muted)]">
                    <FileText size={12} strokeWidth={1.75} />
                    文件与图片 ({result.files.length})
                  </div>
                  <div className="space-y-0.5">
                    {result.files.map((f) => (
                      <button
                        key={f.transfer_id}
                        type="button"
                        onClick={() => {
                          onJumpToConversation(f.conv_id, f.msg_id);
                          onClose();
                        }}
                        className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left transition hover:bg-[var(--lm-surface)]"
                      >
                        <span className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-md bg-[var(--lm-brand-soft)] text-[var(--lm-brand)]">
                          {f.is_image ? (
                            <ImageIcon size={15} strokeWidth={1.75} />
                          ) : (
                            <FileText size={15} strokeWidth={1.75} />
                          )}
                        </span>
                        <div className="min-w-0 flex-1">
                          <div className="truncate text-xs font-medium text-[var(--lm-text-primary)]">
                            {highlightText(f.file_name, query)}
                          </div>
                          <div className="mt-0.5 flex items-center gap-2 text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                            <span className="truncate">{f.conv_title}</span>
                            <span>·</span>
                            <span>{formatBytes(f.total_size)}</span>
                            <span>·</span>
                            <span>{formatShortTime(f.created_at)}</span>
                          </div>
                        </div>
                      </button>
                    ))}
                  </div>
                </section>
              ) : null}
            </div>
          )}
        </div>

        {/* Footer */}
        <div className="flex h-9 shrink-0 items-center justify-between border-t border-[var(--lm-border-subtle)] bg-[var(--lm-canvas-subtle)] px-4 text-[11px] text-[var(--lm-text-muted)]">
          <span>支持中英文精确检索（SQLite FTS5）· 点击条目直接跳转高亮定位</span>
          <span className="font-mono">Ctrl+K / Ctrl+F</span>
        </div>
      </div>
    </div>
  );
}
