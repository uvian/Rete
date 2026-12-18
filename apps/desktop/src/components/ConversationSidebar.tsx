import { useMemo, useState } from "react";
import {
  BellOff,
  Monitor,
  Pin,
  Plus,
  Search,
  Send,
  Smartphone,
  Trash2,
} from "lucide-react";
import { CONNECTION_META, formatTimestamp } from "../lib/format";
import type {
  ConversationDto,
  NetworkStatusDto,
  PeerDto,
} from "../types/limes";
import { NetworkCapsule } from "./NetworkCapsule";
import { Avatar } from "./ui/Avatar";
import { Tooltip } from "./ui/Tooltip";

interface ConversationSidebarProps {
  conversations: ConversationDto[];
  peersById: Map<string, PeerDto>;
  activeConvId: string | null;
  onSelectConversation: (convId: string) => void;
  onTogglePin: (convId: string, pinned: boolean) => void;
  onToggleMute: (convId: string, muted: boolean) => void;
  onDeleteConversation: (convId: string) => void;
  onOpenCreateGroup: () => void;
  onOpenBroadcast: () => void;
  onOpenGlobalSearch: () => void;
  networkStatus: NetworkStatusDto;
  onToggleRelay: (enabled: boolean) => Promise<void>;
  onRefreshDiscovery: () => Promise<void>;
  fullWidth?: boolean;
}

export function ConversationSidebar({
  conversations,
  peersById,
  activeConvId,
  onSelectConversation,
  onTogglePin,
  onToggleMute,
  onDeleteConversation,
  onOpenCreateGroup,
  onOpenBroadcast,
  onOpenGlobalSearch,
  networkStatus,
  onToggleRelay,
  onRefreshDiscovery,
  fullWidth = false,
}: ConversationSidebarProps) {
  const [query, setQuery] = useState("");

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    const list = q
      ? conversations.filter(
          (c) =>
            c.title.toLowerCase().includes(q) ||
            c.last_msg_preview.toLowerCase().includes(q) ||
            (c.draft_content?.toLowerCase().includes(q) ?? false),
        )
      : conversations;

    return [...list].sort((a, b) => {
      if (a.is_pinned !== b.is_pinned) return a.is_pinned ? -1 : 1;
      return b.last_msg_at - a.last_msg_at;
    });
  }, [conversations, query]);

  return (
    <section
      className={`flex h-full flex-col bg-[var(--lm-sidebar-bg)] ${
        fullWidth
          ? "min-w-0 flex-1"
          : "w-72 shrink-0 border-r border-[var(--lm-border)]"
      }`}
    >
      {/* Feishu-style flat search bar + borderless ghost actions */}
      <div className="flex h-13 shrink-0 items-center gap-1.5 border-b border-[var(--lm-border-subtle)] px-3">
        <div className="relative flex-1">
          <Search
            size={14}
            strokeWidth={1.75}
            className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-[var(--lm-text-muted)]"
          />
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
                e.preventDefault();
                onOpenGlobalSearch();
              }
            }}
            placeholder="搜索 (Ctrl+K)"
            className="h-8 w-full rounded-md bg-[var(--lm-surface)] pr-2.5 pl-8 text-xs text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:bg-[var(--lm-canvas-bg)] focus:ring-1 focus:ring-[var(--lm-brand)] focus:outline-none"
          />
        </div>

        <Tooltip label="新建群聊" side="bottom">
          <button
            type="button"
            onClick={onOpenCreateGroup}
            className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
            aria-label="新建群聊"
          >
            <Plus size={17} strokeWidth={1.75} />
          </button>
        </Tooltip>

        <Tooltip label="批量群发" side="bottom">
          <button
            type="button"
            onClick={onOpenBroadcast}
            className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
            aria-label="批量群发"
          >
            <Send size={15} strokeWidth={1.75} />
          </button>
        </Tooltip>
      </div>

      {/* Conversation list */}
      <div className="flex-1 overflow-y-auto px-2 py-1.5">
        {filtered.length === 0 ? (
          <div className="flex flex-col items-center justify-center px-4 py-12 text-center">
            <p className="text-xs text-[var(--lm-text-muted)]">
              {query ? "未找到匹配的会话" : "暂无会话，可从通讯录发起聊天"}
            </p>
          </div>
        ) : (
          <div className="space-y-0.5">
            {filtered.map((conv) => {
              const isActive = conv.conv_id === activeConvId;
              const peer = conv.peer_user_id
                ? peersById.get(conv.peer_user_id)
                : undefined;
              const variant =
                conv.conv_type === "self_chat"
                  ? "self"
                  : conv.conv_type === "group"
                    ? "group"
                    : "user";
              const hasDesktop =
                peer?.online_devices.some((d) => d.device_type === "desktop") ??
                false;
              const hasAndroid =
                peer?.online_devices.some((d) => d.device_type === "android") ??
                false;
              const routeMeta =
                peer && peer.is_online
                  ? CONNECTION_META[peer.connection_kind]
                  : null;

              return (
                <div
                  key={conv.conv_id}
                  onClick={() => onSelectConversation(conv.conv_id)}
                  role="button"
                  tabIndex={0}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" || e.key === " ") {
                      e.preventDefault();
                      onSelectConversation(conv.conv_id);
                    }
                  }}
                  className={`group relative flex h-15 items-center gap-2.5 rounded-lg px-2.5 transition select-none ${
                    isActive
                      ? "bg-[var(--lm-active-row)]"
                      : "hover:bg-[var(--lm-surface)]"
                  }`}
                >
                  <Avatar
                    name={conv.title}
                    size="md"
                    variant={variant}
                    presence={peer?.presence ?? "online"}
                    online={
                      conv.conv_type === "self_chat" ||
                      (peer?.is_online ?? false)
                    }
                    showPresenceDot={conv.conv_type === "dm"}
                  />

                  <div className="min-w-0 flex-1">
                    <div className="mb-0.5 flex items-center justify-between gap-2">
                      <div className="flex min-w-0 items-center gap-1">
                        <span className="truncate text-[13px] font-medium text-[var(--lm-text-primary)]">
                          {conv.title}
                        </span>
                        {conv.is_pinned ? (
                          <Pin
                            size={11}
                            strokeWidth={1.75}
                            className="shrink-0 text-[var(--lm-text-muted)]"
                          />
                        ) : null}
                        {hasDesktop ? (
                          <Monitor
                            size={11}
                            strokeWidth={1.75}
                            className="shrink-0 text-[var(--lm-text-muted)]"
                          />
                        ) : null}
                        {hasAndroid ? (
                          <Smartphone
                            size={11}
                            strokeWidth={1.75}
                            className="shrink-0 text-[var(--lm-text-muted)]"
                          />
                        ) : null}
                        {routeMeta ? (
                          <span
                            className={`shrink-0 rounded px-1 py-0 text-[10px] leading-4 font-medium ${routeMeta.pillClass}`}
                          >
                            {routeMeta.shortLabel}
                          </span>
                        ) : null}
                      </div>

                      {/* Timestamp swaps cleanly to hover actions */}
                      <span className="shrink-0 text-[11px] text-[var(--lm-text-muted)] tabular-nums group-hover:hidden">
                        {formatTimestamp(conv.last_msg_at)}
                      </span>
                      <div
                        className="hidden shrink-0 items-center gap-0.5 group-hover:flex"
                        onClick={(e) => e.stopPropagation()}
                      >
                        <Tooltip label={conv.is_pinned ? "取消置顶" : "置顶"} side="top">
                          <button
                            type="button"
                            onClick={() =>
                              onTogglePin(conv.conv_id, !conv.is_pinned)
                            }
                            className="inline-flex h-6 w-6 items-center justify-center rounded text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                            aria-label={conv.is_pinned ? "取消置顶" : "置顶"}
                          >
                            <Pin size={12} strokeWidth={1.75} />
                          </button>
                        </Tooltip>
                        <Tooltip label={conv.is_muted ? "取消免打扰" : "免打扰"} side="top">
                          <button
                            type="button"
                            onClick={() =>
                              onToggleMute(conv.conv_id, !conv.is_muted)
                            }
                            className="inline-flex h-6 w-6 items-center justify-center rounded text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                            aria-label={conv.is_muted ? "取消免打扰" : "免打扰"}
                          >
                            <BellOff size={12} strokeWidth={1.75} />
                          </button>
                        </Tooltip>
                        {conv.conv_type !== "self_chat" ? (
                          <Tooltip label="删除会话" side="top">
                            <button
                              type="button"
                              onClick={() => onDeleteConversation(conv.conv_id)}
                              className="inline-flex h-6 w-6 items-center justify-center rounded text-[var(--lm-text-secondary)] hover:bg-[#FEECEB] hover:text-[#D83931] dark:hover:bg-[#422325] dark:hover:text-[#FF827D]"
                              aria-label="删除会话"
                            >
                              <Trash2 size={12} strokeWidth={1.75} />
                            </button>
                          </Tooltip>
                        ) : null}
                      </div>
                    </div>

                    <div className="flex items-center justify-between gap-2">
                      <p className="truncate text-xs text-[var(--lm-text-muted)]">
                        {conv.draft_content ? (
                          <>
                            <span className="mr-1 font-medium text-[#F54A45]">
                              [草稿]
                            </span>
                            {conv.draft_content}
                          </>
                        ) : (
                          conv.last_msg_preview ||
                          (conv.conv_type === "self_chat"
                            ? "跨设备互传文件、图片与备忘"
                            : "点击开始对话")
                        )}
                      </p>

                      <div className="flex shrink-0 items-center gap-1.5">
                        {conv.is_muted ? (
                          <BellOff
                            size={12}
                            strokeWidth={1.75}
                            className="text-[var(--lm-text-muted)]"
                          />
                        ) : null}
                        {conv.unread_count > 0 ? (
                          <span
                            className={`inline-flex h-4 min-w-4 items-center justify-center rounded-full px-1 text-[10px] font-medium text-white tabular-nums ${
                              conv.is_muted
                                ? "bg-[#BBBFD0] dark:bg-[#525660]"
                                : "bg-[#F54A45]"
                            }`}
                          >
                            {conv.unread_count > 99 ? "99+" : conv.unread_count}
                          </span>
                        ) : null}
                      </div>
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>

      {/* Left-bottom restrained Network & Relay capsule */}
      <NetworkCapsule
        status={networkStatus}
        onToggleRelay={onToggleRelay}
        onRefreshDiscovery={onRefreshDiscovery}
      />
    </section>
  );
}
