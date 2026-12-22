import { useRef, useState } from "react";
import {
  AlertCircle,
  ArrowUpCircle,
  CheckCircle2,
  Download,
  FileCheck2,
  FileDown,
  RefreshCw,
  RotateCcw,
  Share2,
  ShieldCheck,
  Trash2,
  Upload,
} from "lucide-react";
import { formatBytes } from "../../lib/format";
import { isTauriRuntime, limesApi } from "../../lib/ipc";
import type {
  NetworkStatusDto,
  SelfProfileDto,
  UpdateStatusDto,
} from "../../types/limes";
import { BrandLogo } from "../ui/BrandLogo";
import { ACTION_BUTTON_CLASS } from "./settingsShared";

interface AboutSettingsSectionProps {
  selfProfile: SelfProfileDto;
  networkStatus: NetworkStatusDto;
  updateStatus: UpdateStatusDto | null;
  onCheckUpdates: () => Promise<void>;
  onDownloadUpdate: () => Promise<void>;
  onCancelUpdateDownload: () => Promise<void>;
  onApplyUpdate: () => Promise<void>;
  onImportRelease: (packagePath: string, manifestPath: string) => Promise<boolean>;
  onClearSharedRelease: () => Promise<void>;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

export function AboutSettingsSection({
  selfProfile,
  networkStatus,
  updateStatus,
  onCheckUpdates,
  onDownloadUpdate,
  onCancelUpdateDownload,
  onApplyUpdate,
  onImportRelease,
  onClearSharedRelease,
  onNotify,
}: AboutSettingsSectionProps) {
  const [pickingReleaseFile, setPickingReleaseFile] = useState(false);
  const [exportingDiag, setExportingDiag] = useState(false);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [updateActionBusy, setUpdateActionBusy] = useState(false);
  const [importPanelOpen, setImportPanelOpen] = useState(false);
  const [importPackagePath, setImportPackagePath] = useState("");
  const [importManifestPath, setImportManifestPath] = useState("");
  const [importingRelease, setImportingRelease] = useState(false);

  // About page 5-click "LO" tribute easter egg state
  const logoClickTimesRef = useRef<number[]>([]);
  const [showLoEasterEgg, setShowLoEasterEgg] = useState(false);

  const handleAboutLogoClick = () => {
    const now = Date.now();
    const recent = logoClickTimesRef.current.filter((t) => now - t <= 2000);
    recent.push(now);
    logoClickTimesRef.current = recent;
    if (recent.length >= 5) {
      logoClickTimesRef.current = [];
      setShowLoEasterEgg(true);
    }
  };

  const handleExportDiagnostics = async () => {
    if (exportingDiag) return;
    if (!isTauriRuntime()) {
      onNotify("诊断日志导出需在桌面客户端中运行");
      return;
    }
    setExportingDiag(true);
    try {
      const day = new Date().toISOString().slice(0, 10);
      const outPath = await limesApi.pickSaveWithFilter(
        `limes-diagnostics-${day}.zip`,
        "导出诊断日志",
        "ZIP 压缩包",
        ["zip"],
      );
      if (!outPath) return;
      const res = await limesApi.exportDiagnosticLogs(outPath);
      onNotify(`已导出诊断日志（共 ${res.files_included} 项）`);
    } catch (err) {
      onNotify(`导出诊断日志失败：${String(err)}`, "error");
    } finally {
      setExportingDiag(false);
    }
  };

  const currentVer = updateStatus?.current_version ?? "0.1.1";
  const available = updateStatus?.available_update ?? null;
  const shared = updateStatus?.shared_release ?? null;
  const phase = updateStatus?.download_phase ?? "idle";
  const dlBytes = updateStatus?.downloaded_bytes ?? 0;
  const totalBytes = updateStatus?.total_bytes || available?.file_size || 0;
  const dlPercent =
    totalBytes > 0 ? Math.min(100, Math.round((dlBytes / totalBytes) * 100)) : 0;

  const handleCheckClick = async () => {
    setCheckingUpdate(true);
    try {
      await onCheckUpdates();
    } finally {
      setCheckingUpdate(false);
    }
  };

  const handleDownloadClick = async () => {
    setUpdateActionBusy(true);
    try {
      await onDownloadUpdate();
    } finally {
      setUpdateActionBusy(false);
    }
  };

  const handleApplyClick = async () => {
    setUpdateActionBusy(true);
    try {
      await onApplyUpdate();
    } finally {
      setUpdateActionBusy(false);
    }
  };

  const handlePickInstaller = async () => {
    if (pickingReleaseFile) return;
    if (!isTauriRuntime()) {
      onNotify("选择安装包需在桌面客户端中运行");
      return;
    }
    setPickingReleaseFile(true);
    try {
      const picked = await limesApi.pickUpdateInstallerFile();
      if (picked) setImportPackagePath(picked);
    } catch (err) {
      onNotify(`选择安装包失败：${String(err)}`, "error");
    } finally {
      setPickingReleaseFile(false);
    }
  };

  const handlePickManifest = async () => {
    if (pickingReleaseFile) return;
    if (!isTauriRuntime()) {
      onNotify("选择更新清单需在桌面客户端中运行");
      return;
    }
    setPickingReleaseFile(true);
    try {
      const picked = await limesApi.pickUpdateManifestFile();
      if (picked) setImportManifestPath(picked);
    } catch (err) {
      onNotify(`选择更新清单失败：${String(err)}`, "error");
    } finally {
      setPickingReleaseFile(false);
    }
  };

  const handleSubmitImport = async () => {
    const pkg = importPackagePath.trim();
    const mf = importManifestPath.trim();
    if (!pkg || !mf) {
      onNotify("请先选择安装包与对应的更新清单文件", "error");
      return;
    }
    if (!/\.(exe|msi)$/i.test(pkg)) {
      onNotify("安装包文件须为 .exe 或 .msi 格式", "error");
      return;
    }
    if (!/\.json$/i.test(mf)) {
      onNotify("更新清单文件须为 .json 格式", "error");
      return;
    }
    setImportingRelease(true);
    try {
      const ok = await onImportRelease(pkg, mf);
      if (ok) {
        setImportPanelOpen(false);
        setImportPackagePath("");
        setImportManifestPath("");
      }
    } finally {
      setImportingRelease(false);
    }
  };

  return (
    <div className="space-y-8">
      <section className="flex flex-wrap items-center justify-between gap-4 border-b border-[var(--lm-border-subtle)] pb-6">
        <div className="flex min-w-0 items-center gap-4">
          <button
            type="button"
            onClick={handleAboutLogoClick}
            aria-label="Rete"
            className="inline-flex shrink-0 items-center justify-center rounded-2xl transition-transform active:scale-[0.95] focus:outline-none focus-visible:ring-2 focus-visible:ring-[var(--lm-brand)]/40"
          >
            <BrandLogo size="lg" />
          </button>
          <div className="min-w-0">
            <div className="flex items-center gap-2">
              <h2 className="text-base font-semibold text-[var(--lm-text-primary)]">
                Rete
              </h2>
              <span className="rounded bg-[var(--lm-surface)] px-1.5 py-0.5 font-mono text-[11px] text-[var(--lm-text-secondary)]">
                v{currentVer}
              </span>
            </div>
            <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
              局域网即时通讯客户端
            </p>
          </div>
        </div>
        <button
          type="button"
          disabled={checkingUpdate}
          onClick={() => void handleCheckClick()}
          className={`${ACTION_BUTTON_CLASS} gap-1.5`}
        >
          <RefreshCw
            size={13}
            strokeWidth={1.75}
            className={checkingUpdate ? "animate-spin" : ""}
          />
          {checkingUpdate ? "检查中..." : "检查更新"}
        </button>
      </section>

      {/* Section 1: 局域网软件更新 */}
      <section>
        <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
          软件更新
        </h2>

        {available ? (
          <div className="space-y-3 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-canvas-subtle)] p-4">
            <div className="flex flex-wrap items-start justify-between gap-3">
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-2">
                  <ArrowUpCircle
                    size={16}
                    strokeWidth={1.75}
                    className="shrink-0 text-[var(--lm-brand-text)]"
                  />
                  <span className="text-sm font-semibold text-[var(--lm-text-primary)]">
                    发现新版本 v{available.version}
                  </span>
                  <span className="inline-flex items-center gap-1 rounded bg-[#E8F8E7] px-1.5 py-0.5 text-[10px] font-medium text-[#1D7F14] dark:bg-[#1D3521] dark:text-[#6CD368]">
                    <ShieldCheck size={11} strokeWidth={1.75} />
                    已通过安全校验
                  </span>
                </div>
                <p className="mt-1 min-w-0 [overflow-wrap:anywhere] text-xs text-[var(--lm-text-muted)]">
                  {available.file_name} · {formatBytes(available.file_size)}
                  {updateStatus && updateStatus.available_seeder_count > 0
                    ? ` · 局域网内 ${updateStatus.available_seeder_count} 台设备可获取`
                    : ""}
                </p>
              </div>

              {phase === "ready_to_install" ? (
                <button
                  type="button"
                  disabled={updateActionBusy}
                  onClick={() => void handleApplyClick()}
                  className="inline-flex h-8 shrink-0 items-center gap-1.5 rounded-md bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
                >
                  <RotateCcw size={13} strokeWidth={1.75} />
                  {updateActionBusy ? "准备重启..." : "立即重启更新"}
                </button>
              ) : phase === "downloading" || phase === "verifying" ? (
                <button
                  type="button"
                  disabled={updateActionBusy}
                  onClick={() => {
                    if (updateActionBusy) return;
                    setUpdateActionBusy(true);
                    void onCancelUpdateDownload().finally(() =>
                      setUpdateActionBusy(false),
                    );
                  }}
                  className={ACTION_BUTTON_CLASS}
                >
                  暂停
                </button>
              ) : (
                <button
                  type="button"
                  disabled={updateActionBusy}
                  onClick={() => void handleDownloadClick()}
                  className="inline-flex h-8 shrink-0 items-center gap-1.5 rounded-md bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
                >
                  <Download size={13} strokeWidth={1.75} />
                  {phase === "failed" ? "重试获取" : "获取更新"}
                </button>
              )}
            </div>

            {available.changelog.trim() ? (
              <div className="rounded-md bg-[var(--lm-surface-elevated)] px-3 py-2.5 text-xs leading-relaxed whitespace-pre-wrap text-[var(--lm-text-secondary)] [overflow-wrap:anywhere]">
                {available.changelog}
              </div>
            ) : null}

            {phase === "downloading" || phase === "verifying" ? (
              <div className="space-y-1.5">
                <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-[var(--lm-text-secondary)] tabular-nums">
                  <span>
                    {phase === "verifying"
                      ? "下载完成，正在进行安全校验..."
                      : "正在从局域网获取安装包..."}
                  </span>
                  <span>
                    {formatBytes(dlBytes)} / {formatBytes(totalBytes)} ({dlPercent}%)
                  </span>
                </div>
                <div className="h-1.5 w-full overflow-hidden rounded-full bg-[var(--lm-surface)]">
                  <div
                    style={{
                      width: `${phase === "verifying" ? 100 : dlPercent}%`,
                    }}
                    className="h-full rounded-full bg-[var(--lm-brand)] transition-all duration-150"
                  />
                </div>
              </div>
            ) : null}

            {phase === "ready_to_install" ? (
              <div className="flex items-center gap-2 rounded-md bg-[#E8F8E7]/70 px-3 py-2 text-xs text-[#1D7F14] dark:bg-[#1D3521]/70 dark:text-[#6CD368]">
                <CheckCircle2 size={14} strokeWidth={1.75} className="shrink-0" />
                <span>
                  安装包已就绪并通过安全校验。点击「立即重启更新」前将自动保存本地数据，再启动安装程序。
                </span>
              </div>
            ) : null}

            {phase === "failed" && updateStatus?.last_error ? (
              <div className="flex items-start gap-2 rounded-md bg-[#FDECEC] px-3 py-2 text-xs text-[#D83931] dark:bg-[#3A1E20] dark:text-[#FF827D]">
                <AlertCircle size={14} strokeWidth={1.75} className="mt-0.5 shrink-0" />
                <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">
                  {updateStatus.last_error}
                </span>
              </div>
            ) : null}
          </div>
        ) : (
          <div className="flex items-center justify-between gap-4 rounded-lg border border-[var(--lm-border-subtle)] bg-[var(--lm-canvas-subtle)] px-4 py-3.5 text-xs">
            <div className="flex min-w-0 items-center gap-2 text-[var(--lm-text-secondary)]">
              <CheckCircle2
                size={15}
                strokeWidth={1.75}
                className="shrink-0 text-[#2EA121]"
              />
              <span>当前已是局域网内最新版本（v{currentVer}）</span>
            </div>
          </div>
        )}
      </section>

      {/* Section 2: 局域网内部分发安装包 */}
      <section>
        <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
          局域网版本分发
        </h2>
        <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
          <div className="py-4">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-2 text-[13.5px] text-[var(--lm-text-primary)]">
                  <span>分享已校验的新版本安装包</span>
                  {shared ? (
                    <span className="inline-flex items-center gap-1 rounded bg-[var(--lm-brand-soft)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--lm-brand-text)]">
                      <Share2 size={10} strokeWidth={1.75} />
                      正在分享 v{shared.version}
                    </span>
                  ) : null}
                </div>
                <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                  导入新版本安装包与配套更新清单，通过安全校验后自动向在线同事推送更新提示
                </p>
              </div>
              <div className="flex shrink-0 items-center gap-2">
                {shared ? (
                  <button
                    type="button"
                    disabled={updateActionBusy}
                    onClick={() => {
                      if (updateActionBusy) return;
                      setUpdateActionBusy(true);
                      void onClearSharedRelease().finally(() =>
                        setUpdateActionBusy(false),
                      );
                    }}
                    className={`${ACTION_BUTTON_CLASS} gap-1.5 text-[#D83931] dark:text-[#FF827D]`}
                  >
                    <Trash2 size={13} strokeWidth={1.75} />
                    停止分享
                  </button>
                ) : null}
                <button
                  type="button"
                  onClick={() => setImportPanelOpen((v) => !v)}
                  className={`${ACTION_BUTTON_CLASS} gap-1.5`}
                >
                  <Upload size={13} strokeWidth={1.75} />
                  {importPanelOpen ? "收起" : "导入安装包"}
                </button>
              </div>
            </div>

            {shared ? (
              <div className="mt-3 flex flex-wrap items-center justify-between gap-2 rounded-md bg-[var(--lm-canvas-subtle)] px-3 py-2 text-xs text-[var(--lm-text-secondary)]">
                <div className="flex min-w-0 items-center gap-2">
                  <FileCheck2
                    size={14}
                    strokeWidth={1.75}
                    className="shrink-0 text-[#2EA121]"
                  />
                  <span className="truncate font-medium text-[var(--lm-text-primary)]">
                    {shared.file_name}
                  </span>
                  <span className="shrink-0 text-[11px] text-[var(--lm-text-muted)]">
                    {formatBytes(shared.file_size)}
                  </span>
                </div>
                <span className="shrink-0 text-[11px] text-[#1D7F14] dark:text-[#6CD368]">
                  已通过安全校验
                </span>
              </div>
            ) : null}

            {importPanelOpen ? (
              <div className="mt-3 space-y-3 rounded-lg bg-[var(--lm-canvas-subtle)] p-4">
                <div className="space-y-2">
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-xs text-[var(--lm-text-secondary)]">
                      1. 新版本安装包（.exe / .msi）
                    </span>
                    <button
                      type="button"
                      onClick={() => void handlePickInstaller()}
                      className={ACTION_BUTTON_CLASS}
                    >
                      选择安装包
                    </button>
                  </div>
                  <input
                    value={importPackagePath}
                    onChange={(e) => setImportPackagePath(e.target.value)}
                    placeholder="选择本地安装包路径"
                    className="h-8 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-2.5 font-mono text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
                  />
                </div>

                <div className="space-y-2">
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-xs text-[var(--lm-text-secondary)]">
                      2. 配套更新清单（.limes-release.json）
                    </span>
                    <button
                      type="button"
                      onClick={() => void handlePickManifest()}
                      className={ACTION_BUTTON_CLASS}
                    >
                      选择清单
                    </button>
                  </div>
                  <input
                    value={importManifestPath}
                    onChange={(e) => setImportManifestPath(e.target.value)}
                    placeholder="选择对应的更新清单文件路径"
                    className="h-8 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-2.5 font-mono text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
                  />
                </div>

                <div className="flex flex-wrap items-center justify-between gap-3 pt-1">
                  <span className="text-[11px] text-[var(--lm-text-muted)]">
                    仅通过安全校验的官方安装包允许在局域网内分发
                  </span>
                  <button
                    type="button"
                    disabled={
                      importingRelease ||
                      !importPackagePath.trim() ||
                      !importManifestPath.trim()
                    }
                    onClick={() => void handleSubmitImport()}
                    className="inline-flex h-8 shrink-0 items-center justify-center rounded-md bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
                  >
                    {importingRelease ? "校验中..." : "校验并开启分享"}
                  </button>
                </div>
              </div>
            ) : null}
          </div>
        </div>
      </section>

      {/* Section 3: 设备与诊断 */}
      <section>
        <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
          设备与诊断
        </h2>
        <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)] text-[13px]">
          <div className="flex items-center justify-between gap-4 py-3.5">
            <span className="text-[var(--lm-text-secondary)]">
              当前版本
            </span>
            <span className="font-mono text-xs text-[var(--lm-text-primary)]">
              {currentVer}
            </span>
          </div>
          <div className="flex items-center justify-between gap-4 py-3.5">
            <span className="text-[var(--lm-text-secondary)]">
              本机设备
            </span>
            <span className="truncate text-right text-[var(--lm-text-primary)]">
              {selfProfile.device_name}
            </span>
          </div>
          <div className="flex flex-wrap items-center justify-between gap-2 py-3.5">
            <span className="text-[var(--lm-text-secondary)]">
              通信地址
            </span>
            <span className="min-w-0 break-all text-right font-mono text-xs text-[var(--lm-text-primary)]">
              {networkStatus.quic_addr}
            </span>
          </div>
          <div className="flex items-center justify-between gap-4 py-3.5">
            <div className="min-w-0">
              <div className="text-[var(--lm-text-primary)]">
                诊断日志
              </div>
              <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                导出网络状态与运行日志，用于排查连接问题
              </p>
            </div>
            <button
              type="button"
              disabled={exportingDiag}
              onClick={() => void handleExportDiagnostics()}
              className={`${ACTION_BUTTON_CLASS} gap-1.5`}
            >
              <FileDown size={13} strokeWidth={1.75} />
              {exportingDiag ? "导出中..." : "导出诊断日志"}
            </button>
          </div>
        </div>
      </section>

      {/* Minimalist Tribute Quote (1969 ARPANET) */}
      <footer className="pt-4 pb-6">
        <figure
          className="mx-auto max-w-md"
          style={{
            fontFamily:
              'Georgia, "Kaiti SC", "STKaiti", "KaiTi", "Songti SC", serif',
          }}
        >
          <blockquote className="text-center text-[13.5px] leading-7 text-[var(--lm-text-secondary)] italic">
            “1969 年，加州大学洛杉矶分校与斯坦福研究院通过电话专线实现了第一次计算机通讯。这是现代互联网的开端。”
          </blockquote>
          <figcaption className="mt-3 text-right text-[12px] tracking-wide text-[var(--lm-text-muted)] italic">
            Rete · by Z
          </figcaption>
        </figure>
        {showLoEasterEgg ? (
          <p
            className="animate-lm-fade-in mt-5 text-center text-[12px] tracking-wide text-[var(--lm-text-muted)] italic"
            style={{
              fontFamily:
                'Georgia, "Kaiti SC", "STKaiti", "KaiTi", "Songti SC", serif',
            }}
          >
            1969.10.29 · &ldquo;LO&rdquo; — 致敬每一次纯粹的连接
          </p>
        ) : null}
      </footer>
    </div>
  );
}
