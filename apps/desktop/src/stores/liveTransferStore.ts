import { useCallback, useSyncExternalStore } from "react";
import type { LiveTransferProgress } from "../types/limes";

const SPEED_SAMPLE_MIN_DT_SEC = 0.15;
const FLUSH_INTERVAL_MS = 150;

let progressMap: Record<string, LiveTransferProgress> = {};
const pendingBuffer = new Map<string, LiveTransferProgress>();
let flushTimer: number | null = null;

const itemListeners = new Map<string, Set<() => void>>();
const globalListeners = new Set<() => void>();

function notifyItem(transferId: string) {
  const listeners = itemListeners.get(transferId);
  if (!listeners) return;
  for (const fn of listeners) fn();
}

function notifyGlobal() {
  for (const fn of globalListeners) fn();
}

export function batchUpdateTransferProgress(
  items: readonly LiveTransferProgress[],
): void {
  if (items.length === 0) return;
  let next: Record<string, LiveTransferProgress> | null = null;
  const changedIds: string[] = [];

  for (const item of items) {
    const old = (next ?? progressMap)[item.transfer_id];
    let speed = old?.speed_bytes_per_sec ?? 0;
    if (old && item.updated_at > old.updated_at) {
      const dtSec = (item.updated_at - old.updated_at) / 1000;
      const delta = Math.max(0, item.transferred_bytes - old.transferred_bytes);
      if (dtSec >= SPEED_SAMPLE_MIN_DT_SEC) {
        speed = Math.round(delta / dtSec);
      }
    }
    const merged: LiveTransferProgress = {
      ...item,
      speed_bytes_per_sec: speed,
    };
    if (
      old &&
      old.transferred_bytes === merged.transferred_bytes &&
      old.total_bytes === merged.total_bytes &&
      old.speed_bytes_per_sec === merged.speed_bytes_per_sec &&
      old.updated_at === merged.updated_at
    ) {
      continue;
    }
    if (!next) next = { ...progressMap };
    next[item.transfer_id] = merged;
    changedIds.push(item.transfer_id);
  }

  if (!next) return;
  progressMap = next;
  for (const id of changedIds) notifyItem(id);
  notifyGlobal();
}

export function scheduleTransferProgressUpdate(
  item: LiveTransferProgress,
): void {
  pendingBuffer.set(item.transfer_id, item);
  if (flushTimer !== null) return;
  flushTimer = window.setTimeout(() => {
    flushTimer = null;
    if (pendingBuffer.size === 0) return;
    const batch = Array.from(pendingBuffer.values());
    pendingBuffer.clear();
    batchUpdateTransferProgress(batch);
  }, FLUSH_INTERVAL_MS);
}

export function clearTransferProgress(transferId: string): void {
  pendingBuffer.delete(transferId);
  if (pendingBuffer.size === 0 && flushTimer !== null) {
    window.clearTimeout(flushTimer);
    flushTimer = null;
  }
  if (!(transferId in progressMap)) return;
  const copy = { ...progressMap };
  delete copy[transferId];
  progressMap = copy;
  notifyItem(transferId);
  notifyGlobal();
}

export function clearAllTransferProgress(): void {
  pendingBuffer.clear();
  if (flushTimer !== null) {
    window.clearTimeout(flushTimer);
    flushTimer = null;
  }
  const prevIds = Object.keys(progressMap);
  if (prevIds.length === 0) return;
  progressMap = {};
  for (const id of prevIds) notifyItem(id);
  notifyGlobal();
}

export function cancelPendingTransferProgressFlush(): void {
  pendingBuffer.clear();
  if (flushTimer !== null) {
    window.clearTimeout(flushTimer);
    flushTimer = null;
  }
}

const subscribeNoop = () => () => {};
const subscribeGlobal = (listener: () => void) => {
  globalListeners.add(listener);
  return () => {
    globalListeners.delete(listener);
  };
};
const getGlobalSnapshot = () => progressMap;

export function useTransferProgress(
  transferId: string | null | undefined,
): LiveTransferProgress | undefined {
  const subscribe = useCallback(
    (listener: () => void) => {
      if (!transferId) return subscribeNoop();
      let set = itemListeners.get(transferId);
      if (!set) {
        set = new Set();
        itemListeners.set(transferId, set);
      }
      set.add(listener);
      return () => {
        const cur = itemListeners.get(transferId);
        if (!cur) return;
        cur.delete(listener);
        if (cur.size === 0) itemListeners.delete(transferId);
      };
    },
    [transferId],
  );

  const getSnapshot = useCallback(
    () => (transferId ? progressMap[transferId] : undefined),
    [transferId],
  );

  return useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
}

export function useTransferProgressMap(): Record<string, LiveTransferProgress> {
  return useSyncExternalStore(
    subscribeGlobal,
    getGlobalSnapshot,
    getGlobalSnapshot,
  );
}
