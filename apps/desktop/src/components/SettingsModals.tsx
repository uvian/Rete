import { useEffect, useRef, useState } from "react";
import {
  AlertTriangle,
  Archive,
  Check,
  ClipboardPaste,
  Copy,
  Download,
  FolderCog,
  HardDrive,
  KeyRound,
  Laptop,
  Link2,
  Lock,
  MessageSquareReply,
  QrCode,
  RefreshCw,
  RotateCcw,
  ShieldAlert,
  ShieldCheck,
  Smartphone,
  Trash2,
  Upload,
  X,
} from "lucide-react";
import { formatBytes, formatShortTime } from "../lib/format";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import type {
  AppLockStatusDto,
  AppSettingsDto,
  ConversationDto,
  DataDirMigrationDto,
  MyDeviceDto,
  PairingPayloadPreviewDto,
  PairingQrDto,
  StorageMigrationProgressDto,
  StorageStatsDto,
  UpdateAppSettingsPatch,
} from "../types/limes";

import { useEscapeClose } from "../lib/useEscapeClose";

const modalOverlayClass =
  "fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4";
const modalCardClass =
  "flex max-h-[84vh] w-full flex-col overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] shadow-2xl";
const inputClass =
  "h-8 w-full min-w-0 rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-2.5 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none";
const secondaryBtnClass =
  "inline-flex h-8 shrink-0 items-center justify-center gap-1.5 whitespace-nowrap rounded-md border border-[var(--lm-border)] px-3 text-xs font-medium text-[var(--lm-text-primary)] transition hover:bg-[var(--lm-hover)] disabled:opacity-45";
const primaryBtnClass =
  "inline-flex h-8 shrink-0 items-center justify-center gap-1.5 whitespace-nowrap rounded-md bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-45";

// ---------------------------------------------------------------------------
// 1. My Devices & One-Time 120s QR Pairing Modal
// ---------------------------------------------------------------------------

export function DevicesAndPairingModal({
  hasMasterUserKey,
  onRefreshSnapshot,
  onClose,
  onNotify,
}: {
  hasMasterUserKey: boolean;
  onRefreshSnapshot?: () => Promise<void>;
  onClose: () => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}) {
  const [leftTab, setLeftTab] = useState<"generate" | "join">("generate");
  const [devices, setDevices] = useState<MyDeviceDto[]>([]);
  const [loading, setLoading] = useState(true);
  const [qr, setQr] = useState<PairingQrDto | null>(null);
  const [qrBusy, setQrBusy] = useState(false);
  const [remainingSecs, setRemainingSecs] = useState(0);
  const [revokingId, setRevokingId] = useState<string | null>(null);
  const [copiedPayload, setCopiedPayload] = useState(false);
  const [joinInput, setJoinInput] = useState("");
  const [joinPreview, setJoinPreview] =
    useState<PairingPayloadPreviewDto | null>(null);
  const [joinParseError, setJoinParseError] = useState<string | null>(null);
  const [joinParsing, setJoinParsing] = useState(false);
  const [joinBusy, setJoinBusy] = useState(false);
  const [joinError, setJoinError] = useState<string | null>(null);
  const [joinRemainingSecs, setJoinRemainingSecs] = useState(0);
  const parseSeqRef = useRef(0);
  const copiedTimerRef = useRef<number | null>(null);
  const qrActiveRef = useRef(false);
  qrActiveRef.current = qr !== null;
  const canClose = !qrBusy && !joinBusy && revokingId === null;
  useEscapeClose(true, onClose, canClose);

  useEffect(() => {
    return () => {
      if (copiedTimerRef.current !== null) {
        window.clearTimeout(copiedTimerRef.current);
      }
    };
  }, []);

  const loadDevices = async () => {
    if (!isTauriRuntime()) {
      setDevices([
        {
          device_id: "0000000000000000000000000000000a",
          device_name: "WORKSTATION-01",
          device_type: "desktop",
          is_current: true,
          is_online: true,
          is_revoked: false,
          connection_kind: "direct",
          address: "192.168.10.12:47682",
          issued_at: Date.now() - 86400_000,
          last_seen_at: Date.now(),
        },
      ]);
      setLoading(false);
      return;
    }
    setLoading(true);
    try {
      const list = await limesApi.listMyDevices();
      setDevices(list);
    } catch (err) {
      onNotify(`获取设备列表失败：${String(err)}`, "error");
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    void loadDevices();
    return () => {
      if (isTauriRuntime() && qrActiveRef.current) {
        void limesApi.cancelPairingQr().catch(() => {});
      }
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (!qr) return;
    const update = () => {
      const rem = Math.max(0, Math.ceil((qr.expires_at_ms - Date.now()) / 1000));
      setRemainingSecs(rem);
      return rem;
    };
    if (update() === 0) return;
    const timer = window.setInterval(() => {
      if (update() === 0) {
        window.clearInterval(timer);
      }
    }, 500);
    return () => window.clearInterval(timer);
  }, [qr]);

  useEffect(() => {
    const seq = ++parseSeqRef.current;
    const trimmed = joinInput.trim();
    setJoinError(null);
    if (!trimmed) {
      setJoinPreview(null);
      setJoinParseError(null);
      setJoinParsing(false);
      return;
    }
    if (!isTauriRuntime()) {
      setJoinPreview(null);
      setJoinParseError("解析配对码需要在桌面端运行时使用");
      setJoinParsing(false);
      return;
    }
    setJoinParsing(true);
    const timer = window.setTimeout(() => {
      void limesApi
        .parsePairingPayload(trimmed)
        .then((preview) => {
          if (seq !== parseSeqRef.current) return;
          setJoinPreview(preview);
          setJoinParseError(null);
        })
        .catch((err) => {
          if (seq !== parseSeqRef.current) return;
          setJoinPreview(null);
          setJoinParseError(String(err));
        })
        .finally(() => {
          if (seq !== parseSeqRef.current) return;
          setJoinParsing(false);
        });
    }, 160);
    return () => window.clearTimeout(timer);
  }, [joinInput]);

  useEffect(() => {
    if (!joinPreview) {
      setJoinRemainingSecs(0);
      return;
    }
    const update = () => {
      const rem = Math.max(
        0,
        Math.ceil((joinPreview.expires_at_ms - Date.now()) / 1000),
      );
      setJoinRemainingSecs(rem);
      return rem;
    };
    if (update() === 0) return;
    const timer = window.setInterval(() => {
      if (update() === 0) {
        window.clearInterval(timer);
      }
    }, 500);
    return () => window.clearInterval(timer);
  }, [joinPreview]);

  const joinBlockReason = joinPreview
    ? joinPreview.is_self_device
      ? {
          tone: "error" as const,
          text: "不能绑定本机生成的配对码，请在另一台电脑上粘贴。",
        }
      : joinPreview.is_same_account
        ? {
            tone: "warn" as const,
            text: "本机已属于该账号，无需重复绑定。",
          }
        : joinPreview.has_other_bound_devices
          ? {
              tone: "error" as const,
              text: "当前主设备名下已绑定其他设备，请先移除下属设备后再加入其他账号。",
            }
          : null
    : null;

  const handlePasteJoinPayload = async () => {
    if (joinBusy) return;
    try {
      if (!navigator.clipboard || !navigator.clipboard.readText) {
        onNotify("请点击输入框后按 Ctrl+V 粘贴配对码");
        return;
      }
      const text = await navigator.clipboard.readText();
      if (!text.trim()) {
        onNotify("剪贴板暂无内容，请先在主电脑复制配对码");
        return;
      }
      setJoinInput(text.trim());
    } catch {
      onNotify("无法直接读取剪贴板，请点击输入框后按 Ctrl+V 粘贴");
    }
  };

  const handleClearJoinInput = () => {
    if (joinBusy) return;
    parseSeqRef.current += 1;
    setJoinInput("");
    setJoinPreview(null);
    setJoinParseError(null);
    setJoinError(null);
    setJoinParsing(false);
  };

  const handleJoinWithPayload = async () => {
    const trimmed = joinInput.trim();
    if (
      !trimmed ||
      !joinPreview ||
      joinBlockReason ||
      joinBusy ||
      joinParsing
    ) {
      return;
    }
    if (!isTauriRuntime()) {
      onNotify("绑定已有账号需要在桌面端运行时使用");
      return;
    }
    setJoinBusy(true);
    setJoinError(null);
    try {
      const res = await limesApi.pairWithPayload(trimmed);
      parseSeqRef.current += 1;
      setJoinInput("");
      setJoinPreview(null);
      setJoinParseError(null);
      setJoinError(null);
      setQr(null);
      setCopiedPayload(false);
      onNotify(
        `已成功绑定账号「${res.display_name}」，正在自动同步聊天记录与资料`,
      );
      await onRefreshSnapshot?.();
      await loadDevices();
      setLeftTab("generate");
    } catch (err) {
      const msg = String(err);
      setJoinError(msg);
      onNotify(`加入已有账号失败：${msg}`, "error");
    } finally {
      setJoinBusy(false);
    }
  };

  const handleGenerateQr = async () => {
    if (!isTauriRuntime()) {
      onNotify("二维码配对需要在桌面端运行时生成");
      return;
    }
    setQrBusy(true);
    try {
      const res = await limesApi.createPairingQr();
      setQr(res);
      setCopiedPayload(false);
    } catch (err) {
      onNotify(`生成配对二维码失败：${String(err)}`, "error");
    } finally {
      setQrBusy(false);
    }
  };

  const handleCopyPayload = async () => {
    if (!qr) return;
    try {
      if (isTauriRuntime()) {
        await limesApi.copyPlainText(qr.payload_json);
      } else {
        await navigator.clipboard.writeText(qr.payload_json);
      }
      setCopiedPayload(true);
      onNotify("已复制配对码内容");
      if (copiedTimerRef.current !== null) {
        window.clearTimeout(copiedTimerRef.current);
      }
      copiedTimerRef.current = window.setTimeout(() => {
        copiedTimerRef.current = null;
        setCopiedPayload(false);
      }, 2000);
    } catch (err) {
      onNotify(`复制配对码失败：${String(err)}`, "error");
    }
  };

  const handleRevoke = async (dev: MyDeviceDto) => {
    if (!isTauriRuntime()) return;
    setRevokingId(dev.device_id);
    try {
      await limesApi.revokeDevice(dev.device_id);
      onNotify(`已移除设备「${dev.device_name}」授权并同步至局域网`);
      await loadDevices();
    } catch (err) {
      onNotify(`移除设备授权失败：${String(err)}`, "error");
    } finally {
      setRevokingId(null);
    }
  };

  return (
    <div
      className={modalOverlayClass}
      onClick={() => {
        if (canClose) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        className={`${modalCardClass} max-w-2xl`}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex h-13 shrink-0 items-center justify-between border-b border-[var(--lm-border)] px-5">
          <div className="flex items-center gap-2">
            <QrCode size={16} strokeWidth={1.75} className="text-[var(--lm-brand-text)]" />
            <h2 className="text-sm font-semibold text-[var(--lm-text-primary)]">
              我的设备与扫码配对
            </h2>
          </div>
          <button
            type="button"
            disabled={!canClose}
            onClick={onClose}
            className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] disabled:opacity-35"
            aria-label="关闭"
          >
            <X size={16} strokeWidth={1.75} />
          </button>
        </div>

        <div className="grid flex-1 grid-cols-1 gap-5 overflow-y-auto p-5 md:grid-cols-2">
          {/* Left: QR Pairing / Join Existing Account */}
          <div className="flex flex-col rounded-lg border border-[var(--lm-border)] bg-[var(--lm-canvas-subtle)] p-4">
            <div
              role="tablist"
              aria-label="设备配对方式"
              className="mb-3 grid grid-cols-2 gap-1 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] p-1"
            >
              <button
                type="button"
                role="tab"
                aria-selected={leftTab === "generate"}
                disabled={joinBusy}
                onClick={() => setLeftTab("generate")}
                className={`inline-flex h-7 items-center justify-center gap-1.5 whitespace-nowrap rounded-md px-2 text-xs font-medium transition disabled:opacity-50 ${
                  leftTab === "generate"
                    ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-text-primary)] shadow-xs"
                    : "text-[var(--lm-text-secondary)] hover:text-[var(--lm-text-primary)]"
                }`}
              >
                <QrCode size={13} strokeWidth={1.75} />
                生成配对码
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={leftTab === "join"}
                disabled={joinBusy}
                onClick={() => setLeftTab("join")}
                className={`inline-flex h-7 items-center justify-center gap-1.5 whitespace-nowrap rounded-md px-2 text-xs font-medium transition disabled:opacity-50 ${
                  leftTab === "join"
                    ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-text-primary)] shadow-xs"
                    : "text-[var(--lm-text-secondary)] hover:text-[var(--lm-text-primary)]"
                }`}
              >
                <Link2 size={13} strokeWidth={1.75} />
                加入已有账号
              </button>
            </div>

            {leftTab === "generate" ? (
              <>
                <div className="flex items-center justify-between gap-2">
                  <span className="text-xs font-semibold text-[var(--lm-text-primary)]">
                    一次性扫码配对（120 秒有效）
                  </span>
                  {qr && remainingSecs > 0 ? (
                    <span className="shrink-0 rounded bg-[var(--lm-brand-soft)] px-1.5 py-0.5 text-[11px] font-medium text-[var(--lm-brand-text)] tabular-nums">
                      剩余 {remainingSecs}s
                    </span>
                  ) : null}
                </div>
                <p className="mt-1 text-[11px] leading-relaxed text-[var(--lm-text-muted)]">
                  使用新设备扫描二维码或复制配对码，即可完成授权并自动同步聊天记录。
                </p>

                <div className="my-4 flex flex-1 flex-col items-center justify-center">
                  {!hasMasterUserKey ? (
                    <div className="rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-4 text-center text-xs text-[var(--lm-text-muted)]">
                      当前设备为已配对设备，仅当前主设备可生成新设备配对码。
                    </div>
                  ) : qr ? (
                    <div className="flex flex-col items-center">
                      <div className="relative overflow-hidden rounded-lg border border-[var(--lm-border)] bg-white p-2.5 shadow-xs">
                        <div
                          className={`h-56 w-56 ${remainingSecs === 0 ? "opacity-20 blur-[1px]" : ""}`}
                          dangerouslySetInnerHTML={{ __html: qr.qr_svg }}
                        />
                        {remainingSecs === 0 ? (
                          <div className="absolute inset-0 flex flex-col items-center justify-center bg-black/35 text-white">
                            <span className="text-xs font-medium">二维码已过期</span>
                            <button
                              type="button"
                              onClick={() => void handleGenerateQr()}
                              className="mt-2 rounded-md bg-[var(--lm-brand)] px-3 py-1 text-xs font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)]"
                            >
                              重新生成
                            </button>
                          </div>
                        ) : null}
                      </div>
                      <div className="mt-2.5 max-w-full [overflow-wrap:anywhere] text-center font-mono text-[10px] text-[var(--lm-text-muted)]">
                        直连：{qr.direct_addrs.slice(0, 2).join(" / ")}
                        {qr.bridge_addrs.length > 0
                          ? ` · 中继 ${qr.bridge_addrs.length} 个`
                          : ""}
                      </div>
                      <button
                        type="button"
                        disabled={remainingSecs === 0}
                        onClick={() => void handleCopyPayload()}
                        className={`${secondaryBtnClass} mt-2.5`}
                      >
                        {copiedPayload ? (
                          <>
                            <Check
                              size={13}
                              strokeWidth={2}
                              className="text-[#2EA121] dark:text-[#6CD368]"
                            />
                            已复制配对码
                          </>
                        ) : (
                          <>
                            <Copy size={13} strokeWidth={1.75} />
                            复制配对码
                          </>
                        )}
                      </button>
                    </div>
                  ) : (
                    <div className="flex h-56 w-56 flex-col items-center justify-center rounded-lg border border-dashed border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] text-center">
                      <QrCode
                        size={28}
                        strokeWidth={1.5}
                        className="mb-2 text-[var(--lm-text-muted)]"
                      />
                      <span className="px-3 text-[11px] text-[var(--lm-text-muted)]">
                        点击下方按钮生成一次性配对二维码
                      </span>
                    </div>
                  )}
                </div>

                {hasMasterUserKey ? (
                  <div className="flex items-center justify-end gap-2">
                    {qr ? (
                      <button
                        type="button"
                        onClick={() => {
                          setQr(null);
                          setCopiedPayload(false);
                          if (isTauriRuntime()) {
                            void limesApi.cancelPairingQr().catch(() => {});
                          }
                        }}
                        className={secondaryBtnClass}
                      >
                        作废二维码
                      </button>
                    ) : null}
                    <button
                      type="button"
                      disabled={qrBusy}
                      onClick={() => void handleGenerateQr()}
                      className={primaryBtnClass}
                    >
                      <RefreshCw size={13} strokeWidth={1.75} />
                      {qrBusy ? "生成中..." : qr ? "刷新二维码" : "生成配对二维码"}
                    </button>
                  </div>
                ) : null}
              </>
            ) : (
              <div className="flex flex-1 flex-col gap-3">
                <div>
                  <span className="text-xs font-semibold text-[var(--lm-text-primary)]">
                    粘贴配对码加入已有账号
                  </span>
                  <p className="mt-1 text-[11px] leading-relaxed text-[var(--lm-text-muted)]">
                    在主电脑点击「生成配对二维码 → 复制配对码」，粘贴到此处即可绑定同一账号。
                  </p>
                </div>

                {!hasMasterUserKey ? (
                  <div className="flex items-start gap-2 rounded-lg border border-[#F5D0A9] bg-[#FFF7EB] px-3 py-2 text-[11px] leading-relaxed text-[#9A4D00] dark:border-[#6B4A23] dark:bg-[#3A2B18] dark:text-[#FFBE73]">
                    <AlertTriangle
                      size={13}
                      strokeWidth={1.75}
                      className="mt-0.5 shrink-0"
                    />
                    <span>
                      本机已是副设备，无需重复加入；如需换绑可继续粘贴新主设备的配对码。
                    </span>
                  </div>
                ) : null}

                <div className="space-y-1.5">
                  <div className="flex items-center justify-between gap-2">
                    <label
                      htmlFor="join-pairing-payload-input"
                      className="text-[11px] font-medium text-[var(--lm-text-secondary)]"
                    >
                      配对码内容
                    </label>
                    <div className="flex items-center gap-1">
                      <button
                        type="button"
                        disabled={joinBusy}
                        onClick={() => void handlePasteJoinPayload()}
                        className="inline-flex h-6 items-center gap-1 rounded px-2 text-[11px] font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] disabled:opacity-45"
                      >
                        <ClipboardPaste size={12} strokeWidth={1.75} />
                        粘贴
                      </button>
                      <button
                        type="button"
                        disabled={joinBusy || !joinInput}
                        onClick={handleClearJoinInput}
                        className="inline-flex h-6 items-center gap-1 rounded px-2 text-[11px] font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] disabled:opacity-45"
                      >
                        <X size={12} strokeWidth={1.75} />
                        清空
                      </button>
                    </div>
                  </div>
                  <textarea
                    id="join-pairing-payload-input"
                    rows={3}
                    disabled={joinBusy}
                    value={joinInput}
                    onChange={(e) => setJoinInput(e.target.value)}
                    placeholder='请粘贴主电脑「复制配对码」生成的 JSON 内容（如 {"v":1,...}）'
                    className="w-full resize-none rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-2.5 py-2 font-mono text-[11px] leading-relaxed text-[var(--lm-text-primary)] placeholder:font-sans placeholder:text-[var(--lm-text-muted)] focus:border-[var(--lm-brand)] focus:outline-none disabled:opacity-60"
                  />
                </div>

                {joinParsing ? (
                  <div className="rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-3 py-2 text-[11px] text-[var(--lm-text-muted)]">
                    正在解析配对码...
                  </div>
                ) : joinParseError ? (
                  <div className="flex items-start gap-2 rounded-lg border border-[#F9C6C4] bg-[#FEECEB] px-3 py-2 text-[11px] leading-relaxed text-[#D83931] dark:border-[#5C2B2C] dark:bg-[#422325] dark:text-[#FF827D]">
                    <ShieldAlert
                      size={13}
                      strokeWidth={1.75}
                      className="mt-0.5 shrink-0"
                    />
                    <span className="[overflow-wrap:anywhere]">{joinParseError}</span>
                  </div>
                ) : joinPreview ? (
                  <div className="space-y-2 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-3 text-[11px]">
                    <div className="flex items-center justify-between gap-2">
                      <span className="shrink-0 text-[var(--lm-text-muted)]">
                        主账号 ID
                      </span>
                      <span className="font-mono font-medium text-[var(--lm-text-primary)]">
                        {joinPreview.user_id.slice(0, 12)}
                      </span>
                    </div>
                    <div className="flex items-start justify-between gap-2">
                      <span className="shrink-0 text-[var(--lm-text-muted)]">
                        {joinPreview.direct_addrs.length > 0
                          ? "直连地址"
                          : "中继地址"}
                      </span>
                      <span className="min-w-0 text-right font-mono text-[10.5px] text-[var(--lm-text-primary)] [overflow-wrap:anywhere]">
                        {joinPreview.direct_addrs.length > 0
                          ? joinPreview.direct_addrs.slice(0, 2).join(" / ")
                          : joinPreview.bridge_addrs.slice(0, 2).join(" / ")}
                        {joinPreview.direct_addrs.length > 0 &&
                        joinPreview.bridge_addrs.length > 0
                          ? ` · 中继 ${joinPreview.bridge_addrs.length} 个`
                          : ""}
                      </span>
                    </div>
                    <div className="flex items-center justify-between gap-2 border-t border-[var(--lm-border-subtle)] pt-2">
                      <span className="shrink-0 text-[var(--lm-text-muted)]">
                        有效期
                      </span>
                      {joinPreview.is_expired || joinRemainingSecs === 0 ? (
                        <span className="text-right text-[#9A4D00] dark:text-[#FFBE73]">
                          客户端时间提示已过期，但仍可尝试
                        </span>
                      ) : (
                        <span className="rounded bg-[var(--lm-brand-soft)] px-1.5 py-0.5 font-medium text-[var(--lm-brand-text)] tabular-nums">
                          剩余 {joinRemainingSecs}s
                        </span>
                      )}
                    </div>
                  </div>
                ) : null}

                {joinBlockReason ? (
                  <div
                    className={`flex items-start gap-2 rounded-lg border px-3 py-2 text-[11px] leading-relaxed ${
                      joinBlockReason.tone === "warn"
                        ? "border-[#F5D0A9] bg-[#FFF7EB] text-[#9A4D00] dark:border-[#6B4A23] dark:bg-[#3A2B18] dark:text-[#FFBE73]"
                        : "border-[#F9C6C4] bg-[#FEECEB] text-[#D83931] dark:border-[#5C2B2C] dark:bg-[#422325] dark:text-[#FF827D]"
                    }`}
                  >
                    {joinBlockReason.tone === "warn" ? (
                      <AlertTriangle
                        size={13}
                        strokeWidth={1.75}
                        className="mt-0.5 shrink-0"
                      />
                    ) : (
                      <ShieldAlert
                        size={13}
                        strokeWidth={1.75}
                        className="mt-0.5 shrink-0"
                      />
                    )}
                    <span>{joinBlockReason.text}</span>
                  </div>
                ) : joinPreview && !joinParseError ? (
                  <p className="text-[11px] leading-relaxed text-[var(--lm-text-secondary)]">
                    绑定后本机将作为副设备归属该账号，不保存主密钥，并自动同步主电脑的聊天记录与资料。
                  </p>
                ) : null}

                {joinError ? (
                  <div className="flex items-start gap-2 rounded-lg border border-[#F9C6C4] bg-[#FEECEB] px-3 py-2 text-[11px] leading-relaxed text-[#D83931] dark:border-[#5C2B2C] dark:bg-[#422325] dark:text-[#FF827D]">
                    <ShieldAlert
                      size={13}
                      strokeWidth={1.75}
                      className="mt-0.5 shrink-0"
                    />
                    <span className="[overflow-wrap:anywhere]">{joinError}</span>
                  </div>
                ) : null}

                <div className="mt-auto pt-1">
                  <button
                    type="button"
                    disabled={
                      joinBusy ||
                      joinParsing ||
                      !joinPreview ||
                      joinBlockReason !== null
                    }
                    onClick={() => void handleJoinWithPayload()}
                    className={`${primaryBtnClass} w-full`}
                  >
                    {joinBusy ? (
                      <>
                        <RefreshCw
                          size={13}
                          strokeWidth={1.75}
                          className="animate-spin"
                        />
                        正在连接主设备（最多 10 秒）...
                      </>
                    ) : (
                      <>
                        <Link2 size={13} strokeWidth={1.75} />
                        确认绑定此账号
                      </>
                    )}
                  </button>
                </div>
              </div>
            )}
          </div>

          {/* Right: Bound Devices List */}
          <div className="flex flex-col">
            <div className="mb-2 flex items-center justify-between">
              <span className="text-xs font-semibold text-[var(--lm-text-primary)]">
                本账号已绑定设备 ({devices.length})
              </span>
              <button
                type="button"
                onClick={() => void loadDevices()}
                className="inline-flex h-6 items-center gap-1 rounded px-2 text-[11px] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
              >
                <RefreshCw size={11} strokeWidth={1.75} />
                刷新
              </button>
            </div>

            <div className="flex-1 space-y-2 overflow-y-auto pr-0.5">
              {loading ? (
                <div className="py-10 text-center text-xs text-[var(--lm-text-muted)]">
                  正在加载设备列表...
                </div>
              ) : devices.length === 0 ? (
                <div className="py-10 text-center text-xs text-[var(--lm-text-muted)]">
                  暂无已绑定设备记录
                </div>
              ) : (
                devices.map((dev) => (
                  <div
                    key={dev.device_id}
                    className="rounded-lg border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] p-3"
                  >
                    <div className="flex items-start justify-between gap-2">
                      <div className="flex min-w-0 items-start gap-2.5">
                        <span className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-md bg-[var(--lm-surface)] text-[var(--lm-text-secondary)]">
                          {dev.device_type === "android" ? (
                            <Smartphone size={16} strokeWidth={1.75} />
                          ) : (
                            <Laptop size={16} strokeWidth={1.75} />
                          )}
                        </span>
                        <div className="min-w-0">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <span className="truncate text-xs font-medium text-[var(--lm-text-primary)]">
                              {dev.device_name}
                            </span>
                            {dev.is_current ? (
                              <span className="rounded bg-[var(--lm-brand-soft)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--lm-brand-text)]">
                                本机
                              </span>
                            ) : null}
                            {dev.is_revoked ? (
                              <span className="rounded bg-[#FEECEB] px-1.5 py-0.5 text-[10px] font-medium text-[#D83931] dark:bg-[#422325] dark:text-[#FF827D]">
                                已移除
                              </span>
                            ) : dev.is_online ? (
                              <span className="rounded bg-[#E8F8E7] px-1.5 py-0.5 text-[10px] font-medium text-[#1D7F14] dark:bg-[#1D3521] dark:text-[#6CD368]">
                                在线
                              </span>
                            ) : (
                              <span className="rounded bg-[var(--lm-surface)] px-1.5 py-0.5 text-[10px] text-[var(--lm-text-muted)]">
                                离线
                              </span>
                            )}
                          </div>
                          <div className="mt-0.5 font-mono text-[10px] text-[var(--lm-text-muted)]">
                            ID: {dev.device_id.slice(0, 12)} · 最近活跃{" "}
                            {formatShortTime(dev.last_seen_at)}
                          </div>
                        </div>
                      </div>

                      {!dev.is_current && !dev.is_revoked && hasMasterUserKey ? (
                        <button
                          type="button"
                          disabled={revokingId === dev.device_id}
                          onClick={() => void handleRevoke(dev)}
                          className="inline-flex h-7 shrink-0 items-center gap-1 rounded-md border border-[#F9C6C4] px-2 text-[11px] font-medium text-[#D83931] hover:bg-[#FEECEB] disabled:opacity-45 dark:border-[#5C2B2C] dark:text-[#FF827D] dark:hover:bg-[#422325]"
                        >
                          <ShieldAlert size={12} strokeWidth={1.75} />
                          {revokingId === dev.device_id ? "移除中" : "移除授权"}
                        </button>
                      ) : null}
                    </div>
                  </div>
                ))
              )}
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// 2. App Lock Management Modal (Password + 24-Char Recovery Code + Auto-Lock)
// ---------------------------------------------------------------------------

export function AppLockManageModal({
  appLock,
  settings,
  onUpdateSettings,
  onRefreshSnapshot,
  onClose,
  onNotify,
}: {
  appLock: AppLockStatusDto;
  settings: AppSettingsDto;
  onUpdateSettings: (patch: UpdateAppSettingsPatch) => Promise<boolean>;
  onRefreshSnapshot: () => Promise<void>;
  onClose: () => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}) {
  const [subMode, setSubMode] = useState<"setup" | "change" | "disable" | "recovery">(
    appLock.enabled ? "change" : "setup",
  );
  const [currentPw, setCurrentPw] = useState("");
  const [newPw, setNewPw] = useState("");
  const [confirmPw, setConfirmPw] = useState("");
  const [recoveryInput, setRecoveryInput] = useState("");
  const [generatedCode, setGeneratedCode] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const copiedTimerRef = useRef<number | null>(null);
  const canDismiss = !busy && !generatedCode;
  useEscapeClose(true, onClose, canDismiss);

  useEffect(() => {
    return () => {
      if (copiedTimerRef.current !== null) {
        window.clearTimeout(copiedTimerRef.current);
      }
    };
  }, []);

  const handleSetup = async () => {
    const trimmedNew = newPw.trim();
    const trimmedConfirm = confirmPw.trim();
    if (trimmedNew.length < 4) {
      setError("访问密码至少需要 4 位字符");
      return;
    }
    if (trimmedNew !== trimmedConfirm) {
      setError("两次输入的密码不一致");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const code = await limesApi.setupAppLock(trimmedNew);
      setGeneratedCode(code);
      setSubMode("change");
      setNewPw("");
      setConfirmPw("");
      await onRefreshSnapshot();
      onNotify("已开启客户端访问密码保护，请务必保存 24 位恢复码");
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleChange = async () => {
    if (!currentPw) {
      setError("请输入当前密码");
      return;
    }
    const trimmedNew = newPw.trim();
    const trimmedConfirm = confirmPw.trim();
    if (trimmedNew.length < 4) {
      setError("新密码至少需要 4 位字符");
      return;
    }
    if (trimmedNew !== trimmedConfirm) {
      setError("两次输入的新密码不一致");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const code = await limesApi.changeAppLockPassword(currentPw, trimmedNew);
      setGeneratedCode(code);
      setCurrentPw("");
      setNewPw("");
      setConfirmPw("");
      await onRefreshSnapshot();
      onNotify("访问密码已修改，并已生成新的一次性 24 位恢复码");
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleDisable = async () => {
    if (!currentPw) {
      setError("请输入当前密码以确认关闭锁屏");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const ok = await limesApi.disableAppLock(currentPw);
      if (!ok) {
        setError("当前密码不正确");
        return;
      }
      setCurrentPw("");
      await onRefreshSnapshot();
      onNotify("已关闭客户端访问密码锁屏");
      onClose();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleRecoveryReset = async () => {
    const cleanCode = recoveryInput.trim();
    if (!cleanCode) {
      setError("请输入 24 位恢复码");
      return;
    }
    if (newPw.length > 0 && newPw.trim().length === 0) {
      setError("新密码不能全部为空格");
      return;
    }
    const trimmedNew = newPw.trim();
    if (trimmedNew && trimmedNew.length < 4) {
      setError("新密码至少需要 4 位字符");
      return;
    }
    if (trimmedNew && trimmedNew !== confirmPw.trim()) {
      setError("两次输入的新密码不一致");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const res = await limesApi.resetAppLockWithRecoveryCode(
        cleanCode,
        trimmedNew || null,
      );
      if (!res.valid) {
        setError("恢复码无效，请核对后重试");
        return;
      }
      await onRefreshSnapshot();
      if (res.new_recovery_code) {
        setGeneratedCode(res.new_recovery_code);
        setSubMode("change");
        setRecoveryInput("");
        setNewPw("");
        setConfirmPw("");
        onNotify("已通过恢复码重置密码并生成新恢复码");
      } else {
        onNotify("已通过恢复码关闭访问密码锁屏");
        onClose();
      }
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleCopyCode = async () => {
    if (!generatedCode) return;
    try {
      if (isTauriRuntime()) {
        await limesApi.copyPlainText(generatedCode);
      } else {
        await navigator.clipboard.writeText(generatedCode);
      }
      setCopied(true);
      onNotify("已复制 24 位恢复码");
      if (copiedTimerRef.current !== null) {
        window.clearTimeout(copiedTimerRef.current);
      }
      copiedTimerRef.current = window.setTimeout(() => {
        copiedTimerRef.current = null;
        setCopied(false);
      }, 2000);
    } catch (err) {
      onNotify(`复制恢复码失败：${String(err)}`, "error");
    }
  };

  return (
    <div
      className={modalOverlayClass}
      onClick={() => {
        if (canDismiss) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        className={`${modalCardClass} max-w-lg`}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex h-13 shrink-0 items-center justify-between border-b border-[var(--lm-border)] px-5">
          <div className="flex items-center gap-2">
            <Lock size={16} strokeWidth={1.75} className="text-[var(--lm-brand-text)]" />
            <h2 className="text-sm font-semibold text-[var(--lm-text-primary)]">
              应用安全锁屏与恢复码
            </h2>
          </div>
          <button
            type="button"
            disabled={!canDismiss}
            onClick={onClose}
            className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] disabled:opacity-35"
            aria-label="关闭"
          >
            <X size={16} strokeWidth={1.75} />
          </button>
        </div>

        <div className="space-y-4 overflow-y-auto p-5">
          {/* Recovery Code Display Banner */}
          {generatedCode ? (
            <div className="space-y-3 rounded-lg border border-[#F5D0A9] bg-[#FFF7EB] p-4 text-xs text-[#9A4D00] dark:border-[#6B4A23] dark:bg-[#3A2B18] dark:text-[#FFBE73]">
              <div className="flex items-center gap-1.5 font-semibold">
                <KeyRound size={14} strokeWidth={1.75} />
                一次性 24 位恢复码（仅展示这一次，请立即保存）
              </div>
              <p className="leading-relaxed opacity-90">
                请妥善保存此恢复码；忘记密码时可使用它重置锁屏，不会影响现有聊天记录。
              </p>
              <div className="flex items-center justify-between gap-2 rounded-md bg-white/85 px-3 py-2 font-mono text-[12px] font-semibold tracking-wider text-[#1F2329] select-all dark:bg-black/30 dark:text-[#F3F4F6]">
                <span className="break-all">{generatedCode}</span>
                <button
                  type="button"
                  onClick={() => void handleCopyCode()}
                  className="inline-flex h-7 shrink-0 items-center gap-1 rounded border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-2 text-[11px] font-medium text-[var(--lm-text-primary)] hover:bg-[var(--lm-hover)]"
                >
                  {copied ? (
                    <>
                      <Check size={12} strokeWidth={2} className="text-[#2EA121] dark:text-[#6CD368]" />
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
              <div className="flex justify-end">
                <button
                  type="button"
                  onClick={() => setGeneratedCode(null)}
                  className={primaryBtnClass}
                >
                  我已妥善保存
                </button>
              </div>
            </div>
          ) : null}

          {/* Lock Policy Controls */}
          <div className="space-y-3 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-canvas-subtle)] p-3.5 text-xs">
            <div className="flex items-center justify-between gap-3">
              <div>
                <div className="font-medium text-[var(--lm-text-primary)]">
                  无操作自动锁屏
                </div>
                <div className="mt-0.5 text-[11px] text-[var(--lm-text-muted)]">
                  长时间无操作后自动锁定界面，后台收发照常运行
                </div>
              </div>
              <select
                value={settings.auto_lock_minutes}
                onChange={(e) =>
                  void onUpdateSettings({
                    auto_lock_minutes: Number(e.target.value),
                  })
                }
                className="h-8 min-w-24 shrink-0 whitespace-nowrap rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-2 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
              >
                <option value={0}>关闭</option>
                <option value={5}>5 分钟</option>
                <option value={10}>10 分钟</option>
                <option value={15}>15 分钟</option>
                <option value={30}>30 分钟</option>
                <option value={60}>60 分钟</option>
              </select>
            </div>

            <div className="flex items-center justify-between gap-3 border-t border-[var(--lm-border-subtle)] pt-3">
              <div>
                <div className="font-medium text-[var(--lm-text-primary)]">
                  启动软件时要求输入密码
                </div>
                <div className="mt-0.5 text-[11px] text-[var(--lm-text-muted)]">
                  开启后每次启动 Rete 将先展示锁屏界面
                </div>
              </div>
              <input
                type="checkbox"
                checked={settings.lock_on_startup}
                onChange={(e) =>
                  void onUpdateSettings({ lock_on_startup: e.target.checked })
                }
                className="h-4 w-4 accent-[var(--lm-brand)]"
              />
            </div>

            {appLock.enabled ? (
              <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--lm-border-subtle)] pt-3">
                <span className="text-[11px] text-[var(--lm-text-secondary)]">
                  快捷键 <kbd className="rounded bg-[var(--lm-surface)] px-1 font-mono">{settings.shortcut_quick_lock}</kbd> 或托盘右键均可一键锁屏
                </span>
                <button
                  type="button"
                  onClick={() => {
                    onClose();
                    void limesApi.lockApp().catch((e) => onNotify(String(e), "error"));
                  }}
                  className={secondaryBtnClass}
                >
                  <Lock size={12} strokeWidth={1.75} />
                  立即锁屏
                </button>
              </div>
            ) : null}
          </div>

          {/* Password Action Tabs */}
          {appLock.enabled ? (
            <div className="flex gap-1 border-b border-[var(--lm-border-subtle)] pb-2 text-xs">
              {(
                [
                  { id: "change", label: "修改密码" },
                  { id: "disable", label: "关闭锁屏" },
                  { id: "recovery", label: "恢复码重置" },
                ] as const
              ).map((t) => (
                <button
                  key={t.id}
                  type="button"
                  onClick={() => {
                    setSubMode(t.id);
                    setError(null);
                  }}
                  className={`rounded-md px-2.5 py-1 text-xs font-medium transition ${
                    subMode === t.id
                      ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                      : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-surface)]"
                  }`}
                >
                  {t.label}
                </button>
              ))}
            </div>
          ) : null}

          {!appLock.enabled ? (
            <div className="space-y-3">
              <label className="block">
                <span className="mb-1 block text-xs text-[var(--lm-text-secondary)]">
                  设置访问密码（至少 4 位）
                </span>
                <input
                  type="password"
                  value={newPw}
                  onChange={(e) => setNewPw(e.target.value)}
                  placeholder="输入访问密码"
                  className={inputClass}
                />
              </label>
              <label className="block">
                <span className="mb-1 block text-xs text-[var(--lm-text-secondary)]">
                  确认密码
                </span>
                <input
                  type="password"
                  value={confirmPw}
                  onChange={(e) => setConfirmPw(e.target.value)}
                  placeholder="再次输入访问密码"
                  className={inputClass}
                />
              </label>
              {error ? <p className="text-xs text-[#D83931] dark:text-[#FF827D]">{error}</p> : null}
              <div className="flex justify-end gap-2 pt-1">
                <button type="button" onClick={onClose} className={secondaryBtnClass}>
                  取消
                </button>
                <button
                  type="button"
                  disabled={busy || !newPw}
                  onClick={() => void handleSetup()}
                  className={primaryBtnClass}
                >
                  {busy ? "正在保存..." : "开启访问密码并生成恢复码"}
                </button>
              </div>
            </div>
          ) : subMode === "change" ? (
            <div className="space-y-3">
              <label className="block">
                <span className="mb-1 block text-xs text-[var(--lm-text-secondary)]">
                  当前密码
                </span>
                <input
                  type="password"
                  value={currentPw}
                  onChange={(e) => setCurrentPw(e.target.value)}
                  className={inputClass}
                />
              </label>
              <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                <label className="block">
                  <span className="mb-1 block text-xs text-[var(--lm-text-secondary)]">
                    新密码
                  </span>
                  <input
                    type="password"
                    value={newPw}
                    onChange={(e) => setNewPw(e.target.value)}
                    className={inputClass}
                  />
                </label>
                <label className="block">
                  <span className="mb-1 block text-xs text-[var(--lm-text-secondary)]">
                    确认新密码
                  </span>
                  <input
                    type="password"
                    value={confirmPw}
                    onChange={(e) => setConfirmPw(e.target.value)}
                    className={inputClass}
                  />
                </label>
              </div>
              {error ? <p className="text-xs text-[#D83931] dark:text-[#FF827D]">{error}</p> : null}
              <div className="flex justify-end gap-2 pt-1">
                <button type="button" onClick={onClose} className={secondaryBtnClass}>
                  关闭
                </button>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handleChange()}
                  className={primaryBtnClass}
                >
                  {busy ? "更新中..." : "修改密码并更新恢复码"}
                </button>
              </div>
            </div>
          ) : subMode === "disable" ? (
            <div className="space-y-3">
              <label className="block">
                <span className="mb-1 block text-xs text-[var(--lm-text-secondary)]">
                  验证当前密码以关闭锁屏保护
                </span>
                <input
                  type="password"
                  value={currentPw}
                  onChange={(e) => setCurrentPw(e.target.value)}
                  className={inputClass}
                />
              </label>
              {error ? <p className="text-xs text-[#D83931] dark:text-[#FF827D]">{error}</p> : null}
              <div className="flex justify-end gap-2 pt-1">
                <button type="button" onClick={onClose} className={secondaryBtnClass}>
                  取消
                </button>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handleDisable()}
                  className="inline-flex h-8 items-center justify-center rounded-md bg-[#D83931] px-3.5 text-xs font-medium text-white hover:bg-[#B92D26] disabled:opacity-45"
                >
                  {busy ? "验证中..." : "确认关闭锁屏"}
                </button>
              </div>
            </div>
          ) : (
            <div className="space-y-3">
              <label className="block">
                <span className="mb-1 block text-xs text-[var(--lm-text-secondary)]">
                  输入 24 位一次性恢复码
                </span>
                <input
                  value={recoveryInput}
                  onChange={(e) => setRecoveryInput(e.target.value)}
                  placeholder="XXXX-XXXX-XXXX-XXXX-XXXX-XXXX"
                  className={`${inputClass} font-mono`}
                />
              </label>
              <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                <label className="block">
                  <span className="mb-1 block text-xs text-[var(--lm-text-secondary)]">
                    新密码（留空则直接关闭）
                  </span>
                  <input
                    type="password"
                    value={newPw}
                    onChange={(e) => setNewPw(e.target.value)}
                    className={inputClass}
                  />
                </label>
                <label className="block">
                  <span className="mb-1 block text-xs text-[var(--lm-text-secondary)]">
                    确认新密码
                  </span>
                  <input
                    type="password"
                    value={confirmPw}
                    onChange={(e) => setConfirmPw(e.target.value)}
                    className={inputClass}
                  />
                </label>
              </div>
              {error ? <p className="text-xs text-[#D83931] dark:text-[#FF827D]">{error}</p> : null}
              <div className="flex justify-end gap-2 pt-1">
                <button type="button" onClick={onClose} className={secondaryBtnClass}>
                  取消
                </button>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handleRecoveryReset()}
                  className={primaryBtnClass}
                >
                  {busy ? "重置中..." : "使用恢复码重置"}
                </button>
              </div>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// 3. Storage Analytics, Cleanup, Encrypted Backup & Readable Export Modal
// ---------------------------------------------------------------------------

export function StorageAndBackupModal({
  conversations,
  onRefreshSnapshot,
  onClose,
  onNotify,
}: {
  conversations: ConversationDto[];
  onRefreshSnapshot: () => Promise<void>;
  onClose: () => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}) {
  const [tab, setTab] = useState<"stats" | "backup" | "export">("stats");
  const [stats, setStats] = useState<StorageStatsDto | null>(null);
  const [loadingStats, setLoadingStats] = useState(true);
  const [clearCas, setClearCas] = useState(true);
  const [clearLogs, setClearLogs] = useState(true);
  const [vacuumDb, setVacuumDb] = useState(false);
  const [busy, setBusy] = useState(false);

  // Backup state
  const [includeIdentity, setIncludeIdentity] = useState(false);
  const [backupPass, setBackupPass] = useState("");
  const [importPass, setImportPass] = useState("");
  const [restoreResult, setRestoreResult] = useState<DataDirMigrationDto | null>(null);

  // Readable export state
  const [exportConvId, setExportConvId] = useState(
    conversations[0]?.conv_id ?? "",
  );
  const [exportFormat, setExportFormat] = useState<"markdown" | "txt">("markdown");
  const [backupPassConfirm, setBackupPassConfirm] = useState("");
  useEscapeClose(true, onClose, !busy);

  const loadStats = async () => {
    if (!isTauriRuntime()) {
      setStats({
        data_dir: "D:\\LimesData",
        recv_dir: "D:\\LimesData\\RecvFiles",
        db_bytes: 2_450_000,
        cas_bytes: 18_200_000,
        cas_pinned_bytes: 4_100_000,
        cas_unpinned_bytes: 14_100_000,
        logs_bytes: 320_000,
        recv_files_bytes: 152_000_000,
        total_bytes: 172_970_000,
        data_disk_free_bytes: 180_000_000_000,
        recv_disk_free_bytes: 180_000_000_000,
      });
      setLoadingStats(false);
      return;
    }
    setLoadingStats(true);
    try {
      const s = await limesApi.getStorageStats();
      setStats(s);
    } catch (err) {
      onNotify(`读取存储空间统计失败：${String(err)}`, "error");
    } finally {
      setLoadingStats(false);
    }
  };

  useEffect(() => {
    void loadStats();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const handleCleanup = async () => {
    if (!isTauriRuntime()) return;
    setBusy(true);
    try {
      const rep = await limesApi.cleanupStorage(clearCas, clearLogs, vacuumDb);
      const freed = rep.cas_freed_bytes + rep.logs_freed_bytes;
      onNotify(
        `清理完成：释放 ${formatBytes(freed)}（缓存 ${rep.cas_removed_objects} 项，日志 ${rep.logs_removed_files} 份${rep.vacuumed ? "，已整理存储空间" : ""}）`,
      );
      await loadStats();
    } catch (err) {
      onNotify(`清理失败：${String(err)}`, "error");
    } finally {
      setBusy(false);
    }
  };

  const handleExportBackup = async () => {
    if (busy) return;
    if (!isTauriRuntime()) {
      onNotify("备份导出需在桌面客户端中运行");
      return;
    }
    const trimmedPass = backupPass.trim();
    if (includeIdentity && !trimmedPass) {
      onNotify("包含账号凭证时必须设置加密口令", "error");
      return;
    }
    if (trimmedPass && trimmedPass.length < 4) {
      onNotify("备份加密口令至少需要 4 位字符", "error");
      return;
    }
    if (trimmedPass && trimmedPass !== backupPassConfirm.trim()) {
      onNotify("两次输入的加密口令不一致", "error");
      return;
    }
    setBusy(true);
    try {
      const day = new Date().toISOString().slice(0, 10);
      const outPath = await limesApi.pickSaveWithFilter(
        `limes-backup-${day}.limes-backup`,
        "导出聊天记录备份包",
        "Rete 备份包",
        ["limes-backup"],
      );
      if (!outPath) return;
      const rep = await limesApi.exportEncryptedBackup(
        outPath,
        includeIdentity,
        trimmedPass || null,
      );
      onNotify(
        `备份导出成功（${formatBytes(rep.total_backup_bytes)}，含 ${rep.cas_file_count} 项媒体${rep.encrypted ? "，已加密" : ""}）`,
      );
    } catch (err) {
      onNotify(`导出备份失败：${String(err)}`, "error");
    } finally {
      setBusy(false);
    }
  };

  const handleImportMerge = async () => {
    if (busy) return;
    if (!isTauriRuntime()) {
      onNotify("备份恢复需在桌面客户端中运行");
      return;
    }
    setBusy(true);
    try {
      const path = await limesApi.pickBackupFile();
      if (!path) return;
      const rep = await limesApi.importBackupMerge(path, importPass.trim() || null);
      await onRefreshSnapshot();
      await loadStats();
      onNotify(
        `合并完成：新增 ${rep.merged_messages} 条消息、${rep.merged_conversations} 个会话、${rep.merged_cas_objects} 项媒体，已更新搜索索引`,
      );
    } catch (err) {
      onNotify(`合并恢复失败：${String(err)}`, "error");
    } finally {
      setBusy(false);
    }
  };

  const handleFullRestore = async () => {
    if (busy) return;
    if (!isTauriRuntime()) {
      onNotify("完整恢复需在桌面客户端中运行");
      return;
    }
    setBusy(true);
    try {
      const backupPath = await limesApi.pickBackupFile();
      if (!backupPath) return;
      const targetDir = await limesApi.pickDirectory("选择换机完整恢复的目标数据目录");
      if (!targetDir) return;
      const rep = await limesApi.restoreBackupFull(
        backupPath,
        targetDir,
        importPass.trim() || null,
      );
      setRestoreResult(rep);
      onNotify("完整恢复已写入目标目录并更新配置，重启应用后生效");
    } catch (err) {
      onNotify(`完整恢复失败：${String(err)}`, "error");
    } finally {
      setBusy(false);
    }
  };

  const handleExportReadable = async () => {
    if (busy || !exportConvId) return;
    if (!isTauriRuntime()) {
      onNotify("会话导出需在桌面客户端中运行");
      return;
    }
    setBusy(true);
    try {
      const conv = conversations.find((c) => c.conv_id === exportConvId);
      const ext = exportFormat === "markdown" ? "md" : "txt";
      const safeTitle = (conv?.title || "chat").replace(/[\\/:*?"<>|]/g, "_");
      const outPath = await limesApi.pickSaveWithFilter(
        `${safeTitle}-记录归档.${ext}`,
        "导出会话聊天记录",
        exportFormat === "markdown" ? "Markdown 文档" : "纯文本文件",
        [ext],
      );
      if (!outPath) return;
      const count = await limesApi.exportConversationReadable(
        exportConvId,
        exportFormat,
        outPath,
      );
      onNotify(`已导出 ${count} 条记录至 ${outPath}`);
    } catch (err) {
      onNotify(`导出失败：${String(err)}`, "error");
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      className={modalOverlayClass}
      onClick={() => {
        if (!busy) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        className={`${modalCardClass} max-w-xl`}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex h-13 shrink-0 items-center justify-between border-b border-[var(--lm-border)] px-5">
          <div className="flex items-center gap-2">
            <HardDrive size={16} strokeWidth={1.75} className="text-[var(--lm-brand-text)]" />
            <h2 className="text-sm font-semibold text-[var(--lm-text-primary)]">
              存储空间与记录备份
            </h2>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
            aria-label="关闭"
          >
            <X size={16} strokeWidth={1.75} />
          </button>
        </div>

        <div className="flex shrink-0 flex-wrap gap-1 border-b border-[var(--lm-border-subtle)] px-5 pt-2 text-xs">
          {(
            [
              { id: "stats", label: "空间统计与清理" },
              { id: "backup", label: "加密备份与恢复" },
              { id: "export", label: "会话导出" },
            ] as const
          ).map((t) => (
            <button
              key={t.id}
              type="button"
              onClick={() => setTab(t.id)}
              className={`border-b-2 px-3 pb-2 font-medium transition ${
                tab === t.id
                  ? "border-[var(--lm-brand)] text-[var(--lm-brand-text)]"
                  : "border-transparent text-[var(--lm-text-secondary)] hover:text-[var(--lm-text-primary)]"
              }`}
            >
              {t.label}
            </button>
          ))}
        </div>

        <div className="flex-1 overflow-y-auto p-5">
          {tab === "stats" ? (
            loadingStats || !stats ? (
              <div className="py-10 text-center text-xs text-[var(--lm-text-muted)]">
                正在统计本地目录占用...
              </div>
            ) : (
              <div className="space-y-4">
                <div className="grid grid-cols-2 gap-2.5 text-xs">
                  <div className="rounded-lg border border-[var(--lm-border)] bg-[var(--lm-canvas-subtle)] p-3">
                    <div className="text-[11px] text-[var(--lm-text-muted)]">
                      聊天记录与索引
                    </div>
                    <div className="mt-1 text-sm font-semibold text-[var(--lm-text-primary)] tabular-nums">
                      {formatBytes(stats.db_bytes)}
                    </div>
                  </div>
                  <div className="rounded-lg border border-[var(--lm-border)] bg-[var(--lm-canvas-subtle)] p-3">
                    <div className="text-[11px] text-[var(--lm-text-muted)]">
                      图片与媒体缓存
                    </div>
                    <div className="mt-1 text-sm font-semibold text-[var(--lm-text-primary)] tabular-nums">
                      {formatBytes(stats.cas_bytes)}
                    </div>
                    <div className="mt-0.5 text-[10px] text-[var(--lm-text-muted)] tabular-nums">
                      可清理 {formatBytes(stats.cas_unpinned_bytes)} · 收藏保护{" "}
                      {formatBytes(stats.cas_pinned_bytes)}
                    </div>
                  </div>
                  <div className="rounded-lg border border-[var(--lm-border)] bg-[var(--lm-canvas-subtle)] p-3">
                    <div className="text-[11px] text-[var(--lm-text-muted)]">
                      已接收正式文件归档
                    </div>
                    <div className="mt-1 text-sm font-semibold text-[var(--lm-text-primary)] tabular-nums">
                      {formatBytes(stats.recv_files_bytes)}
                    </div>
                  </div>
                  <div className="rounded-lg border border-[var(--lm-border)] bg-[var(--lm-canvas-subtle)] p-3">
                    <div className="text-[11px] text-[var(--lm-text-muted)]">
                      运行日志 · 目标盘剩余空间
                    </div>
                    <div className="mt-1 text-sm font-semibold text-[var(--lm-text-primary)] tabular-nums">
                      {formatBytes(stats.logs_bytes)}
                    </div>
                    <div className="mt-0.5 text-[10px] text-[#1D7F14] tabular-nums dark:text-[#6CD368]">
                      可用 {formatBytes(stats.data_disk_free_bytes)}
                    </div>
                  </div>
                </div>

                <div className="space-y-2.5 rounded-lg border border-[var(--lm-border)] p-3.5 text-xs">
                  <div className="font-medium text-[var(--lm-text-primary)]">
                    清理缓存空间（不影响已接收文件与收藏内容）
                  </div>
                  <label className="flex items-center gap-2 text-[var(--lm-text-secondary)]">
                    <input
                      type="checkbox"
                      checked={clearCas}
                      onChange={(e) => setClearCas(e.target.checked)}
                      className="accent-[var(--lm-brand)]"
                    />
                    清理图片与小媒体缓存 ({formatBytes(stats.cas_unpinned_bytes)})
                  </label>
                  <label className="flex items-center gap-2 text-[var(--lm-text-secondary)]">
                    <input
                      type="checkbox"
                      checked={clearLogs}
                      onChange={(e) => setClearLogs(e.target.checked)}
                      className="accent-[var(--lm-brand)]"
                    />
                    清理历史运行日志（保留最近 1 份）
                  </label>
                  <label className="flex items-center gap-2 text-[var(--lm-text-secondary)]">
                    <input
                      type="checkbox"
                      checked={vacuumDb}
                      onChange={(e) => setVacuumDb(e.target.checked)}
                      className="accent-[var(--lm-brand)]"
                    />
                    整理并压缩本地数据文件
                  </label>
                  <div className="flex justify-end pt-1">
                    <button
                      type="button"
                      disabled={busy || (!clearCas && !clearLogs && !vacuumDb)}
                      onClick={() => void handleCleanup()}
                      className={primaryBtnClass}
                    >
                      <Trash2 size={13} strokeWidth={1.75} />
                      {busy ? "清理中..." : "立即清理"}
                    </button>
                  </div>
                </div>
              </div>
            )
          ) : tab === "backup" ? (
            <div className="space-y-4 text-xs">
              {/* Export Backup */}
              <div className="space-y-3 rounded-lg border border-[var(--lm-border)] p-4">
                <div className="flex items-center gap-1.5 font-semibold text-[var(--lm-text-primary)]">
                  <Archive size={14} strokeWidth={1.75} className="text-[var(--lm-brand-text)]" />
                  导出完整备份包 (.limes-backup)
                </div>
                <p className="text-[11px] leading-relaxed text-[var(--lm-text-muted)]">
                  打包导出当前聊天记录与媒体文件；设置口令后将加密保存。
                </p>
                <label className="flex items-center gap-2 text-[var(--lm-text-secondary)]">
                  <input
                    type="checkbox"
                    checked={includeIdentity}
                    onChange={(e) => setIncludeIdentity(e.target.checked)}
                    className="accent-[var(--lm-brand)]"
                  />
                  包含账号凭证（换机迁移时勾选，需设置加密口令）
                </label>
                <input
                  type="password"
                  value={backupPass}
                  onChange={(e) => setBackupPass(e.target.value)}
                  placeholder={
                    includeIdentity
                      ? "请输入备份加密口令（必填，至少 4 位）"
                      : "可选：输入加密口令（至少 4 位，建议设置）"
                  }
                  className={inputClass}
                />
                {backupPass.trim() ? (
                  <input
                    type="password"
                    value={backupPassConfirm}
                    onChange={(e) => setBackupPassConfirm(e.target.value)}
                    placeholder="再次输入备份加密口令确认"
                    className={inputClass}
                  />
                ) : null}
                <div className="flex justify-end">
                  <button
                    type="button"
                    disabled={busy || (includeIdentity && !backupPass.trim())}
                    onClick={() => void handleExportBackup()}
                    className={primaryBtnClass}
                  >
                    <Download size={13} strokeWidth={1.75} />
                    {busy ? "导出中..." : "导出 .limes-backup"}
                  </button>
                </div>
              </div>

              {/* Import / Merge / Full Restore */}
              <div className="space-y-3 rounded-lg border border-[var(--lm-border)] p-4">
                <div className="flex items-center gap-1.5 font-semibold text-[var(--lm-text-primary)]">
                  <Upload size={14} strokeWidth={1.75} className="text-[var(--lm-brand-text)]" />
                  从备份恢复或合并记录
                </div>
                <input
                  type="password"
                  value={importPass}
                  onChange={(e) => setImportPass(e.target.value)}
                  placeholder="如备份已加密，请先输入解密口令"
                  className={inputClass}
                />
                <div className="flex flex-wrap justify-end gap-2">
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => void handleFullRestore()}
                    className={secondaryBtnClass}
                  >
                    <RotateCcw size={13} strokeWidth={1.75} />
                    换机完整恢复到新目录
                  </button>
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => void handleImportMerge()}
                    className={primaryBtnClass}
                  >
                    合并历史记录到当前库
                  </button>
                </div>

                {restoreResult ? (
                  <div className="flex flex-wrap items-center justify-between gap-3 rounded-md bg-[var(--lm-brand-soft)] p-3 text-[11px] text-[var(--lm-text-primary)]">
                    <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">
                      已恢复至 <code className="break-all font-mono">{restoreResult.target_dir}</code>，重启应用后生效。
                    </span>
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => {
                        setBusy(true);
                        void limesApi
                          .restartApp()
                          .catch((err) => {
                            onNotify(`重启应用失败：${String(err)}`, "error");
                            setBusy(false);
                          });
                      }}
                      className={primaryBtnClass}
                    >
                      立即重启
                    </button>
                  </div>
                ) : null}
              </div>
            </div>
          ) : (
            <div className="space-y-4 text-xs">
              <p className="text-[11px] leading-relaxed text-[var(--lm-text-muted)]">
                将指定单聊或群聊记录导出为人类可读的归档文件，方便归入项目资料或离线留存。
              </p>
              <label className="block">
                <span className="mb-1 block font-medium text-[var(--lm-text-secondary)]">
                  选择会话
                </span>
                <select
                  value={exportConvId}
                  onChange={(e) => setExportConvId(e.target.value)}
                  className={inputClass}
                >
                  {conversations.map((c) => (
                    <option key={c.conv_id} value={c.conv_id}>
                      {c.title}
                    </option>
                  ))}
                </select>
              </label>

              <div>
                <span className="mb-1.5 block font-medium text-[var(--lm-text-secondary)]">
                  导出格式
                </span>
                <div className="inline-flex items-center gap-1 rounded-lg bg-[var(--lm-surface)] p-1">
                  {(
                    [
                      { id: "markdown", label: "Markdown (.md)" },
                      { id: "txt", label: "纯文本 (.txt)" },
                    ] as const
                  ).map((opt) => (
                    <button
                      key={opt.id}
                      type="button"
                      onClick={() => setExportFormat(opt.id)}
                      className={`h-7 rounded-md px-3 text-xs font-medium transition ${
                        exportFormat === opt.id
                          ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-brand-text)] shadow-2xs"
                          : "text-[var(--lm-text-secondary)]"
                      }`}
                    >
                      {opt.label}
                    </button>
                  ))}
                </div>
              </div>

              <div className="flex justify-end pt-2">
                <button
                  type="button"
                  disabled={busy || !exportConvId}
                  onClick={() => void handleExportReadable()}
                  className={primaryBtnClass}
                >
                  <Download size={13} strokeWidth={1.75} />
                  {busy ? "导出中..." : "选择保存路径并导出"}
                </button>
              </div>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// 4. Storage Location Modal (`recv_dir` change + One-Click `<DataDir>` Move)
// ---------------------------------------------------------------------------

function normalizePathForCompare(raw: string): string {
  let s = raw.trim();
  if (/^\\\\\?\\unc\\/i.test(s)) {
    s = `\\\\${s.slice(8)}`;
  } else if (/^\\\\\?\\[a-zA-Z]:/.test(s)) {
    s = s.slice(4);
  }
  s = s.replace(/\//g, "\\");
  while (
    s.endsWith("\\") &&
    s.length > 1 &&
    !(s.length === 3 && s[1] === ":")
  ) {
    s = s.slice(0, -1);
  }
  return s.toLowerCase();
}

function isPathInsideOrSame(candidate: string, parent: string): boolean {
  if (candidate === parent) return true;
  const prefix = parent.endsWith("\\") ? parent : `${parent}\\`;
  return candidate.startsWith(prefix);
}

function migrationProgressPercent(p: StorageMigrationProgressDto): number {
  if (p.stage === "verifying" || p.stage === "cleaning" || p.stage === "done") {
    return 100;
  }
  if (p.total_bytes > 0) {
    return Math.min(
      100,
      Math.max(0, Math.round((p.bytes_copied / p.total_bytes) * 100)),
    );
  }
  if (p.total_files > 0) {
    return Math.min(
      100,
      Math.max(0, Math.round((p.files_copied / p.total_files) * 100)),
    );
  }
  return 0;
}

function migrationStageLabel(p: StorageMigrationProgressDto): string {
  switch (p.stage) {
    case "preparing":
      return p.kind === "data_dir"
        ? "正在安全暂停消息收发并准备迁移..."
        : "正在准备目标目录与检查空间...";
    case "copying":
      return p.kind === "data_dir"
        ? "正在复制并校验数据文件..."
        : "正在复制并校验历史接收文件...";
    case "verifying":
      return p.kind === "data_dir"
        ? "正在更新历史文件路径索引并校验数据库..."
        : "正在更新历史文件路径索引...";
    case "cleaning":
      return "正在清理旧目录中已迁移的文件...";
    case "done":
      return "迁移校验完成";
  }
}

function MigrationProgressBar({
  progress,
}: {
  progress: StorageMigrationProgressDto;
}) {
  const percent = migrationProgressPercent(progress);
  const indeterminate =
    progress.stage === "preparing" &&
    progress.total_files === 0 &&
    progress.total_bytes === 0;
  return (
    <div className="space-y-2 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-canvas-subtle)] p-3 text-[11px]">
      <div className="flex items-center justify-between gap-2">
        <span className="inline-flex min-w-0 items-center gap-1.5 font-medium text-[var(--lm-text-primary)]">
          <RefreshCw
            size={12}
            strokeWidth={1.75}
            className="shrink-0 animate-spin text-[var(--lm-brand-text)]"
          />
          <span className="truncate">{migrationStageLabel(progress)}</span>
        </span>
        {!indeterminate ? (
          <span className="shrink-0 font-medium text-[var(--lm-brand-text)] tabular-nums">
            {percent}%
          </span>
        ) : null}
      </div>
      <div className="h-1.5 w-full overflow-hidden rounded-full bg-[var(--lm-border)]">
        <div
          className={`h-full rounded-full bg-[var(--lm-brand)] transition-all duration-150 ${
            indeterminate ? "w-2/5 animate-pulse" : ""
          }`}
          style={indeterminate ? undefined : { width: `${percent}%` }}
        />
      </div>
      {progress.total_files > 0 || progress.total_bytes > 0 ? (
        <div className="flex flex-wrap items-center justify-between gap-2 text-[10.5px] text-[var(--lm-text-muted)] tabular-nums">
          <span>
            已处理 {progress.files_copied} / {progress.total_files} 个文件
          </span>
          <span>
            已复制 {formatBytes(progress.bytes_copied)} /{" "}
            {formatBytes(progress.total_bytes)}
          </span>
        </div>
      ) : null}
    </div>
  );
}

export function StorageLocationModal({
  settings,
  onReloadSettings,
  onClose,
  onNotify,
}: {
  settings: AppSettingsDto;
  onReloadSettings: () => Promise<void>;
  onClose: () => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}) {
  const [newRecvDir, setNewRecvDir] = useState(settings.effective_recv_dir);
  const [moveExistingRecv, setMoveExistingRecv] = useState(false);
  const [deleteSourceRecv, setDeleteSourceRecv] = useState(false);
  const [newDataDir, setNewDataDir] = useState("");
  const [deleteSourceAfterRestart, setDeleteSourceAfterRestart] =
    useState(false);
  const [busy, setBusy] = useState(false);
  const [activeKind, setActiveKind] = useState<"recv_dir" | "data_dir" | null>(
    null,
  );
  const [progress, setProgress] = useState<StorageMigrationProgressDto | null>(
    null,
  );
  const [migResult, setMigResult] = useState<DataDirMigrationDto | null>(null);
  const [migFrozenError, setMigFrozenError] = useState<string | null>(null);
  const coreFrozen = migResult !== null || migFrozenError !== null;
  const modalLocked = busy || coreFrozen;
  useEscapeClose(true, onClose, !modalLocked);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    let disposed = false;
    let unlisten: (() => void) | null = null;
    void limesApi
      .onStorageMigrationProgress((payload) => {
        if (!disposed) {
          setProgress(payload);
        }
      })
      .then((fn) => {
        if (disposed) {
          fn();
        } else {
          unlisten = fn;
        }
      })
      .catch(() => {});
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  const normDataDir = normalizePathForCompare(settings.data_dir);
  const normCustomRecv = settings.custom_recv_dir
    ? normalizePathForCompare(settings.custom_recv_dir)
    : null;
  const hasExternalCustomRecvDir =
    normCustomRecv !== null &&
    !isPathInsideOrSame(normCustomRecv, normDataDir);
  const dataDirSectionLocked = modalLocked;

  const handleRestartApp = () => {
    if (busy) return;
    setBusy(true);
    void limesApi.restartApp().catch((err) => {
      onNotify(`重启应用失败：${String(err)}`, "error");
      setBusy(false);
    });
  };

  const handleBrowseRecv = async () => {
    if (modalLocked) return;
    if (!isTauriRuntime()) {
      onNotify("选择目录需在桌面客户端中运行");
      return;
    }
    try {
      const picked = await limesApi.pickDirectory("选择文件默认接收目录");
      if (picked) setNewRecvDir(picked);
    } catch (err) {
      onNotify(`选择目录失败：${String(err)}`, "error");
    }
  };

  const handleSaveRecvDir = async () => {
    if (modalLocked) return;
    if (!isTauriRuntime()) {
      onNotify("更改接收目录需在桌面客户端中运行");
      return;
    }
    const target = newRecvDir.trim();
    if (!target) return;
    if (
      normalizePathForCompare(target) ===
      normalizePathForCompare(settings.effective_recv_dir)
    ) {
      onNotify("新目录与当前接收目录相同，请选择其他目录");
      return;
    }
    setBusy(true);
    setActiveKind("recv_dir");
    setProgress({
      kind: "recv_dir",
      stage: "preparing",
      files_copied: 0,
      total_files: 0,
      bytes_copied: 0,
      total_bytes: 0,
    });
    try {
      const shouldDelete = moveExistingRecv && deleteSourceRecv;
      const rep = await limesApi.changeRecvDir(
        target,
        moveExistingRecv,
        shouldDelete,
      );
      await onReloadSettings();
      setNewRecvDir(rep.new_recv_dir);
      const details: string[] = ["文件接收目录已更新"];
      if (rep.files_migrated > 0) {
        details.push(
          `已校验迁移 ${rep.files_migrated} 个历史文件（${formatBytes(rep.bytes_migrated)}）`,
        );
      } else {
        details.push("立即对新接收文件生效");
      }
      if (rep.source_files_deleted > 0) {
        details.push(`已释放旧文件 ${rep.source_files_deleted} 个`);
      }
      if (rep.source_delete_failed > 0) {
        details.push(
          `${rep.source_delete_failed} 个旧文件因被占用未删除，可稍后手动清理`,
        );
      }
      onNotify(details.join("，"));
    } catch (err) {
      onNotify(`更改接收目录失败：${String(err)}`, "error");
    } finally {
      setBusy(false);
      setActiveKind(null);
      setProgress(null);
    }
  };

  const handleBrowseDataDir = async () => {
    if (dataDirSectionLocked) return;
    if (!isTauriRuntime()) {
      onNotify("选择目录需在桌面客户端中运行");
      return;
    }
    try {
      const picked = await limesApi.pickDirectory(
        "选择新的数据根目录（如 D:\\LimesData）",
      );
      if (picked) setNewDataDir(picked);
    } catch (err) {
      onNotify(`选择目录失败：${String(err)}`, "error");
    }
  };

  const handleMigrateDataDir = async () => {
    if (dataDirSectionLocked) return;
    if (!isTauriRuntime()) {
      onNotify("迁移数据目录需在桌面客户端中运行");
      return;
    }
    const target = newDataDir.trim();
    if (!target) return;
    if (normalizePathForCompare(target) === normDataDir) {
      onNotify("新目录与当前数据目录相同，请选择其他目录", "error");
      return;
    }
    setBusy(true);
    setActiveKind("data_dir");
    setProgress({
      kind: "data_dir",
      stage: "preparing",
      files_copied: 0,
      total_files: 0,
      bytes_copied: 0,
      total_bytes: 0,
    });
    try {
      const rep = await limesApi.migrateDataDir(
        target,
        deleteSourceAfterRestart,
      );
      setMigResult(rep);
      onNotify(
        `数据目录迁移成功（已校验 ${rep.files_copied} 个文件，更新 ${rep.db_rows_updated} 条路径索引），请重启应用生效`,
      );
    } catch (err) {
      const message = String(err);
      if (message.includes("请重启应用以恢复连接")) {
        setMigFrozenError(message);
      }
      onNotify(message, "error");
    } finally {
      setBusy(false);
      setActiveKind(null);
      setProgress(null);
    }
  };

  const recvProgress =
    busy && activeKind === "recv_dir" && progress?.kind === "recv_dir"
      ? progress
      : null;
  const dataProgress =
    busy && activeKind === "data_dir" && progress?.kind === "data_dir"
      ? progress
      : null;

  return (
    <div
      className={modalOverlayClass}
      onClick={() => {
        if (!modalLocked) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        className={`${modalCardClass} max-w-xl`}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex h-13 shrink-0 items-center justify-between border-b border-[var(--lm-border)] px-5">
          <div className="flex items-center gap-2">
            <FolderCog
              size={16}
              strokeWidth={1.75}
              className="text-[var(--lm-brand-text)]"
            />
            <h2 className="text-sm font-semibold text-[var(--lm-text-primary)]">
              文件接收路径与数据目录搬家
            </h2>
          </div>
          <button
            type="button"
            disabled={modalLocked}
            onClick={onClose}
            className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] disabled:opacity-35"
            aria-label="关闭"
          >
            <X size={16} strokeWidth={1.75} />
          </button>
        </div>

        <div className="space-y-4 overflow-y-auto p-5 text-xs">
          {/* 1. Change recv_dir */}
          <section className="space-y-3 rounded-lg border border-[var(--lm-border)] p-4">
            <div className="font-semibold text-[var(--lm-text-primary)]">
              更改文件接收目录
            </div>
            <div className="flex gap-2">
              <input
                value={newRecvDir}
                disabled={modalLocked}
                onChange={(e) => setNewRecvDir(e.target.value)}
                className={`${inputClass} font-mono disabled:opacity-60`}
              />
              <button
                type="button"
                disabled={modalLocked}
                onClick={() => void handleBrowseRecv()}
                className={secondaryBtnClass}
              >
                浏览...
              </button>
            </div>
            <div className="space-y-2">
              <label className="flex cursor-pointer items-center gap-2 text-[var(--lm-text-secondary)]">
                <input
                  type="checkbox"
                  disabled={modalLocked}
                  checked={moveExistingRecv}
                  onChange={(e) => {
                    const checked = e.target.checked;
                    setMoveExistingRecv(checked);
                    if (!checked) setDeleteSourceRecv(false);
                  }}
                  className="accent-[var(--lm-brand)]"
                />
                将历史已接收文件一并迁移至新目录
              </label>
              {moveExistingRecv ? (
                <label className="flex cursor-pointer items-start gap-2 pl-6 text-[11px] leading-relaxed text-[var(--lm-text-muted)]">
                  <input
                    type="checkbox"
                    disabled={modalLocked}
                    checked={deleteSourceRecv}
                    onChange={(e) => setDeleteSourceRecv(e.target.checked)}
                    className="mt-0.5 shrink-0 accent-[var(--lm-brand)]"
                  />
                  <span>
                    迁移校验成功后，删除旧目录中已迁移的文件（释放原盘空间）
                  </span>
                </label>
              ) : null}
            </div>

            {recvProgress ? (
              <MigrationProgressBar progress={recvProgress} />
            ) : null}

            <div className="flex justify-end">
              <button
                type="button"
                disabled={modalLocked || !newRecvDir.trim()}
                onClick={() => void handleSaveRecvDir()}
                className={primaryBtnClass}
              >
                {busy && activeKind === "recv_dir"
                  ? "迁移中..."
                  : "保存接收目录"}
              </button>
            </div>
          </section>

          {/* 2. One-click <DataDir> migration */}
          <section className="space-y-3 rounded-lg border border-[var(--lm-border)] p-4">
            <div className="flex items-center justify-between gap-2">
              <span className="font-semibold text-[var(--lm-text-primary)]">
                整体数据搬家（聊天记录 + 图片缓存 + 默认接收文件）
              </span>
              <span className="shrink-0 rounded bg-[var(--lm-surface)] px-1.5 py-0.5 text-[10px] text-[var(--lm-text-muted)]">
                自动校验迁移
              </span>
            </div>
            <div className="space-y-1 text-[11px] leading-relaxed [overflow-wrap:anywhere] text-[var(--lm-text-muted)]">
              <p>
                当前目录：
                <code className="break-all font-mono text-[var(--lm-text-primary)]">
                  {settings.data_dir}
                </code>
              </p>
              {hasExternalCustomRecvDir ? (
                <p>
                  聊天记录与缓存将完整迁入新目录；外部自定义接收目录（
                  <code className="break-all font-mono text-[var(--lm-text-secondary)]">
                    {settings.custom_recv_dir}
                  </code>
                  ）保持不变。
                </p>
              ) : (
                <p>
                  聊天记录、图片缓存与默认接收文件将一并迁入新目录，并自动更新历史文件路径索引。
                </p>
              )}
            </div>
            <div className="flex gap-2">
              <input
                value={newDataDir}
                disabled={dataDirSectionLocked}
                onChange={(e) => setNewDataDir(e.target.value)}
                placeholder="选择新目录，例如 D:\LimesData_New"
                className={`${inputClass} font-mono disabled:opacity-60`}
              />
              <button
                type="button"
                disabled={dataDirSectionLocked}
                onClick={() => void handleBrowseDataDir()}
                className={secondaryBtnClass}
              >
                浏览...
              </button>
            </div>

            {!migResult && !migFrozenError ? (
              <div className="space-y-1 rounded-md bg-[var(--lm-canvas-subtle)] px-3 py-2">
                <label className="flex cursor-pointer items-center gap-2 text-[var(--lm-text-secondary)]">
                  <input
                    type="checkbox"
                    disabled={dataDirSectionLocked}
                    checked={deleteSourceAfterRestart}
                    onChange={(e) =>
                      setDeleteSourceAfterRestart(e.target.checked)
                    }
                    className="accent-[var(--lm-brand)]"
                  />
                  重启切换到新目录后，自动清理旧数据目录以释放空间
                </label>
                <p className="pl-5 text-[10.5px] leading-relaxed text-[var(--lm-text-muted)]">
                  仅在新目录验证正常启动后才执行清理；若中途失败，原目录完好无损。
                </p>
              </div>
            ) : null}

            {dataProgress ? (
              <MigrationProgressBar progress={dataProgress} />
            ) : null}

            {migResult ? (
              <div className="space-y-2 rounded-lg border border-[#C6E8C3] bg-[#F2FBF1] p-3 text-[11px] leading-relaxed text-[#1D7F14] dark:border-[#2B4E30] dark:bg-[#1A2F1D] dark:text-[#6CD368]">
                <div className="flex items-center gap-1.5 font-semibold">
                  <ShieldCheck size={14} strokeWidth={1.75} className="shrink-0" />
                  <span>
                    迁移校验通过（共 {migResult.files_copied} 个文件，
                    {formatBytes(migResult.bytes_copied)}）
                  </span>
                </div>
                <div className="space-y-1 [overflow-wrap:anywhere]">
                  <div>
                    新数据目录：
                    <code className="break-all font-mono">
                      {migResult.target_dir}
                    </code>
                  </div>
                  <div>
                    已自动更新 {migResult.db_rows_updated} 条历史文件路径索引
                    {" · "}
                    {migResult.cleanup_scheduled
                      ? "已预约重启切换到新目录后自动清理旧数据目录"
                      : "旧数据目录已保留供您核对后自行清理"}
                  </div>
                </div>
                <div className="flex justify-end pt-1">
                  <button
                    type="button"
                    disabled={busy}
                    onClick={handleRestartApp}
                    className={primaryBtnClass}
                  >
                    立即重启应用切换到新目录
                  </button>
                </div>
              </div>
            ) : migFrozenError ? (
              <div className="space-y-2 rounded-lg border border-[#F9C6C4] bg-[#FEECEB] p-3 text-[11px] leading-relaxed text-[#D83931] dark:border-[#5C2B2C] dark:bg-[#422325] dark:text-[#FF827D]">
                <div className="flex items-start gap-1.5 font-medium">
                  <ShieldAlert
                    size={14}
                    strokeWidth={1.75}
                    className="mt-0.5 shrink-0"
                  />
                  <span className="[overflow-wrap:anywhere]">
                    {migFrozenError}
                  </span>
                </div>
                <div className="flex justify-end pt-1">
                  <button
                    type="button"
                    disabled={busy}
                    onClick={handleRestartApp}
                    className={primaryBtnClass}
                  >
                    重启应用恢复连接
                  </button>
                </div>
              </div>
            ) : (
              <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
                <span className="inline-flex items-center gap-1 text-[11px] text-[var(--lm-text-muted)]">
                  <AlertTriangle size={12} strokeWidth={1.75} className="shrink-0" />
                  迁移期间会短暂暂停消息收发，完成后需重启应用生效
                </span>
                <button
                  type="button"
                  disabled={dataDirSectionLocked || !newDataDir.trim()}
                  onClick={() => void handleMigrateDataDir()}
                  className={primaryBtnClass}
                >
                  {busy && activeKind === "data_dir" ? "迁移中..." : "开始迁移"}
                </button>
              </div>
            )}
          </section>
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// 5. Auto-Reply Modal
// ---------------------------------------------------------------------------

export function AutoReplyModal({
  settings,
  onUpdateSettings,
  onClose,
  onNotify,
}: {
  settings: AppSettingsDto;
  onUpdateSettings: (patch: UpdateAppSettingsPatch) => Promise<boolean>;
  onClose: () => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}) {
  const [enabled, setEnabled] = useState(settings.auto_reply_enabled);
  const [message, setMessage] = useState(
    settings.auto_reply_message || "您好，我现在暂时离开工位，稍后看到消息第一时间回复。",
  );
  const [triggerAway, setTriggerAway] = useState(settings.auto_reply_trigger_away);
  const [triggerBusy, setTriggerBusy] = useState(settings.auto_reply_trigger_busy);
  const [triggerDnd, setTriggerDnd] = useState(settings.auto_reply_trigger_dnd);
  const [cooldownSecs, setCooldownSecs] = useState(settings.auto_reply_cooldown_secs);
  const [saving, setSaving] = useState(false);
  useEscapeClose(true, onClose, !saving);

  const presets = [
    "您好，我现在暂时离开工位，稍后看到消息第一时间回复。",
    "正在项目评审会议中，急事请直接发送文件或留言。",
    "外出工地踏勘中，预计今天下午返回办公室处理。",
  ];

  const handleSave = async () => {
    if (saving) return;
    if (enabled && !message.trim()) {
      onNotify("启用自动回复时请填写回复内容", "error");
      return;
    }
    if (enabled && !triggerAway && !triggerBusy && !triggerDnd) {
      onNotify("启用自动回复时请至少选择一个触发状态", "error");
      return;
    }
    setSaving(true);
    try {
      const ok = await onUpdateSettings({
        auto_reply_enabled: enabled,
        auto_reply_message: message.trim(),
        auto_reply_trigger_away: triggerAway,
        auto_reply_trigger_busy: triggerBusy,
        auto_reply_trigger_dnd: triggerDnd,
        auto_reply_cooldown_secs: cooldownSecs,
      });
      if (ok) {
        onNotify("自动回复设置已保存");
        onClose();
      }
    } finally {
      setSaving(false);
    }
  };

  return (
    <div
      className={modalOverlayClass}
      onClick={() => {
        if (!saving) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        className={`${modalCardClass} max-w-md`}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex h-13 shrink-0 items-center justify-between border-b border-[var(--lm-border)] px-5">
          <div className="flex items-center gap-2">
            <MessageSquareReply
              size={16}
              strokeWidth={1.75}
              className="text-[var(--lm-brand-text)]"
            />
            <h2 className="text-sm font-semibold text-[var(--lm-text-primary)]">
              离开 / 忙碌自动回复
            </h2>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
            aria-label="关闭"
          >
            <X size={16} strokeWidth={1.75} />
          </button>
        </div>

        <div className="space-y-4 overflow-y-auto p-5 text-xs">
          <label className="flex items-center justify-between rounded-lg border border-[var(--lm-border)] bg-[var(--lm-canvas-subtle)] p-3">
            <span className="font-medium text-[var(--lm-text-primary)]">
              启用自动回复（内置防循环冷却保护）
            </span>
            <input
              type="checkbox"
              checked={enabled}
              onChange={(e) => setEnabled(e.target.checked)}
              className="h-4 w-4 accent-[var(--lm-brand)]"
            />
          </label>

          <div>
            <span className="mb-1.5 block font-medium text-[var(--lm-text-secondary)]">
              触发状态
            </span>
            <div className="flex flex-wrap gap-2">
              {[
                { label: "离开", checked: triggerAway, set: setTriggerAway },
                { label: "忙碌", checked: triggerBusy, set: setTriggerBusy },
                { label: "勿扰", checked: triggerDnd, set: setTriggerDnd },
              ].map((item) => (
                <label
                  key={item.label}
                  className="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-[var(--lm-border)] px-2.5 py-1.5 text-xs text-[var(--lm-text-primary)]"
                >
                  <input
                    type="checkbox"
                    checked={item.checked}
                    onChange={(e) => item.set(e.target.checked)}
                    className="accent-[var(--lm-brand)]"
                  />
                  {item.label}
                </label>
              ))}
            </div>
          </div>

          <div>
            <span className="mb-1.5 block font-medium text-[var(--lm-text-secondary)]">
              自动回复正文（最多 200 字）
            </span>
            <textarea
              value={message}
              onChange={(e) => setMessage(e.target.value)}
              rows={3}
              maxLength={200}
              className="w-full resize-none rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] p-2.5 text-xs leading-relaxed text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
            />
            <div className="mt-1.5 flex flex-wrap gap-1.5">
              {presets.map((p, idx) => (
                <button
                  key={idx}
                  type="button"
                  onClick={() => setMessage(p)}
                  className="rounded bg-[var(--lm-surface)] px-2 py-0.5 text-[11px] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                >
                  预设 {idx + 1}
                </button>
              ))}
            </div>
          </div>

          <label className="flex items-center justify-between">
            <span className="text-[var(--lm-text-secondary)]">
              同一同事最小回复间隔
            </span>
            <select
              value={cooldownSecs}
              onChange={(e) => setCooldownSecs(Number(e.target.value))}
              className="h-8 rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-2 text-xs text-[var(--lm-text-primary)]"
            >
              <option value={300}>5 分钟</option>
              <option value={600}>10 分钟（推荐）</option>
              <option value={1800}>30 分钟</option>
              <option value={3600}>60 分钟</option>
            </select>
          </label>
        </div>

        <div className="flex h-13 shrink-0 items-center justify-end gap-2 border-t border-[var(--lm-border)] px-5">
          <button type="button" onClick={onClose} className={secondaryBtnClass}>
            取消
          </button>
          <button
            type="button"
            disabled={saving}
            onClick={() => void handleSave()}
            className={primaryBtnClass}
          >
            {saving ? "保存中..." : "保存设置"}
          </button>
        </div>
      </div>
    </div>
  );
}
