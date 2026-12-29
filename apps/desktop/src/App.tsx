import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { AppLockScreen } from "./components/AppLockScreen";
import { AppModals } from "./components/AppModals";
import type { AvatarPreviewTarget } from "./components/AvatarPreviewModal";
import {
  AppErrorScreen,
  AppLoadingScreen,
  AppToastStack,
  AppUpdateBanner,
} from "./components/AppOverlays";
import { ChatPane } from "./components/ChatPane";
import { ContactDetailPane } from "./components/ContactDetailPane";
import { ContactsSidebar } from "./components/ContactsSidebar";
import { ConversationSidebar } from "./components/ConversationSidebar";
import { NavRail } from "./components/NavRail";
import type { OcrTargetRequest } from "./components/OcrResultModal";
import type { SettingsCategory } from "./components/SettingsPane";
import type { WorkbenchSection } from "./components/ToolsPane";
import type { UnifiedSearchTab } from "./components/UnifiedSearchModal";
import { WindowControls } from "./components/WindowControls";
import { DropZoneProvider } from "./contexts/DropZoneContext";
import { useAppUpdates } from "./hooks/useAppUpdates";
import { useChatActions } from "./hooks/useChatActions";
import { useCollabCardsActions } from "./hooks/useCollabCardsActions";
import { useCompactLayout } from "./hooks/useCompactLayout";
import { useContactAndToolActions } from "./hooks/useContactAndToolActions";
import { useConversationData } from "./hooks/useConversationData";
import {
  type CoreEventHandlers,
  useCoreEventSubscription,
} from "./hooks/useCoreEventSubscription";
import { useGlobalAppShortcuts } from "./hooks/useGlobalAppShortcuts";
import { useLanClockSync } from "./hooks/useLanClockSync";
import {
  DEFAULT_SIDEBAR_WIDTH,
  SidebarResizeHandle,
  useSidebarWidth,
} from "./hooks/useSidebarWidth";
import { useThemeAndAppearance } from "./hooks/useThemeAndAppearance";
import { useToasts } from "./hooks/useToasts";
import { EMPTY_TYPING_USERS, useTypingState } from "./hooks/useTypingState";
import { useWorkbenchData } from "./hooks/useWorkbenchData";
import { isTauriRuntime, limesApi } from "./lib/ipc";
import type {
  ConversationDto,
  DraftDto,
  GroupReadStatusDto,
  LiveTransferProgress,
  MessageDto,
  NavTab,
  PeerDto,
  WorkbenchSnapshotDto,
} from "./types/limes";

const SettingsPane = lazy(() =>
  import("./components/SettingsPane").then((m) => ({
    default: m.SettingsPane,
  })),
);
const ToolsPane = lazy(() =>
  import("./components/ToolsPane").then((m) => ({ default: m.ToolsPane })),
);
const TransferCenterPane = lazy(() =>
  import("./components/TransferCenterPane").then((m) => ({
    default: m.TransferCenterPane,
  })),
);

export function App() {
  const isCompact = useCompactLayout();
  const { setSidebarWidth, effectiveSidebarWidth, persistSidebarWidth } =
    useSidebarWidth();
  const [compactView, setCompactView] = useState<"list" | "detail">("list");

  const { toasts, setToasts, notify, dismissToast } = useToasts();
  const {
    themeMode,
    isDark,
    sendMode,
    appSettings,
    appSettingsRef,
    loadAppSettings,
    handleUpdateSettings,
    handleSelectTheme,
    cycleTheme,
    handleChangeSendMode,
    handleUpdateConvWallpaper,
  } = useThemeAndAppearance(notify);
  const { typingByConv, clearTypingEntry, recordTypingEntry } =
    useTypingState();

  const [promptedTransferIds, setPromptedTransferIds] = useState<Set<string>>(
    () => new Set(),
  );
  const [dismissedTransferIds, setDismissedTransferIds] = useState<Set<string>>(
    () => new Set(),
  );
  const [seenPendingTransferIds, setSeenPendingTransferIds] = useState<
    Set<string>
  >(() => new Set());
  const [multiDeviceEventTick, setMultiDeviceEventTick] = useState(0);
  const [openAppLockOnSettings, setOpenAppLockOnSettings] = useState(false);
  const [jumpTargetMsgId, setJumpTargetMsgId] = useState<string | null>(null);
  const [historyWindowConvId, setHistoryWindowConvId] = useState<string | null>(
    null,
  );
  const [hasMoreOlderByConv, setHasMoreOlderByConv] = useState<
    Record<string, boolean>
  >({});
  const [loadingOlderByConv, setLoadingOlderByConv] = useState<
    Record<string, boolean>
  >({});
  const [activeTab, setActiveTab] = useState<NavTab>("messages");
  const [snapshot, setSnapshot] = useState<WorkbenchSnapshotDto | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);

  const [activeConvId, setActiveConvId] = useState<string | null>(null);
  const [messagesByConv, setMessagesByConv] = useState<
    Record<string, MessageDto[]>
  >({});
  const messagesByConvRef = useRef(messagesByConv);
  messagesByConvRef.current = messagesByConv;
  const [draftsByConv, setDraftsByConv] = useState<Record<string, DraftDto>>(
    {},
  );
  const [liveProgress, setLiveProgress] = useState<
    Record<string, LiveTransferProgress>
  >({});
  const [offlineNoticesByUser, setOfflineNoticesByUser] = useState<
    Record<string, string>
  >({});
  const peersByIdRef = useRef<Map<string, PeerDto>>(new Map());

  const [selectedContactId, setSelectedContactId] = useState<string | null>(
    null,
  );
  const [removeContactTarget, setRemoveContactTarget] =
    useState<PeerDto | null>(null);
  const [clearConvTarget, setClearConvTarget] =
    useState<ConversationDto | null>(null);
  const [manualIpMode, setManualIpMode] = useState(false);
  const [broadcastOpen, setBroadcastOpen] = useState(false);
  const [createGroupOpen, setCreateGroupOpen] = useState(false);
  const [groupManageState, setGroupManageState] = useState<{
    groupId: string;
    tab: "profile" | "announcement" | "members";
  } | null>(null);
  const [forwardMsg, setForwardMsg] = useState<MessageDto | null>(null);
  const [searchModalState, setSearchModalState] = useState<{
    scope: "current" | "all";
    tab: UnifiedSearchTab;
  } | null>(null);
  const [avatarCropOpen, setAvatarCropOpen] = useState(false);
  const [avatarPreviewTarget, setAvatarPreviewTarget] =
    useState<AvatarPreviewTarget | null>(null);
  const [workbenchSection, setWorkbenchSection] =
    useState<WorkbenchSection>("overview");
  const [shareRefreshSignal, setShareRefreshSignal] = useState(0);
  const [workbenchOcrTarget, setWorkbenchOcrTarget] =
    useState<OcrTargetRequest | null>(null);
  const [initialSettingsCategory, setInitialSettingsCategory] =
    useState<SettingsCategory | null>(null);
  const [pendingInsertText, setPendingInsertText] = useState<{
    id: number;
    text: string;
  } | null>(null);
  const [pendingMention, setPendingMention] = useState<{
    id: number;
    userId: string;
    displayName: string;
  } | null>(null);
  const insertTextSeqRef = useRef(1);
  const mentionSeqRef = useRef(1);
  const [groupReadModal, setGroupReadModal] = useState<{
    loading: boolean;
    status: GroupReadStatusDto | null;
  } | null>(null);

  const activeConvIdRef = useRef<string | null>(null);
  activeConvIdRef.current = activeConvId;
  const historyWindowConvIdRef = useRef<string | null>(null);
  historyWindowConvIdRef.current = historyWindowConvId;
  const snapshotRef = useRef<WorkbenchSnapshotDto | null>(null);
  snapshotRef.current = snapshot;
  const hasSnapshotRef = useRef(false);
  if (snapshot) hasSnapshotRef.current = true;
  const selfUidRef = useRef<string>("");
  selfUidRef.current = snapshot?.self_profile.user_id ?? "";
  const activeTabRef = useRef<NavTab>(activeTab);
  activeTabRef.current = activeTab;
  const isAppLocked = Boolean(
    snapshot?.app_lock.enabled && snapshot?.app_lock.locked,
  );
  const isLockedRef = useRef(false);
  isLockedRef.current = isAppLocked;
  const markedReadIdsRef = useRef<Map<string, Set<string>>>(new Map());
  const draftLocalEditAtRef = useRef<Map<string, number>>(new Map());
  const groupReadSeqRef = useRef(0);
  const inFlightActionsRef = useRef<Set<string>>(new Set());
  const progressBufferRef = useRef<Map<string, LiveTransferProgress>>(new Map());
  const progressFlushTimerRef = useRef<number | null>(null);
  const updateProgressBufferRef = useRef<{
    downloaded_bytes: number;
    total_bytes: number;
  } | null>(null);
  const updateProgressFlushTimerRef = useRef<number | null>(null);
  const pendingNavTakenRef = useRef(false);

  const runWithGuard = useCallback(
    async <T,>(key: string, task: () => Promise<T>): Promise<T | undefined> => {
      if (inFlightActionsRef.current.has(key)) return undefined;
      inFlightActionsRef.current.add(key);
      try {
        return await task();
      } finally {
        inFlightActionsRef.current.delete(key);
      }
    },
    [],
  );

  const selectConversation = useCallback(
    (convId: string | null, opts?: { switchToMessages?: boolean }) => {
      setHistoryWindowConvId(null);
      setJumpTargetMsgId(null);
      setActiveConvId(convId);
      if (opts?.switchToMessages) {
        setActiveTab("messages");
      }
      setCompactView(convId ? "detail" : "list");
    },
    [],
  );

  const handleOpenFile = useCallback(
    async (path: string) => {
      if (!isTauriRuntime()) {
        notify(`预览模式：打开文件 ${path}`);
        return;
      }
      try {
        await limesApi.openLocalFile(path);
      } catch (err) {
        notify(`打开文件失败：${String(err)}`, "error");
      }
    },
    [notify],
  );

  const handleRevealFile = useCallback(
    async (path: string) => {
      if (!isTauriRuntime()) {
        notify(`预览模式：定位文件 ${path}`);
        return;
      }
      try {
        const res = await limesApi.revealInExplorer(path, false);
        if (res.status === "missing_with_parent" && res.parent_path) {
          const parentDir = res.parent_path;
          notify(res.message ?? "原文件已被移动或删除", "info", {
            label: "打开所在目录",
            onClick: () => {
              void limesApi.openLocalFile(parentDir).catch((e) => {
                notify(`打开所在目录失败：${String(e)}`, "error");
              });
            },
          });
        } else if (res.status === "parent_opened" && res.message) {
          notify(res.message, "info");
        } else if (res.status === "not_found") {
          notify(res.message ?? "原文件及所在目录均已不存在", "error");
        }
      } catch (err) {
        notify(`定位文件失败：${String(err)}`, "error");
      }
    },
    [notify],
  );

  const handleSelectNavTab = useCallback(
    (tab: NavTab) => {
      if (tab === activeTab && isCompact && compactView === "detail") {
        setCompactView("list");
        return;
      }
      setActiveTab(tab);
      if (!isCompact && tab === "messages" && activeConvIdRef.current) {
        setCompactView("detail");
      } else {
        setCompactView("list");
      }
    },
    [activeTab, compactView, isCompact],
  );

  const handleOpenAboutSettings = useCallback(() => {
    setInitialSettingsCategory("about");
    setActiveTab("settings");
  }, []);

  const convData = useConversationData({
    setSnapshot,
    setLoadError,
    setDraftsByConv,
    setActiveConvId,
    setCompactView,
    messagesByConv,
    setMessagesByConv,
    setHasMoreOlderByConv,
    loadingOlderByConv,
    setLoadingOlderByConv,
    setHistoryWindowConvId,
    setJumpTargetMsgId,
    setActiveTab,
    setOpenAppLockOnSettings,
    snapshotRef,
    hasSnapshotRef,
    selfUidRef,
    activeConvIdRef,
    historyWindowConvIdRef,
    markedReadIdsRef,
    draftLocalEditAtRef,
    notify,
  });

  const updates = useAppUpdates({ notify, runWithGuard });

  const workbench = useWorkbenchData({
    notify,
    runWithGuard,
    inFlightActionsRef,
    refreshSnapshot: convData.refreshSnapshot,
    loadConversationMessages: convData.loadConversationMessages,
    setOfflineNoticesByUser,
  });

  const clock = useLanClockSync({
    activeTab,
    workbenchSection,
    notify,
  });

  const chatActions = useChatActions({
    snapshot,
    setSnapshot,
    activeConvId,
    activeConvIdRef,
    historyWindowConvIdRef,
    messagesByConv,
    setMessagesByConv,
    setDraftsByConv,
    setHasMoreOlderByConv,
    setLoadingOlderByConv,
    setHistoryWindowConvId,
    setJumpTargetMsgId,
    setActiveConvId,
    setCompactView,
    setLiveProgress,
    setOfflineNoticesByUser,
    setGroupReadModal,
    markedReadIdsRef,
    draftLocalEditAtRef,
    progressBufferRef,
    groupReadSeqRef,
    runWithGuard,
    refreshSnapshot: convData.refreshSnapshot,
    loadConversationMessages: convData.loadConversationMessages,
    notify,
  });

  const collabActions = useCollabCardsActions({
    snapshot,
    activeConvIdRef,
    setMessagesByConv,
    refreshSnapshot: convData.refreshSnapshot,
    loadConversationMessages: convData.loadConversationMessages,
    notify,
  });

  const contactTools = useContactAndToolActions({
    isCompact,
    activeConvId,
    activeConvIdRef,
    historyWindowConvIdRef,
    snapshot,
    setSnapshot,
    setCompactView,
    setSelectedContactId,
    setOfflineNoticesByUser,
    setMessagesByConv,
    setDraftsByConv,
    setHasMoreOlderByConv,
    setLoadingOlderByConv,
    setHistoryWindowConvId,
    setJumpTargetMsgId,
    setActiveConvId,
    setWorkbenchOcrTarget,
    markedReadIdsRef,
    draftLocalEditAtRef,
    selectConversation,
    refreshSnapshot: convData.refreshSnapshot,
    loadConversationMessages: convData.loadConversationMessages,
    runWithGuard,
    notify,
  });

  useEffect(() => {
    void convData.refreshSnapshot();
    void loadAppSettings();
    void updates.refreshUpdateStatus();
  }, [convData.refreshSnapshot, loadAppSettings, updates.refreshUpdateStatus]);

  // Handle pending navigation from Nudge popup (including after tray rebuild)
  useEffect(() => {
    if (!isTauriRuntime()) return;
    let active = true;
    let unlisten: (() => void) | null = null;
    let navSeq = 0;
    const navigateToConv = async (convId: string) => {
      if (!convId) return;
      const seq = ++navSeq;
      await convData.ensureConversationVisible(convId);
      if (!active || seq !== navSeq) return;
      selectConversation(convId, { switchToMessages: true });
    };
    if (!pendingNavTakenRef.current) {
      pendingNavTakenRef.current = true;
      void limesApi
        .takePendingNavigation()
        .then((cid) => {
          if (cid && active) void navigateToConv(cid);
        })
        .catch((err) => {
          console.warn("Failed to take pending navigation:", err);
        });
      void limesApi
        .takePendingOcrTarget()
        .then((pendingOcr) => {
          if (pendingOcr) {
            setWorkbenchOcrTarget({
              fileName: pendingOcr.file_name,
              localPath: pendingOcr.local_path,
            });
          }
        })
        .catch((err) => {
          console.warn("Failed to take pending OCR target:", err);
        });
    }
    void limesApi
      .subscribeNavigateConv((cid) => {
        if (!active) return;
        // Consume the Rust pending navigation slot immediately so closing & reopening
        // the main window never jumps back to this stale conversation.
        void limesApi.takePendingNavigation().catch(() => {});
        void navigateToConv(cid);
      })
      .then((fn) => {
        if (!active) {
          fn();
          return;
        }
        unlisten = fn;
      })
      .catch((err) => {
        console.warn("Failed to subscribe navigate-conv:", err);
      });
    return () => {
      active = false;
      unlisten?.();
    };
  }, [convData.ensureConversationVisible, selectConversation]);

  useEffect(() => {
    if (activeConvId && historyWindowConvId !== activeConvId) {
      const canMarkRead =
        activeTabRef.current === "messages" &&
        !isLockedRef.current &&
        document.hasFocus() &&
        !document.hidden;
      void convData.loadConversationMessages(activeConvId, canMarkRead);
    }
  }, [activeConvId, historyWindowConvId, convData.loadConversationMessages]);

  const wasBlockedFromReadingRef = useRef(false);
  useEffect(() => {
    if (!isTauriRuntime()) return;
    const isViewBlocked = isAppLocked || activeTab !== "messages";
    const becameUnblocked = !isViewBlocked && wasBlockedFromReadingRef.current;
    wasBlockedFromReadingRef.current = isViewBlocked;

    const flushActiveReadReceipts = () => {
      const cid = activeConvIdRef.current;
      if (
        !cid ||
        activeTabRef.current !== "messages" ||
        isLockedRef.current ||
        historyWindowConvIdRef.current === cid ||
        !document.hasFocus() ||
        document.hidden
      ) {
        return;
      }
      const selfUid = selfUidRef.current;
      if (!selfUid) return;
      const list = messagesByConvRef.current[cid] ?? [];
      const conv = snapshotRef.current?.conversations.find(
        (c) => c.conv_id === cid,
      );
      const markedSet = markedReadIdsRef.current.get(cid);
      const hasUnmarkedIncoming = list
        .slice(-50)
        .some(
          (m) =>
            m.sender_uid !== selfUid &&
            m.status !== "recalled" &&
            m.msg_type !== "system" &&
            !(markedSet?.has(m.msg_id) ?? false),
        );
      if ((conv?.unread_count ?? 0) > 0 || hasUnmarkedIncoming) {
        void convData.loadConversationMessages(cid, true);
      }
    };

    window.addEventListener("focus", flushActiveReadReceipts);
    document.addEventListener("visibilitychange", flushActiveReadReceipts);
    if (becameUnblocked) {
      flushActiveReadReceipts();
    }
    return () => {
      window.removeEventListener("focus", flushActiveReadReceipts);
      document.removeEventListener("visibilitychange", flushActiveReadReceipts);
    };
  }, [activeTab, isAppLocked, convData.loadConversationMessages]);

  useEffect(() => {
    if (
      activeTab === "messages" &&
      activeConvId === null &&
      compactView === "detail"
    ) {
      setCompactView("list");
    }
  }, [activeTab, activeConvId, compactView]);

  // Keep Rust backend informed about which conversation is actively viewed so foreground
  // desktop notifications do not interrupt the active chat window.
  useEffect(() => {
    if (!isTauriRuntime()) return;
    const viewedConv = activeTab === "messages" ? activeConvId : null;
    void limesApi.setActiveConversation(viewedConv).catch(() => {});
    return () => {
      void limesApi.setActiveConversation(null).catch(() => {});
    };
  }, [activeTab, activeConvId]);

  useEffect(() => {
    if (activeTab !== "transfers" || promptedTransferIds.size === 0) return;
    setSeenPendingTransferIds((prev) => {
      let changed = false;
      for (const id of promptedTransferIds) {
        if (!prev.has(id)) {
          changed = true;
          break;
        }
      }
      if (!changed) return prev;
      const next = new Set(prev);
      for (const id of promptedTransferIds) next.add(id);
      return next;
    });
  }, [activeTab, promptedTransferIds]);

  const coreHandlersRef = useRef<CoreEventHandlers>({
    loadConversationMessages: convData.loadConversationMessages,
    notify,
    refreshClipboardHistory: workbench.refreshClipboardHistory,
    refreshSnapshot: convData.refreshSnapshot,
    scheduleSnapshotRefresh: convData.scheduleSnapshotRefresh,
    refreshUpdateStatus: updates.refreshUpdateStatus,
  });
  coreHandlersRef.current = {
    loadConversationMessages: convData.loadConversationMessages,
    notify,
    refreshClipboardHistory: workbench.refreshClipboardHistory,
    refreshSnapshot: convData.refreshSnapshot,
    scheduleSnapshotRefresh: convData.scheduleSnapshotRefresh,
    refreshUpdateStatus: updates.refreshUpdateStatus,
  };

  useCoreEventSubscription({
    coreHandlersRef,
    activeConvIdRef,
    activeTabRef,
    isLockedRef,
    historyWindowConvIdRef,
    selfUidRef,
    peersByIdRef,
    messagesByConvRef,
    appSettingsRef,
    markedReadIdsRef,
    draftLocalEditAtRef,
    progressBufferRef,
    progressFlushTimerRef,
    updateProgressBufferRef,
    updateProgressFlushTimerRef,
    clearTypingEntry,
    recordTypingEntry,
    setLiveProgress,
    setMessagesByConv,
    setDraftsByConv,
    setHasMoreOlderByConv,
    setLoadingOlderByConv,
    setOfflineNoticesByUser,
    setPromptedTransferIds,
    setDismissedTransferIds,
    setToasts,
    setMultiDeviceEventTick,
    setWorkbenchOcrTarget,
    setSnapshot,
    setDismissedUpdateVersion: updates.setDismissedUpdateVersion,
    setUpdateStatus: updates.setUpdateStatus,
    onOpenAboutSettings: handleOpenAboutSettings,
    setShareRefreshSignal,
    setSelectedContactId,
    setHistoryWindowConvId,
    setJumpTargetMsgId,
    setActiveConvId,
    setCompactView,
  });

  useGlobalAppShortcuts({
    isLockedRef,
    activeTabRef,
    activeConvIdRef,
    handleSelectNavTab,
    onOpenSearch: setSearchModalState,
  });

  const handleInsertTextToActiveChat = useCallback(
    (text: string) => {
      const targetConvId =
        activeConvIdRef.current ?? snapshotRef.current?.conversations[0]?.conv_id;
      if (!targetConvId) {
        notify("请先创建或选择一个会话", "error");
        return;
      }
      if (!activeConvIdRef.current) {
        setActiveConvId(targetConvId);
      }
      setPendingInsertText({ id: insertTextSeqRef.current++, text });
      setActiveTab("messages");
      setCompactView("detail");
    },
    [notify],
  );

  const handleMentionMemberInGroup = useCallback(
    (convId: string, userId: string, displayName: string) => {
      if (activeConvIdRef.current !== convId) {
        setActiveConvId(convId);
      }
      setActiveTab("messages");
      setCompactView("detail");
      setPendingMention({
        id: mentionSeqRef.current++,
        userId,
        displayName,
      });
    },
    [],
  );

  const peersById = useMemo(() => {
    const map = new Map<string, PeerDto>();
    for (const p of snapshot?.peers ?? []) map.set(p.user_id, p);
    return map;
  }, [snapshot?.peers]);
  peersByIdRef.current = peersById;

  const groupsById = useMemo(() => {
    const map = new Map<
      string,
      NonNullable<typeof snapshot>["groups"][number]
    >();
    for (const g of snapshot?.groups ?? []) map.set(g.group_id, g);
    return map;
  }, [snapshot?.groups]);

  const activeConversation = useMemo(
    () =>
      snapshot?.conversations.find((c) => c.conv_id === activeConvId) ?? null,
    [snapshot?.conversations, activeConvId],
  );

  const activePeer = useMemo(
    () =>
      activeConversation?.peer_user_id
        ? (peersById.get(activeConversation.peer_user_id) ?? null)
        : null,
    [activeConversation, peersById],
  );

  const activeGroup = useMemo(
    () =>
      activeConversation?.group_id
        ? (groupsById.get(activeConversation.group_id) ?? null)
        : null,
    [activeConversation, groupsById],
  );

  const unreadTotal = useMemo(
    () =>
      (snapshot?.conversations ?? []).reduce(
        (sum, c) => sum + (c.is_muted ? 0 : c.unread_count),
        0,
      ),
    [snapshot?.conversations],
  );

  const activeTransferCount = useMemo(
    () =>
      (snapshot?.transfers ?? []).filter(
        (t) =>
          t.state === "queued" ||
          t.state === "transferring" ||
          (t.state === "pending_manual" &&
            promptedTransferIds.has(t.transfer_id) &&
            !dismissedTransferIds.has(t.transfer_id) &&
            !seenPendingTransferIds.has(t.transfer_id)),
      ).length,
    [
      snapshot?.transfers,
      promptedTransferIds,
      dismissedTransferIds,
      seenPendingTransferIds,
    ],
  );

  if (loadError) {
    return (
      <AppErrorScreen
        loadError={loadError}
        onRetry={() => void convData.refreshSnapshot()}
      />
    );
  }

  if (!snapshot) {
    return <AppLoadingScreen />;
  }

  const managedGroup = groupManageState
    ? (groupsById.get(groupManageState.groupId) ?? null)
    : null;

  return (
    <DropZoneProvider suspended={isAppLocked}>
    <div className="flex h-screen w-screen flex-row overflow-hidden bg-[var(--lm-canvas-bg)] text-[var(--lm-text-primary)]">
      {/* Full-height L1 navigation rail extending to the very top edge */}
      <NavRail
        activeTab={activeTab}
        onSelectTab={handleSelectNavTab}
        selfProfile={snapshot.self_profile}
        unreadTotal={unreadTotal}
        activeTransferCount={activeTransferCount}
        hasUpdateAvailable={Boolean(updates.updateStatus?.available_update)}
        networkStatus={snapshot.network_status}
        onToggleRelay={convData.handleToggleRelay}
        onRefreshDiscovery={convData.handleRefreshDiscovery}
        themeMode={themeMode}
        onCycleTheme={cycleTheme}
        onChangePresence={convData.handleChangePresence}
        onUpdateProfile={convData.handleUpdateProfile}
        onOpenAvatarCrop={() => setAvatarCropOpen(true)}
        onPreviewAvatar={setAvatarPreviewTarget}
        onResetAvatar={convData.handleResetAvatar}
        onClickLockPlaceholder={convData.handleClickLockRail}
      />

      <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
        {/* Dedicated 32px frameless top caption bar — keeps OS controls outside app content headers */}
        <div
          data-tauri-drag-region
          className="flex h-8 shrink-0 items-center justify-end bg-[var(--lm-sidebar-bg)]"
        >
          <WindowControls />
        </div>

        <div className="flex min-h-0 flex-1 overflow-hidden">
          {activeTab === "messages" ? (
            <>
              {!isCompact || compactView === "list" ? (
                <ConversationSidebar
                  fullWidth={isCompact}
                  width={effectiveSidebarWidth}
                  conversations={snapshot.conversations}
                  peersById={peersById}
                  activeConvId={activeConvId}
                  typingByConv={typingByConv}
                  onSelectConversation={(cid) => {
                    selectConversation(
                      !isCompact && cid === activeConvId ? null : cid,
                    );
                  }}
                  onTogglePin={chatActions.handleTogglePin}
                  onToggleMute={chatActions.handleToggleMute}
                  onMarkAsRead={chatActions.handleMarkAsRead}
                  onHideConversation={chatActions.handleHideConversation}
                  onRequestClearConversation={(conv) => setClearConvTarget(conv)}
                  onOpenCreateGroup={() => setCreateGroupOpen(true)}
                  onOpenBroadcast={() => setBroadcastOpen(true)}
                  onOpenGlobalSearch={() =>
                    setSearchModalState({ scope: "all", tab: "all" })
                  }
                />
              ) : null}

              {!isCompact ? (
                <SidebarResizeHandle
                  width={effectiveSidebarWidth}
                  onResize={setSidebarWidth}
                  onCommit={persistSidebarWidth}
                  onReset={() => persistSidebarWidth(DEFAULT_SIDEBAR_WIDTH)}
                />
              ) : null}

              {!isCompact || compactView === "detail" ? (
                <ChatPane
                  conversation={activeConversation}
                  peer={activePeer}
                  peersById={peersById}
                  group={activeGroup}
                  selfProfile={snapshot.self_profile}
                  selfUserId={snapshot.self_profile.user_id}
                  selfDisplayName={snapshot.self_profile.display_name}
                  selfDepartment={snapshot.self_profile.department}
                  selfAvatarHash={snapshot.self_profile.avatar_hash}
                  onPreviewAvatar={setAvatarPreviewTarget}
                  messages={
                    activeConvId ? (messagesByConv[activeConvId] ?? []) : []
                  }
                  draft={activeConvId ? draftsByConv[activeConvId] : undefined}
                  liveProgress={liveProgress}
                  offlineNoticeOverride={
                    activePeer
                      ? (offlineNoticesByUser[activePeer.user_id] ?? null)
                      : null
                  }
                  typingUsers={
                    activeConvId
                      ? (typingByConv[activeConvId] ?? EMPTY_TYPING_USERS)
                      : EMPTY_TYPING_USERS
                  }
                  sendMode={sendMode}
                  isDark={isDark}
                  fontSize={appSettings.font_size}
                  fontFamily={appSettings.font_family}
                  globalWallpaper={appSettings.chat_wallpaper}
                  convWallpaperOverride={
                    activeConvId
                      ? (appSettings.conv_wallpapers[activeConvId] ?? null)
                      : null
                  }
                  wallpaperOpacity={appSettings.wallpaper_opacity}
                  wallpaperBlur={appSettings.wallpaper_blur}
                  wallpaperDarkDim={appSettings.wallpaper_dark_dim}
                  emptyStateQuote={appSettings.empty_state_quote}
                  onUpdateConvWallpaper={handleUpdateConvWallpaper}
                  hasMoreOlder={
                    activeConvId
                      ? (hasMoreOlderByConv[activeConvId] ?? false)
                      : false
                  }
                  loadingOlder={
                    activeConvId
                      ? (loadingOlderByConv[activeConvId] ?? false)
                      : false
                  }
                  onLoadOlderMessages={convData.loadOlderMessages}
                  showBackButton={isCompact}
                  onBack={() => setCompactView("list")}
                  onSendText={chatActions.handleSendText}
                  onSendBurnText={chatActions.handleSendBurnText}
                  onSendBurnImages={chatActions.handleSendBurnImages}
                  onSendBurnPastedImage={chatActions.handleSendBurnPastedImage}
                  onRevealBurn={chatActions.handleRevealBurn}
                  onSendAckNotice={collabActions.handleSendAckNotice}
                  onSendPollCard={collabActions.handleSendPollCard}
                  onConfirmAck={collabActions.handleConfirmAck}
                  onVotePoll={collabActions.handleVotePoll}
                  onSubmitJielong={collabActions.handleSubmitJielong}
                  onClosePoll={collabActions.handleClosePoll}
                  onSendRaffleCard={collabActions.handleSendRaffleCard}
                  onJoinSignupRaffle={collabActions.handleJoinSignupRaffle}
                  onFinalizeSignupRaffle={
                    collabActions.handleFinalizeSignupRaffle
                  }
                  onDrawBlindBoxLot={collabActions.handleDrawBlindBoxLot}
                  onRevealBlindBoxRaffle={
                    collabActions.handleRevealBlindBoxRaffle
                  }
                  quickPhrases={workbench.quickPhrases}
                  onUseQuickPhrase={workbench.handleUseQuickPhraseById}
                  onOpenManagePhrases={() => {
                    setWorkbenchSection("phrases");
                    setActiveTab("tools");
                  }}
                  pendingInsertText={pendingInsertText}
                  onConsumePendingInsert={() => setPendingInsertText(null)}
                  pendingMention={pendingMention}
                  onConsumePendingMention={() => setPendingMention(null)}
                  onSendFiles={chatActions.handleSendFiles}
                  onSendPastedImage={chatActions.handleSendPastedImage}
                  customStickers={workbench.customStickers}
                  uploadingSticker={workbench.uploadingSticker}
                  onSendSticker={workbench.handleSendSticker}
                  onUploadSticker={workbench.handleUploadSticker}
                  onDeleteSticker={workbench.handleDeleteSticker}
                  onReorderStickers={workbench.handleReorderStickers}
                  onSaveMessageAsSticker={workbench.handleSaveMessageAsSticker}
                  onToggleReaction={chatActions.handleToggleReaction}
                  onRetryMessage={chatActions.handleRetryMessage}
                  onRecallMessage={chatActions.handleRecallMessage}
                  onDeleteMessage={chatActions.handleDeleteMessage}
                  onOpenForward={(msg) => setForwardMsg(msg)}
                  onOpenGroupReadStatus={(gid, mid) =>
                    void chatActions.handleOpenGroupReadStatus(gid, mid)
                  }
                  onOpenGroupManage={(tab) => {
                    if (activeGroup) {
                      setGroupManageState({
                        groupId: activeGroup.group_id,
                        tab,
                      });
                    }
                  }}
                  onOpenChatSearch={(initialTab = "all") =>
                    setSearchModalState({
                      scope: activeConvId ? "current" : "all",
                      tab: initialTab,
                    })
                  }
                  jumpTargetMsgId={jumpTargetMsgId}
                  isHistoryWindow={
                    historyWindowConvId === activeConvId && activeConvId !== null
                  }
                  onConsumeJumpTarget={() => setJumpTargetMsgId(null)}
                  onJumpToMessageAround={(cid, mid) =>
                    convData.handleJumpToConversation(cid, mid)
                  }
                  onReturnToLatest={convData.handleReturnToLatest}
                  promptedTransferIds={promptedTransferIds}
                  dismissedTransferIds={dismissedTransferIds}
                  onAcceptTransfer={chatActions.handleAcceptTransfer}
                  onRejectTransfer={(tid) =>
                    chatActions.handleRejectTransfer(tid, true)
                  }
                  onCancelTransfer={chatActions.handleCancelTransfer}
                  onRevealFile={handleRevealFile}
                  onOpenFile={handleOpenFile}
                  onStartScreenshot={contactTools.handleStartScreenshot}
                  onSaveDraftLocal={chatActions.handleSaveDraftLocal}
                  onNotify={notify}
                />
              ) : null}
            </>
          ) : activeTab === "contacts" ? (
            <>
              {!isCompact || compactView === "list" ? (
                <ContactsSidebar
                  fullWidth={isCompact}
                  width={effectiveSidebarWidth}
                  peers={snapshot.peers}
                  groups={snapshot.groups}
                  selfUserId={snapshot.self_profile.user_id}
                  selectedUserId={selectedContactId}
                  manualIpSelected={manualIpMode}
                  onSelectPeer={(uid) => {
                    setManualIpMode(false);
                    setSelectedContactId(uid);
                    if (isCompact) setCompactView("detail");
                  }}
                  onOpenGroup={(gid) =>
                    void contactTools.handleOpenGroupConversation(gid)
                  }
                  onSelectManualIp={() => {
                    setManualIpMode(true);
                    if (isCompact) setCompactView("detail");
                  }}
                  onOpenBroadcast={() => setBroadcastOpen(true)}
                  onStartChat={(uid) =>
                    void contactTools.handleStartChatWithPeer(uid)
                  }
                  onToggleBlocked={(uid, blocked) =>
                    void contactTools.handleTogglePeerBlocked(uid, blocked)
                  }
                  onRequestRemoveContact={(peer) => setRemoveContactTarget(peer)}
                />
              ) : null}

              {!isCompact ? (
                <SidebarResizeHandle
                  width={effectiveSidebarWidth}
                  onResize={setSidebarWidth}
                  onCommit={persistSidebarWidth}
                  onReset={() => persistSidebarWidth(DEFAULT_SIDEBAR_WIDTH)}
                />
              ) : null}

              {!isCompact || compactView === "detail" ? (
                <ContactDetailPane
                  peer={
                    selectedContactId
                      ? (peersById.get(selectedContactId) ?? null)
                      : null
                  }
                  manualIpMode={manualIpMode}
                  showBackButton={isCompact}
                  onBack={() => setCompactView("list")}
                  onStartChat={contactTools.handleStartChatWithPeer}
                  onSaveRemark={contactTools.handleSavePeerRemark}
                  onToggleBlocked={contactTools.handleTogglePeerBlocked}
                  onRequestRemoveContact={(peer) => setRemoveContactTarget(peer)}
                  onPreviewAvatar={setAvatarPreviewTarget}
                  onRefreshDiscovery={convData.handleRefreshDiscovery}
                  onNotify={notify}
                />
              ) : null}
            </>
          ) : activeTab === "transfers" ? (
            <Suspense fallback={null}>
              <TransferCenterPane
                isCompact={isCompact}
                transfers={snapshot.transfers}
                liveProgress={liveProgress}
                promptedTransferIds={promptedTransferIds}
                dismissedTransferIds={dismissedTransferIds}
                onRefreshTransfers={convData.refreshSnapshot}
                onAcceptTransfer={chatActions.handleAcceptTransfer}
                onRejectTransfer={(tid) =>
                  chatActions.handleRejectTransfer(tid, false)
                }
                onCancelTransfer={chatActions.handleCancelTransfer}
                onDeleteTransfer={chatActions.handleDeleteTransfer}
                onClearTransfers={chatActions.handleClearTransfers}
                onJumpToMessage={(convId, msgId) => {
                  void convData.handleJumpToConversation(convId, msgId);
                }}
                onRevealFile={handleRevealFile}
                onOpenFile={handleOpenFile}
              />
            </Suspense>
          ) : activeTab === "tools" ? (
            <Suspense fallback={null}>
              <ToolsPane
                isCompact={isCompact}
                activeSection={workbenchSection}
                onChangeSection={setWorkbenchSection}
                selfName={snapshot.self_profile.display_name}
                peers={snapshot.peers}
                groups={snapshot.groups}
                conversations={snapshot.conversations}
                activeConvTitle={activeConversation?.title ?? null}
                clipboardEntries={workbench.clipboardEntries}
                clipboardStatus={workbench.clipboardStatus}
                quickPhrases={workbench.quickPhrases}
                transfers={snapshot.transfers}
                liveProgress={liveProgress}
                shareRefreshSignal={shareRefreshSignal}
                networkStatus={snapshot.network_status}
                onRefreshTransfers={convData.refreshSnapshot}
                onOpenTransferCenter={() => setActiveTab("transfers")}
                onRevealFile={handleRevealFile}
                onOpenFile={handleOpenFile}
                onRefreshClipboard={workbench.refreshClipboardHistory}
                onUpdateClipboardStatus={workbench.handleUpdateClipboardStatus}
                onCopyClipboardEntry={workbench.handleCopyClipboardEntry}
                onInsertTextToChat={handleInsertTextToActiveChat}
                onSendClipboardImageToChat={
                  contactTools.handleSendClipboardImageToChat
                }
                onToggleClipboardPin={workbench.handleToggleClipboardPin}
                onDeleteClipboardEntry={workbench.handleDeleteClipboardEntry}
                onClearClipboardHistory={workbench.handleClearClipboardHistory}
                onSaveQuickPhrase={workbench.handleSaveQuickPhrase}
                onDeleteQuickPhrase={workbench.handleDeleteQuickPhrase}
                onSeedDefaultPhrases={workbench.handleSeedDefaultPhrases}
                onUseQuickPhrase={(phrase) => {
                  workbench.handleUseQuickPhraseById(phrase.phrase_id);
                  handleInsertTextToActiveChat(phrase.content);
                }}
                onSendRaffleResult={async (convId, text) => {
                  await chatActions.handleSendText(convId, text, null);
                }}
                onCreateGroupRaffle={async (payload) => {
                  await collabActions.handleSendRaffleCard(payload);
                  selectConversation(payload.convId, {
                    switchToMessages: true,
                  });
                }}
                onOpenBroadcast={() => setBroadcastOpen(true)}
                onOpenManualIp={() => {
                  setManualIpMode(true);
                  setActiveTab("contacts");
                  if (isCompact) setCompactView("detail");
                }}
                onOpenNetworkDiagnostic={() => {
                  setInitialSettingsCategory("network");
                  setActiveTab("settings");
                }}
                onOpenImageOcr={contactTools.handleOpenImageOcr}
                onStartScreenshot={contactTools.handleStartScreenshot}
                onPinLocalImage={contactTools.handlePinLocalImage}
                onNotify={notify}
                clockReport={clock.clockReport}
                clockDriftOffsetMs={clock.clockDriftOffsetMs}
                clockProbing={clock.clockProbing}
                clockCalibrating={clock.clockCalibrating}
                clockManualReference={clock.clockManualReference}
                clockTrustedDeviceIds={clock.clockTrustedDeviceIds}
                onRefreshClockProbe={() =>
                  clock.refreshClockProbe({ silent: false })
                }
                onToggleClockManualRef={clock.handleToggleClockManualRef}
                onToggleClockTrustDevice={clock.handleToggleClockTrustDevice}
                onApplyClockOffset={clock.handleApplyClockOffset}
              />
            </Suspense>
          ) : (
            <Suspense fallback={null}>
              <SettingsPane
                isCompact={isCompact}
                isDark={isDark}
                selfProfile={snapshot.self_profile}
                appLock={snapshot.app_lock}
                appSettings={appSettings}
                conversations={snapshot.conversations}
                themeMode={themeMode}
                sendMode={sendMode}
                networkStatus={snapshot.network_status}
                updateStatus={updates.updateStatus}
                onCheckUpdates={updates.handleCheckUpdates}
                onDownloadUpdate={updates.handleDownloadUpdate}
                onCancelUpdateDownload={updates.handleCancelUpdateDownload}
                onApplyUpdate={updates.handleApplyUpdate}
                onImportRelease={updates.handleImportRelease}
                onClearSharedRelease={updates.handleClearSharedRelease}
                initialCategory={initialSettingsCategory}
                onConsumeInitialCategory={() =>
                  setInitialSettingsCategory(null)
                }
                initialOpenAppLock={openAppLockOnSettings}
                onConsumeInitialOpenAppLock={() =>
                  setOpenAppLockOnSettings(false)
                }
                onSelectTheme={handleSelectTheme}
                onChangeSendMode={handleChangeSendMode}
                onUpdateSettings={handleUpdateSettings}
                onReloadSettings={loadAppSettings}
                onRefreshSnapshot={convData.refreshSnapshot}
                onUpdateProfile={convData.handleUpdateProfile}
                onOpenAvatarCrop={() => setAvatarCropOpen(true)}
                onPreviewAvatar={setAvatarPreviewTarget}
                onResetAvatar={convData.handleResetAvatar}
                onToggleRelay={convData.handleToggleRelay}
                onRefreshDiscovery={convData.handleRefreshDiscovery}
                multiDeviceEventTick={multiDeviceEventTick}
                onNotify={notify}
              />
            </Suspense>
          )}
        </div>

        {updates.activeUpdateBanner ? (
          <AppUpdateBanner
            activeUpdateBanner={updates.activeUpdateBanner}
            updateStatus={updates.updateStatus}
            onApplyUpdate={() => void updates.handleApplyUpdate()}
            onOpenAboutSettings={handleOpenAboutSettings}
            onDownloadUpdate={() => void updates.handleDownloadUpdate()}
            onDismiss={() =>
              updates.setDismissedUpdateVersion(
                updates.activeUpdateBanner!.version,
              )
            }
          />
        ) : null}
      </div>

      <AppModals
        snapshot={snapshot}
        messagesByConv={messagesByConv}
        activeConvId={activeConvId}
        broadcastOpen={broadcastOpen}
        onCloseBroadcast={() => setBroadcastOpen(false)}
        createGroupOpen={createGroupOpen}
        onCloseCreateGroup={() => setCreateGroupOpen(false)}
        groupManageState={groupManageState}
        managedGroup={managedGroup}
        onCloseGroupManage={() => setGroupManageState(null)}
        forwardMsg={forwardMsg}
        onCloseForward={() => setForwardMsg(null)}
        groupReadModal={groupReadModal}
        onCloseGroupReadModal={() => setGroupReadModal(null)}
        searchModalState={searchModalState}
        onCloseSearchModal={() => setSearchModalState(null)}
        removeContactTarget={removeContactTarget}
        onConfirmRemoveContact={contactTools.handleRemoveContactConfirm}
        onCloseRemoveContact={() => setRemoveContactTarget(null)}
        clearConvTarget={clearConvTarget}
        onConfirmClearConversation={chatActions.handleClearConversationConfirm}
        onCloseClearConversation={() => setClearConvTarget(null)}
        avatarCropOpen={avatarCropOpen}
        onSaveAvatar={convData.handleSaveAvatar}
        onCloseAvatarCrop={() => setAvatarCropOpen(false)}
        avatarPreviewTarget={avatarPreviewTarget}
        onPreviewAvatar={setAvatarPreviewTarget}
        onCloseAvatarPreview={() => setAvatarPreviewTarget(null)}
        workbenchOcrTarget={workbenchOcrTarget}
        onCloseOcrTarget={() => setWorkbenchOcrTarget(null)}
        onInsertTextToActiveChat={handleInsertTextToActiveChat}
        onMentionMemberInGroup={handleMentionMemberInGroup}
        onRefreshSnapshot={convData.refreshSnapshot}
        onLoadConversationMessages={convData.loadConversationMessages}
        onSelectConversation={selectConversation}
        onJumpToConversation={convData.handleJumpToConversation}
        onJumpToDate={convData.handleJumpToDate}
        onOpenFile={handleOpenFile}
        onRevealFile={handleRevealFile}
        onNotify={notify}
      />

      {snapshot.app_lock.enabled && snapshot.app_lock.locked ? (
        <AppLockScreen
          displayName={snapshot.self_profile.display_name}
          deviceName={snapshot.self_profile.device_name}
          onUnlocked={async () => {
            await convData.refreshSnapshot();
          }}
          onNotify={notify}
        />
      ) : null}

      <AppToastStack toasts={toasts} onDismiss={dismissToast} />
    </div>
    </DropZoneProvider>
  );
}

export default App;
