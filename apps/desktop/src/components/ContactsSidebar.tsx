import { useMemo, useState } from "react";
import {
  Ban,
  Globe,
  Megaphone,
  Monitor,
  Search,
  Smartphone,
} from "lucide-react";
import { CONNECTION_META, peerLabel } from "../lib/format";
import type { NetworkStatusDto, PeerDto } from "../types/limes";
import { NetworkCapsule } from "./NetworkCapsule";
import { Avatar } from "./ui/Avatar";
import { Tooltip } from "./ui/Tooltip";

interface ContactsSidebarProps {
  peers: PeerDto[];
  selectedUserId: string | null;
  manualIpSelected: boolean;
  onSelectPeer: (userId: string) => void;
  onSelectManualIp: () => void;
  onOpenBroadcast: () => void;
  networkStatus: NetworkStatusDto;
  onToggleRelay: (enabled: boolean) => Promise<void>;
  onRefreshDiscovery: () => Promise<void>;
}

type ContactFilter = "all" | "online" | "blocked";

export function ContactsSidebar({
  peers,
  selectedUserId,
  manualIpSelected,
  onSelectPeer,
  onSelectManualIp,
  onOpenBroadcast,
  networkStatus,
  onToggleRelay,
  onRefreshDiscovery,
}: ContactsSidebarProps) {
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<ContactFilter>("all");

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

  return (
    <section className="flex h-full w-76 shrink-0 flex-col border-r border-slate-200 bg-white dark:border-slate-800 dark:bg-slate-900/70">
      {/* Header */}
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
            placeholder="搜索姓名、备注或部门"
            className="h-8 w-full rounded-lg border border-slate-200 bg-slate-50 pr-2.5 pl-8 text-xs text-slate-900 placeholder:text-slate-400 focus:border-indigo-500 focus:bg-white focus:outline-none dark:border-slate-700 dark:bg-slate-800/80 dark:text-slate-100"
          />
        </div>

        <Tooltip label="免建群批量群发" side="bottom">
          <button
            type="button"
            onClick={onOpenBroadcast}
            className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-slate-200 bg-white text-slate-600 transition hover:bg-slate-100 hover:text-slate-900 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-300 dark:hover:bg-slate-700"
            aria-label="免建群批量群发"
          >
            <Megaphone size={16} strokeWidth={1.75} />
          </button>
        </Tooltip>

        <Tooltip label="手动 IP 兜底直连" side="bottom">
          <button
            type="button"
            onClick={onSelectManualIp}
            className={`inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border transition ${
              manualIpSelected
                ? "border-indigo-500 bg-indigo-50 text-indigo-700 dark:border-indigo-400 dark:bg-indigo-500/20 dark:text-indigo-200"
                : "border-slate-200 bg-white text-slate-600 hover:bg-slate-100 hover:text-slate-900 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-300 dark:hover:bg-slate-700"
            }`}
            aria-label="手动 IP 兜底直连"
          >
            <Globe size={16} strokeWidth={1.75} />
          </button>
        </Tooltip>
      </div>

      {/* Filter pills */}
      <div className="flex items-center gap-1.5 border-b border-slate-100 px-3 py-2 dark:border-slate-800/80">
        {(
          [
            { id: "all", label: "全部" },
            { id: "online", label: `在线 (${onlineCount})` },
            { id: "blocked", label: `已屏蔽 (${blockedCount})` },
          ] as const
        ).map((tab) => (
          <button
            key={tab.id}
            type="button"
            onClick={() => setFilter(tab.id)}
            className={`inline-flex h-7 items-center justify-center rounded-md px-2.5 text-xs font-medium transition ${
              filter === tab.id
                ? "bg-slate-900 text-white dark:bg-slate-100 dark:text-slate-900"
                : "text-slate-600 hover:bg-slate-100 dark:text-slate-400 dark:hover:bg-slate-800"
            }`}
          >
            {tab.label}
          </button>
        ))}
      </div>

      {/* Contacts list */}
      <div className="flex-1 overflow-y-auto p-2">
        {/* Manual IP quick entry row */}
        <button
          type="button"
          onClick={onSelectManualIp}
          className={`mb-2 flex w-full items-center gap-3 rounded-xl border px-2.5 py-2 text-left transition ${
            manualIpSelected
              ? "border-indigo-200 bg-indigo-50/90 dark:border-indigo-500/40 dark:bg-indigo-500/15"
              : "border-dashed border-slate-200 bg-slate-50/70 hover:border-slate-300 hover:bg-slate-100/70 dark:border-slate-700/80 dark:bg-slate-800/40 dark:hover:bg-slate-800"
          }`}
        >
          <span className="inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-indigo-100 text-indigo-700 dark:bg-indigo-500/20 dark:text-indigo-300">
            <Globe size={18} strokeWidth={1.75} />
          </span>
          <div className="min-w-0 flex-1">
            <div className="text-xs font-semibold text-slate-900 dark:text-slate-100">
              手动 IP 兜底直连
            </div>
            <div className="truncate text-[11px] text-slate-500 dark:text-slate-400">
              跨三层 VLAN / 禁广播环境直发消息与文件
            </div>
          </div>
        </button>

        {filtered.length === 0 ? (
          <div className="px-4 py-10 text-center text-xs text-slate-500 dark:text-slate-400">
            {filter === "online"
              ? "当前暂无其他在线局域网同事，可刷新发现或使用手动 IP 直连"
              : filter === "blocked"
                ? "当前没有被屏蔽的联系人"
                : "暂无发现到的局域网联系人"}
          </div>
        ) : (
          <div className="space-y-1">
            {filtered.map((peer) => {
              const active = !manualIpSelected && selectedUserId === peer.user_id;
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
                  className={`flex w-full items-center gap-3 rounded-xl px-2.5 py-2.5 text-left transition ${
                    active
                      ? "bg-indigo-50/90 ring-1 ring-indigo-200/80 dark:bg-indigo-500/15 dark:ring-indigo-500/30"
                      : "hover:bg-slate-100/80 dark:hover:bg-slate-800/70"
                  }`}
                >
                  <Avatar
                    name={peerLabel(peer)}
                    size="md"
                    presence={peer.presence}
                    online={peer.is_online}
                    showPresenceDot
                  />

                  <div className="min-w-0 flex-1">
                    <div className="mb-0.5 flex items-center justify-between gap-1.5">
                      <div className="flex min-w-0 items-center gap-1.5">
                        <span className="truncate text-[13px] font-semibold text-slate-900 dark:text-slate-100">
                          {peerLabel(peer)}
                        </span>
                        {peer.is_blocked ? (
                          <Ban
                            size={12}
                            strokeWidth={1.75}
                            className="shrink-0 text-rose-500"
                          />
                        ) : null}
                      </div>

                      <span
                        className={`shrink-0 rounded border px-1.5 py-0 text-[10px] font-medium leading-4 ${routeMeta.pillClass}`}
                      >
                        {routeMeta.shortLabel}
                      </span>
                    </div>

                    <div className="flex items-center justify-between gap-2 text-[11px] text-slate-500 dark:text-slate-400">
                      <span className="truncate">
                        {peer.status_text ||
                          peer.department ||
                          (peer.is_online ? "局域网在线" : "离线")}
                      </span>
                      <span className="flex shrink-0 items-center gap-1 text-slate-400">
                        {hasDesktop ? (
                          <Monitor size={12} strokeWidth={1.75} />
                        ) : null}
                        {hasAndroid ? (
                          <Smartphone size={12} strokeWidth={1.75} />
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

      <NetworkCapsule
        status={networkStatus}
        onToggleRelay={onToggleRelay}
        onRefreshDiscovery={onRefreshDiscovery}
      />
    </section>
  );
}
