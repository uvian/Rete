import { useCallback, useSyncExternalStore } from "react";
import type { TypingUserEntry } from "../components/ui/TypingDots";

export const TYPING_EXPIRY_MS = 5500;
export const EMPTY_TYPING_USERS: TypingUserEntry[] = [];

let typingByConv: Record<string, TypingUserEntry[]> = {};
const typingTimers = new Map<string, number>();

const convListeners = new Map<string, Set<() => void>>();
const globalListeners = new Set<() => void>();

function notifyConv(convId: string) {
  const listeners = convListeners.get(convId);
  if (!listeners) return;
  for (const fn of listeners) fn();
}

function notifyGlobal() {
  for (const fn of globalListeners) fn();
}

function removeEntryFromConv(convId: string, uid: string): boolean {
  const list = typingByConv[convId];
  if (!list) return false;
  const filtered = list.filter((entry) => entry.uid !== uid);
  if (filtered.length === list.length) return false;
  if (filtered.length === 0) {
    const copy = { ...typingByConv };
    delete copy[convId];
    typingByConv = copy;
  } else {
    typingByConv = { ...typingByConv, [convId]: filtered };
  }
  return true;
}

export function clearTypingEntry(convId: string | null, uid: string): void {
  if (convId !== null) {
    const key = `${convId}|${uid}`;
    const timer = typingTimers.get(key);
    if (timer !== undefined) {
      window.clearTimeout(timer);
      typingTimers.delete(key);
    }
    if (removeEntryFromConv(convId, uid)) {
      notifyConv(convId);
      notifyGlobal();
    }
    return;
  }

  const suffix = `|${uid}`;
  for (const [key, timer] of typingTimers.entries()) {
    if (key.endsWith(suffix)) {
      window.clearTimeout(timer);
      typingTimers.delete(key);
    }
  }
  const changedConvs: string[] = [];
  let next: Record<string, TypingUserEntry[]> | null = null;
  for (const [cid, list] of Object.entries(typingByConv)) {
    const filtered = list.filter((entry) => entry.uid !== uid);
    if (filtered.length === list.length) continue;
    if (!next) next = { ...typingByConv };
    changedConvs.push(cid);
    if (filtered.length === 0) {
      delete next[cid];
    } else {
      next[cid] = filtered;
    }
  }
  if (!next) return;
  typingByConv = next;
  for (const cid of changedConvs) notifyConv(cid);
  notifyGlobal();
}

export function recordTypingEntry(
  convId: string,
  uid: string,
  name: string,
): void {
  const key = `${convId}|${uid}`;
  const prevTimer = typingTimers.get(key);
  if (prevTimer !== undefined) {
    window.clearTimeout(prevTimer);
  }
  const expiresAt = Date.now() + TYPING_EXPIRY_MS;
  const list = typingByConv[convId] ?? [];
  const rest = list.filter((entry) => entry.uid !== uid);
  typingByConv = {
    ...typingByConv,
    [convId]: [...rest, { uid, name, expiresAt }],
  };
  notifyConv(convId);
  notifyGlobal();

  const timer = window.setTimeout(() => {
    typingTimers.delete(key);
    if (removeEntryFromConv(convId, uid)) {
      notifyConv(convId);
      notifyGlobal();
    }
  }, TYPING_EXPIRY_MS);
  typingTimers.set(key, timer);
}

export function clearAllTypingEntries(): void {
  for (const timer of typingTimers.values()) {
    window.clearTimeout(timer);
  }
  typingTimers.clear();
  const prevConvs = Object.keys(typingByConv);
  if (prevConvs.length === 0) return;
  typingByConv = {};
  for (const cid of prevConvs) notifyConv(cid);
  notifyGlobal();
}

const subscribeNoop = () => () => {};
const subscribeGlobal = (listener: () => void) => {
  globalListeners.add(listener);
  return () => {
    globalListeners.delete(listener);
  };
};
const getGlobalSnapshot = () => typingByConv;

export function useConversationTyping(
  convId: string | null,
): TypingUserEntry[] {
  const subscribe = useCallback(
    (listener: () => void) => {
      if (!convId) return subscribeNoop();
      let set = convListeners.get(convId);
      if (!set) {
        set = new Set();
        convListeners.set(convId, set);
      }
      set.add(listener);
      return () => {
        const cur = convListeners.get(convId);
        if (!cur) return;
        cur.delete(listener);
        if (cur.size === 0) convListeners.delete(convId);
      };
    },
    [convId],
  );

  const getSnapshot = useCallback(
    () =>
      convId
        ? (typingByConv[convId] ?? EMPTY_TYPING_USERS)
        : EMPTY_TYPING_USERS,
    [convId],
  );

  return useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
}

export function useTypingByConvMap(): Record<string, TypingUserEntry[]> {
  return useSyncExternalStore(
    subscribeGlobal,
    getGlobalSnapshot,
    getGlobalSnapshot,
  );
}
