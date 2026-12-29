import { useMemo, useState, type MouseEvent as ReactMouseEvent } from "react";
import {
  Bell,
  BellOff,
  CheckCheck,
  EyeOff,
  Monitor,
  Pin,
  PinOff,
  Plus,
  Search,
  Send,
  Smartphone,
  Trash2,
} from "lucide-react";
import { CONNECTION_META, formatTimestamp } from "../lib/format";
import { useTypingByConvMap } from "../stores/typingStore";
import type {
  ConversationDto,
  PeerDto,
} from "../types/limes";
import { Avatar } from "./ui/Avatar";
import { ContextMenu, type ContextMenuGroup } from "./ui/ContextMenu";
import { EmojiText } from "./ui/EmojiGlyph";
import { Tooltip } from "./ui/Tooltip";
import { formatTypingLabel, TypingDots } from "./ui/TypingDots";

interface ConversationSidebarProps {
  conversations: ConversationDto[];
  peersById: Map<string, PeerDto>;
  activeConvId: string | null;
  width?: number;
  onSelectConversation: (convId: string) => void;
  onTogglePin: (convId: string, pinned: boolean) => void;
  onToggleMute: (convId: string, muted: boolean) => void;
  onMarkAsRead: (convId: string) => void;
  onHideConversation: (convId: string) => void;
  onRequestClearConversation: (conv: ConversationDto) => void;
  onOpenCreateGroup: () => void;
  onOpenBroadcast: () => void;
  onOpenGlobalSearch: () => void;
  fullWidth?: boolean;
}

export function ConversationSidebar({
  conversations,
  peersById,
  activeConvId,
  width = 280,
  onSelectConversation,
  onTogglePin,
  onToggleMute,
  onMarkAsRead,
  onHideConversation,
  onRequestClearConversation,
  onOpenCreateGroup,
  onOpenBroadcast,
  onOpenGlobalSearch,
  fullWidth = false,
}: ConversationSidebarProps) {
  const typingByConv = useTypingByConvMap();
  const [query, setQuery] = useState("");
  const [contextMenu, setContextMenu] = useState<{
    convId: string;
    x: number;
    y: number;
  } | null>(null);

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

  const contextConv = useMemo(
    () =>
      contextMenu
        ? conversations.find((c) => c.conv_id === contextMenu.convId) ?? null
        : null,
    [contextMenu, conversations],
  );

  const contextMenuGroups = useMemo<ContextMenuGroup[]>(() => {
    if (!contextConv) return [];
    const primaryItems: ContextMenuGroup["items"] = [
      {
        id: "pin",
        label: contextConv.is_pinned ? "取消置顶" : "置顶会话",
        icon: contextConv.is_pinned ? PinOff : Pin,
        onSelect: () => onTogglePin(contextConv.conv_id, !contextConv.is_pinned),
      },
      {
        id: "mute",
        label: contextConv.is_muted ? "取消免打扰" : "消息免打扰",
        icon: contextConv.is_muted ? Bell : BellOff,
        onSelect: () => onToggleMute(contextConv.conv_id, !contextConv.is_muted),
      },
    ];
    if (contextConv.unread_count > 0) {
      primaryItems.push({
        id: "mark-read",
        label: "标为已读",
        icon: CheckCheck,
        onSelect: () => onMarkAsRead(contextConv.conv_id),
      });
    }

    const groups: ContextMenuGroup[] = [
      { id: "conv-actions", items: primaryItems },
    ];

    if (contextConv.conv_type !== "self_chat") {
      groups.push({
        id: "conv-visibility",
        items: [
          {
            id: "hide",
            label: "不显示该会话",
            icon: EyeOff,
            onSelect: () => onHideConversation(contextConv.conv_id),
          },
        ],
      });
    }

    groups.push({
      id: "conv-danger",
      items: [
        {
          id: "clear",
          label: "清空聊天记录",
          icon: Trash2,
          danger: true,
          onSelect: () => onRequestClearConversation(contextConv),
        },
      ],
    });
    return groups;
  }, [
    contextConv,
    onHideConversation,
    onMarkAsRead,
    onRequestClearConversation,
    onToggleMute,
    onTogglePin,
  ]);

  const handleRowContextMenu = (
    e: ReactMouseEvent<HTMLDivElement>,
    convId: string,
  ) => {
    e.preventDefault();
    e.stopPropagation();
    setContextMenu({ convId, x: e.clientX, y: e.clientY });
  };

  return (
    <section
      style={fullWidth ? undefined : { width: `${width}px` }}
      className={`flex h-full flex-col bg-[var(--lm-sidebar-bg)] ${
        fullWidth
          ? "min-w-0 flex-1"
          : "shrink-0 border-r border-[var(--lm-divider)]"
      }`}
    >
      {/* Clean 48px search bar aligned with right content header below top caption strip */}
      <div className="flex h-12 shrink-0 items-center gap-1.5 border-b border-[var(--lm-divider)] px-3">
        <div className="relative min-w-0 flex-1">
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
            className="h-8 w-full rounded-md bg-[var(--lm-search-bg)] pr-2.5 pl-8 text-xs text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:bg-[var(--lm-canvas-bg)] focus:ring-1 focus:ring-[var(--lm-brand)] focus:outline-none"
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
              const isContextTarget = contextMenu?.convId === conv.conv_id;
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
              const typingList = typingByConv[conv.conv_id];
              const typingLabel =
                typingList && typingList.length > 0
                  ? formatTypingLabel(typingList, conv.conv_type === "group")
                  : "";
              const mentionBadgeLabel =
                conv.unread_count > 0 && conv.has_unread_mention
                  ? conv.unread_mention_type === "me"
                    ? "[有人@我]"
                    : conv.unread_mention_type === "all"
                      ? "[@所有人]"
                      : null
                  : null;

              return (
                <div
                  key={conv.conv_id}
                  onClick={() => onSelectConversation(conv.conv_id)}
                  onContextMenu={(e) => handleRowContextMenu(e, conv.conv_id)}
                  role="button"
                  tabIndex={0}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" || e.key === " ") {
                      e.preventDefault();
                      onSelectConversation(conv.conv_id);
                    }
                  }}
                  className={`relative flex h-15 items-center gap-2.5 rounded-lg px-2.5 transition select-none ${
                    isActive
                      ? "bg-[var(--lm-active-row)]"
                      : isContextTarget
                        ? "bg-[var(--lm-surface)] ring-1 ring-[var(--lm-brand)]/35"
                        : "hover:bg-[var(--lm-surface)]"
                  }`}
                >
                  <Avatar
                    name={conv.title}
                    avatarHash={
                      conv.conv_type === "group"
                        ? (conv.avatar_hash ?? null)
                        : (peer?.avatar_hash ?? null)
                    }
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

                      <span className="shrink-0 text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                        {formatTimestamp(conv.last_msg_at)}
                      </span>
                    </div>

                    <div className="flex items-center justify-between gap-2">
                      <p className="min-w-0 flex-1 truncate text-xs text-[var(--lm-text-muted)]">
                        {typingLabel ? (
                          <span className="inline-flex max-w-full items-center gap-1 truncate align-bottom">
                            {conv.draft_content ? (
                              <span className="shrink-0 font-medium text-[#F54A45]">
                                [草稿]
                              </span>
                            ) : null}
                            {mentionBadgeLabel ? (
                              <span className="shrink-0 font-medium text-[#F54A45]">
                                {mentionBadgeLabel}
                              </span>
                            ) : null}
                            <span className="inline-flex min-w-0 items-center gap-1 truncate font-medium text-[var(--lm-brand-text)]">
                              <TypingDots />
                              <span className="truncate">{typingLabel}</span>
                            </span>
                          </span>
                        ) : conv.draft_content ? (
                          <>
                            <span className="mr-1 font-medium text-[#F54A45]">
                              [草稿]
                            </span>
                            {mentionBadgeLabel ? (
                              <span className="mr-1 font-medium text-[#F54A45]">
                                {mentionBadgeLabel}
                              </span>
                            ) : null}
                            <EmojiText text={conv.draft_content} />
                          </>
                        ) : conv.last_msg_preview ? (
                          <>
                            {mentionBadgeLabel ? (
                              <span className="mr-1 font-medium text-[#F54A45]">
                                {mentionBadgeLabel}
                              </span>
                            ) : null}
                            <EmojiText text={conv.last_msg_preview} />
                          </>
                        ) : mentionBadgeLabel ? (
                          <span className="font-medium text-[#F54A45]">
                            {mentionBadgeLabel}
                          </span>
                        ) : conv.conv_type === "self_chat" ? (
                          "跨设备互传文件、图片与备忘"
                        ) : (
                          "点击开始对话"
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
                              conv.is_muted && !conv.has_unread_mention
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

      <ContextMenu
        open={contextMenu !== null && contextConv !== null}
        x={contextMenu?.x ?? 0}
        y={contextMenu?.y ?? 0}
        groups={contextMenuGroups}
        onClose={() => setContextMenu(null)}
      />
    </section>
  );
}
