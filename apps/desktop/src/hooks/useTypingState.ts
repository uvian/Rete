import { useCallback, useEffect, useRef, useState } from "react";
import type { TypingUserEntry } from "../components/ui/TypingDots";

export const TYPING_EXPIRY_MS = 5500;
export const EMPTY_TYPING_USERS: TypingUserEntry[] = [];

export function useTypingState() {
  const [typingByConv, setTypingByConv] = useState<
    Record<string, TypingUserEntry[]>
  >({});
  const typingTimersRef = useRef<Map<string, number>>(new Map());

  const clearTypingEntry = useCallback((convId: string | null, uid: string) => {
    if (convId !== null) {
      const key = `${convId}|${uid}`;
      const timer = typingTimersRef.current.get(key);
      if (timer !== undefined) {
        window.clearTimeout(timer);
        typingTimersRef.current.delete(key);
      }
      setTypingByConv((prev) => {
        const list = prev[convId];
        if (!list) return prev;
        const filtered = list.filter((entry) => entry.uid !== uid);
        if (filtered.length === list.length) return prev;
        if (filtered.length === 0) {
          const copy = { ...prev };
          delete copy[convId];
          return copy;
        }
        return { ...prev, [convId]: filtered };
      });
      return;
    }

    const suffix = `|${uid}`;
    for (const [key, timer] of typingTimersRef.current.entries()) {
      if (key.endsWith(suffix)) {
        window.clearTimeout(timer);
        typingTimersRef.current.delete(key);
      }
    }
    setTypingByConv((prev) => {
      let changed = false;
      const next: Record<string, TypingUserEntry[]> = {};
      for (const [cid, list] of Object.entries(prev)) {
        const filtered = list.filter((entry) => entry.uid !== uid);
        if (filtered.length !== list.length) changed = true;
        if (filtered.length > 0) next[cid] = filtered;
      }
      return changed ? next : prev;
    });
  }, []);

  const recordTypingEntry = useCallback(
    (convId: string, uid: string, name: string) => {
      const key = `${convId}|${uid}`;
      const prevTimer = typingTimersRef.current.get(key);
      if (prevTimer !== undefined) {
        window.clearTimeout(prevTimer);
      }
      const expiresAt = Date.now() + TYPING_EXPIRY_MS;
      setTypingByConv((prev) => {
        const list = prev[convId] ?? [];
        const rest = list.filter((entry) => entry.uid !== uid);
        return {
          ...prev,
          [convId]: [...rest, { uid, name, expiresAt }],
        };
      });
      const timer = window.setTimeout(() => {
        typingTimersRef.current.delete(key);
        setTypingByConv((prev) => {
          const list = prev[convId];
          if (!list) return prev;
          const filtered = list.filter((entry) => entry.uid !== uid);
          if (filtered.length === list.length) return prev;
          if (filtered.length === 0) {
            const copy = { ...prev };
            delete copy[convId];
            return copy;
          }
          return { ...prev, [convId]: filtered };
        });
      }, TYPING_EXPIRY_MS);
      typingTimersRef.current.set(key, timer);
    },
    [],
  );

  useEffect(() => {
    const timers = typingTimersRef.current;
    return () => {
      for (const timer of timers.values()) {
        window.clearTimeout(timer);
      }
      timers.clear();
    };
  }, []);

  return {
    typingByConv,
    typingTimersRef,
    clearTypingEntry,
    recordTypingEntry,
  };
}
