import { useCallback, useEffect, useRef, useState } from "react";

export interface ToastNotice {
  id: number;
  message: string;
  tone: "info" | "error";
  transferId?: string;
  action?: {
    label: string;
    onClick: () => void;
  };
}

export function useToasts() {
  const [toasts, setToasts] = useState<ToastNotice[]>([]);
  const toastIdRef = useRef(1);
  const toastTimersRef = useRef<Set<number>>(new Set());

  useEffect(() => {
    const toastTimers = toastTimersRef.current;
    return () => {
      for (const id of toastTimers) window.clearTimeout(id);
      toastTimers.clear();
    };
  }, []);

  const notify = useCallback(
    (
      message: string,
      tone: "info" | "error" = "info",
      action?: { label: string; onClick: () => void },
      transferId?: string,
    ) => {
      const id = toastIdRef.current++;
      setToasts((prev) => [
        ...prev.slice(-2),
        { id, message, tone, transferId, action },
      ]);
      const timerId = window.setTimeout(() => {
        toastTimersRef.current.delete(timerId);
        setToasts((prev) => prev.filter((t) => t.id !== id));
      }, action ? 6500 : 3600);
      toastTimersRef.current.add(timerId);
    },
    [],
  );

  const dismissToast = useCallback((id: number) => {
    setToasts((prev) => prev.filter((item) => item.id !== id));
  }, []);

  return { toasts, setToasts, notify, dismissToast };
}
