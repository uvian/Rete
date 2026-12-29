import { useMemo, useState, type MouseEvent as ReactMouseEvent } from "react";
import {
  Ban,
  ChevronDown,
  ChevronRight,
  Crown,
  Globe,
  MessageSquare,
  Monitor,
  Search,
  Send,
  Smartphone,
  Trash2,
  UserCheck,
} from "lucide-react";
import { CONNECTION_META, peerLabel } from "../lib/format";
import type { GroupDto, PeerDto } from "../types/limes";
import { Avatar } from "./ui/Avatar";
import { ContextMenu, type ContextMenuGroup } from "./ui/ContextMenu";
import { Tooltip } from "./ui/Tooltip";

interface ContactsSidebarProps {
  peers: PeerDto[];
  groups: GroupDto[];
  selfUserId: string;
  selectedUserId: string | null;
  manualIpSelected: boolean;
  width?: number;
  onSelectPeer: (userId: string) => void;
  onOpenGroup: (groupId: string) => void;
  onSelectManualIp: () => void;
  onOpenBroadcast: () => void;
  onStartChat: (userId: string) => void;
  onToggleBlocked: (userId: string, blocked: boolean) => void;
  onRequestRemoveContact: (peer: PeerDto) => void;
  fullWidth?: boolean;
}

type ContactFilter = "all" | "online" | "blocked";

export function ContactsSidebar({
  peers,
  groups,
  selfUserId,
  selectedUserId,
  manualIpSelected,
  width = 280,
  onSelectPeer,
  onOpenGroup,
  onSelectManualIp,
  onOpenBroadcast,
  onStartChat,
  onToggleBlocked,
  onRequestRemoveContact,
  fullWidth = false,
}: ContactsSidebarProps) {
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<ContactFilter>("all");
  const [groupsExpanded, setGroupsExpanded] = useState(true);
  const [contextMenu, setContextMenu] = useState<{
    userId: string;
    x: number;
    y: number;
  } | null>(null);

  const peerNameById = useMemo(() => {
    const map = new Map<string, string>();
    for (const p of peers) {
      map.set(p.user_id, peerLabel(p));
    }
    return map;
  }, [peers]);

  const filteredGroups = useMemo(() => {
    const q = query.trim().toLowerCase();
    return groups
      .filter((g) => {
        if (!q) return true;
        return (
          g.name.toLowerCase().includes(q) ||
          g.description.toLowerCase().includes(q) ||
          g.announcement.toLowerCase().includes(q)
        );
      })
      .sort((a, b) => b.updated_at - a.updated_at);
  }, [groups, query]);

  const showGroupsSection =
    filter === "all" || (query.trim().length > 0 && filteredGroups.length > 0);
  const isGroupsOpen = query.trim().length > 0 ? true : groupsExpanded;

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return peers
      .filter((p) => !p.is_self)
      .filter((p) => {
        if (filter === "online") return p.is_online && !p.is_blocked;
        if (filter === "blocked") return p.is_blocked;
        return !p.is_blocked;
      })
      .filter((p) => {
        if (!q) return true;
        return (
          p.display_name.toLowerCase().includes(q) ||
          p.remark.toLowerCase().includes(q) ||
          p.department.toLowerCase().includes(q) ||
          p.status_text.toLowerCase().includes(q)
        );
      })
      .sort((a, b) => {
        if (a.is_online !== b.is_online) return a.is_online ? -1 : 1;
        return peerLabel(a).localeCompare(peerLabel(b), "zh-CN");
      });
  }, [peers, query, filter]);

  const onlineCount = peers.filter(
    (p) => !p.is_self && p.is_online && !p.is_blocked,
  ).length;
  const blockedCount = peers.filter((p) => !p.is_self && p.is_blocked).length;

  const contextPeer = useMemo(
    () =>
      contextMenu
        ? peers.find((p) => p.user_id === contextMenu.userId) ?? null
        : null,
    [contextMenu, peers],
  );

  const contextMenuGroups = useMemo<ContextMenuGroup[]>(() => {
    if (!contextPeer) return [];
    return [
      {
        id: "primary",
        items: [
          {
            id: "start-chat",
            label: "发消息",
            icon: MessageSquare,
            disabled: contextPeer.is_blocked,
            onSelect: () => onStartChat(contextPeer.user_id),
          },
          {
            id: "toggle-block",
            label: contextPeer.is_blocked ? "解除屏蔽" : "屏蔽联系人",
            icon: contextPeer.is_blocked ? UserCheck : Ban,
            onSelect: () =>
              onToggleBlocked(contextPeer.user_id, !contextPeer.is_blocked),
          },
        ],
      },
      {
        id: "danger",
        items: [
          {
            id: "remove-contact",
            label: "移除联系人",
            icon: Trash2,
            danger: true,
            onSelect: () => onRequestRemoveContact(contextPeer),
          },
        ],
      },
    ];
  }, [contextPeer, onStartChat, onToggleBlocked, onRequestRemoveContact]);

  const handleRowContextMenu = (
    e: ReactMouseEvent<HTMLButtonElement>,
    userId: string,
  ) => {
    e.preventDefault();
    e.stopPropagation();
    setContextMenu({ userId, x: e.clientX, y: e.clientY });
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
      {/* Clean 48px search bar aligned with right content header */}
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
            placeholder="搜索同事/群"
            className="h-8 w-full rounded-md bg-[var(--lm-search-bg)] pr-2.5 pl-8 text-xs text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:bg-[var(--lm-canvas-bg)] focus:ring-1 focus:ring-[var(--lm-brand)] focus:outline-none"
          />
        </div>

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

        <Tooltip label="指定 IP 直连" side="bottom">
          <button
            type="button"
            onClick={onSelectManualIp}
            className={`inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-md transition ${
              manualIpSelected
                ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
            }`}
            aria-label="指定 IP 直连"
          >
            <Globe size={16} strokeWidth={1.75} />
          </button>
        </Tooltip>
      </div>

      {/* Clean segmented tabs */}
      <div className="flex flex-wrap items-center gap-1 border-b border-[var(--lm-divider)] px-3 py-2">
        {(
          [
            { id: "all", label: "全部" },
            { id: "online", label: `在线 ${onlineCount}` },
            { id: "blocked", label: `已屏蔽 ${blockedCount}` },
          ] as const
        ).map((tab) => (
          <button
            key={tab.id}
            type="button"
            onClick={() => setFilter(tab.id)}
            className={`inline-flex h-7 items-center justify-center rounded-md px-2.5 text-xs font-medium transition tabular-nums ${
              filter === tab.id
                ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-surface)] hover:text-[var(--lm-text-primary)]"
            }`}
          >
            {tab.label}
          </button>
        ))}
      </div>

      {/* Contacts list */}
      <div className="flex-1 overflow-y-auto px-2 py-1.5">
        <button
          type="button"
          onClick={onSelectManualIp}
          className={`mb-1.5 flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left transition ${
            manualIpSelected
              ? "bg-[var(--lm-active-row)]"
              : "hover:bg-[var(--lm-surface)]"
          }`}
        >
          <span className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-full bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]">
            <Globe size={16} strokeWidth={1.75} />
          </span>
          <div className="min-w-0 flex-1">
            <div className="text-[13px] font-medium text-[var(--lm-text-primary)]">
              指定 IP 直连
            </div>
            <div className="truncate text-[11px] text-[var(--lm-text-muted)]">
              跨网段或禁广播环境下直接收发消息与文件
            </div>
          </div>
        </button>

        <div className="mx-2 my-1.5 h-px bg-[var(--lm-border-subtle)]" />

        {showGroupsSection ? (
          <>
            <button
              type="button"
              onClick={() => setGroupsExpanded((prev) => !prev)}
              aria-expanded={isGroupsOpen}
              className="flex h-7 w-full items-center justify-between rounded-md px-2 text-left text-[11px] font-medium text-[var(--lm-text-muted)] transition hover:bg-[var(--lm-surface)] hover:text-[var(--lm-text-primary)]"
            >
              <span className="flex min-w-0 items-center gap-1">
                {isGroupsOpen ? (
                  <ChevronDown size={13} strokeWidth={1.75} className="shrink-0" />
                ) : (
                  <ChevronRight size={13} strokeWidth={1.75} className="shrink-0" />
                )}
                <span className="truncate tabular-nums">
                  群聊 ({filteredGroups.length})
                </span>
              </span>
            </button>

            {isGroupsOpen ? (
              filteredGroups.length === 0 ? (
                <div className="px-3 py-3 text-center text-[11px] text-[var(--lm-text-muted)]">
                  {query.trim() ? "未找到匹配的群聊" : "暂无已加入的群聊"}
                </div>
              ) : (
                <div className="mt-0.5 space-y-0.5">
                  {filteredGroups.map((group) => {
                    const isOwner = group.owner_uid === selfUserId;
                    const ownerName =
                      group.members.find((m) => m.user_id === group.owner_uid)
                        ?.display_name ??
                      peerNameById.get(group.owner_uid) ??
                      "";

                    return (
                      <button
                        key={group.group_id}
                        type="button"
                        onClick={() => onOpenGroup(group.group_id)}
                        className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left transition hover:bg-[var(--lm-surface)]"
                      >
                        <Avatar
                          name={group.name}
                          avatarHash={group.avatar_hash}
                          size="md"
                          variant="group"
                        />

                        <div className="min-w-0 flex-1">
                          <div className="mb-0.5 flex items-center justify-between gap-2">
                            <span className="min-w-0 flex-1 truncate text-[13px] font-medium text-[var(--lm-text-primary)]">
                              {group.name}
                            </span>

                            <span className="shrink-0 text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                              {group.members.length} 人
                            </span>
                          </div>

                          <div className="flex min-w-0 items-center gap-1.5 text-[11px] text-[var(--lm-text-muted)]">
                            {isOwner ? (
                              <span className="inline-flex shrink-0 items-center gap-0.5 rounded bg-[var(--lm-brand-soft)] px-1 py-0 text-[10px] leading-4 font-medium text-[var(--lm-brand-text)]">
                                <Crown size={10} strokeWidth={1.75} />
                                群主
                              </span>
                            ) : null}
                            <span className="min-w-0 flex-1 truncate">
                              {group.description
                                ? group.description
                                : group.announcement
                                  ? group.announcement
                                  : !isOwner && ownerName
                                    ? `群主：${ownerName}`
                                    : "点击打开群聊"}
                            </span>
                          </div>
                        </div>
                      </button>
                    );
                  })}
                </div>
              )
            ) : null}

            <div className="mx-2 my-1.5 h-px bg-[var(--lm-border-subtle)]" />
          </>
        ) : null}

        {filtered.length === 0 ? (
          <div className="px-4 py-10 text-center text-xs text-[var(--lm-text-muted)]">
            {filter === "online"
              ? "当前暂无其他在线局域网同事"
              : filter === "blocked"
                ? "当前没有被屏蔽的联系人"
                : "暂无发现到的局域网同事"}
          </div>
        ) : (
          <div className="space-y-0.5">
            {filtered.map((peer) => {
              const active = !manualIpSelected && selectedUserId === peer.user_id;
              const isContextTarget = contextMenu?.userId === peer.user_id;
              const routeMeta = CONNECTION_META[peer.connection_kind];
              const hasDesktop = peer.online_devices.some(
                (d) => d.device_type === "desktop",
              );
              const hasAndroid = peer.online_devices.some(
                (d) => d.device_type === "android",
              );

              return (
                <button
                  key={peer.user_id}
                  type="button"
                  onClick={() => onSelectPeer(peer.user_id)}
                  onContextMenu={(e) => handleRowContextMenu(e, peer.user_id)}
                  className={`flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left transition ${
                    active
                      ? "bg-[var(--lm-active-row)]"
                      : isContextTarget
                        ? "bg-[var(--lm-hover)]"
                        : "hover:bg-[var(--lm-surface)]"
                  }`}
                >
                  <Avatar
                    name={peerLabel(peer)}
                    avatarHash={peer.avatar_hash}
                    size="md"
                    presence={peer.presence}
                    online={peer.is_online}
                    showPresenceDot
                  />

                  <div className="min-w-0 flex-1">
                    <div className="mb-0.5 flex items-center justify-between gap-1.5">
                      <div className="flex min-w-0 items-center gap-1">
                        <span className="truncate text-[13px] font-medium text-[var(--lm-text-primary)]">
                          {peerLabel(peer)}
                        </span>
                        {peer.is_blocked ? (
                          <Ban
                            size={12}
                            strokeWidth={1.75}
                            className="shrink-0 text-[#F54A45]"
                          />
                        ) : null}
                      </div>

                      <span
                        className={`shrink-0 rounded px-1.5 py-0 text-[10px] leading-4 font-medium ${routeMeta.pillClass}`}
                      >
                        {routeMeta.shortLabel}
                      </span>
                    </div>

                    <div className="flex items-center justify-between gap-2 text-[11px] text-[var(--lm-text-muted)]">
                      <span className="truncate">
                        {peer.status_text ||
                          peer.department ||
                          (peer.is_online ? "局域网在线" : "离线")}
                      </span>
                      <span className="flex shrink-0 items-center gap-1">
                        {hasDesktop ? (
                          <Monitor size={11} strokeWidth={1.75} />
                        ) : null}
                        {hasAndroid ? (
                          <Smartphone size={11} strokeWidth={1.75} />
                        ) : null}
                      </span>
                    </div>
                  </div>
                </button>
              );
            })}
          </div>
        )}
      </div>

      <ContextMenu
        open={contextMenu !== null && contextPeer !== null}
        x={contextMenu?.x ?? 0}
        y={contextMenu?.y ?? 0}
        groups={contextMenuGroups}
        onClose={() => setContextMenu(null)}
      />
    </section>
  );
}
