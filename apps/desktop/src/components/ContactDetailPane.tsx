import { useEffect, useMemo, useState, type MouseEvent as ReactMouseEvent } from "react";
import {
  Ban,
  Check,
  ChevronLeft,
  Copy,
  FileUp,
  Globe,
  MessageSquare,
  Monitor,
  MoreHorizontal,
  RefreshCw,
  Send,
  ShieldCheck,
  Smartphone,
  Trash2,
  UserCheck,
  Users,
} from "lucide-react";
import { CONNECTION_META, peerLabel, PRESENCE_META } from "../lib/format";
import { limesApi } from "../lib/ipc";
import type { PeerDto } from "../types/limes";
import type { AvatarPreviewTarget } from "./AvatarPreviewModal";
import { Avatar } from "./ui/Avatar";
import { ContextMenu, type ContextMenuGroup } from "./ui/ContextMenu";
import { Tooltip } from "./ui/Tooltip";

interface ContactDetailPaneProps {
  peer: PeerDto | null;
  manualIpMode: boolean;
  showBackButton?: boolean;
  onBack?: () => void;
  onStartChat: (userId: string) => Promise<void>;
  onSaveRemark: (userId: string, remark: string) => Promise<void>;
  onToggleBlocked: (userId: string, blocked: boolean) => Promise<void>;
  onRequestRemoveContact: (peer: PeerDto) => void;
  onPreviewAvatar?: (target: AvatarPreviewTarget) => void;
  onRefreshDiscovery: () => Promise<void>;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

export function ContactDetailPane({
  peer,
  manualIpMode,
  showBackButton = false,
  onBack,
  onStartChat,
  onSaveRemark,
  onToggleBlocked,
  onRequestRemoveContact,
  onPreviewAvatar,
  onRefreshDiscovery,
  onNotify,
}: ContactDetailPaneProps) {
  const [remark, setRemark] = useState(peer?.remark ?? "");
  const [savingRemark, setSavingRemark] = useState(false);
  const [togglingBlock, setTogglingBlock] = useState(false);
  const [startingChat, setStartingChat] = useState(false);
  const [moreMenuPos, setMoreMenuPos] = useState<{ x: number; y: number } | null>(
    null,
  );

  const [manualAddr, setManualAddr] = useState("");
  const [manualText, setManualText] = useState("");
  const [manualBusy, setManualBusy] = useState(false);

  const isValidIpOrHostPort = (raw: string): boolean => {
    const trimmed = raw.trim();
    if (!trimmed) return false;
    let host = trimmed;
    let portStr: string | null = null;
    if (trimmed.startsWith("[")) {
      const end = trimmed.indexOf("]");
      if (end < 0) return false;
      host = trimmed.slice(1, end);
      const rest = trimmed.slice(end + 1);
      if (rest) {
        if (!rest.startsWith(":")) return false;
        portStr = rest.slice(1);
      }
      if (!host.includes(":")) return false;
    } else if (trimmed.includes(":")) {
      const parts = trimmed.split(":");
      if (parts.length !== 2) return false;
      host = parts[0];
      portStr = parts[1];
    }
    if (portStr !== null) {
      if (!/^\d+$/.test(portStr)) return false;
      const port = Number(portStr);
      if (port < 1 || port > 65535) return false;
    }
    if (/^\d{1,3}(\.\d{1,3}){3}$/.test(host)) {
      return host.split(".").every((o) => Number(o) >= 0 && Number(o) <= 255);
    }
    return host.includes(":");
  };

  useEffect(() => {
    setRemark(peer?.remark ?? "");
    setMoreMenuPos(null);
  }, [peer?.user_id, peer?.remark]);

  const moreMenuGroups = useMemo<ContextMenuGroup[]>(() => {
    if (!peer) return [];
    return [
      {
        id: "info",
        items: [
          {
            id: "copy-uid",
            label: "复制用户 ID",
            icon: Copy,
            onSelect: () => {
              void navigator.clipboard
                ?.writeText(peer.user_id)
                .then(() => onNotify("已复制用户 ID"))
                .catch(() => onNotify("复制失败，请手动选中复制", "error"));
            },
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
            onSelect: () => onRequestRemoveContact(peer),
          },
        ],
      },
    ];
  }, [peer, onNotify, onRequestRemoveContact]);

  if (manualIpMode) {
    const handleManualSendText = async () => {
      if (manualBusy || !manualAddr.trim() || !manualText.trim()) return;
      if (!isValidIpOrHostPort(manualAddr)) {
        onNotify("请输入有效的 IP 或 IP:端口（端口 1–65535）", "error");
        return;
      }
      setManualBusy(true);
      try {
        await limesApi.sendManualIpMessage(manualAddr.trim(), manualText.trim());
        setManualText("");
        onNotify(`已直连发送消息至 ${manualAddr.trim()}`);
      } catch (err) {
        onNotify(`手动 IP 发送失败：${String(err)}`, "error");
      } finally {
        setManualBusy(false);
      }
    };

    const handleManualSendFile = async () => {
      if (manualBusy) return;
      if (!manualAddr.trim()) {
        onNotify("请先输入对端 IP 地址", "error");
        return;
      }
      if (!isValidIpOrHostPort(manualAddr)) {
        onNotify("请输入有效的 IP 或 IP:端口（端口 1–65535）", "error");
        return;
      }
      try {
        const files = await limesApi.pickFiles(false);
        if (files.length === 0) return;
        setManualBusy(true);
        await limesApi.sendManualIpFile(manualAddr.trim(), files[0]);
        onNotify(`已直连发送文件至 ${manualAddr.trim()}`);
      } catch (err) {
        onNotify(`手动 IP 发送文件失败：${String(err)}`, "error");
      } finally {
        setManualBusy(false);
      }
    };

    return (
      <main className="flex min-w-0 flex-1 flex-col overflow-hidden bg-[var(--lm-canvas-subtle)]">
        <header className="flex h-12 shrink-0 items-center justify-between gap-2 border-b border-[var(--lm-divider)] bg-[var(--lm-sidebar-bg)] px-3 sm:px-5">
          <div className="flex min-w-0 flex-1 items-center gap-1.5">
            {showBackButton && onBack ? (
              <button
                type="button"
                onClick={onBack}
                className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                aria-label="返回通讯录"
              >
                <ChevronLeft size={18} strokeWidth={1.75} />
              </button>
            ) : null}
            <h1 className="truncate text-sm font-semibold text-[var(--lm-text-primary)] select-none">
              指定 IP 直连
            </h1>
          </div>
          {showBackButton ? (
            <button
              type="button"
              onClick={() => void onRefreshDiscovery()}
              className="inline-flex h-8 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-md px-2.5 text-xs font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
            >
              <RefreshCw size={14} strokeWidth={1.75} />
              刷新
            </button>
          ) : null}
        </header>

        <div className="flex-1 overflow-y-auto p-4 sm:p-6 lg:p-8">
          <div className="mx-auto w-full max-w-xl space-y-5">
            {!showBackButton ? (
              <div className="flex flex-wrap items-start justify-between gap-3">
                <div className="flex min-w-0 items-center gap-3">
                  <div className="inline-flex h-10 w-10 shrink-0 items-center justify-center rounded-full bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]">
                    <Globe size={18} strokeWidth={1.75} />
                  </div>
                  <div className="min-w-0">
                    <h1 className="text-base font-semibold text-[var(--lm-text-primary)]">
                      指定 IP 直连
                    </h1>
                    <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                      适用于无法自动发现的跨网段环境，默认端口 47682
                    </p>
                  </div>
                </div>

                <button
                  type="button"
                  onClick={() => void onRefreshDiscovery()}
                  className="inline-flex h-8 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-3 text-xs font-medium text-[var(--lm-text-primary)] transition hover:bg-[var(--lm-hover)]"
                >
                  <RefreshCw size={14} strokeWidth={1.75} />
                  重新扫描局域网
                </button>
              </div>
            ) : (
              <p className="text-xs text-[var(--lm-text-muted)]">
                适用于无法自动发现的跨网段或禁广播环境，默认端口 47682。
              </p>
            )}

            <div className="rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-4 sm:p-5">
              <div className="space-y-4">
                <label className="block">
                  <span className="mb-1.5 block text-xs font-medium text-[var(--lm-text-secondary)]">
                    目标 IP 或 IP:端口
                  </span>
                  <input
                    value={manualAddr}
                    onChange={(e) => setManualAddr(e.target.value)}
                    placeholder="例如：192.168.10.28 或 10.20.1.15:47682"
                    className="h-9 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-3 font-mono text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
                  />
                </label>

                <label className="block">
                  <span className="mb-1.5 block text-xs font-medium text-[var(--lm-text-secondary)]">
                    消息内容（端到端加密）
                  </span>
                  <textarea
                    value={manualText}
                    onChange={(e) => setManualText(e.target.value)}
                    rows={3}
                    placeholder="输入要直发给该地址的文本消息..."
                    className="w-full resize-none rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] p-3 text-[13px] text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
                  />
                </label>

                <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--lm-border-subtle)] pt-4">
                  <button
                    type="button"
                    disabled={manualBusy || !manualAddr.trim()}
                    onClick={() => void handleManualSendFile()}
                    className="inline-flex h-8 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-md border border-[var(--lm-border)] bg-transparent px-3 text-xs font-medium text-[var(--lm-text-primary)] transition hover:bg-[var(--lm-hover)] disabled:opacity-50"
                  >
                    <FileUp size={14} strokeWidth={1.75} />
                    发送文件...
                  </button>

                  <button
                    type="button"
                    disabled={manualBusy || !manualAddr.trim() || !manualText.trim()}
                    onClick={() => void handleManualSendText()}
                    className="inline-flex h-8 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-md bg-[var(--lm-brand)] px-4 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
                  >
                    <Send size={14} strokeWidth={1.75} />
                    {manualBusy ? "发送中..." : "发送消息"}
                  </button>
                </div>
              </div>
            </div>
          </div>
        </div>
      </main>
    );
  }

  if (!peer) {
    return (
      <main className="flex min-w-0 flex-1 flex-col items-center justify-center bg-[var(--lm-canvas-bg)] p-8 text-center">
        <Users
          size={32}
          strokeWidth={1.5}
          className="mb-3 text-[var(--lm-text-muted)] opacity-50"
        />
        <p className="text-sm font-medium text-[var(--lm-text-secondary)]">
          选择联系人查看资料与连接状态
        </p>
        <p className="mt-1 text-xs text-[var(--lm-text-muted)]">
          也可点击左侧「指定 IP 直连」进行跨网段直传
        </p>
      </main>
    );
  }

  const routeMeta = CONNECTION_META[peer.connection_kind];
  const presenceMeta = PRESENCE_META[peer.presence];

  const handleSaveRemark = async () => {
    setSavingRemark(true);
    try {
      await onSaveRemark(peer.user_id, remark.trim());
    } finally {
      setSavingRemark(false);
    }
  };

  return (
    <main className="flex min-w-0 flex-1 flex-col overflow-hidden bg-[var(--lm-canvas-subtle)]">
      <header className="flex h-12 shrink-0 items-center justify-between gap-2 border-b border-[var(--lm-divider)] bg-[var(--lm-sidebar-bg)] px-3 sm:px-5">
        <div className="flex min-w-0 flex-1 items-center gap-1.5">
          {showBackButton && onBack ? (
            <button
              type="button"
              onClick={onBack}
              className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-md text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              aria-label="返回通讯录"
            >
              <ChevronLeft size={18} strokeWidth={1.75} />
            </button>
          ) : null}
          <h1 className="truncate text-sm font-semibold text-[var(--lm-text-primary)] select-none">
            {showBackButton ? peerLabel(peer) : "联系人详情"}
          </h1>
        </div>
      </header>

      <div className="flex-1 overflow-y-auto p-4 sm:p-6 lg:p-8">
        <div className="mx-auto w-full max-w-xl space-y-4">
          {/* Identity Header */}
          <div className="rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-5 sm:p-6">
            <div className="flex flex-wrap items-start justify-between gap-4">
              <div className="flex min-w-0 items-center gap-3.5">
              {peer.avatar_hash && onPreviewAvatar ? (
                <Tooltip label="查看高清头像" side="top">
                  <button
                    type="button"
                    onClick={() =>
                      onPreviewAvatar({
                        avatarHash: peer.avatar_hash!,
                        displayName: peerLabel(peer),
                        subtitle:
                          peer.department ||
                          (peer.remark && peer.remark !== peer.display_name
                            ? peer.display_name
                            : null),
                      })
                    }
                    className="inline-flex shrink-0 cursor-pointer rounded-full transition hover:ring-2 hover:ring-[var(--lm-brand)]/35 focus:outline-none"
                    aria-label={`查看 ${peerLabel(peer)} 的高清头像`}
                  >
                    <Avatar
                      name={peerLabel(peer)}
                      avatarHash={peer.avatar_hash}
                      size="lg"
                      presence={peer.presence}
                      online={peer.is_online}
                      showPresenceDot
                    />
                  </button>
                </Tooltip>
              ) : (
                <Avatar
                  name={peerLabel(peer)}
                  avatarHash={peer.avatar_hash}
                  size="lg"
                  presence={peer.presence}
                  online={peer.is_online}
                  showPresenceDot
                />
              )}
              <div className="min-w-0">
                <div className="flex flex-wrap items-center gap-2">
                  <h1 className="truncate text-base font-semibold text-[var(--lm-text-primary)]">
                    {peerLabel(peer)}
                  </h1>
                  <span
                    className={`rounded px-1.5 py-0.5 text-[11px] font-medium ${
                      peer.is_online
                        ? presenceMeta.badgeClass
                        : "bg-[var(--lm-surface)] text-[var(--lm-text-muted)]"
                    }`}
                  >
                    {peer.is_online ? presenceMeta.label : "离线"}
                  </span>
                  {peer.is_online ? (
                    <span
                      className={`rounded px-1.5 py-0.5 text-[11px] font-medium ${routeMeta.pillClass}`}
                    >
                      {routeMeta.label}
                    </span>
                  ) : null}
                </div>

                <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-0.5 text-xs text-[var(--lm-text-muted)]">
                  <span>姓名：{peer.display_name}</span>
                  {peer.department ? <span>部门：{peer.department}</span> : null}
                  <span className="font-mono text-[11px]">
                    {peer.user_id.slice(0, 12)}
                  </span>
                </div>

                {peer.status_text ? (
                  <p className="mt-2 [overflow-wrap:anywhere] text-xs text-[var(--lm-text-secondary)]">
                    {peer.status_text}
                  </p>
                ) : null}
              </div>
            </div>

            <div className="flex shrink-0 items-center gap-2">
              <button
                type="button"
                disabled={togglingBlock}
                onClick={() => {
                  if (togglingBlock) return;
                  setTogglingBlock(true);
                  void onToggleBlocked(peer.user_id, !peer.is_blocked).finally(
                    () => setTogglingBlock(false),
                  );
                }}
                className="inline-flex h-8 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-md border border-[var(--lm-border)] px-3 text-xs font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] disabled:opacity-45"
              >
                {peer.is_blocked ? (
                  <>
                    <UserCheck size={14} strokeWidth={1.75} />
                    解除屏蔽
                  </>
                ) : (
                  <>
                    <Ban size={14} strokeWidth={1.75} />
                    屏蔽
                  </>
                )}
              </button>

              <button
                type="button"
                disabled={peer.is_blocked || startingChat}
                onClick={() => {
                  if (startingChat) return;
                  setStartingChat(true);
                  void onStartChat(peer.user_id).finally(() =>
                    setStartingChat(false),
                  );
                }}
                className="inline-flex h-8 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-md bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
              >
                <MessageSquare size={14} strokeWidth={1.75} />
                发消息
              </button>

              <Tooltip label="更多操作" side="bottom">
                <button
                  type="button"
                  onClick={(e: ReactMouseEvent<HTMLButtonElement>) => {
                    const rect = e.currentTarget.getBoundingClientRect();
                    setMoreMenuPos({ x: rect.right, y: rect.bottom + 6 });
                  }}
                  className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-md border border-[var(--lm-border)] text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  aria-label="更多操作"
                  aria-haspopup="menu"
                  aria-expanded={moreMenuPos !== null}
                >
                  <MoreHorizontal size={16} strokeWidth={1.75} />
                </button>
              </Tooltip>
            </div>
          </div>

          {peer.offline_notice ? (
            <div className="mt-4 rounded-lg bg-[#FFF7EB] px-3 py-2 text-xs [overflow-wrap:anywhere] text-[#A85500] dark:bg-[#3A2B18] dark:text-[#FFBE73]">
              <span className="font-medium">离线留言：</span>
              {peer.offline_notice}
            </div>
          ) : null}
        </div>

        {/* Remark */}
        <div className="rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-5">
          <div className="mb-2 text-xs font-medium text-[var(--lm-text-secondary)]">
            备注名
          </div>
          <div className="flex items-center gap-2">
            <input
              value={remark}
              onChange={(e) => setRemark(e.target.value)}
              placeholder="设置本地备注名（如：王工-结构组）"
              maxLength={32}
              className="h-8 min-w-0 flex-1 rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-3 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
            />
            <button
              type="button"
              disabled={savingRemark}
              onClick={() => void handleSaveRemark()}
              className="inline-flex h-8 shrink-0 items-center gap-1 whitespace-nowrap rounded-md border border-[var(--lm-border)] px-3 text-xs font-medium text-[var(--lm-text-primary)] hover:bg-[var(--lm-hover)] disabled:opacity-50"
            >
              <Check size={14} strokeWidth={1.75} />
              保存
            </button>
          </div>
        </div>

        {/* Online devices */}
        <div className="rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-5">
          <div className="mb-3 flex items-center justify-between">
            <h2 className="text-xs font-semibold text-[var(--lm-text-primary)]">
              在线设备 ({peer.online_devices.length})
            </h2>
            <span className="inline-flex items-center gap-1 text-[11px] text-[var(--lm-text-muted)]">
              <ShieldCheck size={13} strokeWidth={1.75} className="text-[#2EA121]" />
              端到端加密
            </span>
          </div>

          {peer.online_devices.length === 0 ? (
            <div className="rounded-lg bg-[var(--lm-surface)] p-4 text-center text-xs text-[var(--lm-text-muted)]">
              当前无在线设备；发送文本消息将自动进入离线补发队列。
            </div>
          ) : (
            <div className="space-y-2">
              {peer.online_devices.map((dev) => {
                const devRoute = CONNECTION_META[dev.connection_kind];
                return (
                  <div
                    key={dev.device_id}
                    className="flex items-center justify-between gap-3 rounded-lg bg-[var(--lm-surface)] px-3 py-2.5"
                  >
                    <div className="flex min-w-0 items-center gap-2.5">
                      <span className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-[var(--lm-surface-elevated)] text-[var(--lm-text-secondary)]">
                        {dev.device_type === "android" ? (
                          <Smartphone size={15} strokeWidth={1.75} />
                        ) : (
                          <Monitor size={15} strokeWidth={1.75} />
                        )}
                      </span>
                      <div className="min-w-0">
                        <div className="truncate text-xs font-medium text-[var(--lm-text-primary)]">
                          {dev.device_name}
                        </div>
                        <div className="truncate font-mono text-[11px] text-[var(--lm-text-muted)]">
                          {dev.connection_kind === "direct"
                            ? `直连 ${dev.address}`
                            : `跃点 ${dev.bridge_addr ?? dev.address} · ${dev.rtt_ms ?? 0}ms`}
                        </div>
                      </div>
                    </div>

                    <span
                      className={`shrink-0 rounded px-1.5 py-0.5 text-[11px] font-medium ${devRoute.pillClass}`}
                    >
                      {devRoute.shortLabel}
                    </span>
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </div>
      </div>

      <ContextMenu
        open={moreMenuPos !== null && peer !== null}
        x={moreMenuPos?.x ?? 0}
        y={moreMenuPos?.y ?? 0}
        groups={moreMenuGroups}
        onClose={() => setMoreMenuPos(null)}
      />
    </main>
  );
}
