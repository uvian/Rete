import { AlertCircle, ArrowUpCircle, CheckCircle2, X } from "lucide-react";
import type { ToastNotice } from "../hooks/useToasts";
import type { UpdateStatusDto } from "../types/limes";
import { BrandLogo } from "./ui/BrandLogo";
import { WindowControls } from "./WindowControls";

export function AppErrorScreen({
  loadError,
  onRetry,
}: {
  loadError: string;
  onRetry: () => void;
}) {
  return (
    <div className="flex h-screen w-screen flex-col items-center justify-center bg-[var(--lm-canvas-bg)] p-6 text-center">
      <div
        data-tauri-drag-region
        className="fixed top-0 right-0 left-0 flex h-8 items-center justify-end"
      >
        <WindowControls />
      </div>
      <AlertCircle
        size={28}
        strokeWidth={1.75}
        className="mb-3 text-[#D83931] dark:text-[#FF827D]"
      />
      <h1 className="text-sm font-semibold text-[var(--lm-text-primary)]">
        无法连接到 Rete 本地服务
      </h1>
      <p className="mt-1 min-w-0 max-w-full [overflow-wrap:anywhere] text-xs text-[var(--lm-text-muted)] sm:max-w-md">
        {loadError}
      </p>
      <button
        type="button"
        onClick={onRetry}
        className="mt-4 inline-flex h-8 items-center rounded-md bg-[var(--lm-brand)] px-4 text-xs font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)]"
      >
        重试连接
      </button>
    </div>
  );
}

export function AppLoadingScreen() {
  return (
    <div className="flex h-screen w-screen flex-col items-center justify-center gap-3 bg-[var(--lm-canvas-bg)] text-xs text-[var(--lm-text-muted)]">
      <div
        data-tauri-drag-region
        className="fixed top-0 right-0 left-0 flex h-8 items-center justify-end"
      >
        <WindowControls />
      </div>
      <BrandLogo size="md" />
      <span>正在启动 Rete...</span>
    </div>
  );
}

export function AppUpdateBanner({
  activeUpdateBanner,
  updateStatus,
  onApplyUpdate,
  onOpenAboutSettings,
  onDownloadUpdate,
  onDismiss,
}: {
  activeUpdateBanner: NonNullable<UpdateStatusDto["available_update"]>;
  updateStatus: UpdateStatusDto | null;
  onApplyUpdate: () => void;
  onOpenAboutSettings: () => void;
  onDownloadUpdate: () => void;
  onDismiss: () => void;
}) {
  return (
    <div className="flex min-h-9 shrink-0 flex-wrap items-center justify-between gap-2 border-t border-[var(--lm-border)] bg-[var(--lm-brand-soft)] px-3 py-1.5 text-xs">
      <div className="flex min-w-0 max-w-full flex-1 items-center gap-2">
        <ArrowUpCircle
          size={14}
          strokeWidth={1.75}
          className="shrink-0 text-[var(--lm-brand-text)]"
        />
        <span className="min-w-0 max-w-full [overflow-wrap:anywhere] font-medium text-[var(--lm-text-primary)]">
          {updateStatus?.download_phase === "ready_to_install"
            ? `新版本 v${activeUpdateBanner.version} 已通过安全校验，可立即更新`
            : updateStatus?.download_phase === "downloading"
              ? `正在获取新版本 v${activeUpdateBanner.version}（${
                  updateStatus.total_bytes > 0
                    ? Math.min(
                        100,
                        Math.round(
                          (updateStatus.downloaded_bytes /
                            updateStatus.total_bytes) *
                            100,
                        ),
                      )
                    : 0
                }%）`
              : `发现新版本 v${activeUpdateBanner.version}`}
        </span>
      </div>
      <div className="flex shrink-0 flex-wrap items-center gap-1.5">
        {updateStatus?.download_phase === "ready_to_install" ? (
          <button
            type="button"
            onClick={onApplyUpdate}
            className="inline-flex h-6 shrink-0 items-center whitespace-nowrap rounded bg-[var(--lm-brand)] px-2.5 text-[11px] font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)]"
          >
            立即重启更新
          </button>
        ) : updateStatus?.download_phase === "downloading" ||
          updateStatus?.download_phase === "verifying" ? (
          <button
            type="button"
            onClick={onOpenAboutSettings}
            className="inline-flex h-6 shrink-0 items-center whitespace-nowrap rounded bg-[var(--lm-surface-elevated)] px-2.5 text-[11px] font-medium text-[var(--lm-brand-text)] transition hover:bg-[var(--lm-surface)]"
          >
            查看进度
          </button>
        ) : (
          <>
            <button
              type="button"
              onClick={onOpenAboutSettings}
              className="inline-flex h-6 shrink-0 items-center whitespace-nowrap rounded px-2 text-[11px] text-[var(--lm-text-primary)] transition hover:bg-[var(--lm-surface)]"
            >
              查看详情
            </button>
            <button
              type="button"
              onClick={onDownloadUpdate}
              className="inline-flex h-6 shrink-0 items-center whitespace-nowrap rounded bg-[var(--lm-brand)] px-2.5 text-[11px] font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)]"
            >
              获取更新
            </button>
          </>
        )}
        <button
          type="button"
          onClick={onDismiss}
          className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded text-[var(--lm-text-muted)] transition hover:bg-[var(--lm-surface)] hover:text-[var(--lm-text-primary)]"
          aria-label="暂时忽略更新提示"
        >
          <X size={13} strokeWidth={1.75} />
        </button>
      </div>
    </div>
  );
}

export function AppToastStack({
  toasts,
  onDismiss,
}: {
  toasts: ToastNotice[];
  onDismiss: (id: number) => void;
}) {
  if (toasts.length === 0) return null;

  return (
    <div className="pointer-events-none fixed right-4 bottom-4 left-4 z-50 flex max-w-[calc(100vw-2rem)] flex-col items-end gap-2 sm:left-auto">
      {toasts.map((t) => (
        <div
          key={t.id}
          className={`pointer-events-auto flex w-full min-w-0 max-w-full items-center gap-2 rounded-lg border px-3.5 py-2.5 text-xs font-medium shadow-lg sm:w-auto sm:max-w-sm ${
            t.tone === "error"
              ? "border-[#F9C6C4] bg-[var(--lm-surface-elevated)] text-[#D83931] dark:border-[#5C2B2C] dark:text-[#FF827D]"
              : "border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] text-[var(--lm-text-primary)]"
          }`}
        >
          {t.tone === "error" ? (
            <AlertCircle size={15} strokeWidth={1.75} className="shrink-0" />
          ) : (
            <CheckCircle2
              size={15}
              strokeWidth={1.75}
              className="shrink-0 text-[var(--lm-brand-text)]"
            />
          )}
          <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">
            {t.message}
          </span>
          {t.action ? (
            <button
              type="button"
              onClick={() => {
                t.action?.onClick();
                onDismiss(t.id);
              }}
              className="shrink-0 rounded bg-[var(--lm-brand-soft)] px-2 py-0.5 text-[11px] font-medium text-[var(--lm-brand-text)] transition hover:bg-[var(--lm-brand)] hover:text-[var(--lm-brand-fg)]"
            >
              {t.action.label}
            </button>
          ) : null}
          <button
            type="button"
            onClick={() => onDismiss(t.id)}
            className="shrink-0 text-[var(--lm-text-muted)] hover:text-[var(--lm-text-primary)]"
            aria-label="关闭通知"
          >
            <X size={13} strokeWidth={1.75} />
          </button>
        </div>
      ))}
    </div>
  );
}
