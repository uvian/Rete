import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  ArrowLeft,
  Check,
  CheckSquare,
  ChevronRight,
  Download,
  ExternalLink,
  Eye,
  EyeOff,
  File,
  FileArchive,
  FileImage,
  FileSpreadsheet,
  FileText,
  Folder,
  FolderOpen,
  FolderPlus,
  FolderSearch,
  HardDrive,
  HardDriveDownload,
  KeyRound,
  Lock,
  Pause,
  Pencil,
  Play,
  RefreshCw,
  Search,
  Square,
  Trash2,
  UploadCloud,
  Users,
  X,
} from "lucide-react";
import { useDropZone } from "../../contexts/DropZoneContext";
import {
  CONNECTION_META,
  formatBytes,
  formatTimestamp,
} from "../../lib/format";
import { isTauriRuntime, limesApi } from "../../lib/ipc";
import type {
  GroupDto,
  LiveTransferProgress,
  LocalShareCabinetDto,
  PeerDto,
  RemoteShareCabinetDto,
  ShareEntryDto,
  ShareVisibility,
  TransferDto,
} from "../../types/limes";
import { Avatar } from "../ui/Avatar";
import { Tooltip } from "../ui/Tooltip";
import { useEscapeClose } from "../../lib/useEscapeClose";

const MAX_SHARE_NAME_BYTES = 96;
const MAX_SHARE_PASSCODE_BYTES = 64;
const UTF8_ENCODER = new TextEncoder();

function utf8ByteLen(value: string): number {
  return UTF8_ENCODER.encode(value).length;
}

interface ShareCabinetPanelProps {
  peers: PeerDto[];
  groups: GroupDto[];
  transfers: TransferDto[];
  liveProgress: Record<string, LiveTransferProgress>;
  refreshSignal: number;
  onRefreshTransfers: () => Promise<void>;
  onOpenTransferCenter: () => void;
  onRevealFile: (path: string) => Promise<void>;
  onOpenFile: (path: string) => Promise<void>;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

type ShareSubTab = "discover" | "mine";

interface EditorFormState {
  shareId: string | null;
  name: string;
  rootPath: string;
  enabled: boolean;
  visibility: ShareVisibility;
  allowedUserIds: string[];
  allowedGroupIds: string[];
  hasExistingPasscode: boolean;
  passcodeMode: "keep" | "clear" | "set";
  passcodeValue: string;
}

function fileIconForName(name: string) {
  const lower = name.toLowerCase();
  if (/\.(png|jpe?g|webp|gif|bmp|svg|ico)$/.test(lower)) return FileImage;
  if (/\.(xlsx?|csv|ods)$/.test(lower)) return FileSpreadsheet;
  if (/\.(zip|rar|7z|tar|gz|tgz)$/.test(lower)) return FileArchive;
  if (/\.(pdf|docx?|pptx?|txt|md|json|xml|yaml|yml|log)$/.test(lower)) {
    return FileText;
  }
  return File;
}

function formatEntryDate(ms: number): string {
  if (!ms) return "—";
  return formatTimestamp(ms);
}

export function ShareCabinetPanel({
  peers,
  groups,
  transfers,
  liveProgress,
  refreshSignal,
  onRefreshTransfers,
  onOpenTransferCenter,
  onRevealFile,
  onOpenFile,
  onNotify,
}: ShareCabinetPanelProps) {
  const [subTab, setSubTab] = useState<ShareSubTab>("discover");
  const [localCabinets, setLocalCabinets] = useState<LocalShareCabinetDto[]>(
    [],
  );
  const [remoteCabinets, setRemoteCabinets] = useState<RemoteShareCabinetDto[]>(
    [],
  );
  const [discovering, setDiscovering] = useState(false);
  const [busyIds, setBusyIds] = useState<Set<string>>(() => new Set());

  // Local Cabinet Add/Edit Modal
  const [editor, setEditor] = useState<EditorFormState | null>(null);
  const [savingEditor, setSavingEditor] = useState(false);
  const [pickingDir, setPickingDir] = useState(false);
  const [showEditorPasscode, setShowEditorPasscode] = useState(false);
  const [pendingDelete, setPendingDelete] =
    useState<LocalShareCabinetDto | null>(null);

  // Remote Browser State
  const browseSeqRef = useRef(0);
  const [activeRemote, setActiveRemote] =
    useState<RemoteShareCabinetDto | null>(null);
  const [currentRelPath, setCurrentRelPath] = useState("");
  const [entries, setEntries] = useState<ShareEntryDto[]>([]);
  const [entriesTruncated, setEntriesTruncated] = useState(false);
  const [browsing, setBrowsing] = useState(false);
  const [browserError, setBrowserError] = useState<{
    code: string;
    message: string;
    retryAfterSecs: number | null;
  } | null>(null);
  const [cooldownSecs, setCooldownSecs] = useState(0);

  // Session passcode cache keyed by `${peer_device_id}:${share_id}`
  const [passcodeCache, setPasscodeCache] = useState<Record<string, string>>(
    {},
  );
  const [passcodeInput, setPasscodeInput] = useState("");
  const [showUnlockPasscode, setShowUnlockPasscode] = useState(false);
  const [needsPasscodePrompt, setNeedsPasscodePrompt] = useState(false);

  // Search & Batch selection inside active remote browser
  const [searchInput, setSearchInput] = useState("");
  const [activeSearchQuery, setActiveSearchQuery] = useState("");
  const [selectedRelPaths, setSelectedRelPaths] = useState<Set<string>>(
    () => new Set(),
  );
  const [pullingPaths, setPullingPaths] = useState<Set<string>>(
    () => new Set(),
  );
  const [batchPulling, setBatchPulling] = useState(false);
  // Maps `${peer_device_id}:${share_id}:${rel_path}` -> transfer_id
  const [sessionTransfers, setSessionTransfers] = useState<
    Record<string, string>
  >({});

  const selectablePeers = useMemo(
    () => peers.filter((p) => !p.is_self && !p.is_blocked),
    [peers],
  );

  const peerByUid = useMemo(() => {
    const map = new Map<string, PeerDto>();
    for (const p of peers) {
      map.set(p.user_id, p);
    }
    return map;
  }, [peers]);

  const transferById = useMemo(() => {
    const map = new Map<string, TransferDto>();
    for (const t of transfers) {
      map.set(t.transfer_id, t);
    }
    return map;
  }, [transfers]);

  const loadLocalCabinets = useCallback(async () => {
    if (!isTauriRuntime()) return;
    try {
      const list = await limesApi.listLocalShareCabinets();
      setLocalCabinets(list);
    } catch (err) {
      onNotify(`加载本地共享柜失败：${String(err)}`, "error");
    }
  }, [onNotify]);

  const loadRemoteCabinets = useCallback(
    async (activeProbe: boolean) => {
      if (!isTauriRuntime()) return;
      if (activeProbe) setDiscovering(true);
      try {
        const list = activeProbe
          ? await limesApi.discoverRemoteShareCabinets()
          : await limesApi.listRemoteShareCabinets();
        setRemoteCabinets(list);
      } catch (err) {
        if (activeProbe) {
          onNotify(`刷新局域网共享柜失败：${String(err)}`, "error");
        }
      } finally {
        if (activeProbe) setDiscovering(false);
      }
    },
    [onNotify],
  );

  useEffect(() => {
    void loadLocalCabinets();
    void loadRemoteCabinets(true);
  }, [loadLocalCabinets, loadRemoteCabinets]);

  useEffect(() => {
    if (refreshSignal === 0) return;
    void loadLocalCabinets();
    void loadRemoteCabinets(false);
  }, [refreshSignal, loadLocalCabinets, loadRemoteCabinets]);

  // Keep activeRemote metadata synced with latest discovered cabinet list
  useEffect(() => {
    if (!activeRemote) return;
    const latest = remoteCabinets.find(
      (c) =>
        c.peer_device_id === activeRemote.peer_device_id &&
        c.share_id === activeRemote.share_id,
    );
    if (latest && latest !== activeRemote) {
      setActiveRemote(latest);
    }
  }, [remoteCabinets, activeRemote]);

  // Rate-limit retry cooldown countdown
  useEffect(() => {
    if (cooldownSecs <= 0) return;
    const timer = window.setInterval(() => {
      setCooldownSecs((prev) => (prev > 1 ? prev - 1 : 0));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [cooldownSecs]);

  // Invalidate in-flight browse/search requests on unmount
  useEffect(() => {
    return () => {
      browseSeqRef.current += 1;
    };
  }, []);

  useEscapeClose(Boolean(editor) && !savingEditor, () => setEditor(null));
  useEscapeClose(Boolean(pendingDelete), () => setPendingDelete(null));

  const handleEditorDropPaths = useCallback(
    async (paths: string[]) => {
      if (!editor || savingEditor || paths.length === 0 || !isTauriRuntime()) {
        return;
      }
      try {
        const inspected = await limesApi.inspectDroppedPaths(paths);
        const dirs = inspected.filter((item) => item.is_dir);
        if (dirs.length === 0) {
          onNotify("共享柜仅支持拖入本地文件夹，请拖入文件夹", "error");
          return;
        }
        const firstDir = dirs[0];
        const folderName =
          firstDir.name ||
          firstDir.path
            .replace(/[\\/]+$/, "")
            .split(/[\\/]/)
            .pop() ||
          "共享文件夹";
        setEditor((prev) =>
          prev
            ? {
                ...prev,
                rootPath: firstDir.path,
                name: prev.name.trim() ? prev.name : folderName,
              }
            : prev,
        );
        onNotify(
          dirs.length > 1
            ? `已填入首个文件夹「${folderName}」`
            : `已填入共享文件夹「${folderName}」`,
        );
      } catch (err) {
        onNotify(`读取拖入路径失败：${String(err)}`, "error");
      }
    },
    [editor, onNotify, savingEditor],
  );

  const { isDragging: isEditorDragging } = useDropZone({
    id: "share-cabinet-editor-modal",
    priority: 100,
    enabled: isTauriRuntime() && Boolean(editor),
    onDropPaths: (paths) => {
      void handleEditorDropPaths(paths);
    },
  });

  const resetRemoteBrowserState = useCallback(() => {
    browseSeqRef.current += 1;
    setActiveRemote(null);
    setCurrentRelPath("");
    setSearchInput("");
    setActiveSearchQuery("");
    setEntries([]);
    setEntriesTruncated(false);
    setSelectedRelPaths(new Set());
    setBrowserError(null);
    setCooldownSecs(0);
    setPasscodeInput("");
    setShowUnlockPasscode(false);
    setNeedsPasscodePrompt(false);
    setBrowsing(false);
  }, []);

  // -------------------------------------------------------------------------
  // Local Cabinet Actions ("我的共享柜")
  // -------------------------------------------------------------------------

  const openCreateModal = async () => {
    if (pickingDir) return;
    let pickedPath = "";
    if (isTauriRuntime()) {
      setPickingDir(true);
      try {
        const dir = await limesApi.pickDirectory("选择要共享的本地文件夹");
        if (!dir) return;
        pickedPath = dir;
      } catch (err) {
        onNotify(`选择文件夹失败：${String(err)}`, "error");
        return;
      } finally {
        setPickingDir(false);
      }
    } else {
      pickedPath = "D:\\项目资料";
    }
    const folderName =
      pickedPath
        .replace(/[\\/]+$/, "")
        .split(/[\\/]/)
        .pop() || "共享文件夹";
    setShowEditorPasscode(false);
    setEditor({
      shareId: null,
      name: folderName,
      rootPath: pickedPath,
      enabled: true,
      visibility: "all_peers",
      allowedUserIds: [],
      allowedGroupIds: [],
      hasExistingPasscode: false,
      passcodeMode: "clear",
      passcodeValue: "",
    });
  };

  const openEditModal = (cab: LocalShareCabinetDto) => {
    setShowEditorPasscode(false);
    setEditor({
      shareId: cab.share_id,
      name: cab.name,
      rootPath: cab.root_path,
      enabled: cab.enabled,
      visibility: cab.visibility,
      allowedUserIds: [...cab.allowed_user_ids],
      allowedGroupIds: [...cab.allowed_group_ids],
      hasExistingPasscode: cab.has_passcode,
      passcodeMode: cab.has_passcode ? "keep" : "clear",
      passcodeValue: "",
    });
  };

  const handlePickEditorFolder = async () => {
    if (!editor || !isTauriRuntime() || pickingDir || savingEditor) return;
    setPickingDir(true);
    try {
      const dir = await limesApi.pickDirectory("选择要共享的本地文件夹");
      if (!dir) return;
      const folderName =
        dir
          .replace(/[\\/]+$/, "")
          .split(/[\\/]/)
          .pop() || editor.name;
      setEditor((prev) =>
        prev
          ? {
              ...prev,
              rootPath: dir,
              name: prev.name.trim() ? prev.name : folderName,
            }
          : prev,
      );
    } catch (err) {
      onNotify(`选择文件夹失败：${String(err)}`, "error");
    } finally {
      setPickingDir(false);
    }
  };

  const handleSaveEditor = async () => {
    if (!editor || savingEditor) return;
    const trimmedName = editor.name.trim();
    if (!editor.rootPath.trim()) {
      onNotify("请选择需要共享的本地文件夹", "error");
      return;
    }
    if (!trimmedName) {
      onNotify("请输入共享柜名称", "error");
      return;
    }
    if (utf8ByteLen(trimmedName) > MAX_SHARE_NAME_BYTES) {
      onNotify("共享柜名称过长，请精简后再保存", "error");
      return;
    }
    if (
      editor.visibility === "selected_targets" &&
      editor.allowedUserIds.length === 0 &&
      editor.allowedGroupIds.length === 0
    ) {
      onNotify("请至少选择一位同事或一个群组", "error");
      return;
    }
    const trimmedPasscode = editor.passcodeValue.trim();
    if (editor.passcodeMode === "set") {
      if (!trimmedPasscode) {
        onNotify("请输入访问口令，或切换为免口令访问", "error");
        return;
      }
      if (utf8ByteLen(trimmedPasscode) > MAX_SHARE_PASSCODE_BYTES) {
        onNotify("访问口令过长，请缩短后再保存", "error");
        return;
      }
    }

    setSavingEditor(true);
    try {
      if (!isTauriRuntime()) {
        const mock: LocalShareCabinetDto = {
          share_id: editor.shareId ?? `mock-${Date.now()}`,
          name: trimmedName,
          root_path: editor.rootPath.trim(),
          enabled: editor.enabled,
          root_available: true,
          visibility: editor.visibility,
          allowed_user_ids: editor.allowedUserIds,
          allowed_group_ids: editor.allowedGroupIds,
          has_passcode:
            editor.passcodeMode === "set" ||
            (editor.passcodeMode === "keep" && editor.hasExistingPasscode),
          file_count: 12,
          total_bytes: 28_400_000,
          created_at_ms: Date.now(),
          updated_at_ms: Date.now(),
        };
        setLocalCabinets((prev) =>
          editor.shareId
            ? prev.map((c) => (c.share_id === editor.shareId ? mock : c))
            : [...prev, mock],
        );
        setEditor(null);
        onNotify(editor.shareId ? "共享柜设置已更新" : "已开启只读共享柜");
        return;
      }

      await limesApi.upsertLocalShareCabinet({
        share_id: editor.shareId,
        name: trimmedName,
        root_path: editor.rootPath.trim(),
        enabled: editor.enabled,
        visibility: editor.visibility,
        allowed_user_ids: editor.allowedUserIds,
        allowed_group_ids: editor.allowedGroupIds,
        passcode_mode: editor.passcodeMode,
        passcode_value: editor.passcodeMode === "set" ? trimmedPasscode : null,
      });
      await loadLocalCabinets();
      setEditor(null);
      onNotify(editor.shareId ? "共享柜设置已保存" : "共享柜已创建并开启");
    } catch (err) {
      onNotify(String(err), "error");
    } finally {
      setSavingEditor(false);
    }
  };

  const withBusyId = async (id: string, fn: () => Promise<void>) => {
    setBusyIds((prev) => {
      const next = new Set(prev);
      next.add(id);
      return next;
    });
    try {
      await fn();
    } finally {
      setBusyIds((prev) => {
        const next = new Set(prev);
        next.delete(id);
        return next;
      });
    }
  };

  const handleToggleEnabled = async (cab: LocalShareCabinetDto) => {
    await withBusyId(cab.share_id, async () => {
      if (!isTauriRuntime()) {
        setLocalCabinets((prev) =>
          prev.map((c) =>
            c.share_id === cab.share_id ? { ...c, enabled: !c.enabled } : c,
          ),
        );
        return;
      }
      try {
        await limesApi.setLocalShareCabinetEnabled(cab.share_id, !cab.enabled);
        await loadLocalCabinets();
        onNotify(
          cab.enabled
            ? `已暂停共享「${cab.name}」`
            : `已恢复共享「${cab.name}」`,
        );
      } catch (err) {
        onNotify(String(err), "error");
      }
    });
  };

  const handleRefreshLocalStats = async (cab: LocalShareCabinetDto) => {
    await withBusyId(cab.share_id, async () => {
      if (!isTauriRuntime()) return;
      try {
        await limesApi.refreshLocalShareCabinetStats(cab.share_id);
        await loadLocalCabinets();
      } catch (err) {
        onNotify(String(err), "error");
      }
    });
  };

  const handleConfirmRemove = async () => {
    if (!pendingDelete) return;
    const target = pendingDelete;
    setPendingDelete(null);
    await withBusyId(target.share_id, async () => {
      if (!isTauriRuntime()) {
        setLocalCabinets((prev) =>
          prev.filter((c) => c.share_id !== target.share_id),
        );
        onNotify(`已移除共享柜「${target.name}」`);
        return;
      }
      try {
        await limesApi.removeLocalShareCabinet(target.share_id);
        await loadLocalCabinets();
        onNotify(`已停止并移除「${target.name}」（本地文件不受影响）`);
      } catch (err) {
        onNotify(String(err), "error");
      }
    });
  };

  // -------------------------------------------------------------------------
  // Remote Cabinet Browser Actions ("发现共享柜")
  // -------------------------------------------------------------------------

  const cabinetCacheKey = (cab: RemoteShareCabinetDto) =>
    `${cab.peer_device_id}:${cab.share_id}`;

  const fetchRemoteDirectory = useCallback(
    async (
      cab: RemoteShareCabinetDto,
      relPath: string,
      passcodeOverride?: string | null,
    ) => {
      if (!isTauriRuntime()) return;
      const seq = ++browseSeqRef.current;
      const cacheKey = `${cab.peer_device_id}:${cab.share_id}`;
      const code =
        passcodeOverride !== undefined
          ? passcodeOverride
          : (passcodeCache[cacheKey] ?? null);

      setBrowsing(true);
      setBrowserError(null);
      setSelectedRelPaths(new Set());
      setActiveSearchQuery("");

      try {
        const resp = await limesApi.browseRemoteShareDir({
          peerDeviceId: cab.peer_device_id,
          shareId: cab.share_id,
          relPath,
          passcode: code,
        });
        if (seq !== browseSeqRef.current) return;

        if (resp.error_code) {
          if (
            resp.error_code === "auth_required" ||
            resp.error_code === "invalid_passcode" ||
            resp.error_code === "rate_limited"
          ) {
            setNeedsPasscodePrompt(true);
          }
          if (resp.retry_after_secs && resp.retry_after_secs > 0) {
            setCooldownSecs(resp.retry_after_secs);
          }
          setBrowserError({
            code: resp.error_code,
            message: resp.error_message ?? "暂时无法访问该共享目录",
            retryAfterSecs: resp.retry_after_secs,
          });
          setEntries([]);
          setEntriesTruncated(false);
          return;
        }

        if (code && code.trim()) {
          setPasscodeCache((prev) => ({ ...prev, [cacheKey]: code.trim() }));
        }
        setCooldownSecs(0);
        setNeedsPasscodePrompt(false);
        setCurrentRelPath(resp.rel_path);
        setEntries(resp.entries);
        setEntriesTruncated(resp.truncated);
      } catch (err) {
        if (seq !== browseSeqRef.current) return;
        setBrowserError({
          code: "network",
          message: `连接对方共享柜失败：${String(err)}`,
          retryAfterSecs: null,
        });
        setEntries([]);
        setEntriesTruncated(false);
      } finally {
        if (seq === browseSeqRef.current) setBrowsing(false);
      }
    },
    [passcodeCache],
  );

  const openRemoteCabinet = (cab: RemoteShareCabinetDto) => {
    browseSeqRef.current += 1;
    setActiveRemote(cab);
    setCurrentRelPath("");
    setSearchInput("");
    setActiveSearchQuery("");
    setEntries([]);
    setEntriesTruncated(false);
    setSelectedRelPaths(new Set());
    setBrowserError(null);
    setCooldownSecs(0);
    setShowUnlockPasscode(false);

    const cacheKey = cabinetCacheKey(cab);
    const savedCode = passcodeCache[cacheKey];
    if (cab.requires_passcode && !savedCode) {
      setPasscodeInput("");
      setNeedsPasscodePrompt(true);
      return;
    }
    setNeedsPasscodePrompt(false);
    void fetchRemoteDirectory(cab, "", savedCode ?? null);
  };

  const handleUnlockSubmit = () => {
    if (!activeRemote || browsing || cooldownSecs > 0) return;
    const code = passcodeInput.trim();
    if (!code) {
      onNotify("请输入访问口令", "error");
      return;
    }
    void fetchRemoteDirectory(activeRemote, currentRelPath, code);
  };

  const handleSearchRemote = async () => {
    if (!activeRemote || !isTauriRuntime() || browsing) return;
    const q = searchInput.trim();
    if (!q) {
      void fetchRemoteDirectory(activeRemote, currentRelPath);
      return;
    }
    const seq = ++browseSeqRef.current;
    const cacheKey = cabinetCacheKey(activeRemote);
    const code = passcodeCache[cacheKey] ?? null;

    setBrowsing(true);
    setBrowserError(null);
    setSelectedRelPaths(new Set());
    try {
      const resp = await limesApi.searchRemoteShareFiles({
        peerDeviceId: activeRemote.peer_device_id,
        shareId: activeRemote.share_id,
        query: q,
        baseRelPath: currentRelPath,
        passcode: code,
        limit: 100,
      });
      if (seq !== browseSeqRef.current) return;
      if (resp.error_code) {
        if (
          resp.error_code === "auth_required" ||
          resp.error_code === "invalid_passcode" ||
          resp.error_code === "rate_limited"
        ) {
          setNeedsPasscodePrompt(true);
        }
        if (resp.retry_after_secs && resp.retry_after_secs > 0) {
          setCooldownSecs(resp.retry_after_secs);
        }
        setBrowserError({
          code: resp.error_code,
          message: resp.error_message ?? "检索失败",
          retryAfterSecs: resp.retry_after_secs,
        });
        setEntries([]);
        setEntriesTruncated(false);
        return;
      }
      setActiveSearchQuery(q);
      setEntries(resp.entries);
      setEntriesTruncated(resp.truncated);
    } catch (err) {
      if (seq !== browseSeqRef.current) return;
      setEntries([]);
      setEntriesTruncated(false);
      setBrowserError({
        code: "network",
        message: `搜索失败：${String(err)}`,
        retryAfterSecs: null,
      });
    } finally {
      if (seq === browseSeqRef.current) setBrowsing(false);
    }
  };

  const handlePullSingleFile = async (entry: ShareEntryDto) => {
    if (
      !activeRemote ||
      entry.is_dir ||
      !isTauriRuntime() ||
      pullingPaths.has(entry.rel_path)
    ) {
      return;
    }
    const cacheKey = cabinetCacheKey(activeRemote);
    const code = passcodeCache[cacheKey] ?? null;
    const rowKey = `${cacheKey}:${entry.rel_path}`;

    setPullingPaths((prev) => {
      const next = new Set(prev);
      next.add(entry.rel_path);
      return next;
    });
    try {
      const res = await limesApi.pullRemoteShareFile({
        peerDeviceId: activeRemote.peer_device_id,
        shareId: activeRemote.share_id,
        relPath: entry.rel_path,
        passcode: code,
      });
      setSessionTransfers((prev) => ({ ...prev, [rowKey]: res.transfer_id }));
      onNotify(`已开始下载「${res.file_name}」，可在传输中心查看进度`);
      void onRefreshTransfers();
    } catch (err) {
      onNotify(String(err), "error");
    } finally {
      setPullingPaths((prev) => {
        const next = new Set(prev);
        next.delete(entry.rel_path);
        return next;
      });
    }
  };

  const handleBatchPull = async () => {
    if (
      !activeRemote ||
      batchPulling ||
      selectedRelPaths.size === 0 ||
      !isTauriRuntime()
    ) {
      return;
    }
    const paths = Array.from(selectedRelPaths);
    const cacheKey = cabinetCacheKey(activeRemote);
    const code = passcodeCache[cacheKey] ?? null;

    setBatchPulling(true);
    setPullingPaths((prev) => {
      const next = new Set(prev);
      for (const p of paths) next.add(p);
      return next;
    });

    try {
      const results = await limesApi.pullRemoteShareFilesBatch({
        peerDeviceId: activeRemote.peer_device_id,
        shareId: activeRemote.share_id,
        relPaths: paths,
        passcode: code,
      });
      let okCount = 0;
      let failCount = 0;
      const nextTransfers: Record<string, string> = {};
      for (const item of results) {
        if (item.transfer_id) {
          okCount += 1;
          nextTransfers[`${cacheKey}:${item.rel_path}`] = item.transfer_id;
        } else {
          failCount += 1;
        }
      }
      setSessionTransfers((prev) => ({ ...prev, ...nextTransfers }));
      setSelectedRelPaths(new Set());
      if (failCount === 0) {
        onNotify(`已批量加入 ${okCount} 个下载任务`);
      } else {
        onNotify(
          `已加入 ${okCount} 个下载任务，${failCount} 个文件暂无法下载`,
          "error",
        );
      }
      void onRefreshTransfers();
    } catch (err) {
      onNotify(`批量下载失败：${String(err)}`, "error");
    } finally {
      setBatchPulling(false);
      setPullingPaths((prev) => {
        const next = new Set(prev);
        for (const p of paths) next.delete(p);
        return next;
      });
    }
  };

  const fileEntries = useMemo(
    () => entries.filter((e) => !e.is_dir),
    [entries],
  );
  const allFilesSelected =
    fileEntries.length > 0 &&
    fileEntries.every((e) => selectedRelPaths.has(e.rel_path));

  const toggleSelectAllFiles = () => {
    if (allFilesSelected) {
      setSelectedRelPaths(new Set());
    } else {
      setSelectedRelPaths(new Set(fileEntries.map((e) => e.rel_path)));
    }
  };

  const toggleSelectFile = (relPath: string) => {
    setSelectedRelPaths((prev) => {
      const next = new Set(prev);
      if (next.has(relPath)) next.delete(relPath);
      else next.add(relPath);
      return next;
    });
  };

  const breadcrumbs = useMemo(() => {
    if (!currentRelPath) return [];
    const parts = currentRelPath.split("/").filter(Boolean);
    return parts.map((label, idx) => ({
      label,
      relPath: parts.slice(0, idx + 1).join("/"),
    }));
  }, [currentRelPath]);

  const activeLocalCount = useMemo(
    () => localCabinets.filter((c) => c.enabled && c.root_available).length,
    [localCabinets],
  );

  // -------------------------------------------------------------------------
  // Render Helpers
  // -------------------------------------------------------------------------

  const renderRemoteBrowser = (cab: RemoteShareCabinetDto) => {
    const connMeta = CONNECTION_META[cab.connection_kind];
    const cacheKey = cabinetCacheKey(cab);
    const peerInfo = peerByUid.get(cab.peer_user_id);

    return (
      <div className="space-y-4">
        {/* Top Navigation Bar */}
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-4 py-3">
          <div className="flex min-w-0 items-center gap-3">
            <button
              type="button"
              onClick={resetRemoteBrowserState}
              className="inline-flex h-8 shrink-0 items-center gap-1 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] px-2.5 text-xs font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
            >
              <ArrowLeft size={14} strokeWidth={1.75} />
              返回列表
            </button>

            <Avatar
              name={cab.peer_display_name}
              avatarHash={peerInfo?.avatar_hash}
              size="sm"
            />
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="truncate text-[13.5px] font-semibold text-[var(--lm-text-primary)]">
                  {cab.name}
                </span>
                <span
                  className={`shrink-0 rounded px-1.5 py-0.5 text-[10px] font-medium ${connMeta.pillClass}`}
                >
                  {connMeta.shortLabel}
                </span>
                {cab.requires_passcode ? (
                  <span className="inline-flex shrink-0 items-center gap-0.5 rounded bg-amber-500/12 px-1.5 py-0.5 text-[10px] font-medium text-amber-700 dark:text-amber-300">
                    <Lock size={10} strokeWidth={1.75} />
                    口令保护
                  </span>
                ) : null}
              </div>
              <div className="truncate text-[11px] text-[var(--lm-text-muted)]">
                来自 {cab.peer_display_name}（{cab.peer_device_name}）· 仅读浏览
              </div>
            </div>
          </div>

          <button
            type="button"
            onClick={onOpenTransferCenter}
            className="inline-flex h-8 shrink-0 items-center gap-1.5 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] px-3 text-xs font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
          >
            <HardDriveDownload size={14} strokeWidth={1.75} />
            传输中心
          </button>
        </div>

        {needsPasscodePrompt ? (
          <div className="mx-auto max-w-md rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-6 text-center">
            <div className="mx-auto flex h-11 w-11 items-center justify-center rounded-full bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]">
              <KeyRound size={20} strokeWidth={1.75} />
            </div>
            <h3 className="mt-3 text-sm font-semibold text-[var(--lm-text-primary)]">
              需要输入访问口令
            </h3>
            <p className="mt-1 [overflow-wrap:anywhere] text-xs text-[var(--lm-text-muted)]">
              「{cab.name}」已启用口令验证，请输入对方提供的口令后继续浏览。
            </p>

            <div className="mt-4 flex flex-wrap items-center gap-2">
              <div className="relative min-w-[160px] flex-1">
                <input
                  type={showUnlockPasscode ? "text" : "password"}
                  value={passcodeInput}
                  onChange={(e) => setPasscodeInput(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") handleUnlockSubmit();
                  }}
                  placeholder="输入访问口令"
                  autoFocus
                  className="h-9 w-full rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] pr-9 pl-3 text-xs text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
                />
                <button
                  type="button"
                  onClick={() => setShowUnlockPasscode((v) => !v)}
                  aria-label={showUnlockPasscode ? "隐藏口令" : "显示口令"}
                  className="absolute top-1/2 right-2 -translate-y-1/2 rounded p-1 text-[var(--lm-text-muted)] hover:text-[var(--lm-text-primary)]"
                >
                  {showUnlockPasscode ? (
                    <EyeOff size={14} strokeWidth={1.75} />
                  ) : (
                    <Eye size={14} strokeWidth={1.75} />
                  )}
                </button>
              </div>
              <button
                type="button"
                disabled={browsing || cooldownSecs > 0}
                onClick={handleUnlockSubmit}
                className="inline-flex h-9 shrink-0 items-center justify-center rounded-lg bg-[var(--lm-brand)] px-4 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-50"
              >
                {browsing
                  ? "验证中..."
                  : cooldownSecs > 0
                    ? `请等待 ${cooldownSecs}s`
                    : "进入"}
              </button>
            </div>

            {browserError ? (
              <div className="mt-3 rounded-lg border border-rose-500/30 bg-rose-500/8 px-3 py-2 text-xs [overflow-wrap:anywhere] text-rose-600 dark:text-rose-400">
                {browserError.message}
                {cooldownSecs > 0 ? `（${cooldownSecs} 秒后可重试）` : ""}
              </div>
            ) : null}
          </div>
        ) : (
          <div className="overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)]">
            {/* Breadcrumb + Search + Batch Bar */}
            <div className="space-y-3 border-b border-[var(--lm-border-subtle)] px-4 py-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                {/* Breadcrumbs */}
                <nav
                  aria-label="目录导航"
                  className="flex min-w-0 flex-wrap items-center gap-1 text-xs"
                >
                  <button
                    type="button"
                    onClick={() => {
                      setSearchInput("");
                      void fetchRemoteDirectory(cab, "");
                    }}
                    className={`rounded-md px-2 py-1 font-medium transition ${
                      !currentRelPath && !activeSearchQuery
                        ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                        : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                    }`}
                  >
                    全部文件
                  </button>
                  {breadcrumbs.map((crumb, idx) => {
                    const isLast =
                      idx === breadcrumbs.length - 1 && !activeSearchQuery;
                    return (
                      <div
                        key={crumb.relPath}
                        className="flex min-w-0 items-center gap-1"
                      >
                        <ChevronRight
                          size={13}
                          strokeWidth={1.75}
                          className="shrink-0 text-[var(--lm-text-muted)]"
                        />
                        <button
                          type="button"
                          onClick={() => {
                            setSearchInput("");
                            void fetchRemoteDirectory(cab, crumb.relPath);
                          }}
                          className={`max-w-44 truncate rounded-md px-2 py-1 font-medium transition ${
                            isLast
                              ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                              : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                          }`}
                        >
                          {crumb.label}
                        </button>
                      </div>
                    );
                  })}
                </nav>

                {/* Search Input & Refresh */}
                <div className="flex min-w-0 items-center gap-2">
                  <div className="relative min-w-0 flex-1 sm:w-56 sm:flex-none">
                    <Search
                      size={13}
                      strokeWidth={1.75}
                      className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-[var(--lm-text-muted)]"
                    />
                    <input
                      value={searchInput}
                      onChange={(e) => setSearchInput(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") void handleSearchRemote();
                      }}
                      placeholder="按文件名搜索..."
                      className="h-8 w-full rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] pr-7 pl-8 text-xs text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
                    />
                    {searchInput || activeSearchQuery ? (
                      <button
                        type="button"
                        onClick={() => {
                          setSearchInput("");
                          if (activeSearchQuery) {
                            void fetchRemoteDirectory(cab, currentRelPath);
                          }
                        }}
                        className="absolute top-1/2 right-2 -translate-y-1/2 text-[var(--lm-text-muted)] hover:text-[var(--lm-text-primary)]"
                        aria-label="清除搜索"
                      >
                        <X size={12} strokeWidth={1.75} />
                      </button>
                    ) : null}
                  </div>

                  <button
                    type="button"
                    disabled={browsing}
                    onClick={() => void handleSearchRemote()}
                    className="inline-flex h-8 shrink-0 items-center rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] px-2.5 text-xs font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] disabled:opacity-50"
                  >
                    搜索
                  </button>

                  <Tooltip label="刷新目录" side="bottom">
                    <button
                      type="button"
                      disabled={browsing}
                      onClick={() =>
                        activeSearchQuery
                          ? void handleSearchRemote()
                          : void fetchRemoteDirectory(cab, currentRelPath)
                      }
                      aria-label="刷新目录"
                      className="inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] disabled:opacity-50"
                    >
                      <RefreshCw
                        size={14}
                        strokeWidth={1.75}
                        className={browsing ? "animate-spin" : ""}
                      />
                    </button>
                  </Tooltip>
                </div>
              </div>

              {/* Selection & Search Context Strip */}
              <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                <div className="flex items-center gap-2 text-[var(--lm-text-muted)]">
                  {fileEntries.length > 0 ? (
                    <button
                      type="button"
                      onClick={toggleSelectAllFiles}
                      className="inline-flex items-center gap-1.5 rounded-md px-1.5 py-0.5 text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                    >
                      {allFilesSelected ? (
                        <CheckSquare
                          size={14}
                          strokeWidth={1.75}
                          className="text-[var(--lm-brand-text)]"
                        />
                      ) : (
                        <Square size={14} strokeWidth={1.75} />
                      )}
                      <span>
                        {allFilesSelected ? "取消全选" : "全选当前文件"}
                      </span>
                    </button>
                  ) : null}
                  {activeSearchQuery ? (
                    <span className="min-w-0 [overflow-wrap:anywhere]">
                      搜索「{activeSearchQuery}」命中 {entries.length} 项
                      {entriesTruncated ? "（已显示前 100 项）" : ""}
                    </span>
                  ) : (
                    <span>
                      共 {entries.length} 项
                      {entriesTruncated ? "（已截断显示）" : ""}
                    </span>
                  )}
                </div>

                {selectedRelPaths.size > 0 ? (
                  <button
                    type="button"
                    disabled={batchPulling}
                    onClick={() => void handleBatchPull()}
                    className="inline-flex h-8 items-center gap-1.5 rounded-lg bg-[var(--lm-brand)] px-3 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-50"
                  >
                    <Download size={13} strokeWidth={1.75} />
                    {batchPulling
                      ? "请求中..."
                      : `批量下载 (${selectedRelPaths.size})`}
                  </button>
                ) : null}
              </div>
            </div>

            {/* Directory Listing Body */}
            {browserError ? (
              <div className="p-8 text-center">
                <p className="text-sm font-medium [overflow-wrap:anywhere] text-rose-600 dark:text-rose-400">
                  {browserError.message}
                </p>
                <button
                  type="button"
                  disabled={browsing || cooldownSecs > 0}
                  onClick={() =>
                    activeSearchQuery
                      ? void handleSearchRemote()
                      : void fetchRemoteDirectory(cab, currentRelPath)
                  }
                  className="mt-3 inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--lm-border)] px-3 text-xs font-medium text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] disabled:opacity-50"
                >
                  <RefreshCw size={13} strokeWidth={1.75} />
                  {cooldownSecs > 0 ? `等待 ${cooldownSecs}s` : "重试"}
                </button>
              </div>
            ) : browsing && entries.length === 0 ? (
              <div className="p-10 text-center text-xs text-[var(--lm-text-muted)]">
                正在读取目录内容...
              </div>
            ) : entries.length === 0 ? (
              <div className="flex flex-col items-center justify-center px-4 py-12 text-center">
                <FolderOpen
                  size={28}
                  strokeWidth={1.5}
                  className="mb-2 text-[var(--lm-text-muted)] opacity-50"
                />
                <p className="text-sm font-medium text-[var(--lm-text-secondary)]">
                  {activeSearchQuery ? "未找到匹配的文件" : "该文件夹为空"}
                </p>
                <p className="mt-1 text-xs text-[var(--lm-text-muted)]">
                  {activeSearchQuery
                    ? "可尝试更换关键词或返回上级目录查找"
                    : "对方暂未在该目录下放入文件"}
                </p>
              </div>
            ) : (
              <div className="divide-y divide-[var(--lm-border-subtle)]">
                {entries.map((entry) => {
                  const Icon = entry.is_dir
                    ? Folder
                    : fileIconForName(entry.name);
                  const selected = selectedRelPaths.has(entry.rel_path);
                  const rowKey = `${cacheKey}:${entry.rel_path}`;
                  const tid = sessionTransfers[rowKey];
                  const transfer = tid ? transferById.get(tid) : undefined;
                  const live = tid ? liveProgress[tid] : undefined;
                  const isPulling = pullingPaths.has(entry.rel_path);
                  const isTransferring =
                    transfer?.state === "queued" ||
                    transfer?.state === "transferring" ||
                    transfer?.state === "paused";
                  const isDone = transfer?.state === "done";
                  const pct =
                    live && live.total_bytes > 0
                      ? Math.min(
                          100,
                          Math.round(
                            (live.transferred_bytes / live.total_bytes) * 100,
                          ),
                        )
                      : transfer && transfer.total_size > 0
                        ? Math.min(
                            100,
                            Math.round(
                              (transfer.transferred / transfer.total_size) *
                                100,
                            ),
                          )
                        : 0;

                  return (
                    <div
                      key={entry.rel_path}
                      className={`flex flex-col gap-2 px-4 py-2.5 transition sm:flex-row sm:items-center sm:justify-between ${
                        selected
                          ? "bg-[var(--lm-brand-soft)]/50"
                          : "hover:bg-[var(--lm-hover)]/65"
                      }`}
                    >
                      <div className="flex min-w-0 flex-1 items-center gap-2.5">
                        {entry.is_dir ? (
                          <span className="h-4 w-4 shrink-0" />
                        ) : (
                          <button
                            type="button"
                            onClick={() => toggleSelectFile(entry.rel_path)}
                            className="inline-flex h-4 w-4 shrink-0 items-center justify-center text-[var(--lm-text-muted)] hover:text-[var(--lm-brand-text)]"
                            aria-label={`选择 ${entry.name}`}
                          >
                            {selected ? (
                              <CheckSquare
                                size={15}
                                strokeWidth={1.75}
                                className="text-[var(--lm-brand-text)]"
                              />
                            ) : (
                              <Square size={15} strokeWidth={1.75} />
                            )}
                          </button>
                        )}

                        <span
                          className={`inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-lg ${
                            entry.is_dir
                              ? "bg-amber-500/12 text-amber-600 dark:text-amber-400"
                              : "bg-[var(--lm-surface)] text-[var(--lm-text-secondary)]"
                          }`}
                        >
                          <Icon size={16} strokeWidth={1.75} />
                        </span>

                        <div className="min-w-0 flex-1">
                          {entry.is_dir ? (
                            <button
                              type="button"
                              onClick={() => {
                                setSearchInput("");
                                void fetchRemoteDirectory(cab, entry.rel_path);
                              }}
                              className="block max-w-full truncate text-left text-[13px] font-medium text-[var(--lm-text-primary)] hover:text-[var(--lm-brand-text)]"
                            >
                              {entry.name}
                            </button>
                          ) : (
                            <div className="truncate text-[13px] font-medium text-[var(--lm-text-primary)]">
                              {entry.name}
                            </div>
                          )}

                          <div className="mt-0.5 flex flex-wrap items-center gap-x-3 gap-y-0.5 text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                            {activeSearchQuery && entry.rel_path !== entry.name ? (
                              <span className="max-w-full truncate font-mono">
                                {entry.rel_path}
                              </span>
                            ) : null}
                            <span>
                              {entry.is_dir ? "文件夹" : formatBytes(entry.size)}
                            </span>
                            <span>{formatEntryDate(entry.modified_at_ms)}</span>
                          </div>
                        </div>
                      </div>

                      <div className="flex shrink-0 flex-wrap items-center gap-1.5 pl-6 sm:pl-0">
                        {entry.is_dir ? (
                          <button
                            type="button"
                            onClick={() => {
                              setSearchInput("");
                              void fetchRemoteDirectory(cab, entry.rel_path);
                            }}
                            className="inline-flex h-7 items-center gap-1 rounded-md px-2.5 text-xs font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-surface)] hover:text-[var(--lm-text-primary)]"
                          >
                            打开
                            <ChevronRight size={13} strokeWidth={1.75} />
                          </button>
                        ) : isDone && transfer ? (
                          <>
                            <span className="inline-flex items-center gap-1 rounded-md bg-emerald-500/12 px-2 py-0.5 text-[11px] font-medium text-emerald-600 dark:text-emerald-400">
                              <Check size={11} strokeWidth={2} />
                              已下载
                            </span>
                            {transfer.local_exists ? (
                              <button
                                type="button"
                                onClick={() =>
                                  void onOpenFile(transfer.local_path)
                                }
                                className="inline-flex h-7 items-center gap-1 rounded-md px-2 text-xs text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-surface)] hover:text-[var(--lm-text-primary)]"
                              >
                                <ExternalLink size={12} strokeWidth={1.75} />
                                打开
                              </button>
                            ) : null}
                            <button
                              type="button"
                              onClick={() =>
                                void onRevealFile(transfer.local_path)
                              }
                              className="inline-flex h-7 items-center gap-1 rounded-md px-2 text-xs text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-surface)] hover:text-[var(--lm-text-primary)]"
                            >
                              <FolderSearch size={12} strokeWidth={1.75} />
                              定位文件
                            </button>
                          </>
                        ) : isTransferring ? (
                          <div className="flex items-center gap-2">
                            <div className="h-1.5 w-20 overflow-hidden rounded-full bg-[var(--lm-surface)]">
                              <div
                                className="h-full rounded-full bg-[var(--lm-brand)] transition-all duration-200"
                                style={{ width: `${pct}%` }}
                              />
                            </div>
                            <span className="w-8 text-right text-[11px] font-medium text-[var(--lm-brand-text)] tabular-nums">
                              {pct}%
                            </span>
                          </div>
                        ) : (
                          <button
                            type="button"
                            disabled={isPulling}
                            onClick={() => void handlePullSingleFile(entry)}
                            className="inline-flex h-7 items-center gap-1 rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-2.5 text-xs font-medium text-[var(--lm-text-primary)] transition hover:border-[var(--lm-brand)]/45 hover:bg-[var(--lm-brand-soft)] hover:text-[var(--lm-brand-text)] disabled:opacity-50"
                          >
                            <Download size={12} strokeWidth={1.75} />
                            {isPulling ? "请求中..." : "下载"}
                          </button>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        )}
      </div>
    );
  };

  // -------------------------------------------------------------------------
  // Modals (Portal to document.body)
  // -------------------------------------------------------------------------

  const editorModal =
    editor && typeof document !== "undefined"
      ? createPortal(
          <div
            className="fixed inset-0 z-[9998] flex items-center justify-center bg-black/45 p-4 backdrop-blur-[1px]"
            onClick={() => {
              if (!savingEditor) setEditor(null);
            }}
          >
            <div
              role="dialog"
              aria-modal="true"
              aria-label={editor.shareId ? "编辑共享柜设置" : "添加只读共享文件夹"}
              onClick={(e) => e.stopPropagation()}
              className="relative flex max-h-[88vh] w-full max-w-lg flex-col overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] shadow-2xl"
            >
              {isEditorDragging && !savingEditor ? (
                <div className="pointer-events-none absolute inset-3 z-20 flex flex-col items-center justify-center rounded-xl border-2 border-dashed border-[var(--lm-brand)] bg-[var(--lm-brand-soft)]/94 backdrop-blur-xs">
                  <UploadCloud
                    size={30}
                    strokeWidth={1.75}
                    className="mb-2 text-[var(--lm-brand-text)]"
                  />
                  <p className="text-sm font-medium text-[var(--lm-text-primary)]">
                    松开鼠标填入共享文件夹路径
                  </p>
                  <p className="mt-1 text-xs text-[var(--lm-text-secondary)]">
                    请拖入单个本地文件夹
                  </p>
                </div>
              ) : null}
              <div className="flex items-center justify-between border-b border-[var(--lm-border-subtle)] px-5 py-3.5">
                <h3 className="text-sm font-semibold text-[var(--lm-text-primary)]">
                  {editor.shareId ? "编辑共享柜设置" : "添加只读共享文件夹"}
                </h3>
                <button
                  type="button"
                  disabled={savingEditor}
                  onClick={() => setEditor(null)}
                  aria-label="关闭"
                  className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-muted)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                >
                  <X size={15} strokeWidth={1.75} />
                </button>
              </div>

              <div className="flex-1 space-y-4 overflow-y-auto px-5 py-4">
                {/* Folder Picker */}
                <div className="space-y-1.5">
                  <label className="block text-xs font-medium text-[var(--lm-text-secondary)]">
                    本地文件夹
                  </label>
                  <div className="flex items-center gap-2">
                    <input
                      value={editor.rootPath}
                      readOnly
                      className="h-9 min-w-0 flex-1 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] px-3 text-xs text-[var(--lm-text-primary)]"
                    />
                    <button
                      type="button"
                      disabled={pickingDir || savingEditor}
                      onClick={() => void handlePickEditorFolder()}
                      className="inline-flex h-9 shrink-0 items-center gap-1.5 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-3 text-xs font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] disabled:opacity-50"
                    >
                      <FolderOpen size={14} strokeWidth={1.75} />
                      {pickingDir ? "选择中..." : "更改"}
                    </button>
                  </div>
                  <p className="text-[11px] text-[var(--lm-text-muted)]">
                    支持直接将本地文件夹拖入此窗口
                  </p>
                </div>

                {/* Display Name */}
                <div className="space-y-1.5">
                  <label className="block text-xs font-medium text-[var(--lm-text-secondary)]">
                    共享柜名称
                  </label>
                  <input
                    value={editor.name}
                    onChange={(e) =>
                      setEditor((prev) =>
                        prev ? { ...prev, name: e.target.value } : prev,
                      )
                    }
                    placeholder="例如：项目图纸资料"
                    className="h-9 w-full rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] px-3 text-xs text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
                  />
                  {utf8ByteLen(editor.name.trim()) > MAX_SHARE_NAME_BYTES ? (
                    <p className="text-[11px] text-[#D83931] dark:text-[#FF827D]">
                      名称过长，请精简后再保存
                    </p>
                  ) : null}
                </div>

                {/* Visibility Scope */}
                <div className="space-y-2">
                  <label className="block text-xs font-medium text-[var(--lm-text-secondary)]">
                    可见范围
                  </label>
                  <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                    <button
                      type="button"
                      onClick={() =>
                        setEditor((prev) =>
                          prev ? { ...prev, visibility: "all_peers" } : prev,
                        )
                      }
                      className={`flex h-9 items-center justify-center gap-1.5 rounded-lg border text-xs font-medium transition ${
                        editor.visibility === "all_peers"
                          ? "border-[var(--lm-brand)] bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                          : "border-[var(--lm-border)] bg-[var(--lm-surface)] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                      }`}
                    >
                      <Users size={14} strokeWidth={1.75} />
                      全体局域网同事
                    </button>
                    <button
                      type="button"
                      onClick={() =>
                        setEditor((prev) =>
                          prev
                            ? { ...prev, visibility: "selected_targets" }
                            : prev,
                        )
                      }
                      className={`flex h-9 items-center justify-center gap-1.5 rounded-lg border text-xs font-medium transition ${
                        editor.visibility === "selected_targets"
                          ? "border-[var(--lm-brand)] bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                          : "border-[var(--lm-border)] bg-[var(--lm-surface)] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                      }`}
                    >
                      <Lock size={14} strokeWidth={1.75} />
                      仅指定群组或同事
                    </button>
                  </div>

                  {editor.visibility === "selected_targets" ? (
                    <div className="space-y-3 rounded-lg border border-[var(--lm-border-subtle)] bg-[var(--lm-surface)] p-3">
                      {groups.length > 0 ? (
                        <div className="space-y-1.5">
                          <div className="text-[11px] font-medium text-[var(--lm-text-muted)]">
                            允许的群组（群成员自动可见）
                          </div>
                          <div className="flex max-h-24 flex-wrap gap-1.5 overflow-y-auto">
                            {groups.map((g) => {
                              const active = editor.allowedGroupIds.includes(
                                g.group_id,
                              );
                              return (
                                <button
                                  key={g.group_id}
                                  type="button"
                                  onClick={() =>
                                    setEditor((prev) => {
                                      if (!prev) return prev;
                                      const next = active
                                        ? prev.allowedGroupIds.filter(
                                            (id) => id !== g.group_id,
                                          )
                                        : [...prev.allowedGroupIds, g.group_id];
                                      return { ...prev, allowedGroupIds: next };
                                    })
                                  }
                                  className={`inline-flex h-7 items-center gap-1 rounded-md px-2.5 text-xs transition ${
                                    active
                                      ? "bg-[var(--lm-brand)] font-medium text-[var(--lm-brand-fg)]"
                                      : "bg-[var(--lm-surface-elevated)] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                                  }`}
                                >
                                  {active ? (
                                    <Check size={12} strokeWidth={2} />
                                  ) : null}
                                  <span className="max-w-36 truncate">
                                    {g.name}
                                  </span>
                                </button>
                              );
                            })}
                          </div>
                        </div>
                      ) : null}

                      <div className="space-y-1.5">
                        <div className="text-[11px] font-medium text-[var(--lm-text-muted)]">
                          允许的同事
                        </div>
                        {selectablePeers.length === 0 ? (
                          <div className="text-xs text-[var(--lm-text-muted)]">
                            暂无可选同事记录
                          </div>
                        ) : (
                          <div className="flex max-h-28 flex-wrap gap-1.5 overflow-y-auto">
                            {selectablePeers.map((p) => {
                              const active = editor.allowedUserIds.includes(
                                p.user_id,
                              );
                              const label = p.remark || p.display_name;
                              return (
                                <button
                                  key={p.user_id}
                                  type="button"
                                  onClick={() =>
                                    setEditor((prev) => {
                                      if (!prev) return prev;
                                      const next = active
                                        ? prev.allowedUserIds.filter(
                                            (id) => id !== p.user_id,
                                          )
                                        : [...prev.allowedUserIds, p.user_id];
                                      return { ...prev, allowedUserIds: next };
                                    })
                                  }
                                  className={`inline-flex h-7 items-center gap-1 rounded-md px-2.5 text-xs transition ${
                                    active
                                      ? "bg-[var(--lm-brand)] font-medium text-[var(--lm-brand-fg)]"
                                      : "bg-[var(--lm-surface-elevated)] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                                  }`}
                                >
                                  {active ? (
                                    <Check size={12} strokeWidth={2} />
                                  ) : null}
                                  <span className="max-w-36 truncate">
                                    {label}
                                  </span>
                                </button>
                              );
                            })}
                          </div>
                        )}
                      </div>
                    </div>
                  ) : null}
                </div>

                {/* Optional Access Passcode */}
                <div className="space-y-2">
                  <label className="block text-xs font-medium text-[var(--lm-text-secondary)]">
                    访问口令（可选）
                  </label>
                  <div className="flex flex-wrap gap-1.5">
                    {editor.hasExistingPasscode ? (
                      <button
                        type="button"
                        onClick={() =>
                          setEditor((prev) =>
                            prev ? { ...prev, passcodeMode: "keep" } : prev,
                          )
                        }
                        className={`h-8 rounded-lg px-3 text-xs font-medium transition ${
                          editor.passcodeMode === "keep"
                            ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)] ring-1 ring-[var(--lm-brand)]/35"
                            : "bg-[var(--lm-surface)] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                        }`}
                      >
                        保持原口令
                      </button>
                    ) : null}
                    <button
                      type="button"
                      onClick={() =>
                        setEditor((prev) =>
                          prev
                            ? {
                                ...prev,
                                passcodeMode: "clear",
                                passcodeValue: "",
                              }
                            : prev,
                        )
                      }
                      className={`h-8 rounded-lg px-3 text-xs font-medium transition ${
                        editor.passcodeMode === "clear"
                          ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)] ring-1 ring-[var(--lm-brand)]/35"
                          : "bg-[var(--lm-surface)] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                      }`}
                    >
                      免口令访问
                    </button>
                    <button
                      type="button"
                      onClick={() =>
                        setEditor((prev) =>
                          prev ? { ...prev, passcodeMode: "set" } : prev,
                        )
                      }
                      className={`h-8 rounded-lg px-3 text-xs font-medium transition ${
                        editor.passcodeMode === "set"
                          ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)] ring-1 ring-[var(--lm-brand)]/35"
                          : "bg-[var(--lm-surface)] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                      }`}
                    >
                      {editor.hasExistingPasscode ? "更换新口令" : "设置口令"}
                    </button>
                  </div>

                  {editor.passcodeMode === "set" ? (
                    <div className="space-y-1">
                      <div className="relative">
                        <input
                          type={showEditorPasscode ? "text" : "password"}
                          value={editor.passcodeValue}
                          onChange={(e) =>
                            setEditor((prev) =>
                              prev
                                ? { ...prev, passcodeValue: e.target.value }
                                : prev,
                            )
                          }
                          placeholder="输入访问口令（区分大小写）"
                          className="h-9 w-full rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] pr-9 pl-3 text-xs text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
                        />
                        <button
                          type="button"
                          onClick={() => setShowEditorPasscode((v) => !v)}
                          aria-label={showEditorPasscode ? "隐藏口令" : "显示口令"}
                          className="absolute top-1/2 right-2 -translate-y-1/2 rounded p-1 text-[var(--lm-text-muted)] hover:text-[var(--lm-text-primary)]"
                        >
                          {showEditorPasscode ? (
                            <EyeOff size={14} strokeWidth={1.75} />
                          ) : (
                            <Eye size={14} strokeWidth={1.75} />
                          )}
                        </button>
                      </div>
                      {utf8ByteLen(editor.passcodeValue.trim()) >
                      MAX_SHARE_PASSCODE_BYTES ? (
                        <p className="text-[11px] text-[#D83931] dark:text-[#FF827D]">
                          口令过长，请缩短后再保存
                        </p>
                      ) : null}
                    </div>
                  ) : null}
                </div>

                <div className="rounded-lg bg-[var(--lm-surface)] px-3 py-2.5 text-xs leading-relaxed text-[var(--lm-text-muted)]">
                  同事仅可浏览和下载所选文件夹内的文件，无法修改、重命名或删除本地内容。
                </div>
              </div>

              <div className="flex items-center justify-end gap-2 border-t border-[var(--lm-border-subtle)] px-5 py-3">
                <button
                  type="button"
                  disabled={savingEditor}
                  onClick={() => setEditor(null)}
                  className="inline-flex h-8 items-center rounded-lg border border-[var(--lm-border)] px-3 text-xs font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                >
                  取消
                </button>
                <button
                  type="button"
                  disabled={savingEditor}
                  onClick={() => void handleSaveEditor()}
                  className="inline-flex h-8 items-center rounded-lg bg-[var(--lm-brand)] px-4 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-50"
                >
                  {savingEditor ? "保存中..." : "保存并应用"}
                </button>
              </div>
            </div>
          </div>,
          document.body,
        )
      : null;

  const confirmDeleteModal =
    pendingDelete && typeof document !== "undefined"
      ? createPortal(
          <div
            className="fixed inset-0 z-[9998] flex items-center justify-center bg-black/45 p-4 backdrop-blur-[1px]"
            onClick={() => setPendingDelete(null)}
          >
            <div
              role="dialog"
              aria-modal="true"
              aria-label={`移除共享柜「${pendingDelete.name}」`}
              onClick={(e) => e.stopPropagation()}
              className="w-full max-w-sm rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-5 shadow-2xl"
            >
              <div className="flex items-start justify-between gap-3">
                <h3 className="min-w-0 [overflow-wrap:anywhere] text-sm font-semibold text-[var(--lm-text-primary)]">
                  移除共享柜「{pendingDelete.name}」？
                </h3>
                <button
                  type="button"
                  onClick={() => setPendingDelete(null)}
                  aria-label="关闭"
                  className="inline-flex h-6 w-6 items-center justify-center rounded-md text-[var(--lm-text-muted)] hover:bg-[var(--lm-hover)]"
                >
                  <X size={14} strokeWidth={1.75} />
                </button>
              </div>
              <p className="mt-2 text-xs leading-relaxed text-[var(--lm-text-secondary)]">
                移除后同事将无法再浏览或下载该文件夹。仅停止共享，不会删除电脑本地的任何文件。
              </p>
              <div className="mt-4 flex items-center justify-end gap-2">
                <button
                  type="button"
                  onClick={() => setPendingDelete(null)}
                  className="inline-flex h-8 items-center rounded-lg border border-[var(--lm-border)] px-3 text-xs font-medium text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                >
                  取消
                </button>
                <button
                  type="button"
                  onClick={() => void handleConfirmRemove()}
                  className="inline-flex h-8 items-center rounded-lg bg-[#D83931] px-3.5 text-xs font-medium text-white hover:bg-[#BE2F28]"
                >
                  确认移除
                </button>
              </div>
            </div>
          </div>,
          document.body,
        )
      : null;

  // -------------------------------------------------------------------------
  // Main Layout
  // -------------------------------------------------------------------------

  return (
    <div className="mx-auto max-w-4xl space-y-5 pb-6">
      {/* Header + Segmented View Switcher */}
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <h2 className="text-base font-semibold text-[var(--lm-text-primary)]">
            文件共享柜
          </h2>
          <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
            免系统设置，将本地文件夹设为局域网只读共享，供同事按需浏览和高速下载
          </p>
        </div>

        <div className="flex shrink-0 items-center gap-2">
          {subTab === "mine" ? (
            <button
              type="button"
              disabled={pickingDir}
              onClick={() => void openCreateModal()}
              className="inline-flex h-9 items-center gap-1.5 rounded-lg bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-50"
            >
              <FolderPlus size={15} strokeWidth={1.75} />
              {pickingDir ? "选择中..." : "添加共享文件夹"}
            </button>
          ) : !activeRemote ? (
            <button
              type="button"
              disabled={discovering}
              onClick={() => void loadRemoteCabinets(true)}
              className="inline-flex h-9 items-center gap-1.5 rounded-lg bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-50"
            >
              <RefreshCw
                size={14}
                strokeWidth={1.75}
                className={discovering ? "animate-spin" : ""}
              />
              {discovering ? "刷新中..." : "刷新发现"}
            </button>
          ) : null}
        </div>
      </div>

      {/* Sub-Tab Bar */}
      <div className="inline-flex rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] p-1">
        <button
          type="button"
          onClick={() => setSubTab("discover")}
          className={`inline-flex h-8 items-center gap-1.5 rounded-md px-3 text-xs font-medium transition ${
            subTab === "discover"
              ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-text-primary)] shadow-2xs"
              : "text-[var(--lm-text-secondary)] hover:text-[var(--lm-text-primary)]"
          }`}
        >
          <HardDrive size={14} strokeWidth={1.75} />
          <span>发现共享柜</span>
          {remoteCabinets.length > 0 ? (
            <span className="rounded-full bg-[var(--lm-brand-soft)] px-1.5 py-0.5 text-[10px] leading-none text-[var(--lm-brand-text)] tabular-nums">
              {remoteCabinets.length}
            </span>
          ) : null}
        </button>

        <button
          type="button"
          onClick={() => {
            setSubTab("mine");
            resetRemoteBrowserState();
          }}
          className={`inline-flex h-8 items-center gap-1.5 rounded-md px-3 text-xs font-medium transition ${
            subTab === "mine"
              ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-text-primary)] shadow-2xs"
              : "text-[var(--lm-text-secondary)] hover:text-[var(--lm-text-primary)]"
          }`}
        >
          <FolderOpen size={14} strokeWidth={1.75} />
          <span>我的共享柜</span>
          {activeLocalCount > 0 ? (
            <span className="rounded-full bg-emerald-500/15 px-1.5 py-0.5 text-[10px] leading-none text-emerald-600 dark:text-emerald-400 tabular-nums">
              {activeLocalCount}
            </span>
          ) : null}
        </button>
      </div>

      {/* View 1: Discover Remote Shared Cabinets */}
      {subTab === "discover" ? (
        activeRemote ? (
          renderRemoteBrowser(activeRemote)
        ) : remoteCabinets.length === 0 ? (
          <div className="flex flex-col items-center justify-center rounded-xl border border-dashed border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-6 py-14 text-center">
            <HardDrive
              size={30}
              strokeWidth={1.5}
              className="mb-3 text-[var(--lm-text-muted)] opacity-55"
            />
            <p className="text-sm font-medium text-[var(--lm-text-secondary)]">
              {discovering
                ? "正在搜索在线同事的共享柜..."
                : "当前暂无可访问的同事共享柜"}
            </p>
            <p className="mt-1 max-w-sm text-xs leading-relaxed text-[var(--lm-text-muted)]">
              同事在「我的共享柜」开启共享后会自动出现在此处，跨网段同事也可直接浏览和下载。
            </p>
          </div>
        ) : (
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            {remoteCabinets.map((cab) => {
              const connMeta = CONNECTION_META[cab.connection_kind];
              const peerInfo = peerByUid.get(cab.peer_user_id);
              return (
                <button
                  key={`${cab.peer_device_id}:${cab.share_id}`}
                  type="button"
                  onClick={() => openRemoteCabinet(cab)}
                  className="group flex min-w-0 flex-col justify-between gap-3 rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-4 text-left transition hover:border-[var(--lm-brand)]/45 hover:shadow-xs"
                >
                  <div className="flex min-w-0 items-start justify-between gap-2.5">
                    <div className="flex min-w-0 items-center gap-2.5">
                      <Avatar
                        name={cab.peer_display_name}
                        avatarHash={peerInfo?.avatar_hash}
                        size="sm"
                      />
                      <div className="min-w-0">
                        <div className="flex items-center gap-1.5">
                          <span className="truncate text-[13.5px] font-semibold text-[var(--lm-text-primary)] group-hover:text-[var(--lm-brand-text)]">
                            {cab.name}
                          </span>
                          {cab.requires_passcode ? (
                            <Lock
                              size={12}
                              strokeWidth={1.75}
                              className="shrink-0 text-amber-500"
                            />
                          ) : null}
                        </div>
                        <div className="mt-0.5 truncate text-xs text-[var(--lm-text-muted)]">
                          {cab.peer_display_name} · {cab.peer_device_name}
                        </div>
                      </div>
                    </div>

                    <span
                      className={`shrink-0 rounded px-1.5 py-0.5 text-[10px] font-medium ${connMeta.pillClass}`}
                    >
                      {connMeta.shortLabel}
                    </span>
                  </div>

                  <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--lm-border-subtle)] pt-2.5 text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                    <span>
                      {cab.file_count} 个文件 · {formatBytes(cab.total_bytes)}
                    </span>
                    <span className="inline-flex items-center gap-0.5 font-medium text-[var(--lm-brand-text)]">
                      浏览文件
                      <ChevronRight size={13} strokeWidth={1.75} />
                    </span>
                  </div>
                </button>
              );
            })}
          </div>
        )
      ) : /* View 2: My Local Shared Cabinets */ localCabinets.length === 0 ? (
        <div className="flex flex-col items-center justify-center rounded-xl border border-dashed border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-6 py-14 text-center">
          <FolderPlus
            size={30}
            strokeWidth={1.5}
            className="mb-3 text-[var(--lm-text-muted)] opacity-55"
          />
          <p className="text-sm font-medium text-[var(--lm-text-secondary)]">
            暂未添加本地共享文件夹
          </p>
          <p className="mt-1 max-w-sm text-xs leading-relaxed text-[var(--lm-text-muted)]">
            选择一个文件夹设为只读共享后，同事可随时搜索和下载其中文件，您也可一键暂停或停止共享。
          </p>
          <button
            type="button"
            disabled={pickingDir}
            onClick={() => void openCreateModal()}
            className="mt-4 inline-flex h-9 items-center gap-1.5 rounded-lg bg-[var(--lm-brand)] px-4 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-50"
          >
            <FolderPlus size={15} strokeWidth={1.75} />
            选择文件夹开始共享
          </button>
        </div>
      ) : (
        <div className="space-y-3">
          {localCabinets.map((cab) => {
            const busy = busyIds.has(cab.share_id);
            const scopeSummary =
              cab.visibility === "all_peers"
                ? "全体同事可见"
                : `指定范围（${cab.allowed_group_ids.length} 群组 · ${cab.allowed_user_ids.length} 同事）`;

            return (
              <div
                key={cab.share_id}
                className="rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-4"
              >
                <div className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
                  <div className="flex min-w-0 flex-1 items-start gap-3">
                    <span
                      className={`mt-0.5 inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-lg ${
                        !cab.root_available
                          ? "bg-amber-500/12 text-amber-600 dark:text-amber-400"
                          : cab.enabled
                            ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                            : "bg-[var(--lm-surface)] text-[var(--lm-text-muted)]"
                      }`}
                    >
                      <FolderOpen size={18} strokeWidth={1.75} />
                    </span>

                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="truncate text-[13.5px] font-semibold text-[var(--lm-text-primary)]">
                          {cab.name}
                        </span>
                        {!cab.root_available ? (
                          <span className="rounded-full bg-amber-500/12 px-2 py-0.5 text-[10.5px] font-medium text-amber-700 dark:text-amber-300">
                            目录不可用
                          </span>
                        ) : cab.enabled ? (
                          <span className="inline-flex items-center gap-1 rounded-full bg-emerald-500/12 px-2 py-0.5 text-[10.5px] font-medium text-emerald-600 dark:text-emerald-400">
                            <span className="h-1.5 w-1.5 rounded-full bg-emerald-500" />
                            共享中
                          </span>
                        ) : (
                          <span className="rounded-full bg-[var(--lm-surface)] px-2 py-0.5 text-[10.5px] font-medium text-[var(--lm-text-muted)]">
                            已暂停
                          </span>
                        )}
                        {cab.has_passcode ? (
                          <span className="inline-flex items-center gap-0.5 rounded-full bg-amber-500/10 px-2 py-0.5 text-[10.5px] font-medium text-amber-700 dark:text-amber-300">
                            <Lock size={10} strokeWidth={1.75} />
                            已设口令
                          </span>
                        ) : null}
                      </div>

                      <div
                        title={cab.root_path}
                        className="mt-1 truncate font-mono text-[11px] text-[var(--lm-text-muted)]"
                      >
                        {cab.root_path}
                      </div>

                      <div className="mt-1.5 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-[var(--lm-text-secondary)] tabular-nums">
                        <span>{scopeSummary}</span>
                        <span>
                          {cab.file_count} 个文件 ·{" "}
                          {formatBytes(cab.total_bytes)}
                        </span>
                      </div>
                    </div>
                  </div>

                  {/* Row Actions */}
                  <div className="flex shrink-0 flex-wrap items-center gap-1.5 pl-12 sm:pl-0">
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => void handleToggleEnabled(cab)}
                      className={`inline-flex h-8 items-center gap-1 rounded-lg border px-2.5 text-xs font-medium transition disabled:opacity-50 ${
                        cab.enabled
                          ? "border-[var(--lm-border)] bg-[var(--lm-surface)] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                          : "border-[var(--lm-brand)]/40 bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)] hover:bg-[var(--lm-brand)] hover:text-[var(--lm-brand-fg)]"
                      }`}
                    >
                      {cab.enabled ? (
                        <>
                          <Pause size={13} strokeWidth={1.75} />
                          暂停
                        </>
                      ) : (
                        <>
                          <Play size={13} strokeWidth={1.75} />
                          开启
                        </>
                      )}
                    </button>

                    <Tooltip label="编辑可见范围与口令" side="top">
                      <button
                        type="button"
                        disabled={busy}
                        onClick={() => openEditModal(cab)}
                        aria-label="编辑设置"
                        className="inline-flex h-8 w-8 items-center justify-center rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] disabled:opacity-50"
                      >
                        <Pencil size={13} strokeWidth={1.75} />
                      </button>
                    </Tooltip>

                    <Tooltip label="重新统计文件数" side="top">
                      <button
                        type="button"
                        disabled={busy}
                        onClick={() => void handleRefreshLocalStats(cab)}
                        aria-label="重新统计文件数"
                        className="inline-flex h-8 w-8 items-center justify-center rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] disabled:opacity-50"
                      >
                        <RefreshCw
                          size={13}
                          strokeWidth={1.75}
                          className={busy ? "animate-spin" : ""}
                        />
                      </button>
                    </Tooltip>

                    <Tooltip label="打开本地文件夹" side="top">
                      <button
                        type="button"
                        onClick={() => void onOpenFile(cab.root_path)}
                        aria-label="打开本地文件夹"
                        className="inline-flex h-8 w-8 items-center justify-center rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                      >
                        <FolderSearch size={13} strokeWidth={1.75} />
                      </button>
                    </Tooltip>

                    <Tooltip label="停止并移除共享" side="top">
                      <button
                        type="button"
                        disabled={busy}
                        onClick={() => setPendingDelete(cab)}
                        aria-label="停止并移除共享"
                        className="inline-flex h-8 w-8 items-center justify-center rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] text-[var(--lm-text-muted)] transition hover:border-rose-500/30 hover:bg-rose-500/10 hover:text-rose-600 dark:hover:text-rose-400 disabled:opacity-50"
                      >
                        <Trash2 size={13} strokeWidth={1.75} />
                      </button>
                    </Tooltip>
                  </div>
                </div>
              </div>
            );
          })}
        </div>
      )}

      {editorModal}
      {confirmDeleteModal}
    </div>
  );
}
