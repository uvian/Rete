import { useMemo, useState } from "react";
import {
  BellOff,
  Megaphone,
  Monitor,
  Pin,
  Search,
  Smartphone,
  Trash2,
  UserPlus,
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
    <section className="flex h-full w-76 shrink-0 flex-col border-r border-slate-200 bg-white dark:border-slate-800 dark:bg-slate-900/70">
      {/* Top search & quick actions */}
      <div className="flex h-14 shrink-0 items-center gap-2 border-b border-slate-200 px-3 dark:border-slate-800">
        <div className="relative flex-1">
          <Search
            size={15}
            strokeWidth={1.75}
            className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-slate-400"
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
            placeholder="筛选会话 (Ctrl+K 全局检索)"
            className="h-8 w-full rounded-lg border border-slate-200 bg-slate-50 pr-2.5 pl-8 text-xs text-slate-900 placeholder:text-slate-400 focus:border-indigo-500 focus:bg-white focus:outline-none dark:border-slate-700 dark:bg-slate-800/80 dark:text-slate-100 dark:focus:border-indigo-400"
          />
        </div>

        <Tooltip label="新建群聊" side="bottom">
          <button
            type="button"
            onClick={onOpenCreateGroup}
            className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-slate-200 bg-white text-slate-600 transition hover:bg-slate-100 hover:text-slate-900 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-300 dark:hover:bg-slate-700 dark:hover:text-slate-100"
            aria-label="新建群聊"
          >
            <UserPlus size={16} strokeWidth={1.75} />
          </button>
        </Tooltip>

        <Tooltip label="免建群批量群发" side="bottom">
          <button
            type="button"
            onClick={onOpenBroadcast}
            className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-slate-200 bg-white text-slate-600 transition hover:bg-slate-100 hover:text-slate-900 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-300 dark:hover:bg-slate-700 dark:hover:text-slate-100"
            aria-label="免建群批量群发"
          >
            <Megaphone size={16} strokeWidth={1.75} />
          </button>
        </Tooltip>
      </div>

      {/* Conversation list */}
      <div className="flex-1 overflow-y-auto p-2">
        {filtered.length === 0 ? (
          <div className="flex flex-col items-center justify-center px-4 py-12 text-center">
            <p className="text-xs font-medium text-slate-500 dark:text-slate-400">
              {query ? "未找到匹配的会话" : "暂无会话，可从通讯录发起聊天"}
            </p>
          </div>
        ) : (
          <div className="space-y-1">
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
                  className={`group relative flex items-center gap-3 rounded-xl px-2.5 py-2.5 transition select-none ${
                    isActive
                      ? "bg-indigo-50/90 ring-1 ring-indigo-200/80 dark:bg-indigo-500/15 dark:ring-indigo-500/30"
                      : "hover:bg-slate-100/80 dark:hover:bg-slate-800/70"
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
                      <div className="flex min-w-0 items-center gap-1.5">
                        <span
                          className={`truncate text-[13px] font-semibold ${
                            isActive
                              ? "text-indigo-950 dark:text-indigo-100"
                              : "text-slate-900 dark:text-slate-100"
                          }`}
                        >
                          {conv.title}
                        </span>
                        {conv.is_pinned ? (
                          <Pin
                            size={11}
                            strokeWidth={1.75}
                            className="shrink-0 text-slate-400"
                          />
                        ) : null}
                        {hasDesktop ? (
                          <Monitor
                            size={12}
                            strokeWidth={1.75}
                            className="shrink-0 text-slate-400"
                          />
                        ) : null}
                        {hasAndroid ? (
                          <Smartphone
                            size={12}
                            strokeWidth={1.75}
                            className="shrink-0 text-slate-400"
                          />
                        ) : null}
                        {routeMeta ? (
                          <span
                            className={`shrink-0 rounded border px-1 py-0 text-[10px] font-medium leading-4 ${routeMeta.pillClass}`}
                          >
                            {routeMeta.shortLabel}
                          </span>
                        ) : null}
                      </div>

                      <span className="shrink-0 text-[11px] text-slate-400 tabular-nums">
                        {formatTimestamp(conv.last_msg_at)}
                      </span>
                    </div>

                    <div className="flex items-center justify-between gap-2">
                      <p className="truncate text-xs text-slate-500 dark:text-slate-400">
                        {conv.draft_content ? (
                          <>
                            <span className="mr-1 font-medium text-rose-600 dark:text-rose-400">
                              [草稿]
                            </span>
                            {conv.draft_content}
                          </>
                        ) : (
                          conv.last_msg_preview ||
                          (conv.conv_type === "self_chat"
                            ? "跨设备秒传文件、截图与备忘"
                            : "点击开始会话")
                        )}
                      </p>

                      <div className="flex shrink-0 items-center gap-1.5">
                        {conv.is_muted ? (
                          <BellOff
                            size={13}
                            strokeWidth={1.75}
                            className="text-slate-400"
                          />
                        ) : null}
                        {conv.unread_count > 0 ? (
                          <span
                            className={`inline-flex h-4.5 min-w-4.5 items-center justify-center rounded-full px-1 text-[10px] font-semibold text-white tabular-nums ${
                              conv.is_muted ? "bg-slate-400" : "bg-indigo-600 dark:bg-indigo-500"
                            }`}
                          >
                            {conv.unread_count > 99 ? "99+" : conv.unread_count}
                          </span>
                        ) : null}
                      </div>
                    </div>
                  </div>

                  {/* Subtle hover actions */}
                  <div
                    className="absolute top-1.5 right-1.5 hidden items-center gap-0.5 rounded-lg border border-slate-200 bg-white/95 p-0.5 shadow-sm group-hover:flex dark:border-slate-700 dark:bg-slate-800/95"
                    onClick={(e) => e.stopPropagation()}
                  >
                    <Tooltip label={conv.is_pinned ? "取消置顶" : "置顶会话"} side="top">
                      <button
                        type="button"
                        onClick={() => onTogglePin(conv.conv_id, !conv.is_pinned)}
                        className="inline-flex h-6 w-6 items-center justify-center rounded-md text-slate-500 hover:bg-slate-100 hover:text-slate-900 dark:text-slate-400 dark:hover:bg-slate-700 dark:hover:text-slate-100"
                        aria-label={conv.is_pinned ? "取消置顶" : "置顶会话"}
                      >
                        <Pin size={12} strokeWidth={1.75} />
                      </button>
                    </Tooltip>
                    <Tooltip label={conv.is_muted ? "取消免打扰" : "设为免打扰"} side="top">
                      <button
                        type="button"
                        onClick={() => onToggleMute(conv.conv_id, !conv.is_muted)}
                        className="inline-flex h-6 w-6 items-center justify-center rounded-md text-slate-500 hover:bg-slate-100 hover:text-slate-900 dark:text-slate-400 dark:hover:bg-slate-700 dark:hover:text-slate-100"
                        aria-label={conv.is_muted ? "取消免打扰" : "设为免打扰"}
                      >
                        <BellOff size={12} strokeWidth={1.75} />
                      </button>
                    </Tooltip>
                    {conv.conv_type !== "self_chat" ? (
                      <Tooltip label="删除会话" side="top">
                        <button
                          type="button"
                          onClick={() => onDeleteConversation(conv.conv_id)}
                          className="inline-flex h-6 w-6 items-center justify-center rounded-md text-slate-500 hover:bg-rose-50 hover:text-rose-600 dark:text-slate-400 dark:hover:bg-rose-500/20 dark:hover:text-rose-300"
                          aria-label="删除会话"
                        >
                          <Trash2 size={12} strokeWidth={1.75} />
                        </button>
                      </Tooltip>
                    ) : null}
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>

      {/* Left-bottom compact Network & Relay status capsule */}
      <NetworkCapsule
        status={networkStatus}
        onToggleRelay={onToggleRelay}
        onRefreshDiscovery={onRefreshDiscovery}
      />
    </section>
  );
}
