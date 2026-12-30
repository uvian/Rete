import {
  useCallback,
  useEffect,
  useRef,
  type Dispatch,
  type RefObject,
  type SetStateAction,
} from "react";
import { primeAvatarCache } from "../lib/avatarCache";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import type {
  DraftDto,
  MessageDto,
  NavTab,
  UiPresence,
  WorkbenchSnapshotDto,
} from "../types/limes";
import { buildBrowserPreviewData } from "./useBrowserPreviewData";

const SNAPSHOT_REFRESH_DEBOUNCE_MS = 80;

export function useConversationData({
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
}: {
  setSnapshot: Dispatch<SetStateAction<WorkbenchSnapshotDto | null>>;
  setLoadError: Dispatch<SetStateAction<string | null>>;
  setDraftsByConv: Dispatch<SetStateAction<Record<string, DraftDto>>>;
  setActiveConvId: Dispatch<SetStateAction<string | null>>;
  setCompactView: Dispatch<SetStateAction<"list" | "detail">>;
  messagesByConv: Record<string, MessageDto[]>;
  setMessagesByConv: Dispatch<SetStateAction<Record<string, MessageDto[]>>>;
  setHasMoreOlderByConv: Dispatch<SetStateAction<Record<string, boolean>>>;
  loadingOlderByConv: Record<string, boolean>;
  setLoadingOlderByConv: Dispatch<SetStateAction<Record<string, boolean>>>;
  setHistoryWindowConvId: Dispatch<SetStateAction<string | null>>;
  setJumpTargetMsgId: Dispatch<SetStateAction<string | null>>;
  setActiveTab: Dispatch<SetStateAction<NavTab>>;
  setOpenAppLockOnSettings: Dispatch<SetStateAction<boolean>>;
  snapshotRef: RefObject<WorkbenchSnapshotDto | null>;
  hasSnapshotRef: RefObject<boolean>;
  selfUidRef: RefObject<string>;
  activeConvIdRef: RefObject<string | null>;
  historyWindowConvIdRef: RefObject<string | null>;
  markedReadIdsRef: { current: Map<string, Set<string>> };
  draftLocalEditAtRef: { current: Map<string, number> };
  notify: (message: string, tone?: "info" | "error") => void;
}) {
  const refreshSnapshotInFlightRef = useRef<Promise<void> | null>(null);
  const refreshSnapshotDirtyRef = useRef(false);
  const refreshSnapshotTimerRef = useRef<number | null>(null);
  const msgLoadInFlightRef = useRef<Map<string, Promise<void>>>(new Map());
  const msgLoadPendingRef = useRef<
    Map<
      string,
      {
        markRead: boolean;
        allowDuringHistoryWindow: boolean;
        specificUnreadIds: Set<string> | null;
      }
    >
  >(new Map());
  const discoveryTimerRef = useRef<number | null>(null);
  const jumpReqSeqRef = useRef(0);

  useEffect(() => {
    return () => {
      if (discoveryTimerRef.current !== null) {
        window.clearTimeout(discoveryTimerRef.current);
        discoveryTimerRef.current = null;
      }
      if (refreshSnapshotTimerRef.current !== null) {
        window.clearTimeout(refreshSnapshotTimerRef.current);
        refreshSnapshotTimerRef.current = null;
      }
    };
  }, []);

  const clearScheduledSnapshotRefresh = useCallback(() => {
    if (refreshSnapshotTimerRef.current !== null) {
      window.clearTimeout(refreshSnapshotTimerRef.current);
      refreshSnapshotTimerRef.current = null;
    }
  }, []);

  const refreshSnapshot = useCallback(async () => {
    clearScheduledSnapshotRefresh();
    if (!isTauriRuntime()) {
      const preview = buildBrowserPreviewData();
      setSnapshot((prev) => prev ?? preview.snapshot);
      setMessagesByConv((prev) =>
        Object.keys(prev).length > 0 ? prev : preview.messages,
      );
      return;
    }
    if (refreshSnapshotInFlightRef.current) {
      refreshSnapshotDirtyRef.current = true;
      return refreshSnapshotInFlightRef.current;
    }
    const run = async () => {
      try {
        do {
          refreshSnapshotDirtyRef.current = false;
          const snap = await limesApi.getWorkbenchSnapshot();
          setSnapshot(snap);
          setLoadError(null);
          setDraftsByConv((prev) => {
            const now = Date.now();
            const map: Record<string, DraftDto> = {};
            for (const d of snap.drafts) {
              const localTs = draftLocalEditAtRef.current.get(d.conv_id);
              if (localTs && now - localTs < 1500) {
                if (prev[d.conv_id]) {
                  map[d.conv_id] = prev[d.conv_id];
                }
              } else {
                map[d.conv_id] = d;
              }
            }
            for (const [cid, localTs] of draftLocalEditAtRef.current.entries()) {
              if (now - localTs < 1500 && prev[cid] && !(cid in map)) {
                map[cid] = prev[cid];
              } else if (now - localTs >= 1500) {
                draftLocalEditAtRef.current.delete(cid);
              }
            }
            return map;
          });
          setActiveConvId((prev) => {
            if (prev && snap.conversations.some((c) => c.conv_id === prev)) {
              return prev;
            }
            return null;
          });
          if (
            activeConvIdRef.current &&
            !snap.conversations.some((c) => c.conv_id === activeConvIdRef.current)
          ) {
            setCompactView("list");
          }
        } while (refreshSnapshotDirtyRef.current);
      } catch (err) {
        if (!hasSnapshotRef.current) {
          setLoadError(String(err));
        } else {
          notify(`刷新数据失败：${String(err)}`, "error");
        }
      } finally {
        refreshSnapshotInFlightRef.current = null;
      }
    };
    const promise = run();
    refreshSnapshotInFlightRef.current = promise;
    return promise;
  }, [
    activeConvIdRef,
    clearScheduledSnapshotRefresh,
    draftLocalEditAtRef,
    hasSnapshotRef,
    notify,
    setActiveConvId,
    setCompactView,
    setDraftsByConv,
    setLoadError,
    setMessagesByConv,
    setSnapshot,
  ]);

  const scheduleSnapshotRefresh = useCallback(() => {
    if (!isTauriRuntime()) {
      void refreshSnapshot();
      return;
    }
    if (refreshSnapshotInFlightRef.current) {
      refreshSnapshotDirtyRef.current = true;
      return;
    }
    if (refreshSnapshotTimerRef.current !== null) return;
    refreshSnapshotTimerRef.current = window.setTimeout(() => {
      refreshSnapshotTimerRef.current = null;
      void refreshSnapshot();
    }, SNAPSHOT_REFRESH_DEBOUNCE_MS);
  }, [refreshSnapshot]);

  const loadConversationMessages = useCallback(
    async (
      convId: string,
      markRead = true,
      opts?: { allowDuringHistoryWindow?: boolean; specificUnreadIds?: string[] },
    ) => {
      if (!isTauriRuntime()) return;
      const allowDuringHistory = Boolean(opts?.allowDuringHistoryWindow);
      if (!allowDuringHistory && historyWindowConvIdRef.current === convId) {
        return;
      }

      const existingInFlight = msgLoadInFlightRef.current.get(convId);
      if (existingInFlight) {
        const prev = msgLoadPendingRef.current.get(convId);
        const incomingSpecific =
          opts?.specificUnreadIds && opts.specificUnreadIds.length > 0
            ? opts.specificUnreadIds
            : null;
        if (!prev) {
          msgLoadPendingRef.current.set(convId, {
            markRead,
            allowDuringHistoryWindow: allowDuringHistory,
            specificUnreadIds:
              markRead && incomingSpecific ? new Set(incomingSpecific) : null,
          });
        } else {
          let mergedSpecific = prev.specificUnreadIds;
          if (markRead) {
            if (!prev.markRead) {
              mergedSpecific = incomingSpecific
                ? new Set(incomingSpecific)
                : null;
            } else if (mergedSpecific !== null) {
              if (incomingSpecific === null) {
                mergedSpecific = null;
              } else {
                for (const id of incomingSpecific) mergedSpecific.add(id);
              }
            }
          }
          msgLoadPendingRef.current.set(convId, {
            markRead: prev.markRead || markRead,
            allowDuringHistoryWindow:
              prev.allowDuringHistoryWindow || allowDuringHistory,
            specificUnreadIds: mergedSpecific,
          });
        }
        return existingInFlight;
      }

      const run = async () => {
        let nextParams: {
          markRead: boolean;
          allowDuringHistoryWindow: boolean;
          specificUnreadIds: string[] | undefined;
        } | null = {
          markRead,
          allowDuringHistoryWindow: allowDuringHistory,
          specificUnreadIds: opts?.specificUnreadIds,
        };

        try {
          while (nextParams) {
            const current = nextParams;
            nextParams = null;

            if (
              current.allowDuringHistoryWindow ||
              historyWindowConvIdRef.current !== convId
            ) {
              try {
                const pageSize = 100;
                const fresh = await limesApi.listMessages(
                  convId,
                  null,
                  pageSize,
                );
                if (
                  current.allowDuringHistoryWindow ||
                  historyWindowConvIdRef.current !== convId
                ) {
                  setMessagesByConv((prev) => {
                    const existing = prev[convId] ?? [];
                    if (existing.length === 0 || fresh.length === 0) {
                      return { ...prev, [convId]: fresh };
                    }
                    // Preserve any already-paginated older history before the fresh tail window
                    const freshIds = new Set(fresh.map((m) => m.msg_id));
                    const oldestFreshTs = fresh[0].created_at;
                    const preservedOlder = existing.filter(
                      (m) =>
                        m.created_at < oldestFreshTs && !freshIds.has(m.msg_id),
                    );
                    if (preservedOlder.length === 0) {
                      return { ...prev, [convId]: fresh };
                    }
                    return { ...prev, [convId]: [...preservedOlder, ...fresh] };
                  });
                  setHasMoreOlderByConv((prev) => {
                    if (convId in prev) return prev;
                    return { ...prev, [convId]: fresh.length >= pageSize };
                  });

                  if (current.markRead) {
                    const selfUid = selfUidRef.current;
                    if (selfUid) {
                      let markedSet = markedReadIdsRef.current.get(convId);
                      if (!markedSet) {
                        markedSet = new Set<string>();
                        markedReadIdsRef.current.set(convId, markedSet);
                      }
                      const specificSet =
                        current.specificUnreadIds &&
                        current.specificUnreadIds.length > 0
                          ? new Set(current.specificUnreadIds)
                          : null;
                      const incomingMessages = fresh.filter(
                        (m) =>
                          m.sender_uid !== selfUid &&
                          m.status !== "recalled" &&
                          m.msg_type !== "system" &&
                          !(
                            m.burn_card &&
                            !m.burn_card.burned &&
                            m.burn_card.revealed_at_ms === null
                          ),
                      );
                      const conv = snapshotRef.current?.conversations.find(
                        (c) => c.conv_id === convId,
                      );
                      const hasConvUnread = (conv?.unread_count ?? 0) > 0;
                      const candidateIds = specificSet
                        ? incomingMessages
                            .filter((m) => specificSet.has(m.msg_id))
                            .map((m) => m.msg_id)
                        : incomingMessages.slice(-50).map((m) => m.msg_id);
                      const toMark = candidateIds.filter(
                        (id) => !markedSet!.has(id),
                      );
                      if (
                        toMark.length > 0 ||
                        (hasConvUnread && !specificSet)
                      ) {
                        for (const id of toMark) markedSet.add(id);
                        void limesApi
                          .markConversationRead(convId, toMark)
                          .then(() => refreshSnapshot())
                          .catch((err) => {
                            for (const id of toMark) markedSet?.delete(id);
                            console.warn(
                              "Failed to mark conversation read:",
                              err,
                            );
                          });
                      }
                    }
                  }
                }
              } catch (err) {
                notify(`加载聊天记录失败：${String(err)}`, "error");
              }
            }

            const pending = msgLoadPendingRef.current.get(convId);
            if (pending) {
              msgLoadPendingRef.current.delete(convId);
              nextParams = {
                markRead: pending.markRead,
                allowDuringHistoryWindow: pending.allowDuringHistoryWindow,
                specificUnreadIds: pending.specificUnreadIds
                  ? Array.from(pending.specificUnreadIds)
                  : undefined,
              };
            }
          }
        } finally {
          msgLoadPendingRef.current.delete(convId);
          msgLoadInFlightRef.current.delete(convId);
        }
      };

      const promise = run();
      msgLoadInFlightRef.current.set(convId, promise);
      return promise;
    },
    [
      historyWindowConvIdRef,
      markedReadIdsRef,
      notify,
      refreshSnapshot,
      selfUidRef,
      setHasMoreOlderByConv,
      setMessagesByConv,
      snapshotRef,
    ],
  );

  const loadOlderMessages = useCallback(
    async (convId: string) => {
      if (!isTauriRuntime()) return;
      if (loadingOlderByConv[convId]) return;
      const existing = messagesByConv[convId] ?? [];
      if (existing.length === 0) {
        setHasMoreOlderByConv((prev) => ({ ...prev, [convId]: false }));
        return;
      }

      const oldestTs = existing[0].created_at;
      const pageSize = 100;
      setLoadingOlderByConv((prev) => ({ ...prev, [convId]: true }));
      try {
        const older = await limesApi.listMessages(convId, oldestTs, pageSize);
        if (older.length < pageSize) {
          setHasMoreOlderByConv((prev) => ({ ...prev, [convId]: false }));
        }
        if (older.length > 0) {
          setMessagesByConv((prev) => {
            const cur = prev[convId] ?? [];
            const seen = new Set(cur.map((m) => m.msg_id));
            const uniqueOlder = older.filter((m) => !seen.has(m.msg_id));
            if (uniqueOlder.length === 0) return prev;
            const merged = [...uniqueOlder, ...cur].sort((a, b) =>
              a.created_at !== b.created_at
                ? a.created_at - b.created_at
                : a.msg_id.localeCompare(b.msg_id),
            );
            return { ...prev, [convId]: merged };
          });
        }
      } catch (err) {
        notify(`加载更早消息失败：${String(err)}`, "error");
      } finally {
        setLoadingOlderByConv((prev) => ({ ...prev, [convId]: false }));
      }
    },
    [
      loadingOlderByConv,
      messagesByConv,
      notify,
      setHasMoreOlderByConv,
      setLoadingOlderByConv,
      setMessagesByConv,
    ],
  );

  useEffect(() => {
    if (!isTauriRuntime()) return;
    const timer = window.setInterval(() => {
      void limesApi
        .getNetworkStatus()
        .then((net) => {
          setSnapshot((prev) => {
            if (!prev) return prev;
            const cur = prev.network_status;
            const sameNics =
              cur.nics.length === net.nics.length &&
              cur.nics.every(
                (n, i) =>
                  n.name === net.nics[i]?.name &&
                  n.ip === net.nics[i]?.ip &&
                  n.prefix_len === net.nics[i]?.prefix_len,
              );
            if (
              sameNics &&
              cur.online_peer_count === net.online_peer_count &&
              cur.is_bridge === net.is_bridge &&
              cur.relay_enabled === net.relay_enabled &&
              cur.relay_active_streams === net.relay_active_streams &&
              cur.relay_max_streams === net.relay_max_streams &&
              cur.relay_bytes_per_sec === net.relay_bytes_per_sec &&
              cur.relay_total_bytes === net.relay_total_bytes &&
              cur.quic_addr === net.quic_addr &&
              cur.discovery_addr === net.discovery_addr
            ) {
              return prev;
            }
            return { ...prev, network_status: net };
          });
        })
        .catch(() => {});
    }, 3000);
    return () => window.clearInterval(timer);
  }, [setSnapshot]);

  const handleToggleRelay = async (enabled: boolean) => {
    if (!isTauriRuntime()) {
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              network_status: { ...prev.network_status, relay_enabled: enabled },
            }
          : prev,
      );
      notify(enabled ? "已开启跨网段转发" : "已暂停跨网段转发");
      return;
    }
    try {
      const net = await limesApi.setRelayEnabled(enabled);
      setSnapshot((prev) => (prev ? { ...prev, network_status: net } : prev));
      notify(enabled ? "已开启跨网段转发" : "已暂停跨网段转发");
    } catch (err) {
      notify(`切换转发开关失败：${String(err)}`, "error");
    }
  };

  const handleRefreshDiscovery = async () => {
    if (!isTauriRuntime()) {
      notify("已刷新在线同事列表");
      return;
    }
    try {
      await limesApi.triggerDiscoveryBurst();
      notify("正在重新查找在线同事");
      if (discoveryTimerRef.current !== null) {
        window.clearTimeout(discoveryTimerRef.current);
      }
      discoveryTimerRef.current = window.setTimeout(() => {
        discoveryTimerRef.current = null;
        void refreshSnapshot();
      }, 600);
    } catch (err) {
      notify(`刷新网络失败：${String(err)}`, "error");
    }
  };

  const handleChangePresence = async (presence: UiPresence) => {
    if (!isTauriRuntime()) {
      setSnapshot((prev) =>
        prev
          ? { ...prev, self_profile: { ...prev.self_profile, presence } }
          : prev,
      );
      return;
    }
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
  }): Promise<boolean> => {
    if (!isTauriRuntime()) {
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              self_profile: {
                ...prev.self_profile,
                display_name: payload.displayName,
                department: payload.department,
                status_text: payload.statusText,
                offline_notice: payload.offlineNotice,
              },
            }
          : prev,
      );
      notify("个人资料已更新");
      return true;
    }
    try {
      await limesApi.updateProfile(payload);
      await refreshSnapshot();
      notify("个人资料已同步至在线同事");
      return true;
    } catch (err) {
      notify(`更新资料失败：${String(err)}`, "error");
      return false;
    }
  };

  const handleSaveAvatar = async (bytes: number[], previewDataUrl: string) => {
    if (!isTauriRuntime()) {
      const mockHash = `preview-${Date.now()}`;
      primeAvatarCache(mockHash, previewDataUrl);
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              self_profile: { ...prev.self_profile, avatar_hash: mockHash },
            }
          : prev,
      );
      notify("头像已更新");
      return;
    }
    try {
      await limesApi.updateProfile({ avatarBytes: bytes });
      const snap = await limesApi.getWorkbenchSnapshot();
      if (snap.self_profile.avatar_hash) {
        primeAvatarCache(snap.self_profile.avatar_hash, previewDataUrl);
      }
      setSnapshot(snap);
      notify("个人头像已更新并同步至在线同事");
    } catch (err) {
      notify(`更新头像失败：${String(err)}`, "error");
      throw err;
    }
  };

  const handleResetAvatar = async () => {
    if (!isTauriRuntime()) {
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              self_profile: { ...prev.self_profile, avatar_hash: null },
            }
          : prev,
      );
      notify("已恢复默认头像");
      return;
    }
    try {
      await limesApi.updateProfile({ clearAvatar: true });
      await refreshSnapshot();
      notify("已恢复默认头像并同步至在线同事");
    } catch (err) {
      notify(`恢复默认头像失败：${String(err)}`, "error");
    }
  };

  const ensureConversationVisible = useCallback(
    async (convId: string) => {
      if (!isTauriRuntime() || !convId) return;
      if (snapshotRef.current?.conversations.some((c) => c.conv_id === convId)) {
        return;
      }
      try {
        if (convId.startsWith("grp:")) {
          await limesApi.openGroupConversation(convId.slice(4));
          await refreshSnapshot();
        } else if (convId.startsWith("dm:")) {
          await limesApi.openDmConversation(convId.slice(3));
          await refreshSnapshot();
        }
      } catch (err) {
        notify(`打开会话失败：${String(err)}`, "error");
      }
    },
    [notify, refreshSnapshot, snapshotRef],
  );

  const handleJumpToConversation = useCallback(
    async (convId: string, targetMsgId?: string | null) => {
      const reqId = ++jumpReqSeqRef.current;
      await ensureConversationVisible(convId);
      if (reqId !== jumpReqSeqRef.current) {
        return;
      }
      setActiveTab("messages");
      setActiveConvId(convId);
      setCompactView("detail");

      if (!targetMsgId) {
        setHistoryWindowConvId(null);
        setJumpTargetMsgId(null);
        return;
      }

      if (!isTauriRuntime()) {
        setJumpTargetMsgId(targetMsgId);
        return;
      }

      try {
        const res = await limesApi.listMessagesAround(convId, targetMsgId);
        if (
          reqId !== jumpReqSeqRef.current ||
          activeConvIdRef.current !== convId
        ) {
          return;
        }
        if (res.messages.length > 0) {
          setMessagesByConv((prev) => ({ ...prev, [convId]: res.messages }));
          setHasMoreOlderByConv((prev) => ({ ...prev, [convId]: true }));
          setHistoryWindowConvId(convId);
          setJumpTargetMsgId(res.target_msg_id ?? targetMsgId);
        }
      } catch (err) {
        if (reqId !== jumpReqSeqRef.current) return;
        notify(`定位消息失败：${String(err)}`, "error");
      }
    },
    [
      activeConvIdRef,
      ensureConversationVisible,
      notify,
      setActiveConvId,
      setActiveTab,
      setCompactView,
      setHasMoreOlderByConv,
      setHistoryWindowConvId,
      setJumpTargetMsgId,
      setMessagesByConv,
    ],
  );

  const handleJumpToDate = useCallback(
    async (convId: string, year: number, month: number, day: number) => {
      const reqId = ++jumpReqSeqRef.current;
      if (!isTauriRuntime()) {
        const list = messagesByConv[convId] ?? [];
        const match = list.find((m) => {
          const dt = new Date(m.created_at);
          return (
            dt.getFullYear() === year &&
            dt.getMonth() + 1 === month &&
            dt.getDate() === day
          );
        });
        if (match) {
          setJumpTargetMsgId(match.msg_id);
        } else {
          notify("当天没有聊天记录");
        }
        return;
      }
      try {
        const res = await limesApi.jumpToDate(convId, year, month, day);
        if (
          reqId !== jumpReqSeqRef.current ||
          activeConvIdRef.current !== convId
        ) {
          return;
        }
        if (!res.target_msg_id || res.messages.length === 0) {
          notify("当天没有聊天记录");
          return;
        }
        setMessagesByConv((prev) => ({ ...prev, [convId]: res.messages }));
        setHasMoreOlderByConv((prev) => ({ ...prev, [convId]: true }));
        setHistoryWindowConvId(convId);
        setJumpTargetMsgId(res.target_msg_id);
        notify(
          `已跳转至 ${year}-${String(month).padStart(2, "0")}-${String(day).padStart(2, "0")} 首条消息`,
        );
      } catch (err) {
        if (reqId !== jumpReqSeqRef.current) return;
        notify(`按日期跳转失败：${String(err)}`, "error");
      }
    },
    [
      activeConvIdRef,
      messagesByConv,
      notify,
      setHasMoreOlderByConv,
      setHistoryWindowConvId,
      setJumpTargetMsgId,
      setMessagesByConv,
    ],
  );

  const handleReturnToLatest = useCallback(
    async (convId: string) => {
      setHistoryWindowConvId(null);
      setJumpTargetMsgId(null);
      await loadConversationMessages(convId, true, {
        allowDuringHistoryWindow: true,
      });
    },
    [loadConversationMessages, setHistoryWindowConvId, setJumpTargetMsgId],
  );

  const handleClickLockRail = useCallback(() => {
    const snap = snapshotRef.current;
    if (!snap) return;
    if (snap.app_lock.enabled) {
      if (isTauriRuntime()) {
        void limesApi
          .lockApp()
          .then(() => refreshSnapshot())
          .catch((err) => notify(`锁屏失败：${String(err)}`, "error"));
      } else {
        setSnapshot((prev) =>
          prev
            ? { ...prev, app_lock: { ...prev.app_lock, locked: true } }
            : prev,
        );
      }
    } else {
      setActiveTab("settings");
      setOpenAppLockOnSettings(true);
    }
  }, [notify, refreshSnapshot, setActiveTab, setOpenAppLockOnSettings, setSnapshot, snapshotRef]);

  return {
    refreshSnapshot,
    scheduleSnapshotRefresh,
    ensureConversationVisible,
    loadConversationMessages,
    loadOlderMessages,
    handleToggleRelay,
    handleRefreshDiscovery,
    handleChangePresence,
    handleUpdateProfile,
    handleSaveAvatar,
    handleResetAvatar,
    handleJumpToConversation,
    handleJumpToDate,
    handleReturnToLatest,
    handleClickLockRail,
  };
}
