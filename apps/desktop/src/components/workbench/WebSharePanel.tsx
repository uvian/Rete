import { useCallback, useEffect, useRef, useState } from "react";
import {
  Check,
  ClipboardPaste,
  Clock,
  Copy,
  ExternalLink,
  FileUp,
  FolderSearch,
  Laptop,
  MessageSquareText,
  Network,
  Plus,
  Power,
  QrCode,
  RefreshCw,
  Send,
  Smartphone,
  Trash2,
  UploadCloud,
  X,
} from "lucide-react";
import { useDropZone, useDropZoneSuspended } from "../../contexts/DropZoneContext";
import {
  isNoClipboardImageError,
  MAX_PASTE_IMAGE_BYTES,
  useClipboardPasteFiles,
} from "../../hooks/useClipboardPasteFiles";
import { formatBytes } from "../../lib/format";
import { isTauriRuntime, limesApi } from "../../lib/ipc";
import type {
  NetworkStatusDto,
  SharedWebTextDto,
  WebShareStatusDto,
} from "../../types/limes";

interface WebSharePanelProps {
  networkStatus: NetworkStatusDto;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

const TTL_OPTIONS = [10, 15, 30, 60];
const LIMIT_MB_OPTIONS = [100, 512, 1024];
const MAX_WEB_SHARE_TEXT_BYTES = 64 * 1024;
const MAX_WEB_SHARE_TEXT_ITEMS = 50;

interface PendingShareFile {
  path: string;
  name: string;
  sizeBytes: number;
}

function fileNameFromPath(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

function formatCountdown(secs: number): string {
  const safe = Math.max(0, Math.floor(secs));
  const m = Math.floor(safe / 60);
  const s = safe % 60;
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

function formatClockTime(ms: number): string {
  const d = new Date(ms || 0);
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}:${String(d.getSeconds()).padStart(2, "0")}`;
}

function utf8ByteLength(text: string): number {
  return new TextEncoder().encode(text).length;
}

export function WebSharePanel({ networkStatus, onNotify }: WebSharePanelProps) {
  const dropZoneSuspended = useDropZoneSuspended();
  const [status, setStatus] = useState<WebShareStatusDto | null>(null);
  const statusRef = useRef<WebShareStatusDto | null>(null);
  statusRef.current = status;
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
  const [pendingFiles, setPendingFiles] = useState<PendingShareFile[]>([]);
  const pendingFilesRef = useRef<PendingShareFile[]>([]);
  pendingFilesRef.current = pendingFiles;
  const [textDraft, setTextDraft] = useState("");
  const [sendingText, setSendingText] = useState(false);
  const [sendingClipboardText, setSendingClipboardText] = useState(false);
  const [removingTextIds, setRemovingTextIds] = useState<Set<string>>(() => new Set());
  const [copiedTextId, setCopiedTextId] = useState<string | null>(null);
  const copyTextTimerRef = useRef<number | null>(null);
  const seenPhoneTextIdsRef = useRef<Set<string>>(new Set());
  const phoneTextSessionKeyRef = useRef<string | null>(null);

  useEffect(() => {
    return () => {
      if (copyTextTimerRef.current !== null) {
        window.clearTimeout(copyTextTimerRef.current);
      }
    };
  }, []);

  const syncPhoneTextNotifications = useCallback(
    (next: WebShareStatusDto) => {
      if (!next.active) {
        seenPhoneTextIdsRef.current.clear();
        phoneTextSessionKeyRef.current = null;
        return;
      }
      const sessionKey = `${next.port ?? ""}:${next.expires_at_ms ?? ""}`;
      const phoneTextIds = next.shared_texts
        .filter((item) => item.direction === "phone_to_desktop")
        .map((item) => item.text_id);

      if (phoneTextSessionKeyRef.current !== sessionKey) {
        phoneTextSessionKeyRef.current = sessionKey;
        seenPhoneTextIdsRef.current = new Set(phoneTextIds);
        return;
      }

      let hasNewPhoneText = false;
      for (const id of phoneTextIds) {
        if (!seenPhoneTextIdsRef.current.has(id)) {
          seenPhoneTextIdsRef.current.add(id);
          hasNewPhoneText = true;
        }
      }
      if (hasNewPhoneText) {
        onNotify("收到手机发来的新文字");
      }
    },
    [onNotify],
  );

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
            shared_texts: [],
          },
        );
        if (!selectedIpRef.current && previewIps[0]) {
          setSelectedIp(previewIps[0].ip);
        }
        return;
      }

      const next = await limesApi.getWebShareStatus();
      syncPhoneTextNotifications(next);
      setStatus(next);
      setLocalCountdown(next.remaining_secs);
      if (next.selected_ip) {
        setSelectedIp(next.selected_ip);
      } else if (!selectedIpRef.current && next.available_ips.length > 0) {
        setSelectedIp(next.available_ips[0].ip);
      }
    } catch (err) {
      onNotify(`获取扫码互传状态失败：${String(err)}`, "error");
    } finally {
      if (manual) setRefreshing(false);
    }
  }, [networkStatus.nics, onNotify, syncPhoneTextNotifications]);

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
        const mockStatus: WebShareStatusDto = {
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
          shared_texts: [],
        };
        syncPhoneTextNotifications(mockStatus);
        setStatus(mockStatus);
        onNotify("扫码互传已开启");
        return;
      }

      const next = await limesApi.startWebShare({
        ttlMinutes,
        maxUploadMb,
        preferredIp: selectedIp || null,
      });
      syncPhoneTextNotifications(next);
      setStatus(next);
      setLocalCountdown(next.remaining_secs);
      if (next.selected_ip) setSelectedIp(next.selected_ip);

      const queued = pendingFilesRef.current;
      if (queued.length > 0) {
        const addedPaths: string[] = [];
        const skippedNames: string[] = [];
        let latestStatus = next;
        for (const item of queued) {
          try {
            latestStatus = await limesApi.webShareAddFiles([item.path]);
            addedPaths.push(item.path);
          } catch {
            skippedNames.push(item.name);
          }
        }
        setStatus(latestStatus);
        setPendingFiles([]);
        if (skippedNames.length > 0 && addedPaths.length > 0) {
          const preview = skippedNames.slice(0, 3).join("、");
          onNotify(
            `扫码互传服务已开启，已加入 ${addedPaths.length} 个文件；已跳过 ${skippedNames.length} 个已删除或无法读取的文件（${preview}${skippedNames.length > 3 ? " 等" : ""}）`,
            "error",
          );
        } else if (skippedNames.length > 0) {
          onNotify(
            `扫码互传服务已开启，但待分享队列中的 ${skippedNames.length} 个文件均已删除或无法读取，请重新添加`,
            "error",
          );
        } else {
          onNotify(
            `扫码互传服务已开启，已自动加入 ${addedPaths.length} 个待分享文件`,
          );
        }
      } else {
        onNotify("扫码互传服务已开启，手机扫码即可互传文件与文字");
      }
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
        setStatus((prev) => {
          const next = prev
            ? {
                ...prev,
                active: false,
                url: null,
                qr_svg: null,
                port: null,
                remaining_secs: 0,
                shared_files: [],
                received_files: [],
                shared_texts: [],
              }
            : prev;
          if (next) syncPhoneTextNotifications(next);
          return next;
        });
        setTextDraft("");
        onNotify("扫码互传已停止");
        return;
      }
      const next = await limesApi.stopWebShare();
      syncPhoneTextNotifications(next);
      setStatus(next);
      setTextDraft("");
      onNotify("扫码互传服务已关闭");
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

  const enqueueShareFiles = useCallback(
    async (
      items: PendingShareFile[],
      opts?: { fromClipboardImage?: boolean },
    ) => {
      if (items.length === 0) return;
      const uniqueMap = new Map<string, PendingShareFile>();
      for (const item of items) {
        if (item.path && !uniqueMap.has(item.path)) {
          uniqueMap.set(item.path, item);
        }
      }
      const uniqueItems = Array.from(uniqueMap.values());
      if (uniqueItems.length === 0) return;

      if (statusRef.current?.active && isTauriRuntime()) {
        setAddingFiles(true);
        try {
          const next = await limesApi.webShareAddFiles(
            uniqueItems.map((f) => f.path),
          );
          setStatus(next);
          onNotify(
            opts?.fromClipboardImage
              ? "已将剪贴板图片加入手机下载列表"
              : `已添加 ${uniqueItems.length} 个文件供手机下载`,
          );
        } catch (err) {
          onNotify(String(err), "error");
        } finally {
          setAddingFiles(false);
        }
        return;
      }

      const seen = new Set(pendingFilesRef.current.map((p) => p.path));
      const additions = uniqueItems.filter((item) => !seen.has(item.path));

      if (additions.length === 0) {
        onNotify("所选文件已在待分享队列中");
        return;
      }

      pendingFilesRef.current = [...pendingFilesRef.current, ...additions];
      setPendingFiles((prev) => {
        const existing = new Set(prev.map((p) => p.path));
        const merged = additions.filter((item) => !existing.has(item.path));
        return merged.length > 0 ? [...prev, ...merged] : prev;
      });

      onNotify(
        opts?.fromClipboardImage
          ? "已将剪贴板图片暂存至待分享队列，开启后自动加入"
          : `已暂存 ${additions.length} 个文件至待分享队列，开启后自动加入`,
      );
    },
    [onNotify],
  );

  const handleIncomingPaths = useCallback(
    async (rawPaths: string[]) => {
      if (rawPaths.length === 0 || !isTauriRuntime()) return;
      try {
        const inspected = await limesApi.inspectDroppedPaths(rawPaths);
        const files = inspected.filter((item) => !item.is_dir);
        const hasDirs = inspected.some((item) => item.is_dir);
        if (hasDirs) {
          if (files.length === 0) {
            onNotify(
              "暂不支持直接分享文件夹，请拖入单个或多个文件",
              "error",
            );
            return;
          }
          onNotify("已跳过文件夹（暂不支持直接分享文件夹，请拖入单个或多个文件）");
        }
        if (files.length === 0) return;
        await enqueueShareFiles(
          files.map((f) => ({
            path: f.path,
            name: f.name,
            sizeBytes: f.total_bytes,
          })),
        );
      } catch (err) {
        onNotify(`读取文件信息失败：${String(err)}`, "error");
      }
    },
    [enqueueShareFiles, onNotify],
  );

  const handlePastedTempImage = useCallback(
    async (bytes?: number[] | null, fileName?: string | null, silentIfMissing = false) => {
      if (!isTauriRuntime()) return;
      try {
        const savedPath = await limesApi.saveClipboardImageTemp({
          bytes: bytes ?? null,
          fileName: fileName ?? null,
        });
        let sizeBytes = bytes?.length ?? 0;
        let name = fileNameFromPath(savedPath);
        try {
          const [meta] = await limesApi.inspectDroppedPaths([savedPath]);
          if (meta) {
            name = meta.name;
            sizeBytes = meta.total_bytes;
          }
        } catch {
          // Non-fatal; fallback to derived filename.
        }
        await enqueueShareFiles([{ path: savedPath, name, sizeBytes }], {
          fromClipboardImage: true,
        });
      } catch (err) {
        if (silentIfMissing && isNoClipboardImageError(err)) return;
        onNotify(`保存剪贴板图片失败：${String(err)}`, "error");
      }
    },
    [enqueueShareFiles, onNotify],
  );

  const { isDragging } = useDropZone({
    id: "web-share-panel",
    priority: 50,
    enabled: isTauriRuntime(),
    onDropPaths: (paths) => {
      void handleIncomingPaths(paths);
    },
  });

  useClipboardPasteFiles({
    enabled: isTauriRuntime() && !dropZoneSuspended,
    ignoreOpenModals: true,
    preferFilePathsFirst: true,
    onPastePaths: async (paths) => {
      await handleIncomingPaths(paths);
    },
    onPasteImage: async (image) => {
      if (image.blob.size > MAX_PASTE_IMAGE_BYTES) {
        onNotify("剪贴板图片超过 20 MB，请保存为文件后添加", "error");
        return;
      }
      const buf = await image.blob.arrayBuffer();
      await handlePastedTempImage(
        Array.from(new Uint8Array(buf)),
        image.fileName,
        false,
      );
    },
    onTryNativeImageFallback: async () => {
      await handlePastedTempImage(null, null, true);
    },
  });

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

  const sendTextContent = useCallback(
    async (raw: string, opts?: { clearDraft?: boolean; fromClipboard?: boolean }) => {
      if (!raw.trim()) {
        onNotify("请输入要发送的文字", "error");
        return false;
      }
      if (utf8ByteLength(raw) > MAX_WEB_SHARE_TEXT_BYTES) {
        onNotify("文字内容超过单条上限（64 KB）", "error");
        return false;
      }
      if (!isTauriRuntime()) {
        const mockItem: SharedWebTextDto = {
          text_id: `mock-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
          content: raw,
          direction: "desktop_to_phone",
          created_at_ms: Date.now(),
        };
        setStatus((prev) =>
          prev
            ? {
                ...prev,
                shared_texts: [mockItem, ...prev.shared_texts].slice(
                  0,
                  MAX_WEB_SHARE_TEXT_ITEMS,
                ),
              }
            : prev,
        );
        if (opts?.clearDraft) setTextDraft("");
        onNotify(
          opts?.fromClipboard ? "已发送剪贴板文字到手机" : "文字已发送到手机",
        );
        return true;
      }

      const next = await limesApi.webShareAddText(raw);
      syncPhoneTextNotifications(next);
      setStatus(next);
      if (opts?.clearDraft) setTextDraft("");
      onNotify(
        opts?.fromClipboard ? "已发送剪贴板文字到手机" : "文字已发送到手机",
      );
      return true;
    },
    [onNotify, syncPhoneTextNotifications],
  );

  const handleSendText = async () => {
    if (sendingText || sendingClipboardText || !status?.active) return;
    setSendingText(true);
    try {
      await sendTextContent(textDraft, { clearDraft: true });
    } catch (err) {
      onNotify(String(err), "error");
    } finally {
      setSendingText(false);
    }
  };

  const handleSendClipboardText = async () => {
    if (sendingText || sendingClipboardText || !status?.active) return;
    setSendingClipboardText(true);
    try {
      let clipText: string | null = null;
      if (isTauriRuntime()) {
        clipText = await limesApi.readClipboardPlainText();
      } else if (navigator.clipboard?.readText) {
        try {
          clipText = await navigator.clipboard.readText();
        } catch {
          clipText = null;
        }
      }
      if (!clipText || !clipText.trim()) {
        onNotify("当前剪贴板没有可发送的文字");
        return;
      }
      await sendTextContent(clipText, { fromClipboard: true });
    } catch (err) {
      onNotify(String(err), "error");
    } finally {
      setSendingClipboardText(false);
    }
  };

  const handleCopySharedText = async (item: SharedWebTextDto) => {
    try {
      if (isTauriRuntime()) {
        await limesApi.copyPlainText(item.content);
      } else if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(item.content);
      }
      setCopiedTextId(item.text_id);
      if (copyTextTimerRef.current !== null) {
        window.clearTimeout(copyTextTimerRef.current);
      }
      copyTextTimerRef.current = window.setTimeout(() => {
        setCopiedTextId(null);
      }, 1600);
      onNotify("已复制文字内容");
    } catch (err) {
      onNotify(`复制失败：${String(err)}`, "error");
    }
  };

  const handleRemoveSharedText = async (textId: string) => {
    if (removingTextIds.has(textId)) return;
    if (!isTauriRuntime()) {
      setStatus((prev) =>
        prev
          ? {
              ...prev,
              shared_texts: prev.shared_texts.filter(
                (t) => t.text_id !== textId,
              ),
            }
          : prev,
      );
      return;
    }
    setRemovingTextIds((prev) => new Set(prev).add(textId));
    try {
      const next = await limesApi.webShareRemoveText(textId);
      syncPhoneTextNotifications(next);
      setStatus(next);
    } catch (err) {
      onNotify(String(err), "error");
    } finally {
      setRemovingTextIds((prev) => {
        const next = new Set(prev);
        next.delete(textId);
        return next;
      });
    }
  };

  const availableIps = status?.available_ips ?? [];
  const isActive = Boolean(status?.active);
  const totalPendingBytes = pendingFiles.reduce(
    (sum, item) => sum + item.sizeBytes,
    0,
  );

  return (
    <div className="relative mx-auto max-w-4xl space-y-5 pb-6">
      {isDragging ? (
        <div className="pointer-events-none fixed inset-6 z-40 flex flex-col items-center justify-center rounded-xl border-2 border-dashed border-[var(--lm-brand)] bg-[var(--lm-brand-soft)]/92 backdrop-blur-xs">
          <UploadCloud
            size={32}
            strokeWidth={1.75}
            className="mb-2 text-[var(--lm-brand-text)]"
          />
          <p className="text-sm font-medium text-[var(--lm-text-primary)]">
            {isActive ? "松开鼠标添加到扫码分享" : "松开鼠标加入待分享队列"}
          </p>
          <p className="mt-1 text-xs text-[var(--lm-text-secondary)]">
            {isActive
              ? "支持单个或多个文件，添加后手机扫码立即可下"
              : "开启扫码互传后将自动加入手机下载列表"}
          </p>
        </div>
      ) : null}
      {/* Header */}
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <div className="flex min-w-0 flex-wrap items-center gap-2">
            <h2 className="min-w-0 truncate text-base font-semibold text-[var(--lm-text-primary)]">
              扫码互传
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
            手机免装应用，扫码打开局域网临时网页即可与电脑双向传文件与文字，到期自动关闭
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
              开启扫码互传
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

          {pendingFiles.length > 0 ? (
            <div className="space-y-2.5 rounded-lg border border-[var(--lm-brand)]/30 bg-[var(--lm-brand-soft)]/60 p-3.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex min-w-0 items-center gap-2 text-xs">
                  <FileUp
                    size={15}
                    strokeWidth={1.75}
                    className="shrink-0 text-[var(--lm-brand-text)]"
                  />
                  <span className="font-medium text-[var(--lm-text-primary)]">
                    待分享队列（{pendingFiles.length} 个文件）
                  </span>
                  <span className="text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                    {formatBytes(totalPendingBytes)}
                  </span>
                </div>
                <div className="flex shrink-0 items-center gap-1.5">
                  <button
                    type="button"
                    disabled={busy || availableIps.length === 0}
                    onClick={() => void handleStart()}
                    className="inline-flex h-7 items-center gap-1 rounded-md border border-[var(--lm-brand)]/35 bg-[var(--lm-surface-elevated)] px-2.5 text-[11px] font-medium text-[var(--lm-brand-text)] transition hover:bg-[var(--lm-hover)] disabled:opacity-50"
                  >
                    <QrCode size={12} strokeWidth={1.75} />
                    开启并加入
                  </button>
                  <button
                    type="button"
                    onClick={() => setPendingFiles([])}
                    className="inline-flex h-7 items-center rounded-md px-2 text-[11px] font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  >
                    清空
                  </button>
                </div>
              </div>
              <div className="max-h-32 space-y-1 overflow-y-auto pr-0.5">
                {pendingFiles.map((file) => (
                  <div
                    key={file.path}
                    className="flex min-w-0 items-center justify-between gap-2 rounded-md bg-[var(--lm-surface-elevated)]/90 px-2.5 py-1.5 text-xs"
                  >
                    <div className="min-w-0 flex-1 truncate text-[var(--lm-text-primary)]" title={file.path}>
                      {file.name}
                    </div>
                    <div className="flex shrink-0 items-center gap-2">
                      <span className="text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                        {formatBytes(file.sizeBytes)}
                      </span>
                      <button
                        type="button"
                        onClick={() =>
                          setPendingFiles((prev) =>
                            prev.filter((item) => item.path !== file.path),
                          )
                        }
                        aria-label={`移除 ${file.name}`}
                        className="inline-flex h-5 w-5 items-center justify-center rounded text-[var(--lm-text-muted)] hover:bg-rose-500/10 hover:text-rose-500"
                      >
                        <X size={12} strokeWidth={1.75} />
                      </button>
                    </div>
                  </div>
                ))}
              </div>
            </div>
          ) : null}

          <div className="rounded-lg bg-[var(--lm-surface)] px-3.5 py-2.5 text-xs leading-relaxed text-[var(--lm-text-muted)]">
            开启后会生成一次性局域网二维码，手机与电脑处于同一局域网即可双向互传文字、上传照片或文档到接收目录，或下载电脑端添加的文件；关闭后链接与临时文字立即清空失效。
            <span className="mt-1 block text-[11px] text-[var(--lm-text-secondary)]">
              支持拖拽文件至此，或按 Ctrl+V 粘贴文件 / 截图（未开启时将暂存至待分享队列）
            </span>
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

          {/* Right: Bidirectional Text & File Lists */}
          <div className="flex min-w-0 flex-col gap-4 lg:col-span-7">
            {/* Bidirectional Text Share */}
            <section className="flex min-w-0 flex-col gap-3 rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-4">
              <div className="flex items-center justify-between gap-2">
                <div className="flex min-w-0 items-center gap-2">
                  <MessageSquareText
                    size={16}
                    strokeWidth={1.75}
                    className="shrink-0 text-[var(--lm-brand-text)]"
                  />
                  <h3 className="truncate text-[13px] font-semibold text-[var(--lm-text-primary)]">
                    文字互传
                  </h3>
                </div>
                <span className="shrink-0 text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                  {status?.shared_texts.length
                    ? `${status.shared_texts.length} 条 · 关闭自动清空`
                    : "仅内存暂存 · 关闭自动清空"}
                </span>
              </div>

              <div className="space-y-2">
                <textarea
                  value={textDraft}
                  onChange={(e) => setTextDraft(e.target.value)}
                  onKeyDown={(e) => {
                    if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
                      e.preventDefault();
                      void handleSendText();
                    }
                  }}
                  rows={2}
                  placeholder="输入或粘贴文字发送给手机（Ctrl+Enter 发送）"
                  className="w-full resize-none rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] px-3 py-2 text-xs leading-relaxed text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:border-[var(--lm-brand)] focus:outline-none"
                />
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                    单条上限 64 KB · 最多保留 50 条
                  </span>
                  <div className="flex shrink-0 items-center gap-2">
                    <button
                      type="button"
                      disabled={sendingText || sendingClipboardText}
                      onClick={() => void handleSendClipboardText()}
                      title="直接读取系统剪贴板文字并发送到手机"
                      className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] px-3 text-xs font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] disabled:opacity-50"
                    >
                      <ClipboardPaste size={14} strokeWidth={1.75} />
                      {sendingClipboardText ? "读取中..." : "发剪贴板"}
                    </button>
                    <button
                      type="button"
                      disabled={
                        sendingText ||
                        sendingClipboardText ||
                        !textDraft.trim()
                      }
                      onClick={() => void handleSendText()}
                      title="发送文字到手机 (Ctrl+Enter)"
                      className="inline-flex h-8 items-center gap-1.5 rounded-lg bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-50"
                    >
                      <Send size={13} strokeWidth={1.75} />
                      {sendingText ? "发送中..." : "发送"}
                    </button>
                  </div>
                </div>
              </div>

              {status?.shared_texts.length ? (
                <div className="max-h-72 space-y-2 overflow-y-auto pr-0.5">
                  {status.shared_texts.map((item) => {
                    const isPhoneToDesktop =
                      item.direction === "phone_to_desktop";
                    const isCopied = copiedTextId === item.text_id;
                    return (
                      <div
                        key={item.text_id}
                        className="space-y-2 rounded-lg border border-[var(--lm-border-subtle)] bg-[var(--lm-surface)] p-3"
                      >
                        <div className="flex items-center justify-between gap-2">
                          <div className="flex min-w-0 items-center gap-2">
                            <span
                              className={`inline-flex items-center rounded-full px-2 py-0.5 text-[10.5px] font-medium ${
                                isPhoneToDesktop
                                  ? "bg-emerald-500/12 text-emerald-600 dark:text-emerald-400"
                                  : "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                              }`}
                            >
                              {isPhoneToDesktop ? "手机 → 电脑" : "电脑 → 手机"}
                            </span>
                            <span className="text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                              {formatClockTime(item.created_at_ms)}
                            </span>
                          </div>
                          <div className="flex shrink-0 items-center gap-1">
                            <button
                              type="button"
                              onClick={() => void handleCopySharedText(item)}
                              title="复制该条文字"
                              className={`inline-flex h-7 items-center gap-1 rounded-md px-2 text-[11px] font-medium transition ${
                                isCopied
                                  ? "bg-emerald-500/12 text-emerald-600 dark:text-emerald-400"
                                  : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                              }`}
                            >
                              {isCopied ? (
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
                            <button
                              type="button"
                              disabled={removingTextIds.has(item.text_id)}
                              onClick={() =>
                                void handleRemoveSharedText(item.text_id)
                              }
                              title="删除该条文字"
                              aria-label="删除该条文字"
                              className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-muted)] transition hover:bg-rose-500/10 hover:text-rose-500 disabled:opacity-45"
                            >
                              <Trash2 size={13} strokeWidth={1.75} />
                            </button>
                          </div>
                        </div>
                        <div className="max-h-28 overflow-y-auto whitespace-pre-wrap break-words text-xs leading-relaxed text-[var(--lm-text-primary)] select-text">
                          {item.content}
                        </div>
                      </div>
                    );
                  })}
                </div>
              ) : (
                <div className="rounded-lg bg-[var(--lm-surface)] px-3 py-3 text-center text-xs text-[var(--lm-text-muted)]">
                  发送或手机传来的文字将显示在此处，会话结束后自动销毁不落盘
                </div>
              )}
            </section>

            {/* Desktop -> Phone */}
            <section className="flex min-w-0 flex-col gap-3 rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-4">
              <div className="space-y-1">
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
                    className="inline-flex h-8 shrink-0 items-center gap-1 rounded-lg border border-[var(--lm-brand)]/30 bg-[var(--lm-brand-soft)] px-3 text-xs font-medium text-[var(--lm-brand-text)] transition hover:bg-[var(--lm-brand)]/18 disabled:opacity-50"
                  >
                    <Plus size={14} strokeWidth={1.75} />
                    {addingFiles ? "添加中..." : "添加文件"}
                  </button>
                </div>
                <p className="pl-6 text-[11px] text-[var(--lm-text-muted)]">
                  支持拖拽文件至此，或按 Ctrl+V 粘贴文件 / 截图
                </p>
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
