import { useState, type FormEvent } from "react";
import {
  Check,
  Copy,
  Eye,
  EyeOff,
  KeyRound,
  Lock,
  ShieldCheck,
  Unlock,
} from "lucide-react";
import { limesApi } from "../lib/ipc";
import { copyTextSafely } from "./workbench/ClipboardHistoryPanel";
import { BrandLogo } from "./ui/BrandLogo";
import { WindowControls } from "./WindowControls";

interface AppLockScreenProps {
  displayName: string;
  deviceName: string;
  onUnlocked: () => Promise<void>;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

/**
 * Full-window privacy lock overlay. Covers the frontend UI while `LimesCore`
 * continues receiving messages, resuming file transfers, and relaying traffic in the background.
 */
export function AppLockScreen({
  displayName,
  deviceName,
  onUnlocked,
  onNotify,
}: AppLockScreenProps) {
  const [mode, setMode] = useState<"password" | "recovery">("password");
  const [password, setPassword] = useState("");
  const [showPw, setShowPw] = useState(false);

  const [recoveryCode, setRecoveryCode] = useState("");
  const [newPassword, setNewPassword] = useState("");
  const [confirmNewPassword, setConfirmNewPassword] = useState("");
  const [rotatedCode, setRotatedCode] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleUnlock = async (e: FormEvent) => {
    e.preventDefault();
    if (!password || busy) return;
    setBusy(true);
    setError(null);
    try {
      const ok = await limesApi.unlockApp(password);
      if (!ok) {
        setError("访问密码不正确，请重试或使用 24 位恢复码重置");
        return;
      }
      setPassword("");
      await onUnlocked();
    } catch (err) {
      setError(`解锁失败：${String(err)}`);
    } finally {
      setBusy(false);
    }
  };

  const handleRecoveryReset = async (e: FormEvent) => {
    e.preventDefault();
    if (!recoveryCode.trim() || busy) return;
    const trimmedNew = newPassword.trim();
    if (trimmedNew && trimmedNew.length < 4) {
      setError("新密码至少需要 4 位字符");
      return;
    }
    if (trimmedNew && trimmedNew !== confirmNewPassword.trim()) {
      setError("两次输入的新密码不一致");
      return;
    }

    setBusy(true);
    setError(null);
    try {
      const res = await limesApi.resetAppLockWithRecoveryCode(
        recoveryCode.trim(),
        trimmedNew || null,
      );
      if (!res.valid) {
        setError("恢复码无效，请核对 24 位恢复码后重试");
        return;
      }
      if (res.new_recovery_code) {
        setRotatedCode(res.new_recovery_code);
        onNotify("已通过恢复码重置访问密码，请妥善保存新的 24 位恢复码");
      } else {
        onNotify("已通过恢复码解除安全锁屏");
        await onUnlocked();
      }
    } catch (err) {
      setError(`恢复码校验失败：${String(err)}`);
    } finally {
      setBusy(false);
    }
  };

  const handleCopyRotated = async () => {
    if (!rotatedCode) return;
    try {
      await copyTextSafely(rotatedCode);
      setCopied(true);
      onNotify("已复制新的恢复码");
      window.setTimeout(() => setCopied(false), 2000);
    } catch (err) {
      onNotify(`复制失败：${String(err)}`, "error");
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex flex-col items-center justify-center bg-[var(--lm-canvas-subtle)] p-6 select-none">
      {/* Frameless top drag strip & caption buttons remain active even while locked */}
      <div
        data-tauri-drag-region
        className="fixed top-0 right-0 left-0 z-10 flex h-8 items-center justify-end"
      >
        <WindowControls />
      </div>
      <div className="w-full max-w-sm rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-6 shadow-xl">
        {/* Header */}
        <div className="flex flex-col items-center text-center">
          <div className="relative">
            <BrandLogo size="lg" />
            <span className="absolute -right-1 -bottom-1 inline-flex h-5 w-5 items-center justify-center rounded-full border-2 border-[var(--lm-surface-elevated)] bg-[var(--lm-surface)] text-[var(--lm-brand-text)]">
              {mode === "password" ? (
                <Lock size={11} strokeWidth={2} />
              ) : (
                <KeyRound size={11} strokeWidth={2} />
              )}
            </span>
          </div>
          <h1 className="mt-3 text-base font-semibold text-[var(--lm-text-primary)]">
            Rete 已锁定
          </h1>
          <p className="mt-1 text-xs text-[var(--lm-text-muted)]">
            {displayName} · {deviceName}
          </p>
        </div>

        {rotatedCode ? (
          <div className="mt-5 space-y-4">
            <div className="rounded-lg border border-[#F5D0A9] bg-[#FFF7EB] p-3.5 text-xs text-[#9A4D00] dark:border-[#6B4A23] dark:bg-[#3A2B18] dark:text-[#FFBE73]">
              <div className="font-semibold">新的一次性 24 位恢复码（仅展示一次）</div>
              <p className="mt-1 leading-relaxed opacity-90">
                旧恢复码已失效。请及时妥善保存，忘记密码时需使用此码重置。
              </p>
              <div className="mt-2.5 flex items-center justify-between gap-2 rounded-md bg-white/80 px-2.5 py-2 font-mono text-[12px] font-semibold tracking-wider text-[#1F2329] select-all dark:bg-black/30 dark:text-[#F3F4F6]">
                <span className="break-all">{rotatedCode}</span>
                <button
                  type="button"
                  onClick={() => void handleCopyRotated()}
                  className="inline-flex h-7 shrink-0 items-center gap-1 rounded border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-2 text-[11px] font-medium text-[var(--lm-text-primary)] hover:bg-[var(--lm-hover)]"
                >
                  {copied ? (
                    <>
                      <Check size={12} strokeWidth={2} className="text-[#2EA121]" />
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
            </div>

            <button
              type="button"
              onClick={() => void onUnlocked()}
              className="inline-flex h-9 w-full items-center justify-center gap-1.5 rounded-md bg-[var(--lm-brand)] text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)]"
            >
              <Unlock size={14} strokeWidth={1.75} />
              我已妥善保存，进入 Rete
            </button>
          </div>
        ) : mode === "password" ? (
          <form onSubmit={(e) => void handleUnlock(e)} className="mt-5 space-y-3.5">
            <div className="relative">
              <input
                type={showPw ? "text" : "password"}
                value={password}
                onChange={(e) => {
                  setPassword(e.target.value);
                  setError(null);
                }}
                autoFocus
                placeholder="输入访问密码 / PIN 解锁"
                className="h-9 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] pr-9 pl-3 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
              />
              <button
                type="button"
                onClick={() => setShowPw((v) => !v)}
                className="absolute top-1/2 right-2.5 -translate-y-1/2 text-[var(--lm-text-muted)] hover:text-[var(--lm-text-primary)]"
                aria-label={showPw ? "隐藏密码" : "显示密码"}
              >
                {showPw ? (
                  <EyeOff size={15} strokeWidth={1.75} />
                ) : (
                  <Eye size={15} strokeWidth={1.75} />
                )}
              </button>
            </div>

            {error ? (
              <p className="text-xs text-[#D83931] dark:text-[#FF827D]">{error}</p>
            ) : null}

            <button
              type="submit"
              disabled={busy || !password}
              className="inline-flex h-9 w-full items-center justify-center gap-1.5 rounded-md bg-[var(--lm-brand)] text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
            >
              <Unlock size={14} strokeWidth={1.75} />
              {busy ? "验证中..." : "解锁工作台"}
            </button>

            <div className="text-center">
              <button
                type="button"
                onClick={() => {
                  setMode("recovery");
                  setError(null);
                }}
                className="text-xs text-[var(--lm-text-secondary)] hover:text-[var(--lm-brand-text)] hover:underline"
              >
                忘记密码？使用 24 位恢复码重置
              </button>
            </div>
          </form>
        ) : (
          <form onSubmit={(e) => void handleRecoveryReset(e)} className="mt-5 space-y-3">
            <label className="block">
              <span className="mb-1 block text-[11px] font-medium text-[var(--lm-text-secondary)]">
                24 位一次性恢复码
              </span>
              <input
                value={recoveryCode}
                onChange={(e) => {
                  setRecoveryCode(e.target.value);
                  setError(null);
                }}
                autoFocus
                placeholder="XXXX-XXXX-XXXX-XXXX-XXXX-XXXX"
                className="h-9 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-3 font-mono text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
              />
            </label>

            <label className="block">
              <span className="mb-1 block text-[11px] font-medium text-[var(--lm-text-secondary)]">
                设置新密码（留空则直接解除锁屏）
              </span>
              <input
                type="password"
                value={newPassword}
                onChange={(e) => {
                  setNewPassword(e.target.value);
                  setError(null);
                }}
                placeholder="至少 4 位新密码，可留空"
                className="h-9 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-3 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
              />
            </label>

            {newPassword.trim() ? (
              <label className="block">
                <span className="mb-1 block text-[11px] font-medium text-[var(--lm-text-secondary)]">
                  确认新密码
                </span>
                <input
                  type="password"
                  value={confirmNewPassword}
                  onChange={(e) => {
                    setConfirmNewPassword(e.target.value);
                    setError(null);
                  }}
                  placeholder="再次输入新密码"
                  className="h-9 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-3 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
                />
              </label>
            ) : null}

            {error ? (
              <p className="text-xs text-[#D83931] dark:text-[#FF827D]">{error}</p>
            ) : null}

            <button
              type="submit"
              disabled={busy || !recoveryCode.trim()}
              className="inline-flex h-9 w-full items-center justify-center rounded-md bg-[var(--lm-brand)] text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
            >
              {busy ? "校验恢复码..." : newPassword.trim() ? "重置密码并解锁" : "校验并解除锁屏"}
            </button>

            <div className="text-center">
              <button
                type="button"
                onClick={() => {
                  setMode("password");
                  setError(null);
                }}
                className="text-xs text-[var(--lm-text-secondary)] hover:text-[var(--lm-brand-text)] hover:underline"
              >
                返回密码解锁
              </button>
            </div>
          </form>
        )}

        {/* Background engine reassurance */}
        <div className="mt-5 flex items-center justify-center gap-1.5 border-t border-[var(--lm-border-subtle)] pt-3.5 text-[11px] text-[var(--lm-text-muted)]">
          <ShieldCheck size={13} strokeWidth={1.75} className="shrink-0 text-[#2EA121]" />
          <span>后台消息收发、大文件传输与跨网段中继仍正常运行</span>
        </div>
      </div>
    </div>
  );
}
