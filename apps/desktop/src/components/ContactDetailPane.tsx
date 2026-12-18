import { useEffect, useState } from "react";
import {
  Ban,
  Check,
  FileUp,
  Globe,
  MessageSquare,
  Monitor,
  Network,
  RefreshCw,
  Send,
  ShieldCheck,
  Smartphone,
  UserCheck,
} from "lucide-react";
import { CONNECTION_META, peerLabel, PRESENCE_META } from "../lib/format";
import { limesApi } from "../lib/ipc";
import type { PeerDto } from "../types/limes";
import { Avatar } from "./ui/Avatar";

interface ContactDetailPaneProps {
  peer: PeerDto | null;
  manualIpMode: boolean;
  onStartChat: (userId: string) => Promise<void>;
  onSaveRemark: (userId: string, remark: string) => Promise<void>;
  onToggleBlocked: (userId: string, blocked: boolean) => Promise<void>;
  onRefreshDiscovery: () => Promise<void>;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

export function ContactDetailPane({
  peer,
  manualIpMode,
  onStartChat,
  onSaveRemark,
  onToggleBlocked,
  onRefreshDiscovery,
  onNotify,
}: ContactDetailPaneProps) {
  const [remark, setRemark] = useState(peer?.remark ?? "");
  const [savingRemark, setSavingRemark] = useState(false);

  // Manual IP fallback state
  const [manualAddr, setManualAddr] = useState("");
  const [manualText, setManualText] = useState("");
  const [manualBusy, setManualBusy] = useState(false);

  useEffect(() => {
    setRemark(peer?.remark ?? "");
  }, [peer?.user_id, peer?.remark]);

  if (manualIpMode) {
    const handleManualSendText = async () => {
      if (!manualAddr.trim() || !manualText.trim()) return;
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
      if (!manualAddr.trim()) {
        onNotify("请先输入对端 IP 地址", "error");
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
      <main className="flex flex-1 flex-col overflow-y-auto bg-slate-50/70 p-8 dark:bg-slate-950/60">
        <div className="mx-auto w-full max-w-2xl space-y-6">
          <div className="flex items-start justify-between gap-4">
            <div className="flex items-center gap-3">
              <div className="inline-flex h-11 w-11 items-center justify-center rounded-xl bg-indigo-100 text-indigo-700 dark:bg-indigo-500/20 dark:text-indigo-300">
                <Globe size={20} strokeWidth={1.75} />
              </div>
              <div>
                <h1 className="text-lg font-semibold text-slate-900 dark:text-slate-100">
                  手动 IP 兜底直连
                </h1>
                <p className="text-xs text-slate-500 dark:text-slate-400">
                  适用于交换机禁广播或跨三层 VLAN 路由且暂无桥接节点的办公网络环境，默认端口 47682
                </p>
              </div>
            </div>

            <button
              type="button"
              onClick={() => void onRefreshDiscovery()}
              className="inline-flex h-9 shrink-0 items-center gap-1.5 whitespace-nowrap rounded-lg border border-slate-200 bg-white px-3 text-xs font-medium text-slate-700 transition hover:bg-slate-50 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200 dark:hover:bg-slate-700"
            >
              <RefreshCw size={15} strokeWidth={1.75} />
              重新扫描局域网
            </button>
          </div>

          <div className="rounded-2xl border border-slate-200 bg-white p-6 shadow-xs dark:border-slate-800 dark:bg-slate-900">
            <div className="space-y-4">
              <label className="block">
                <span className="mb-1.5 block text-xs font-medium text-slate-700 dark:text-slate-300">
                  目标主机 IP 或 IP:端口
                </span>
                <input
                  value={manualAddr}
                  onChange={(e) => setManualAddr(e.target.value)}
                  placeholder="例如：192.168.10.28 或 10.20.1.15:47682"
                  className="h-9 w-full rounded-lg border border-slate-200 bg-slate-50 px-3 font-mono text-xs text-slate-900 focus:border-indigo-500 focus:bg-white focus:outline-none dark:border-slate-700 dark:bg-slate-800 dark:text-slate-100"
                />
              </label>

              <label className="block">
                <span className="mb-1.5 block text-xs font-medium text-slate-700 dark:text-slate-300">
                  即时消息内容（经 QUIC mTLS 加密直传）
                </span>
                <textarea
                  value={manualText}
                  onChange={(e) => setManualText(e.target.value)}
                  rows={3}
                  placeholder="输入要直发给该 IP 的文本消息..."
                  className="w-full resize-none rounded-lg border border-slate-200 bg-slate-50 p-3 text-sm text-slate-900 focus:border-indigo-500 focus:bg-white focus:outline-none dark:border-slate-700 dark:bg-slate-800 dark:text-slate-100"
                />
              </label>

              <div className="flex items-center justify-between border-t border-slate-100 pt-4 dark:border-slate-800">
                <button
                  type="button"
                  disabled={manualBusy || !manualAddr.trim()}
                  onClick={() => void handleManualSendFile()}
                  className="inline-flex h-9 items-center gap-1.5 rounded-lg border border-slate-200 bg-white px-3.5 text-xs font-medium text-slate-700 transition hover:bg-slate-50 disabled:opacity-50 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200 dark:hover:bg-slate-700"
                >
                  <FileUp size={15} strokeWidth={1.75} />
                  直连发送文件...
                </button>

                <button
                  type="button"
                  disabled={manualBusy || !manualAddr.trim() || !manualText.trim()}
                  onClick={() => void handleManualSendText()}
                  className="inline-flex h-9 items-center gap-1.5 rounded-lg bg-indigo-600 px-4 text-xs font-medium text-white transition hover:bg-indigo-700 disabled:opacity-50 dark:bg-indigo-500 dark:hover:bg-indigo-600"
                >
                  <Send size={15} strokeWidth={1.75} />
                  {manualBusy ? "连接发送中..." : "直连发送消息"}
                </button>
              </div>
            </div>
          </div>
        </div>
      </main>
    );
  }

  if (!peer) {
    return (
      <main className="flex flex-1 flex-col items-center justify-center bg-slate-50/70 p-8 text-center dark:bg-slate-950/60">
        <div className="mb-3 inline-flex h-12 w-12 items-center justify-center rounded-2xl border border-slate-200 bg-white text-slate-400 dark:border-slate-800 dark:bg-slate-900">
          <Network size={22} strokeWidth={1.75} />
        </div>
        <h2 className="text-sm font-semibold text-slate-800 dark:text-slate-200">
          选择同事查看网络路径与名片详情
        </h2>
        <p className="mt-1 max-w-sm text-xs text-slate-500 dark:text-slate-400">
          可直观查看每位同事当前走局域网千兆直连还是双网卡跃点穿透，或切换到左侧「手动 IP 兜底直连」。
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
    <main className="flex flex-1 flex-col overflow-y-auto bg-slate-50/70 p-8 dark:bg-slate-950/60">
      <div className="mx-auto w-full max-w-2xl space-y-5">
        {/* Identity Header Card */}
        <div className="rounded-2xl border border-slate-200 bg-white p-6 shadow-xs dark:border-slate-800 dark:bg-slate-900">
          <div className="flex items-start justify-between gap-4">
            <div className="flex items-center gap-4">
              <Avatar
                name={peerLabel(peer)}
                size="lg"
                presence={peer.presence}
                online={peer.is_online}
                showPresenceDot
              />
              <div className="min-w-0">
                <div className="flex items-center gap-2">
                  <h1 className="truncate text-lg font-semibold text-slate-900 dark:text-slate-100">
                    {peerLabel(peer)}
                  </h1>
                  <span
                    className={`rounded-md border px-2 py-0.5 text-[11px] font-medium ${
                      peer.is_online
                        ? presenceMeta.badgeClass
                        : "border-slate-200 bg-slate-100 text-slate-500 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-400"
                    }`}
                  >
                    {peer.is_online ? presenceMeta.label : "离线"}
                  </span>
                  <span
                    className={`rounded-md border px-2 py-0.5 text-[11px] font-medium ${routeMeta.pillClass}`}
                  >
                    {routeMeta.label}
                  </span>
                </div>

                <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-slate-500 dark:text-slate-400">
                  <span>原名：{peer.display_name}</span>
                  {peer.department ? <span>部门：{peer.department}</span> : null}
                  <span className="font-mono text-[11px]">
                    ID: {peer.user_id.slice(0, 12)}
                  </span>
                </div>

                {peer.status_text ? (
                  <p className="mt-2 text-xs text-slate-600 dark:text-slate-300">
                    签名：{peer.status_text}
                  </p>
                ) : null}
              </div>
            </div>

            <div className="flex shrink-0 items-center gap-2">
              <button
                type="button"
                onClick={() => void onToggleBlocked(peer.user_id, !peer.is_blocked)}
                className={`inline-flex h-9 items-center gap-1.5 rounded-lg border px-3 text-xs font-medium transition ${
                  peer.is_blocked
                    ? "border-emerald-200 bg-emerald-50 text-emerald-700 hover:bg-emerald-100 dark:border-emerald-500/30 dark:bg-emerald-500/15 dark:text-emerald-300"
                    : "border-slate-200 bg-white text-slate-600 hover:border-rose-200 hover:bg-rose-50 hover:text-rose-600 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-300 dark:hover:bg-rose-500/15 dark:hover:text-rose-300"
                }`}
              >
                {peer.is_blocked ? (
                  <>
                    <UserCheck size={15} strokeWidth={1.75} />
                    解除屏蔽
                  </>
                ) : (
                  <>
                    <Ban size={15} strokeWidth={1.75} />
                    本地屏蔽
                  </>
                )}
              </button>

              <button
                type="button"
                disabled={peer.is_blocked}
                onClick={() => void onStartChat(peer.user_id)}
                className="inline-flex h-9 items-center gap-1.5 rounded-lg bg-indigo-600 px-4 text-xs font-medium text-white transition hover:bg-indigo-700 disabled:opacity-50 dark:bg-indigo-500 dark:hover:bg-indigo-600"
              >
                <MessageSquare size={15} strokeWidth={1.75} />
                发消息
              </button>
            </div>
          </div>

          {peer.offline_notice ? (
            <div className="mt-4 rounded-xl border border-amber-200/80 bg-amber-50/70 px-3.5 py-2.5 text-xs text-amber-800 dark:border-amber-500/30 dark:bg-amber-500/10 dark:text-amber-200">
              <span className="font-semibold">预设离线提示语：</span>
              {peer.offline_notice}
            </div>
          ) : null}
        </div>

        {/* Remark editor */}
        <div className="rounded-2xl border border-slate-200 bg-white p-5 shadow-xs dark:border-slate-800 dark:bg-slate-900">
          <div className="mb-2 text-xs font-semibold text-slate-800 dark:text-slate-200">
            同事备注名
          </div>
          <div className="flex items-center gap-2">
            <input
              value={remark}
              onChange={(e) => setRemark(e.target.value)}
              placeholder="设置本地备注名（如：王工-结构组）"
              maxLength={32}
              className="h-9 flex-1 rounded-lg border border-slate-200 bg-slate-50 px-3 text-xs text-slate-900 focus:border-indigo-500 focus:bg-white focus:outline-none dark:border-slate-700 dark:bg-slate-800 dark:text-slate-100"
            />
            <button
              type="button"
              disabled={savingRemark}
              onClick={() => void handleSaveRemark()}
              className="inline-flex h-9 items-center gap-1.5 rounded-lg border border-slate-200 bg-white px-3.5 text-xs font-medium text-slate-700 transition hover:bg-slate-50 disabled:opacity-50 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200 dark:hover:bg-slate-700"
            >
              <Check size={14} strokeWidth={1.75} />
              保存备注
            </button>
          </div>
        </div>

        {/* Online devices & routing details */}
        <div className="rounded-2xl border border-slate-200 bg-white p-5 shadow-xs dark:border-slate-800 dark:bg-slate-900">
          <div className="mb-3 flex items-center justify-between">
            <h2 className="text-xs font-semibold text-slate-800 dark:text-slate-200">
              在线设备与连接路由 ({peer.online_devices.length})
            </h2>
            <span className="inline-flex items-center gap-1 text-[11px] text-slate-500 dark:text-slate-400">
              <ShieldCheck size={13} strokeWidth={1.75} className="text-emerald-600 dark:text-emerald-400" />
              mTLS + E2EE 端到端加密
            </span>
          </div>

          {peer.online_devices.length === 0 ? (
            <div className="rounded-xl border border-dashed border-slate-200 p-4 text-center text-xs text-slate-500 dark:border-slate-800 dark:text-slate-400">
              对方当前无在线设备；发送文本消息将自动进入离线补发队列，上线即达。
            </div>
          ) : (
            <div className="space-y-2">
              {peer.online_devices.map((dev) => {
                const devRoute = CONNECTION_META[dev.connection_kind];
                return (
                  <div
                    key={dev.device_id}
                    className="flex items-center justify-between gap-3 rounded-xl border border-slate-100 bg-slate-50/80 px-3.5 py-2.5 dark:border-slate-800 dark:bg-slate-800/50"
                  >
                    <div className="flex min-w-0 items-center gap-3">
                      <span className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-white text-slate-600 shadow-2xs dark:bg-slate-800 dark:text-slate-300">
                        {dev.device_type === "android" ? (
                          <Smartphone size={16} strokeWidth={1.75} />
                        ) : (
                          <Monitor size={16} strokeWidth={1.75} />
                        )}
                      </span>
                      <div className="min-w-0">
                        <div className="truncate text-xs font-semibold text-slate-800 dark:text-slate-100">
                          {dev.device_name}
                        </div>
                        <div className="truncate font-mono text-[11px] text-slate-500 dark:text-slate-400">
                          {dev.connection_kind === "direct"
                            ? `直连 ${dev.address}`
                            : `经桥接 ${dev.bridge_addr ?? dev.address} · ${dev.rtt_ms ?? 0}ms · 负载 ${dev.bridge_load ?? 0}%`}
                        </div>
                      </div>
                    </div>

                    <span
                      className={`shrink-0 rounded-md border px-2 py-0.5 text-[11px] font-medium ${devRoute.pillClass}`}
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
    </main>
  );
}
