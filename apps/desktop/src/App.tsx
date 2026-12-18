import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AlertCircle, CheckCircle2, X } from "lucide-react";
import { ChatPane } from "./components/ChatPane";
import { ContactDetailPane } from "./components/ContactDetailPane";
import { ContactsSidebar } from "./components/ContactsSidebar";
import { ConversationSidebar } from "./components/ConversationSidebar";
import {
  BroadcastModal,
  CreateGroupModal,
  ForwardModal,
  GlobalSearchPlaceholderModal,
  GroupManageModal,
  GroupReadStatusModal,
} from "./components/Modals";
import { NavRail } from "./components/NavRail";
import {
  SettingsPlaceholderPane,
  ToolsPlaceholderPane,
} from "./components/PlaceholderPanes";
import { TransferCenterPane } from "./components/TransferCenterPane";
import { isTauriRuntime, limesApi } from "./lib/ipc";
import type {
  DraftDto,
  GroupReadStatusDto,
  LiveTransferProgress,
  MessageDto,
  NavTab,
  PeerDto,
  ThemeMode,
  UiCoreEvent,
  UiPresence,
  WorkbenchSnapshotDto,
} from "./types/limes";

const THEME_STORAGE_KEY = "limes.desktop.theme";

interface ToastNotice {
  id: number;
  message: string;
  tone: "info" | "error";
}

function getInitialTheme(): ThemeMode {
  try {
    const saved = localStorage.getItem(THEME_STORAGE_KEY);
    if (saved === "light" || saved === "dark" || saved === "system") {
      return saved;
    }
  } catch {
    // Ignore storage restriction
  }
  return "light";
}

function applyThemeClass(mode: ThemeMode) {
  const prefersDark =
    window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? false;
  const isDark = mode === "dark" || (mode === "system" && prefersDark);
  document.documentElement.classList.toggle("dark", isDark);
}

/**
 * Fallback preview snapshot used ONLY when opening `vite` directly in a browser
 * without the Tauri Rust backend (never used inside Tauri runtime).
 */
function buildBrowserPreviewSnapshot(): WorkbenchSnapshotDto {
  const now = Date.now();
  return {
    self_profile: {
      user_id: "0000000000000000000000000000000000000000000000000000000000000001",
      device_id: "000000000000000000000000000000000000000000000000000000000000000a",
      device_name: "DESKTOP-PREVIEW",
      display_name: "办公终端预览",
      department: "研发部",
      status_text: "预览模式（请使用 Tauri 桌面端连接真实 lm-core）",
      offline_notice: "",
      presence: "online",
      has_master_user_key: true,
      data_dir: "D:\\LimesData",
    },
    conversations: [
      {
        conv_id: "self",
        conv_type: "self_chat",
        title: "我的设备（文件传输助手）",
        peer_user_id: null,
        group_id: null,
        is_pinned: true,
        is_muted: false,
        unread_count: 0,
        last_msg_id: null,
        last_msg_preview: "跨设备秒传文件、截图与备忘",
        last_msg_at: now,
        draft_content: null,
      },
    ],
    peers: [],
    groups: [],
    drafts: [],
    transfers: [],
    network_status: {
      online_peer_count: 0,
      online_device_count: 0,
      is_bridge: false,
      relay_enabled: true,
      relay_bytes_per_sec: 0,
      relay_active_streams: 0,
      relay_max_streams: 64,
      relay_total_bytes: 0,
      relay_bridge_load: 0,
      quic_addr: "0.0.0.0:47682",
      discovery_addr: "0.0.0.0:47681",
      nics: [],
    },
    app_lock: { enabled: false, locked: false },
  };
}

export function App() {
  const [themeMode, setThemeMode] = useState<ThemeMode>(getInitialTheme);
  const [activeTab, setActiveTab] = useState<NavTab>("messages");
  const [snapshot, setSnapshot] = useState<WorkbenchSnapshotDto | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);

  const [activeConvId, setActiveConvId] = useState<string | null>(null);
  const [messagesByConv, setMessagesByConv] = useState<
    Record<string, MessageDto[]>
  >({});
  const [draftsByConv, setDraftsByConv] = useState<Record<string, DraftDto>>(
    {},
  );
  const [liveProgress, setLiveProgress] = useState<
    Record<string, LiveTransferProgress>
  >({});
  const [offlineNoticesByUser, setOfflineNoticesByUser] = useState<
    Record<string, string>
  >({});

  // Contacts view state
  const [selectedContactId, setSelectedContactId] = useState<string | null>(
    null,
  );
  const [manualIpMode, setManualIpMode] = useState(false);

  // Modals state
  const [broadcastOpen, setBroadcastOpen] = useState(false);
  const [createGroupOpen, setCreateGroupOpen] = useState(false);
  const [groupManageState, setGroupManageState] = useState<{
    groupId: string;
    tab: "announcement" | "members";
  } | null>(null);
  const [forwardMsg, setForwardMsg] = useState<MessageDto | null>(null);
  const [globalSearchOpen, setGlobalSearchOpen] = useState(false);
  const [groupReadModal, setGroupReadModal] = useState<{
    loading: boolean;
    status: GroupReadStatusDto | null;
  } | null>(null);

  // Subtle toast notifications
  const [toasts, setToasts] = useState<ToastNotice[]>([]);
  const toastIdRef = useRef(1);
  const activeConvIdRef = useRef<string | null>(null);
  activeConvIdRef.current = activeConvId;

  const notify = useCallback(
    (message: string, tone: "info" | "error" = "info") => {
      const id = toastIdRef.current++;
      setToasts((prev) => [...prev.slice(-2), { id, message, tone }]);
      window.setTimeout(() => {
        setToasts((prev) => prev.filter((t) => t.id !== id));
      }, 3600);
    },
    [],
  );

  // Apply light/dark theme immediately & react to system preference changes
  useEffect(() => {
    applyThemeClass(themeMode);
    try {
      localStorage.setItem(THEME_STORAGE_KEY, themeMode);
    } catch {
      // Ignore
    }
    if (themeMode !== "system") return;
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = () => applyThemeClass("system");
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, [themeMode]);

  const cycleTheme = useCallback(() => {
    setThemeMode((cur) =>
      cur === "light" ? "dark" : cur === "dark" ? "system" : "light",
    );
  }, []);

  const refreshSnapshot = useCallback(async () => {
    if (!isTauriRuntime()) {
      setSnapshot(buildBrowserPreviewSnapshot());
      return;
    }
    try {
      const snap = await limesApi.getWorkbenchSnapshot();
      setSnapshot(snap);
      setLoadError(null);
      setDraftsByConv(() => {
        const map: Record<string, DraftDto> = {};
        for (const d of snap.drafts) map[d.conv_id] = d;
        return map;
      });
      setActiveConvId((prev) => {
        if (prev && snap.conversations.some((c) => c.conv_id === prev)) {
          return prev;
        }
        return snap.conversations[0]?.conv_id ?? null;
      });
    } catch (err) {
      setLoadError(String(err));
    }
  }, []);

  const loadConversationMessages = useCallback(
    async (convId: string, markRead = true) => {
      if (!isTauriRuntime()) return;
      try {
        const list = await limesApi.listMessages(convId, null, 200);
        setMessagesByConv((prev) => ({ ...prev, [convId]: list }));

        if (markRead && snapshot) {
          const selfUid = snapshot.self_profile.user_id;
          const unreadIncoming = list
            .filter(
              (m) =>
                m.sender_uid !== selfUid &&
                m.status !== "recalled" &&
                m.msg_type !== "system",
            )
            .slice(-50)
            .map((m) => m.msg_id);
          if (unreadIncoming.length > 0) {
            void limesApi
              .markConversationRead(convId, unreadIncoming)
              .then(() => refreshSnapshot())
              .catch(() => {});
          }
        }
      } catch (err) {
        notify(`加载聊天记录失败：${String(err)}`, "error");
      }
    },
    [notify, refreshSnapshot, snapshot],
  );

  // Initial state snapshot hydration from lm-core (also runs after tray WebView rebuild!)
  useEffect(() => {
    void refreshSnapshot();
  }, [refreshSnapshot]);

  // Load messages when activeConvId changes
  useEffect(() => {
    if (activeConvId) {
      void loadConversationMessages(activeConvId, true);
    }
  }, [activeConvId, loadConversationMessages]);

  // Periodic light refresh of network/relay telemetry (every 3s)
  useEffect(() => {
    if (!isTauriRuntime()) return;
    const timer = window.setInterval(() => {
      void limesApi
        .getNetworkStatus()
        .then((net) => {
          setSnapshot((prev) =>
            prev ? { ...prev, network_status: net } : prev,
          );
        })
        .catch(() => {});
    }, 3000);
    return () => window.clearInterval(timer);
  }, []);

  // Subscribe to live `limes://core-event` bus from Rust `LimesCore`
  useEffect(() => {
    if (!isTauriRuntime()) return;
    let active = true;
    let unlisten: (() => void) | null = null;

    const handleEvent = (ev: UiCoreEvent) => {
      if (!active) return;

      switch (ev.type) {
        case "file_transfer_progress": {
          const now = Date.now();
          setLiveProgress((prev) => {
            const old = prev[ev.transfer_id];
            let speed = old?.speed_bytes_per_sec ?? 0;
            if (old && now > old.updated_at) {
              const dtSec = (now - old.updated_at) / 1000;
              const delta = Math.max(0, ev.transferred_bytes - old.transferred_bytes);
              if (dtSec >= 0.25) {
                speed = Math.round(delta / dtSec);
              }
            }
            return {
              ...prev,
              [ev.transfer_id]: {
                transfer_id: ev.transfer_id,
                transferred_bytes: ev.transferred_bytes,
                total_bytes: ev.total_bytes,
                speed_bytes_per_sec: speed,
                updated_at: now,
              },
            };
          });
          break;
        }
        case "message_received": {
          void refreshSnapshot();
          if (ev.message.conv_id === activeConvIdRef.current) {
            void loadConversationMessages(ev.message.conv_id, true);
          }
          break;
        }
        case "message_status_updated":
        case "message_recalled":
        case "read_receipt_received": {
          void refreshSnapshot();
          if (ev.conv_id === activeConvIdRef.current) {
            void loadConversationMessages(ev.conv_id, false);
          }
          break;
        }
        case "offline_notice_shown": {
          setOfflineNoticesByUser((prev) => ({
            ...prev,
            [ev.user_id]: ev.notice,
          }));
          break;
        }
        case "file_offer_pending": {
          notify(`收到大文件「${ev.file_name}」，请点击接收或另存为`);
          void refreshSnapshot();
          if (activeConvIdRef.current) {
            void loadConversationMessages(activeConvIdRef.current, false);
          }
          break;
        }
        case "file_transfer_completed": {
          setLiveProgress((prev) => {
            const copy = { ...prev };
            delete copy[ev.transfer_id];
            return copy;
          });
          notify(
            `${ev.direction === "send" ? "发送完成" : "接收完成"}：${ev.file_name}`,
          );
          void refreshSnapshot();
          if (activeConvIdRef.current) {
            void loadConversationMessages(activeConvIdRef.current, false);
          }
          break;
        }
        case "file_transfer_rejected": {
          notify(`文件「${ev.file_name}」已被拒收：${ev.detail}`, "error");
          void refreshSnapshot();
          break;
        }
        case "file_transfer_failed": {
          notify(`文件传输失败：${ev.reason}`, "error");
          void refreshSnapshot();
          break;
        }
        case "nudge_received": {
          notify(
            `收到即时呼唤：${ev.message || "对方提醒您查看消息"}（独立置顶弹窗将于 Session 6B 上线）`,
          );
          break;
        }
        case "peer_discovered":
        case "peer_updated":
        case "peer_offline":
        case "peer_profile_updated":
        case "presence_changed":
        case "group_updated":
        case "group_announcement_updated":
        case "sync_completed":
        case "network_healed":
        case "relay_toggled":
        case "app_lock_changed": {
          void refreshSnapshot();
          if (activeConvIdRef.current) {
            void loadConversationMessages(activeConvIdRef.current, false);
          }
          break;
        }
        default:
          break;
      }
    };

    void limesApi
      .subscribeCoreEvents(handleEvent)
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});

    return () => {
      active = false;
      unlisten?.();
    };
  }, [loadConversationMessages, notify, refreshSnapshot]);

  // Global keyboard shortcuts (Ctrl+K, Alt+1..5)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setGlobalSearchOpen(true);
      } else if (e.altKey && e.key === "1") {
        setActiveTab("messages");
      } else if (e.altKey && e.key === "2") {
        setActiveTab("contacts");
      } else if (e.altKey && e.key === "3") {
        setActiveTab("transfers");
      } else if (e.altKey && e.key === "4") {
        setActiveTab("tools");
      } else if (e.altKey && e.key === "5") {
        setActiveTab("settings");
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  // Derived lookups
  const peersById = useMemo(() => {
    const map = new Map<string, PeerDto>();
    for (const p of snapshot?.peers ?? []) map.set(p.user_id, p);
    return map;
  }, [snapshot?.peers]);

  const groupsById = useMemo(() => {
    const map = new Map<string, (typeof snapshot extends null ? never : NonNullable<typeof snapshot>["groups"][number])>();
    for (const g of snapshot?.groups ?? []) map.set(g.group_id, g);
    return map;
  }, [snapshot?.groups]);

  const activeConversation = useMemo(
    () =>
      snapshot?.conversations.find((c) => c.conv_id === activeConvId) ?? null,
    [snapshot?.conversations, activeConvId],
  );

  const activePeer = useMemo(() => {
    if (!activeConversation?.peer_user_id) return null;
    return peersById.get(activeConversation.peer_user_id) ?? null;
  }, [activeConversation, peersById]);

  const activeGroup = useMemo(() => {
    if (!activeConversation?.group_id) return null;
    return groupsById.get(activeConversation.group_id) ?? null;
  }, [activeConversation, groupsById]);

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
          t.state === "pending_manual" ||
          t.state === "queued" ||
          t.state === "transferring",
      ).length,
    [snapshot?.transfers],
  );

  // Action handlers
  const handleToggleRelay = async (enabled: boolean) => {
    try {
      const net = await limesApi.setRelayEnabled(enabled);
      setSnapshot((prev) => (prev ? { ...prev, network_status: net } : prev));
      notify(enabled ? "已恢复双网卡 E2EE 跃点中继转发" : "已暂停本机跃点中继转发");
    } catch (err) {
      notify(`切换中继状态失败：${String(err)}`, "error");
    }
  };

  const handleRefreshDiscovery = async () => {
    try {
      await limesApi.triggerDiscoveryBurst();
      notify("已广播局域网发现脉冲，正在刷新在线节点");
      window.setTimeout(() => void refreshSnapshot(), 600);
    } catch (err) {
      notify(`刷新网络发现失败：${String(err)}`, "error");
    }
  };

  const handleChangePresence = async (presence: UiPresence) => {
    try {
      await limesApi.setPresence(presence);
      await refreshSnapshot();
    } catch (err) {
      notify(`切换在线状态失败：${String(err)}`, "error");
    }
  };

  const handleUpdateProfile = async (payload: {
    displayName: string;
    department: string;
    statusText: string;
    offlineNotice: string;
  }) => {
    try {
      await limesApi.updateProfile(payload);
      await refreshSnapshot();
      notify("个人资料与离线提示语已同步至在线同事");
    } catch (err) {
      notify(`更新个人资料失败：${String(err)}`, "error");
    }
  };

  const handleSendText = async (
    convId: string,
    text: string,
    replyToId: string | null,
  ) => {
    try {
      if (convId === "self") {
        await limesApi.sendSelfNote(text);
      } else if (convId.startsWith("dm:")) {
        const uid = convId.slice(3);
        const rep = await limesApi.sendDmMessage(uid, text, replyToId);
        if (rep.offline_notice) {
          setOfflineNoticesByUser((prev) => ({
            ...prev,
            [uid]: rep.offline_notice!,
          }));
        }
      } else if (convId.startsWith("grp:")) {
        const gid = convId.slice(4);
        await limesApi.sendGroupMessage(gid, text, replyToId, [], false);
      }
      await refreshSnapshot();
      await loadConversationMessages(convId, false);
    } catch (err) {
      notify(`发送消息失败：${String(err)}`, "error");
    }
  };

  const handleSendFiles = async (convId: string, paths: string[]) => {
    try {
      const count = await limesApi.sendFilesToConversation(convId, paths);
      notify(`已将 ${count} 项文件/文件夹加入高速流式传输队列`);
      await refreshSnapshot();
      await loadConversationMessages(convId, false);
    } catch (err) {
      notify(`发送文件失败：${String(err)}`, "error");
    }
  };

  const handleSendPastedImage = async (
    convId: string,
    fileName: string,
    bytes: number[],
  ) => {
    try {
      await limesApi.sendPastedImage(convId, fileName, bytes);
      await refreshSnapshot();
      await loadConversationMessages(convId, false);
    } catch (err) {
      notify(`发送粘贴图片失败：${String(err)}`, "error");
    }
  };

  const handleOpenGroupReadStatus = async (groupId: string, msgId: string) => {
    setGroupReadModal({ loading: true, status: null });
    try {
      const status = await limesApi.getGroupMessageReadStatus(groupId, msgId);
      setGroupReadModal({ loading: false, status });
    } catch (err) {
      setGroupReadModal(null);
      notify(`获取群已读名单失败：${String(err)}`, "error");
    }
  };

  if (loadError) {
    return (
      <div className="flex h-screen w-screen flex-col items-center justify-center bg-slate-50 p-6 text-center dark:bg-slate-950">
        <AlertCircle size={32} strokeWidth={1.75} className="mb-3 text-rose-500" />
        <h1 className="text-base font-semibold text-slate-900 dark:text-slate-100">
          无法连接到 Limes 本地引擎
        </h1>
        <p className="mt-1 max-w-md text-xs text-slate-500 dark:text-slate-400">
          {loadError}
        </p>
        <button
          type="button"
          onClick={() => void refreshSnapshot()}
          className="mt-4 inline-flex h-9 items-center rounded-lg bg-indigo-600 px-4 text-xs font-medium text-white hover:bg-indigo-700"
        >
          重试连接
        </button>
      </div>
    );
  }

  if (!snapshot) {
    return (
      <div className="flex h-screen w-screen items-center justify-center bg-slate-50 text-xs text-slate-500 dark:bg-slate-950 dark:text-slate-400">
        正在从 Limes 核心引擎恢复工作台状态...
      </div>
    );
  }

  const managedGroup = groupManageState
    ? groupsById.get(groupManageState.groupId) ?? null
    : null;

  return (
    <div className="flex h-screen w-screen overflow-hidden bg-slate-50 text-slate-900 dark:bg-slate-950 dark:text-slate-100">
      {/* Column 1: Left Navigation Rail */}
      <NavRail
        activeTab={activeTab}
        onSelectTab={setActiveTab}
        selfProfile={snapshot.self_profile}
        unreadTotal={unreadTotal}
        activeTransferCount={activeTransferCount}
        themeMode={themeMode}
        onCycleTheme={cycleTheme}
        onChangePresence={handleChangePresence}
        onUpdateProfile={handleUpdateProfile}
        onClickLockPlaceholder={() =>
          notify("客户端访问密码锁屏与 24 位恢复码界面将于 Session 6B 上线")
        }
      />

      {/* Columns 2 & 3 by active tab */}
      {activeTab === "messages" ? (
        <>
          <ConversationSidebar
            conversations={snapshot.conversations}
            peersById={peersById}
            activeConvId={activeConvId}
            onSelectConversation={(cid) => setActiveConvId(cid)}
            onTogglePin={(cid, pinned) => {
              void limesApi
                .setConversationPinned(cid, pinned)
                .then(() => refreshSnapshot())
                .catch((err) => notify(String(err), "error"));
            }}
            onToggleMute={(cid, muted) => {
              void limesApi
                .setConversationMuted(cid, muted)
                .then(() => refreshSnapshot())
                .catch((err) => notify(String(err), "error"));
            }}
            onDeleteConversation={(cid) => {
              void limesApi
                .deleteConversation(cid)
                .then(() => refreshSnapshot())
                .catch((err) => notify(String(err), "error"));
            }}
            onOpenCreateGroup={() => setCreateGroupOpen(true)}
            onOpenBroadcast={() => setBroadcastOpen(true)}
            onOpenGlobalSearch={() => setGlobalSearchOpen(true)}
            networkStatus={snapshot.network_status}
            onToggleRelay={handleToggleRelay}
            onRefreshDiscovery={handleRefreshDiscovery}
          />

          <ChatPane
            conversation={activeConversation}
            peer={activePeer}
            group={activeGroup}
            selfUserId={snapshot.self_profile.user_id}
            messages={activeConvId ? messagesByConv[activeConvId] ?? [] : []}
            draft={activeConvId ? draftsByConv[activeConvId] : undefined}
            liveProgress={liveProgress}
            offlineNoticeOverride={
              activePeer ? offlineNoticesByUser[activePeer.user_id] ?? null : null
            }
            onSendText={handleSendText}
            onSendFiles={handleSendFiles}
            onSendPastedImage={handleSendPastedImage}
            onRetryMessage={async (msgId) => {
              try {
                await limesApi.retryMessage(msgId);
                notify("已重新尝试发送消息");
                await refreshSnapshot();
                if (activeConvId) {
                  await loadConversationMessages(activeConvId, false);
                }
              } catch (err) {
                notify(`重发失败：${String(err)}`, "error");
              }
            }}
            onRecallMessage={async (msgId) => {
              try {
                await limesApi.recallMessage(msgId);
                await refreshSnapshot();
                if (activeConvId) {
                  await loadConversationMessages(activeConvId, false);
                }
              } catch (err) {
                notify(`撤回失败：${String(err)}`, "error");
              }
            }}
            onDeleteMessage={async (msgId) => {
              try {
                await limesApi.deleteMessage(msgId);
                if (activeConvId) {
                  await loadConversationMessages(activeConvId, false);
                }
              } catch (err) {
                notify(`删除失败：${String(err)}`, "error");
              }
            }}
            onOpenForward={(msg) => setForwardMsg(msg)}
            onOpenGroupReadStatus={(gid, mid) =>
              void handleOpenGroupReadStatus(gid, mid)
            }
            onOpenGroupManage={(tab) => {
              if (activeGroup) {
                setGroupManageState({ groupId: activeGroup.group_id, tab });
              }
            }}
            onOpenGlobalSearch={() => setGlobalSearchOpen(true)}
            onAcceptTransfer={async (tid, customPath) => {
              try {
                await limesApi.acceptPendingTransfer(tid, customPath);
                notify("已同意接收大文件，开始校验并高速传输");
                await refreshSnapshot();
              } catch (err) {
                notify(`接收文件失败：${String(err)}`, "error");
              }
            }}
            onRejectTransfer={async (tid) => {
              try {
                await limesApi.rejectPendingTransfer(tid);
                notify("已拒收该大文件");
                await refreshSnapshot();
                if (activeConvId) {
                  await loadConversationMessages(activeConvId, false);
                }
              } catch (err) {
                notify(`拒收失败：${String(err)}`, "error");
              }
            }}
            onCancelTransfer={async (tid) => {
              try {
                await limesApi.cancelTransfer(tid);
                notify("已取消传输任务");
                await refreshSnapshot();
              } catch (err) {
                notify(`取消失败：${String(err)}`, "error");
              }
            }}
            onRevealFile={async (path) => {
              try {
                await limesApi.revealInExplorer(path);
              } catch (err) {
                notify(`定位文件失败：${String(err)}`, "error");
              }
            }}
            onOpenFile={async (path) => {
              try {
                await limesApi.openLocalFile(path);
              } catch (err) {
                notify(`打开文件失败：${String(err)}`, "error");
              }
            }}
            onSaveDraftLocal={(convId, content, replyId) => {
              setDraftsByConv((prev) => {
                const next = { ...prev };
                if (!content.trim() && !replyId) {
                  delete next[convId];
                } else {
                  next[convId] = {
                    conv_id: convId,
                    content,
                    reply_to_id: replyId,
                    updated_at: Date.now(),
                  };
                }
                return next;
              });
              setSnapshot((prev) => {
                if (!prev) return prev;
                return {
                  ...prev,
                  conversations: prev.conversations.map((c) =>
                    c.conv_id === convId
                      ? {
                          ...c,
                          draft_content: content.trim() ? content : null,
                        }
                      : c,
                  ),
                };
              });
            }}
            onNotify={notify}
          />
        </>
      ) : activeTab === "contacts" ? (
        <>
          <ContactsSidebar
            peers={snapshot.peers}
            selectedUserId={selectedContactId}
            manualIpSelected={manualIpMode}
            onSelectPeer={(uid) => {
              setManualIpMode(false);
              setSelectedContactId(uid);
            }}
            onSelectManualIp={() => setManualIpMode(true)}
            onOpenBroadcast={() => setBroadcastOpen(true)}
            networkStatus={snapshot.network_status}
            onToggleRelay={handleToggleRelay}
            onRefreshDiscovery={handleRefreshDiscovery}
          />

          <ContactDetailPane
            peer={
              selectedContactId ? peersById.get(selectedContactId) ?? null : null
            }
            manualIpMode={manualIpMode}
            onStartChat={async (uid) => {
              try {
                const convId = await limesApi.openDmConversation(uid);
                await refreshSnapshot();
                setActiveConvId(convId);
                setActiveTab("messages");
              } catch (err) {
                notify(`打开会话失败：${String(err)}`, "error");
              }
            }}
            onSaveRemark={async (uid, remark) => {
              try {
                await limesApi.setPeerRemark(uid, remark);
                await refreshSnapshot();
                notify("备注名已更新");
              } catch (err) {
                notify(`保存备注失败：${String(err)}`, "error");
              }
            }}
            onToggleBlocked={async (uid, blocked) => {
              try {
                await limesApi.setPeerBlocked(uid, blocked);
                await refreshSnapshot();
                notify(blocked ? "已本地屏蔽该联系人" : "已解除屏蔽");
              } catch (err) {
                notify(`操作失败：${String(err)}`, "error");
              }
            }}
            onRefreshDiscovery={handleRefreshDiscovery}
            onNotify={notify}
          />
        </>
      ) : activeTab === "transfers" ? (
        <TransferCenterPane
          transfers={snapshot.transfers}
          liveProgress={liveProgress}
          networkStatus={snapshot.network_status}
          onRefreshTransfers={refreshSnapshot}
          onAcceptTransfer={async (tid, customPath) => {
            try {
              await limesApi.acceptPendingTransfer(tid, customPath);
              notify("已开始接收大文件");
              await refreshSnapshot();
            } catch (err) {
              notify(`接收失败：${String(err)}`, "error");
            }
          }}
          onRejectTransfer={async (tid) => {
            try {
              await limesApi.rejectPendingTransfer(tid);
              notify("已拒收大文件");
              await refreshSnapshot();
            } catch (err) {
              notify(`拒收失败：${String(err)}`, "error");
            }
          }}
          onCancelTransfer={async (tid) => {
            try {
              await limesApi.cancelTransfer(tid);
              notify("已取消传输");
              await refreshSnapshot();
            } catch (err) {
              notify(`取消失败：${String(err)}`, "error");
            }
          }}
          onRevealFile={async (path) => {
            try {
              await limesApi.revealInExplorer(path);
            } catch (err) {
              notify(`定位文件失败：${String(err)}`, "error");
            }
          }}
          onOpenFile={async (path) => {
            try {
              await limesApi.openLocalFile(path);
            } catch (err) {
              notify(`打开文件失败：${String(err)}`, "error");
            }
          }}
          onToggleRelay={handleToggleRelay}
          onRefreshDiscovery={handleRefreshDiscovery}
        />
      ) : activeTab === "tools" ? (
        <ToolsPlaceholderPane
          networkStatus={snapshot.network_status}
          onToggleRelay={handleToggleRelay}
          onRefreshDiscovery={handleRefreshDiscovery}
        />
      ) : (
        <SettingsPlaceholderPane
          selfProfile={snapshot.self_profile}
          appLock={snapshot.app_lock}
          themeMode={themeMode}
          onSelectTheme={setThemeMode}
          networkStatus={snapshot.network_status}
          onToggleRelay={handleToggleRelay}
          onRefreshDiscovery={handleRefreshDiscovery}
        />
      )}

      {/* Modals */}
      {broadcastOpen ? (
        <BroadcastModal
          peers={snapshot.peers}
          onClose={() => setBroadcastOpen(false)}
          onSent={refreshSnapshot}
          onNotify={notify}
        />
      ) : null}

      {createGroupOpen ? (
        <CreateGroupModal
          peers={snapshot.peers}
          onClose={() => setCreateGroupOpen(false)}
          onCreated={async (grp) => {
            await refreshSnapshot();
            setActiveConvId(grp.conv_id);
            setActiveTab("messages");
            notify(`已创建群聊「${grp.name}」`);
          }}
          onNotify={notify}
        />
      ) : null}

      {groupManageState && managedGroup ? (
        <GroupManageModal
          group={managedGroup}
          selfUserId={snapshot.self_profile.user_id}
          peers={snapshot.peers}
          initialTab={groupManageState.tab}
          onClose={() => setGroupManageState(null)}
          onUpdated={async () => {
            await refreshSnapshot();
            if (activeConvId) {
              await loadConversationMessages(activeConvId, false);
            }
          }}
          onNotify={notify}
        />
      ) : null}

      {forwardMsg ? (
        <ForwardModal
          conversations={snapshot.conversations}
          msgId={forwardMsg.msg_id}
          previewText={forwardMsg.content}
          onClose={() => setForwardMsg(null)}
          onForwarded={(count) => {
            notify(`已转发给 ${count} 个会话`);
            void refreshSnapshot();
          }}
          onNotify={notify}
        />
      ) : null}

      {groupReadModal ? (
        <GroupReadStatusModal
          status={groupReadModal.status}
          loading={groupReadModal.loading}
          onClose={() => setGroupReadModal(null)}
        />
      ) : null}

      {globalSearchOpen ? (
        <GlobalSearchPlaceholderModal
          conversations={snapshot.conversations}
          onSelectConversation={(cid) => {
            setActiveConvId(cid);
            setActiveTab("messages");
          }}
          onClose={() => setGlobalSearchOpen(false)}
        />
      ) : null}

      {/* Non-intrusive Toast Stack */}
      {toasts.length > 0 ? (
        <div className="pointer-events-none fixed right-4 bottom-4 z-50 flex flex-col gap-2">
          {toasts.map((t) => (
            <div
              key={t.id}
              className={`pointer-events-auto flex max-w-sm items-center gap-2.5 rounded-xl border px-3.5 py-2.5 text-xs font-medium shadow-lg ${
                t.tone === "error"
                  ? "border-rose-200 bg-white text-rose-700 dark:border-rose-500/30 dark:bg-slate-900 dark:text-rose-300"
                  : "border-slate-200 bg-white text-slate-800 dark:border-slate-700 dark:bg-slate-900 dark:text-slate-100"
              }`}
            >
              {t.tone === "error" ? (
                <AlertCircle size={15} strokeWidth={1.75} className="shrink-0" />
              ) : (
                <CheckCircle2
                  size={15}
                  strokeWidth={1.75}
                  className="shrink-0 text-indigo-600 dark:text-indigo-400"
                />
              )}
              <span className="flex-1">{t.message}</span>
              <button
                type="button"
                onClick={() =>
                  setToasts((prev) => prev.filter((item) => item.id !== t.id))
                }
                className="text-slate-400 hover:text-slate-600 dark:hover:text-slate-200"
                aria-label="关闭通知"
              >
                <X size={13} strokeWidth={1.75} />
              </button>
            </div>
          ))}
        </div>
      ) : null}
    </div>
  );
}

export default App;
