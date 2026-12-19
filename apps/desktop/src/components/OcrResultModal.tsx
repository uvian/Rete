import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  AlertCircle,
  Check,
  Copy,
  FolderOpen,
  List,
  Loader2,
  RefreshCw,
  ScanText,
  Send,
  Text,
  X,
} from "lucide-react";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import type { OcrRecognizeResponseDto } from "../types/limes";

export interface OcrTargetRequest {
  fileName: string;
  localPath?: string | null;
  casHash?: string | null;
  previewSrc?: string | null;
}

interface OcrResultModalProps {
  target: OcrTargetRequest | null;
  onClose: () => void;
  onInsertToChat?: (text: string) => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

export function OcrResultModal({
  target,
  onClose,
  onInsertToChat,
  onNotify,
}: OcrResultModalProps) {
  const [loading, setLoading] = useState(false);
  const [result, setResult] = useState<OcrRecognizeResponseDto | null>(null);
  const [editableText, setEditableText] = useState("");
  const [viewMode, setViewMode] = useState<"full" | "lines">("full");
  const [copiedAll, setCopiedAll] = useState(false);
  const [openingModelDir, setOpeningModelDir] = useState(false);
  const [previewUrl, setPreviewUrl] = useState<string | null>(null);
  const requestSeqRef = useRef(0);
  const previewTimerRef = useRef<number | null>(null);
  const copiedTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      requestSeqRef.current += 1;
      if (previewTimerRef.current !== null) {
        window.clearTimeout(previewTimerRef.current);
      }
      if (copiedTimerRef.current !== null) {
        window.clearTimeout(copiedTimerRef.current);
      }
    };
  }, []);

  const runOcr = useCallback(async (req: OcrTargetRequest) => {
    const seq = ++requestSeqRef.current;
    if (previewTimerRef.current !== null) {
      window.clearTimeout(previewTimerRef.current);
      previewTimerRef.current = null;
    }
    setLoading(true);
    setCopiedAll(false);

    if (!isTauriRuntime()) {
      previewTimerRef.current = window.setTimeout(() => {
        previewTimerRef.current = null;
        if (seq !== requestSeqRef.current) return;
        const mockText =
          "地下室配筋校审意见汇总\n1. 主楼负二层剪力墙配筋率需核对\n2. 消防水池顶板标高已按最新建筑图调整";
        setResult({
          status: "ok",
          full_text: mockText,
          lines: mockText.split("\n").map((line, i) => ({
            text: line,
            confidence: 0.96 - i * 0.01,
            box_points: [
              [0, i * 28],
              [280, i * 28],
              [280, i * 28 + 22],
              [0, i * 28 + 22],
            ],
          })),
          elapsed_ms: 142,
          image_width: 960,
          image_height: 540,
          model_dir: "assets/models/ocr",
          missing_files: [],
          message: null,
        });
        setEditableText(mockText);
        setLoading(false);
      }, 280);
      return;
    }

    try {
      const resp = await limesApi.recognizeImageOcr({
        path: req.localPath ?? null,
        casHash: req.casHash ?? null,
      });
      if (seq !== requestSeqRef.current) return;
      setResult(resp);
      setEditableText(resp.full_text);
    } catch (err) {
      if (seq !== requestSeqRef.current) return;
      setResult({
        status: "error",
        full_text: "",
        lines: [],
        elapsed_ms: 0,
        image_width: 0,
        image_height: 0,
        model_dir: "assets/models/ocr",
        missing_files: [],
        message: `识别失败：${String(err)}`,
      });
      setEditableText("");
    } finally {
      if (seq === requestSeqRef.current) setLoading(false);
    }
  }, []);

  useEffect(() => {
    if (!target) {
      setResult(null);
      setEditableText("");
      setPreviewUrl(null);
      return;
    }

    setPreviewUrl(target.previewSrc ?? null);
    void runOcr(target);

    if (!target.previewSrc && isTauriRuntime()) {
      let active = true;
      if (target.casHash) {
        void limesApi
          .readCasMediaByHash(target.casHash)
          .then((src) => {
            if (active && src) setPreviewUrl(src);
          })
          .catch(() => {});
      } else if (target.localPath) {
        void limesApi
          .readImageThumbnail(target.localPath, 320)
          .then((src) => {
            if (active && src) setPreviewUrl(src);
          })
          .catch(() => {});
      }
      return () => {
        active = false;
      };
    }
  }, [target, runOcr]);

  useEffect(() => {
    if (!target) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [target, onClose]);

  if (!target || typeof document === "undefined") return null;

  const handleCopyText = async (
    text: string,
    label = "已复制全部识别文字",
  ): Promise<boolean> => {
    if (!text.trim()) return false;
    try {
      if (isTauriRuntime()) {
        await limesApi.copyPlainText(text);
      } else if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(text);
      }
      onNotify(label);
      return true;
    } catch (err) {
      onNotify(`复制失败：${String(err)}`, "error");
      return false;
    }
  };

  const handleCopyAll = async () => {
    const ok = await handleCopyText(editableText, "已复制全部识别文字");
    if (!ok) return;
    setCopiedAll(true);
    if (copiedTimerRef.current !== null) {
      window.clearTimeout(copiedTimerRef.current);
    }
    copiedTimerRef.current = window.setTimeout(() => {
      copiedTimerRef.current = null;
      setCopiedAll(false);
    }, 1800);
  };

  const handleOpenModelDir = async () => {
    if (openingModelDir) return;
    if (!isTauriRuntime()) {
      onNotify("请在桌面客户端中打开本地目录");
      return;
    }
    setOpeningModelDir(true);
    try {
      const dir = await limesApi.openOcrModelDir();
      onNotify(`已打开模型目录：${dir}`);
    } catch (err) {
      onNotify(`打开目录失败：${String(err)}`, "error");
    } finally {
      setOpeningModelDir(false);
    }
  };

  const hasText = editableText.trim().length > 0;

  return createPortal(
    <div
      className="fixed inset-0 z-[70] flex items-center justify-center bg-black/50 p-3 backdrop-blur-[2px] sm:p-6"
      onClick={onClose}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label="识别图片文字"
        className="flex max-h-[86vh] w-full max-w-2xl min-w-0 flex-col overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        {/* Header */}
        <header className="flex h-13 shrink-0 items-center justify-between gap-3 border-b border-[var(--lm-border)] px-4">
          <div className="flex min-w-0 items-center gap-2.5">
            <span className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]">
              <ScanText size={16} strokeWidth={1.75} />
            </span>
            <div className="min-w-0">
              <h2 className="truncate text-sm font-semibold text-[var(--lm-text-primary)]">
                识别文字
              </h2>
              <p className="truncate text-[11px] text-[var(--lm-text-muted)]">
                {target.fileName}
                {result?.status === "ok" && !loading
                  ? ` · 共 ${result.lines.length} 行 · ${result.elapsed_ms} ms`
                  : ""}
              </p>
            </div>
          </div>

          <div className="flex shrink-0 items-center gap-1.5">
            {result?.status === "ok" && result.lines.length > 0 ? (
              <div className="inline-flex rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] p-0.5">
                <button
                  type="button"
                  onClick={() => setViewMode("full")}
                  className={`inline-flex h-7 items-center gap-1 rounded-md px-2 text-[11.5px] font-medium transition ${
                    viewMode === "full"
                      ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-text-primary)] shadow-2xs"
                      : "text-[var(--lm-text-muted)] hover:text-[var(--lm-text-primary)]"
                  }`}
                >
                  <Text size={13} strokeWidth={1.75} />
                  全文
                </button>
                <button
                  type="button"
                  onClick={() => setViewMode("lines")}
                  className={`inline-flex h-7 items-center gap-1 rounded-md px-2 text-[11.5px] font-medium transition ${
                    viewMode === "lines"
                      ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-text-primary)] shadow-2xs"
                      : "text-[var(--lm-text-muted)] hover:text-[var(--lm-text-primary)]"
                  }`}
                >
                  <List size={13} strokeWidth={1.75} />
                  逐行
                </button>
              </div>
            ) : null}

            <button
              type="button"
              onClick={onClose}
              className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-[var(--lm-text-muted)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              aria-label="关闭"
            >
              <X size={16} strokeWidth={1.75} />
            </button>
          </div>
        </header>

        {/* Body */}
        <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-4 sm:flex-row">
          {/* Compact image preview */}
          {previewUrl ? (
            <div className="flex shrink-0 flex-col items-center justify-center overflow-hidden rounded-lg border border-[var(--lm-border-subtle)] bg-[var(--lm-surface)] p-2 sm:w-44">
              <img
                src={previewUrl}
                alt={target.fileName}
                className="max-h-36 w-auto max-w-full rounded object-contain sm:max-h-64"
              />
            </div>
          ) : null}

          {/* Result / status stage */}
          <div className="flex min-h-[220px] min-w-0 flex-1 flex-col">
            {loading ? (
              <div className="flex flex-1 flex-col items-center justify-center gap-2.5 rounded-lg border border-[var(--lm-border-subtle)] bg-[var(--lm-surface)] p-6 text-center">
                <Loader2
                  size={22}
                  strokeWidth={1.75}
                  className="animate-spin text-[var(--lm-brand-text)]"
                />
                <div className="text-xs font-medium text-[var(--lm-text-primary)]">
                  正在识别图片中的文字...
                </div>
                <p className="text-[11px] text-[var(--lm-text-muted)]">
                  首次使用会按需加载本地识别模型，稍候片刻即可完成
                </p>
              </div>
            ) : result?.status === "missing_models" ? (
              <div className="flex flex-1 flex-col justify-between gap-4 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] p-4">
                <div className="space-y-2.5">
                  <div className="flex items-start gap-2.5">
                    <AlertCircle
                      size={18}
                      strokeWidth={1.75}
                      className="mt-0.5 shrink-0 text-amber-500"
                    />
                    <div className="min-w-0 space-y-1">
                      <h3 className="text-xs font-semibold text-[var(--lm-text-primary)]">
                        未检测到本地文字识别模型文件
                      </h3>
                      <p className="text-xs leading-relaxed text-[var(--lm-text-secondary)]">
                        聊天与文件传输不受影响。如需启用本地图片文字识别，请将以下模型文件放入模型目录：
                      </p>
                    </div>
                  </div>

                  <div className="rounded-md border border-[var(--lm-border-subtle)] bg-[var(--lm-surface-elevated)] px-3 py-2 text-[11.5px] text-[var(--lm-text-secondary)] [overflow-wrap:anywhere]">
                    <div className="text-[10.5px] text-[var(--lm-text-muted)]">
                      模型目录
                    </div>
                    <div className="mt-0.5 font-mono text-[11px] text-[var(--lm-text-primary)]">
                      {result.model_dir}
                    </div>
                  </div>

                  <div className="space-y-1">
                    <div className="text-[11px] font-medium text-[var(--lm-text-muted)]">
                      缺少文件（{result.missing_files.length} 项）
                    </div>
                    <ul className="space-y-1">
                      {result.missing_files.map((file) => (
                        <li
                          key={file}
                          className="rounded bg-[var(--lm-surface-elevated)] px-2.5 py-1 font-mono text-[11px] text-[var(--lm-text-secondary)] [overflow-wrap:anywhere]"
                        >
                          {file}
                        </li>
                      ))}
                    </ul>
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    disabled={openingModelDir}
                    onClick={() => void handleOpenModelDir()}
                    className="inline-flex h-8 items-center gap-1.5 rounded-lg bg-[var(--lm-brand)] px-3 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-50"
                  >
                    <FolderOpen size={14} strokeWidth={1.75} />
                    打开模型目录
                  </button>
                  <button
                    type="button"
                    onClick={() => void runOcr(target)}
                    className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-3 text-xs font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  >
                    <RefreshCw size={14} strokeWidth={1.75} />
                    重新检测
                  </button>
                </div>
              </div>
            ) : result?.status === "error" || result?.status === "disabled" ? (
              <div className="flex flex-1 flex-col items-center justify-center gap-3 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] p-6 text-center">
                <AlertCircle
                  size={22}
                  strokeWidth={1.75}
                  className="text-rose-500"
                />
                <p className="max-w-md text-xs leading-relaxed text-[var(--lm-text-secondary)] [overflow-wrap:anywhere]">
                  {result.message || "无法完成文字识别"}
                </p>
                <button
                  type="button"
                  onClick={() => void runOcr(target)}
                  className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-3 text-xs font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)]"
                >
                  <RefreshCw size={14} strokeWidth={1.75} />
                  重试
                </button>
              </div>
            ) : !hasText ? (
              <div className="flex flex-1 flex-col items-center justify-center gap-2 rounded-lg border border-[var(--lm-border-subtle)] bg-[var(--lm-surface)] p-6 text-center">
                <ScanText
                  size={22}
                  strokeWidth={1.75}
                  className="text-[var(--lm-text-muted)] opacity-60"
                />
                <div className="text-xs font-medium text-[var(--lm-text-secondary)]">
                  未在图片中检测到可识别的文字
                </div>
                <p className="text-[11px] text-[var(--lm-text-muted)]">
                  建议选择文字清晰、对比度较高的图片重试
                </p>
              </div>
            ) : viewMode === "full" ? (
              <div className="flex min-h-0 flex-1 flex-col gap-1.5">
                <textarea
                  value={editableText}
                  onChange={(e) => setEditableText(e.target.value)}
                  spellCheck={false}
                  aria-label="识别出的文字内容"
                  className="min-h-[220px] w-full flex-1 resize-none rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] p-3 text-[13px] leading-relaxed text-[var(--lm-text-primary)] select-text focus:border-[var(--lm-brand)] focus:outline-none"
                />
                <div className="text-[11px] text-[var(--lm-text-muted)]">
                  可直接拖动鼠标框选任意片段复制，或修改错字后一键复制全部
                </div>
              </div>
            ) : (
              <div className="flex min-h-[220px] flex-1 flex-col gap-1.5 overflow-y-auto rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] p-2">
                {result?.lines.map((line, idx) => (
                  <div
                    key={`${idx}-${line.text.slice(0, 12)}`}
                    className="group flex items-start justify-between gap-2 rounded-md border border-transparent bg-[var(--lm-surface-elevated)] px-2.5 py-2 transition hover:border-[var(--lm-border)]"
                  >
                    <div className="min-w-0 flex-1 select-text text-[13px] leading-relaxed text-[var(--lm-text-primary)] whitespace-pre-wrap [overflow-wrap:anywhere]">
                      {line.text}
                    </div>
                    <button
                      type="button"
                      onClick={() => void handleCopyText(line.text, "已复制该行文字")}
                      className="inline-flex h-7 shrink-0 items-center gap-1 rounded-md px-2 text-[11px] text-[var(--lm-text-muted)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                    >
                      <Copy size={13} strokeWidth={1.75} />
                      复制
                    </button>
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>

        {/* Footer */}
        <footer className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-t border-[var(--lm-border)] px-4 py-3">
          <button
            type="button"
            disabled={loading}
            onClick={() => void runOcr(target)}
            className="inline-flex h-8 items-center gap-1.5 rounded-lg px-2.5 text-xs font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] disabled:opacity-40"
          >
            <RefreshCw size={14} strokeWidth={1.75} />
            重新识别
          </button>

          <div className="flex items-center gap-2">
            {onInsertToChat && hasText ? (
              <button
                type="button"
                onClick={() => {
                  onInsertToChat(editableText);
                  onClose();
                }}
                className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] px-3 text-xs font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              >
                <Send size={13} strokeWidth={1.75} />
                插入到输入框
              </button>
            ) : null}

            <button
              type="button"
              disabled={!hasText || loading}
              onClick={() => void handleCopyAll()}
              className="inline-flex h-8 items-center gap-1.5 rounded-lg bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-40"
            >
              {copiedAll ? (
                <>
                  <Check size={14} strokeWidth={1.75} />
                  已复制全部
                </>
              ) : (
                <>
                  <Copy size={14} strokeWidth={1.75} />
                  复制全部
                </>
              )}
            </button>
          </div>
        </footer>
      </div>
    </div>,
    document.body,
  );
}
