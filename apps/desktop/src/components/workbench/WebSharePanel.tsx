import { useCallback, useEffect, useRef, useState } from "react";
import {
  Check,
  Clock,
  Copy,
  ExternalLink,
  FileUp,
  FolderSearch,
  Laptop,
  Network,
  Plus,
  Power,
  QrCode,
  RefreshCw,
  Smartphone,
  Trash2,
} from "lucide-react";
import { formatBytes } from "../../lib/format";
import { isTauriRuntime, limesApi } from "../../lib/ipc";
import type { NetworkStatusDto, WebShareStatusDto } from "../../types/limes";

interface WebSharePanelProps {
  networkStatus: NetworkStatusDto;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

const TTL_OPTIONS = [10, 15, 30, 60];
const LIMIT_MB_OPTIONS = [100, 512, 1024];

function formatCountdown(secs: number): string {
  const safe = Math.max(0, Math.floor(secs));
  const m = Math.floor(safe / 60);
  const s = safe % 60;
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

export function WebSharePanel({ networkStatus, onNotify }: WebSharePanelProps) {
  const [status, setStatus] = useState<WebShareStatusDto | null>(null);
  const [busy, setBusy] = useState(false);
  const [ttlMinutes, setTtlMinutes] = useState(15);
  const [maxUploadMb, setMaxUploadMb] = useState(512);
  const [selectedIp, setSelectedIp] = useState<string>("");
  const selectedIpRef = useRef("");
  const [refreshing, setRefreshing] = useState(false);
  const [addingFiles, setAddingFiles] = useState(false);
  const [removingFileIds, setRemovingFileIds] = useState<Set<string>>(() => new Set());
  const [copiedUrl, setCopiedUrl] = useState(false);
  const [localCountdown, setLocalCountdown] = useState(0);

  useEffect(() => {
    selectedIpRef.current = selectedIp;
  }, [selectedIp]);

  const loadStatus = useCallback(async (manual = false) => {
    if (manual) setRefreshing(true);
    try {
      if (!isTauriRuntime()) {
        const previewIps = networkStatus.nics.map((n) => ({
          nic_name: n.name,
          ip: n.ip,
          subnet: n.subnet,
        }));
        setStatus((prev) =>
          prev ?? {
            active: false,
            url: null,
            qr_svg: null,
            selected_ip: previewIps[0]?.ip ?? null,
            available_ips: previewIps,
            port: null,
            expires_at_ms: null,
            remaining_secs: 0,
            ttl_secs: 900,
            max_upload_bytes: 512 * 1024 * 1024,
            recv_dir: "D:\\LimesData\\RecvFiles",
            shared_files: [],
            received_files: [],
          },
        );
        if (!selectedIpRef.current && previewIps[0]) {
          setSelectedIp(previewIps[0].ip);
        }
        return;
      }

      const next = await limesApi.getWebShareStatus();
      setStatus(next);
      setLocalCountdown(next.remaining_secs);
      if (next.selected_ip) {
        setSelectedIp(next.selected_ip);
      } else if (!selectedIpRef.current && next.available_ips.length > 0) {
        setSelectedIp(next.available_ips[0].ip);
      }
    } catch (err) {
      onNotify(`获取扫码传文件状态失败：${String(err)}`, "error");
    } finally {
      if (manual) setRefreshing(false);
    }
  }, [networkStatus.nics, onNotify]);

  useEffect(() => {
    void loadStatus();
  }, [loadStatus]);

  // Poll live uploaded files & expiry while active.
  useEffect(() => {
    if (!status?.active || !isTauriRuntime()) return;
    const id = window.setInterval(() => {
      void loadStatus();
    }, 2500);
    return () => window.clearInterval(id);
  }, [status?.active, loadStatus]);

  // Smooth 1-second countdown display.
  useEffect(() => {
    if (!status?.active) {
      setLocalCountdown(0);
      return;
    }
    setLocalCountdown(status.remaining_secs);
    const id = window.setInterval(() => {
      setLocalCountdown((prev) => (prev > 0 ? prev - 1 : 0));
    }, 1000);
    return () => window.clearInterval(id);
  }, [status?.active, status?.remaining_secs]);

  const handleStart = async () => {
    setBusy(true);
    try {
      if (!isTauriRuntime()) {
        const ip =
          selectedIp || networkStatus.nics[0]?.ip || "192.168.10.12";
        const mockUrl = `http://${ip}:54128/s/7f3b9a1e4c028d6a91b2e4c70a5d3f18`;
        setStatus({
          active: true,
          url: mockUrl,
          qr_svg: `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 29 29" shape-rendering="crispEdges"><rect width="29" height="29" fill="#FFFFFF"/><path d="M3,3h7v7h-7zM4,4v5h5v-5zM5,5h3v3h-3zM19,3h7v7h-7zM20,4v5h5v-5zM21,5h3v3h-3zM3,19h7v7h-7zM4,20v5h5v-5zM5,21h3v3h-3zM13,5h2v2h-2zM13,11h3v3h-3zM17,13h3v2h-3zM13,17h4v4h-4zM20,18h4v3h-4zM19,23h6v3h-6z" fill="#111827"/></svg>`,
          selected_ip: ip,
          available_ips: networkStatus.nics.map((n) => ({
            nic_name: n.name,
            ip: n.ip,
            subnet: n.subnet,
          })),
          port: 54128,
          expires_at_ms: Date.now() + ttlMinutes * 60 * 1000,
          remaining_secs: ttlMinutes * 60,
          ttl_secs: ttlMinutes * 60,
          max_upload_bytes: maxUploadMb * 1024 * 1024,
          recv_dir: "D:\\LimesData\\RecvFiles",
          shared_files: [],
          received_files: [],
        });
        onNotify("扫码传文件已开启");
        return;
      }

      const next = await limesApi.startWebShare({
        ttlMinutes,
        maxUploadMb,
        preferredIp: selectedIp || null,
      });
      setStatus(next);
      setLocalCountdown(next.remaining_secs);
      if (next.selected_ip) setSelectedIp(next.selected_ip);
      onNotify("扫码传文件服务已开启，手机扫码即可互传");
    } catch (err) {
      onNotify(String(err), "error");
    } finally {
      setBusy(false);
    }
  };

  const handleStop = async () => {
    setBusy(true);
    try {
      if (!isTauriRuntime()) {
        setStatus((prev) =>
          prev
            ? {
                ...prev,
                active: false,
                url: null,
                qr_svg: null,
                port: null,
                remaining_secs: 0,
              }
            : prev,
        );
        onNotify("扫码传文件已停止");
        return;
      }
      const next = await limesApi.stopWebShare();
      setStatus(next);
      onNotify("扫码传文件服务已关闭");
    } catch (err) {
      onNotify(`停止失败：${String(err)}`, "error");
    } finally {
      setBusy(false);
    }
  };

  const handleSelectIp = async (ip: string) => {
    setSelectedIp(ip);
    if (!status?.active || !isTauriRuntime()) return;
    try {
      const next = await limesApi.webShareSelectIp(ip);
      setStatus(next);
    } catch (err) {
      onNotify(String(err), "error");
    }
  };

  const handleAddFiles = async () => {
    if (addingFiles) return;
    if (!isTauriRuntime()) {
      onNotify("选择本地文件需在桌面客户端中运行");
      return;
    }
    setAddingFiles(true);
    try {
      const paths = await limesApi.pickFiles(true);
      if (paths.length === 0) return;
      const next = await limesApi.webShareAddFiles(paths);
      setStatus(next);
      onNotify(`已添加 ${paths.length} 个文件供手机下载`);
    } catch (err) {
      onNotify(String(err), "error");
    } finally {
      setAddingFiles(false);
    }
  };

  const handleRemoveFile = async (fileId: string) => {
    if (!isTauriRuntime() || removingFileIds.has(fileId)) return;
    setRemovingFileIds((prev) => new Set(prev).add(fileId));
    try {
      const next = await limesApi.webShareRemoveFile(fileId);
      setStatus(next);
    } catch (err) {
      onNotify(String(err), "error");
    } finally {
      setRemovingFileIds((prev) => {
        const next = new Set(prev);
        next.delete(fileId);
        return next;
      });
    }
  };

  const handleOpenReceived = async (path: string) => {
    try {
      await limesApi.openLocalFile(path);
    } catch (err) {
      onNotify(`打开文件失败：${String(err)}`, "error");
    }
  };

  const handleRevealReceived = async (path: string) => {
    try {
      await limesApi.revealInExplorer(path);
    } catch (err) {
      onNotify(`定位文件失败：${String(err)}`, "error");
    }
  };

  const handleCopyUrl = async () => {
    if (!status?.url) return;
    try {
      if (isTauriRuntime()) {
        await limesApi.copyPlainText(status.url);
      } else if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(status.url);
      }
      setCopiedUrl(true);
      onNotify("已复制局域网访问地址");
      window.setTimeout(() => setCopiedUrl(false), 1800);
    } catch (err) {
      onNotify(`复制失败：${String(err)}`, "error");
    }
  };

  const availableIps = status?.available_ips ?? [];
  const isActive = Boolean(status?.active);

  return (
    <div className="mx-auto max-w-4xl space-y-5 pb-6">
      {/* Header */}
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <div className="flex min-w-0 flex-wrap items-center gap-2">
            <h2 className="min-w-0 truncate text-base font-semibold text-[var(--lm-text-primary)]">
              扫码传文件
            </h2>
            {isActive ? (
              <span className="inline-flex items-center gap-1.5 rounded-full bg-emerald-500/12 px-2.5 py-0.5 text-[11px] font-medium text-emerald-600 dark:text-emerald-400">
                <span className="h-1.5 w-1.5 rounded-full bg-emerald-500" />
                运行中 · 剩余 {formatCountdown(localCountdown)}
              </span>
            ) : (
              <span className="inline-flex items-center rounded-full bg-[var(--lm-surface)] px-2.5 py-0.5 text-[11px] font-medium text-[var(--lm-text-muted)]">
                未开启
              </span>
            )}
          </div>
          <p className="mt-1 text-xs text-[var(--lm-text-muted)]">
            手机免装应用，扫码打开局域网临时网页即可与电脑双向传文件，到期自动关闭
          </p>
        </div>

        <div className="flex shrink-0 items-center gap-2">
          {isActive ? (
            <>
              <button
                type="button"
                disabled={refreshing}
                onClick={() => void loadStatus(true)}
                className="inline-flex h-9 items-center gap-1.5 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-3 text-xs font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] disabled:opacity-50"
              >
                <RefreshCw
                  size={14}
                  strokeWidth={1.75}
                  className={refreshing ? "animate-spin" : ""}
                />
                刷新
              </button>
              <button
                type="button"
                disabled={busy}
                onClick={() => void handleStop()}
                className="inline-flex h-9 items-center gap-1.5 rounded-lg border border-rose-500/35 bg-rose-500/10 px-3.5 text-xs font-medium text-rose-600 transition hover:bg-rose-500/15 dark:text-rose-400 disabled:opacity-50"
              >
                <Power size={14} strokeWidth={1.75} />
                停止服务
              </button>
            </>
          ) : (
            <button
              type="button"
              disabled={busy || availableIps.length === 0}
              onClick={() => void handleStart()}
              className="inline-flex h-9 items-center gap-1.5 rounded-lg bg-[var(--lm-brand)] px-4 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-50"
            >
              <QrCode size={15} strokeWidth={1.75} />
              开启扫码传文件
            </button>
          )}
        </div>
      </div>

      {!isActive ? (
        /* Idle Configuration Card */
        <div className="rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-5 space-y-5">
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <div className="space-y-2">
              <div className="flex items-center gap-1.5 text-xs font-medium text-[var(--lm-text-secondary)]">
                <Clock size={14} strokeWidth={1.75} />
                临时有效期（到期自动关闭）
              </div>
              <div className="flex flex-wrap gap-1.5">
                {TTL_OPTIONS.map((mins) => (
                  <button
                    key={mins}
                    type="button"
                    onClick={() => setTtlMinutes(mins)}
                    className={`h-8 rounded-lg px-3 text-xs font-medium transition ${
                      ttlMinutes === mins
                        ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)] ring-1 ring-[var(--lm-brand)]/35"
                        : "bg-[var(--lm-surface)] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                    }`}
                  >
                    {mins} 分钟
                  </button>
                ))}
              </div>
            </div>

            <div className="space-y-2">
              <div className="flex items-center gap-1.5 text-xs font-medium text-[var(--lm-text-secondary)]">
                <FileUp size={14} strokeWidth={1.75} />
                单文件上传上限
              </div>
              <div className="flex flex-wrap gap-1.5">
                {LIMIT_MB_OPTIONS.map((mb) => (
                  <button
                    key={mb}
                    type="button"
                    onClick={() => setMaxUploadMb(mb)}
                    className={`h-8 rounded-lg px-3 text-xs font-medium transition ${
                      maxUploadMb === mb
                        ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)] ring-1 ring-[var(--lm-brand)]/35"
                        : "bg-[var(--lm-surface)] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                    }`}
                  >
                    {mb >= 1024 ? `${mb / 1024} GB` : `${mb} MB`}
                  </button>
                ))}
              </div>
            </div>
          </div>

          {/* Physical LAN NIC Selection */}
          <div className="space-y-2 border-t border-[var(--lm-border-subtle)] pt-4">
            <div className="flex items-center gap-1.5 text-xs font-medium text-[var(--lm-text-secondary)]">
              <Network size={14} strokeWidth={1.75} />
              本机局域网地址
            </div>
            {availableIps.length === 0 ? (
              <div className="rounded-lg border border-amber-500/30 bg-amber-500/8 px-3 py-2.5 text-xs text-amber-700 dark:text-amber-300">
                当前未检测到可用的物理局域网网卡，请先连接办公室 Wi-Fi 或有线网络。
              </div>
            ) : (
              <div className="flex flex-wrap gap-2">
                {availableIps.map((item) => {
                  const active = (selectedIp || availableIps[0]?.ip) === item.ip;
                  return (
                    <button
                      key={item.ip}
                      type="button"
                      onClick={() => setSelectedIp(item.ip)}
                      className={`inline-flex h-8 items-center gap-2 rounded-lg px-3 text-xs transition ${
                        active
                          ? "bg-[var(--lm-brand-soft)] font-medium text-[var(--lm-brand-text)] ring-1 ring-[var(--lm-brand)]/35"
                          : "bg-[var(--lm-surface)] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                      }`}
                    >
                      <span className="font-mono">{item.ip}</span>
                      <span className="max-w-32 truncate text-[11px] opacity-75">
                        {item.nic_name}
                      </span>
                    </button>
                  );
                })}
              </div>
            )}
          </div>

          <div className="rounded-lg bg-[var(--lm-surface)] px-3.5 py-2.5 text-xs leading-relaxed text-[var(--lm-text-muted)]">
            开启后会生成一次性局域网二维码，手机与电脑处于同一局域网即可直接上传照片、文档到接收目录，或下载电脑端添加的文件；关闭后链接立即失效。
          </div>
        </div>
      ) : (
        /* Active Session Split View */
        <div className="grid grid-cols-1 gap-4 lg:grid-cols-12">
          {/* Left: QR Code & LAN Address */}
          <section className="flex min-w-0 flex-col items-center gap-4 rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-5 lg:col-span-5">
            {status?.qr_svg ? (
              <div
                className="h-52 w-52 shrink-0 overflow-hidden rounded-xl border border-[var(--lm-border)] bg-white p-3 shadow-xs"
                // SVG is generated locally by the Rust `qrcode` crate.
                dangerouslySetInnerHTML={{ __html: status.qr_svg }}
              />
            ) : null}

            <div className="w-full min-w-0 space-y-2.5">
              <div className="text-center text-xs text-[var(--lm-text-secondary)]">
                请使用手机相机或微信扫描上方二维码
              </div>

              {availableIps.length > 1 ? (
                <div className="space-y-1">
                  <div className="text-[11px] font-medium text-[var(--lm-text-muted)]">
                    切换局域网网卡地址
                  </div>
                  <div className="flex flex-wrap gap-1.5">
                    {availableIps.map((item) => {
                      const active = status?.selected_ip === item.ip;
                      return (
                        <button
                          key={item.ip}
                          type="button"
                          onClick={() => void handleSelectIp(item.ip)}
                          className={`inline-flex h-7 items-center gap-1.5 rounded-md px-2.5 text-[11px] transition ${
                            active
                              ? "bg-[var(--lm-brand-soft)] font-medium text-[var(--lm-brand-text)]"
                              : "bg-[var(--lm-surface)] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                          }`}
                        >
                          <span className="font-mono">{item.ip}</span>
                          <span className="max-w-24 truncate opacity-75">
                            {item.nic_name}
                          </span>
                        </button>
                      );
                    })}
                  </div>
                </div>
              ) : null}

              {status?.url ? (
                <div className="flex min-w-0 items-center gap-2 rounded-lg border border-[var(--lm-border-subtle)] bg-[var(--lm-surface)] px-2.5 py-2">
                  <span className="min-w-0 flex-1 font-mono text-[11px] text-[var(--lm-text-secondary)] [overflow-wrap:anywhere]">
                    {status.url}
                  </span>
                  <button
                    type="button"
                    onClick={() => void handleCopyUrl()}
                    className="inline-flex h-7 shrink-0 items-center gap-1 rounded-md bg-[var(--lm-surface-elevated)] px-2.5 text-[11px] font-medium text-[var(--lm-text-primary)] transition hover:bg-[var(--lm-hover)]"
                  >
                    {copiedUrl ? (
                      <>
                        <Check size={12} strokeWidth={1.75} />
                        已复制
                      </>
                    ) : (
                      <>
                        <Copy size={12} strokeWidth={1.75} />
                        复制
                      </>
                    )}
                  </button>
                </div>
              ) : null}

              <div className="text-center text-[11px] text-[var(--lm-text-muted)]">
                单文件上限 {formatBytes(status?.max_upload_bytes ?? 0)} · 到期自动关闭
              </div>
            </div>
          </section>

          {/* Right: Bidirectional File Lists */}
          <div className="flex min-w-0 flex-col gap-4 lg:col-span-7">
            {/* Desktop -> Phone */}
            <section className="flex min-w-0 flex-col gap-3 rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-4">
              <div className="flex items-center justify-between gap-2">
                <div className="flex min-w-0 items-center gap-2">
                  <Laptop
                    size={16}
                    strokeWidth={1.75}
                    className="shrink-0 text-[var(--lm-brand-text)]"
                  />
                  <h3 className="truncate text-[13px] font-semibold text-[var(--lm-text-primary)]">
                    电脑发给手机（供扫码下载）
                  </h3>
                </div>
                <button
                  type="button"
                  disabled={addingFiles}
                  onClick={() => void handleAddFiles()}
                  className="inline-flex h-8 shrink-0 items-center gap-1 rounded-lg bg-[var(--lm-brand)] px-3 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-50"
                >
                  <Plus size={14} strokeWidth={1.75} />
                  {addingFiles ? "添加中..." : "添加文件"}
                </button>
              </div>

              {status?.shared_files.length ? (
                <div className="space-y-1.5">
                  {status.shared_files.map((file) => (
                    <div
                      key={file.file_id}
                      className="flex min-w-0 items-center justify-between gap-2 rounded-lg border border-[var(--lm-border-subtle)] bg-[var(--lm-surface)] px-3 py-2"
                    >
                      <div className="min-w-0 flex-1">
                        <div className="truncate text-xs font-medium text-[var(--lm-text-primary)]">
                          {file.file_name}
                        </div>
                        <div className="mt-0.5 text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                          {formatBytes(file.size_bytes)}
                        </div>
                      </div>
                      <button
                        type="button"
                        disabled={removingFileIds.has(file.file_id)}
                        onClick={() => void handleRemoveFile(file.file_id)}
                        className="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-md text-[var(--lm-text-muted)] transition hover:bg-rose-500/10 hover:text-rose-500 disabled:opacity-45"
                        aria-label={`移除 ${file.file_name}`}
                      >
                        <Trash2 size={14} strokeWidth={1.75} />
                      </button>
                    </div>
                  ))}
                </div>
              ) : (
                <div className="rounded-lg border border-dashed border-[var(--lm-border)] px-3 py-5 text-center text-xs text-[var(--lm-text-muted)]">
                  点击右上角「添加文件」后，手机网页即可直接点击下载
                </div>
              )}
            </section>

            {/* Phone -> Desktop */}
            <section className="flex min-w-0 flex-col gap-3 rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-4">
              <div className="flex items-center justify-between gap-2">
                <div className="flex min-w-0 items-center gap-2">
                  <Smartphone
                    size={16}
                    strokeWidth={1.75}
                    className="shrink-0 text-emerald-500"
                  />
                  <h3 className="truncate text-[13px] font-semibold text-[var(--lm-text-primary)]">
                    手机发到电脑（已安全接收）
                  </h3>
                </div>
                <span className="shrink-0 text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                  {status?.received_files.length ?? 0} 个文件
                </span>
              </div>

              {status?.received_files.length ? (
                <div className="space-y-1.5">
                  {status.received_files.map((file) => (
                    <div
                      key={file.file_id}
                      className="flex min-w-0 items-center justify-between gap-2 rounded-lg border border-[var(--lm-border-subtle)] bg-[var(--lm-surface)] px-3 py-2"
                    >
                      <div className="min-w-0 flex-1">
                        <div className="truncate text-xs font-medium text-[var(--lm-text-primary)]">
                          {file.file_name}
                        </div>
                        <div className="mt-0.5 text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                          {formatBytes(file.size_bytes)}
                        </div>
                      </div>
                      <div className="flex shrink-0 items-center gap-1">
                        <button
                          type="button"
                          onClick={() => void handleOpenReceived(file.saved_path)}
                          className="inline-flex h-7 items-center gap-1 rounded-md px-2 text-[11px] font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                        >
                          <ExternalLink size={12} strokeWidth={1.75} />
                          打开
                        </button>
                        <button
                          type="button"
                          onClick={() => void handleRevealReceived(file.saved_path)}
                          className="inline-flex h-7 items-center gap-1 rounded-md px-2 text-[11px] font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                        >
                          <FolderSearch size={12} strokeWidth={1.75} />
                          定位
                        </button>
                      </div>
                    </div>
                  ))}
                </div>
              ) : (
                <div className="rounded-lg bg-[var(--lm-surface)] px-3 py-5 text-center text-xs text-[var(--lm-text-muted)]">
                  手机上传的文件会自动校验完整性并保存到接收目录
                </div>
              )}

              {status?.recv_dir ? (
                <div className="truncate text-[11px] text-[var(--lm-text-muted)]">
                  接收目录：{status.recv_dir}
                </div>
              ) : null}
            </section>
          </div>
        </div>
      )}
    </div>
  );
}
