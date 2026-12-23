import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useSyncExternalStore,
  type ReactNode,
  type RefObject,
} from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { isTauriRuntime } from "../lib/ipc";

interface DropZoneEntry {
  id: string;
  priority: number;
  order: number;
  enabled: boolean;
  onDropPathsRef: RefObject<(paths: string[]) => void>;
}

interface DropZoneContextValue {
  suspended: boolean;
  registerZone: (entry: Omit<DropZoneEntry, "order">) => void;
  updateZone: (id: string, priority: number, enabled: boolean) => void;
  unregisterZone: (id: string) => void;
  setZoneDragging: (id: string, dragging: boolean) => void;
  subscribe: (listener: () => void) => () => void;
  getActiveDraggingId: () => string | null;
}

const NOOP_CTX: DropZoneContextValue = {
  suspended: false,
  registerZone: () => {},
  updateZone: () => {},
  unregisterZone: () => {},
  setZoneDragging: () => {},
  subscribe: () => () => {},
  getActiveDraggingId: () => null,
};

function hasOpenModalDialog(): boolean {
  if (typeof document === "undefined") return false;
  return Boolean(document.querySelector('[role="dialog"][aria-modal="true"]'));
}

const DropZoneContext = createContext<DropZoneContextValue>(NOOP_CTX);

/**
 * Registers a single global Tauri `onDragDropEvent` listener and routes `enter / over / leave / drop`
 * events exclusively to the highest-priority currently enabled drop zone (ties broken by most
 * recently registered zone).
 */
export function DropZoneProvider({
  suspended = false,
  children,
}: {
  suspended?: boolean;
  children: ReactNode;
}) {
  const entriesRef = useRef<Map<string, DropZoneEntry>>(new Map());
  const seqRef = useRef(1);
  const isDragOverRef = useRef(false);
  const activeDraggingIdRef = useRef<string | null>(null);
  const suspendedRef = useRef(suspended);
  suspendedRef.current = suspended;
  const listenersRef = useRef<Set<() => void>>(new Set());

  const setActiveDraggingId = useCallback((nextId: string | null) => {
    if (activeDraggingIdRef.current === nextId) return;
    activeDraggingIdRef.current = nextId;
    for (const listener of listenersRef.current) {
      listener();
    }
  }, []);

  const resolveTopZone = useCallback((): DropZoneEntry | null => {
    if (suspendedRef.current) return null;
    const modalOpen = hasOpenModalDialog();
    let best: DropZoneEntry | null = null;
    for (const entry of entriesRef.current.values()) {
      if (!entry.enabled) continue;
      // When any modal dialog is open, suspend background drop zones (< 100) so files never leak behind dialogs.
      if (modalOpen && entry.priority < 100) continue;
      if (
        !best ||
        entry.priority > best.priority ||
        (entry.priority === best.priority && entry.order > best.order)
      ) {
        best = entry;
      }
    }
    return best;
  }, []);

  const syncHighlight = useCallback(() => {
    if (!isDragOverRef.current || suspendedRef.current) {
      setActiveDraggingId(null);
      return;
    }
    const winner = resolveTopZone();
    setActiveDraggingId(winner?.id ?? null);
  }, [resolveTopZone, setActiveDraggingId]);

  useEffect(() => {
    if (suspended) {
      isDragOverRef.current = false;
      setActiveDraggingId(null);
    }
  }, [suspended, setActiveDraggingId]);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    let alive = true;
    let unlisten: (() => void) | null = null;

    void getCurrentWebview()
      .onDragDropEvent((event) => {
        if (!alive) return;
        const payload = event.payload;
        if (suspendedRef.current) {
          isDragOverRef.current = false;
          setActiveDraggingId(null);
          return;
        }
        if (payload.type === "enter" || payload.type === "over") {
          isDragOverRef.current = true;
          const winner = resolveTopZone();
          setActiveDraggingId(winner?.id ?? null);
        } else if (payload.type === "leave") {
          isDragOverRef.current = false;
          setActiveDraggingId(null);
        } else if (payload.type === "drop") {
          isDragOverRef.current = false;
          const winner = resolveTopZone();
          setActiveDraggingId(null);
          if (winner && payload.paths.length > 0) {
            winner.onDropPathsRef.current(payload.paths);
          }
        }
      })
      .then((fn) => {
        if (!alive) {
          fn();
          return;
        }
        unlisten = fn;
      })
      .catch((err) => {
        console.warn("Failed to attach global drag-drop listener:", err);
      });

    return () => {
      alive = false;
      isDragOverRef.current = false;
      setActiveDraggingId(null);
      unlisten?.();
    };
  }, [resolveTopZone, setActiveDraggingId]);

  const registerZone = useCallback(
    (entry: Omit<DropZoneEntry, "order">) => {
      const existing = entriesRef.current.get(entry.id);
      const next: DropZoneEntry = {
        ...entry,
        order: existing ? existing.order : seqRef.current++,
      };
      entriesRef.current.set(entry.id, next);
      if (isDragOverRef.current) {
        syncHighlight();
      }
    },
    [syncHighlight],
  );

  const updateZone = useCallback(
    (id: string, priority: number, enabled: boolean) => {
      const entry = entriesRef.current.get(id);
      if (!entry) return;
      if (entry.priority === priority && entry.enabled === enabled) return;
      const becameEnabled = !entry.enabled && enabled;
      entry.priority = priority;
      entry.enabled = enabled;
      if (becameEnabled) {
        // Bump recency order when re-enabling so pre-mounted modals win same-priority ties.
        entry.order = seqRef.current++;
      }
      if (isDragOverRef.current || activeDraggingIdRef.current === id) {
        syncHighlight();
      }
    },
    [syncHighlight],
  );

  const unregisterZone = useCallback(
    (id: string) => {
      if (!entriesRef.current.delete(id)) return;
      if (activeDraggingIdRef.current === id) {
        syncHighlight();
      }
    },
    [syncHighlight],
  );

  const setZoneDragging = useCallback(
    (id: string, dragging: boolean) => {
      if (dragging) {
        if (!suspendedRef.current) {
          setActiveDraggingId(id);
        }
      } else if (activeDraggingIdRef.current === id) {
        setActiveDraggingId(null);
      }
    },
    [setActiveDraggingId],
  );

  const subscribe = useCallback((listener: () => void) => {
    listenersRef.current.add(listener);
    return () => {
      listenersRef.current.delete(listener);
    };
  }, []);

  const getActiveDraggingId = useCallback(() => activeDraggingIdRef.current, []);

  const value = useMemo<DropZoneContextValue>(
    () => ({
      suspended,
      registerZone,
      updateZone,
      unregisterZone,
      setZoneDragging,
      subscribe,
      getActiveDraggingId,
    }),
    [
      suspended,
      registerZone,
      updateZone,
      unregisterZone,
      setZoneDragging,
      subscribe,
      getActiveDraggingId,
    ],
  );

  return (
    <DropZoneContext.Provider value={value}>
      {children}
    </DropZoneContext.Provider>
  );
}

export function useDropZoneSuspended(): boolean {
  return useContext(DropZoneContext).suspended;
}

export function useDropZone({
  id,
  priority,
  enabled = true,
  onDropPaths,
}: {
  id: string;
  priority: number;
  enabled?: boolean;
  onDropPaths: (paths: string[]) => void;
}) {
  const ctx = useContext(DropZoneContext);
  const { registerZone, updateZone, unregisterZone, setZoneDragging } = ctx;
  const onDropPathsRef = useRef(onDropPaths);
  onDropPathsRef.current = onDropPaths;
  const initialPriorityRef = useRef(priority);
  const initialEnabledRef = useRef(enabled);

  useEffect(() => {
    registerZone({
      id,
      priority: initialPriorityRef.current,
      enabled: initialEnabledRef.current,
      onDropPathsRef,
    });
    return () => {
      unregisterZone(id);
    };
  }, [id, registerZone, unregisterZone]);

  useEffect(() => {
    updateZone(id, priority, enabled);
  }, [id, priority, enabled, updateZone]);

  const isDragging = useSyncExternalStore(
    ctx.subscribe,
    () => enabled && !ctx.suspended && ctx.getActiveDraggingId() === id,
    () => false,
  );

  const setIsDragging = useCallback(
    (dragging: boolean) => {
      setZoneDragging(id, dragging);
    },
    [id, setZoneDragging],
  );

  return { isDragging, setIsDragging };
}
