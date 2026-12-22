import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { WorkbenchSection } from "../components/ToolsPane";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import type { ClockProbeResponseDto, NavTab } from "../types/limes";
import { buildPreviewClockReport } from "./useBrowserPreviewData";

const CLOCK_MANUAL_REF_KEY = "limes.desktop.clock_manual_ref";
const CLOCK_TRUSTED_DEVICES_KEY = "limes.desktop.clock_trusted_devices";
const CLOCK_DRIFT_BADGE_THRESHOLD_MS = 30_000;
const CLOCK_INITIAL_DELAY_MS = 15_000;
const CLOCK_POLL_INTERVAL_MS = 15 * 60_000;

function getInitialClockManualRef(): boolean {
  try {
    return localStorage.getItem(CLOCK_MANUAL_REF_KEY) === "true";
  } catch {
    return false;
  }
}

function getInitialClockTrustedDevices(): string[] {
  try {
    const raw = localStorage.getItem(CLOCK_TRUSTED_DEVICES_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (Array.isArray(parsed)) {
      return parsed.filter((v): v is string => typeof v === "string");
    }
  } catch {
    // Ignore storage restriction or malformed entry
  }
  return [];
}

export function useLanClockSync({
  activeTab,
  workbenchSection,
  notify,
}: {
  activeTab: NavTab;
  workbenchSection: WorkbenchSection;
  notify: (message: string, tone?: "info" | "error") => void;
}) {
  const [clockManualReference, setClockManualReference] = useState<boolean>(
    getInitialClockManualRef,
  );
  const [clockTrustedDeviceIds, setClockTrustedDeviceIds] = useState<string[]>(
    getInitialClockTrustedDevices,
  );
  const [clockReport, setClockReport] =
    useState<ClockProbeResponseDto | null>(null);
  const [clockProbing, setClockProbing] = useState(false);
  const [clockCalibrating, setClockCalibrating] = useState(false);
  const clockManualRefRef = useRef<boolean>(clockManualReference);
  clockManualRefRef.current = clockManualReference;
  const clockTrustedIdsRef = useRef<string[]>(clockTrustedDeviceIds);
  clockTrustedIdsRef.current = clockTrustedDeviceIds;

  const clockDriftOffsetMs = useMemo(() => {
    if (
      !clockReport ||
      clockReport.consensus.status !== "drift_detected" ||
      clockReport.consensus.recommended_offset_ms === null
    ) {
      return null;
    }
    return Math.abs(clockReport.consensus.recommended_offset_ms) >=
      CLOCK_DRIFT_BADGE_THRESHOLD_MS
      ? clockReport.consensus.recommended_offset_ms
      : null;
  }, [clockReport]);

  const refreshClockProbe = useCallback(
    async (options?: {
      silent?: boolean;
      trustedOverride?: string[];
      manualOverride?: boolean;
    }) => {
      const silent = options?.silent ?? false;
      const trustedIds = options?.trustedOverride ?? clockTrustedIdsRef.current;
      const manualRef = options?.manualOverride ?? clockManualRefRef.current;
      if (!silent) setClockProbing(true);
      try {
        if (!isTauriRuntime()) {
          setClockReport(buildPreviewClockReport(manualRef, trustedIds));
          return;
        }
        const next = await limesApi.probeLanClocks(trustedIds);
        setClockReport(next);
      } catch (err) {
        if (!silent) {
          notify(`局域网时钟检测失败：${String(err)}`, "error");
        }
      } finally {
        if (!silent) setClockProbing(false);
      }
    },
    [notify],
  );

  // Read-only background LAN clock drift monitor:
  // runs 15s after startup and every 15 minutes thereafter; never triggers UAC.
  useEffect(() => {
    if (!isTauriRuntime()) {
      setClockReport(
        buildPreviewClockReport(
          clockManualRefRef.current,
          clockTrustedIdsRef.current,
        ),
      );
      return;
    }
    if (clockManualRefRef.current) {
      void limesApi.setClockManualReference(true).catch(() => {});
    }
    const initialTimer = window.setTimeout(() => {
      void refreshClockProbe({ silent: true });
    }, CLOCK_INITIAL_DELAY_MS);
    const intervalTimer = window.setInterval(() => {
      void refreshClockProbe({ silent: true });
    }, CLOCK_POLL_INTERVAL_MS);
    return () => {
      window.clearTimeout(initialTimer);
      window.clearInterval(intervalTimer);
    };
  }, [refreshClockProbe]);

  useEffect(() => {
    if (activeTab === "tools" && workbenchSection === "clock" && !clockReport) {
      void refreshClockProbe({ silent: false });
    }
  }, [activeTab, workbenchSection, clockReport, refreshClockProbe]);

  const handleToggleClockManualRef = useCallback(
    async (enabled: boolean) => {
      setClockManualReference(enabled);
      clockManualRefRef.current = enabled;
      try {
        localStorage.setItem(CLOCK_MANUAL_REF_KEY, enabled ? "true" : "false");
      } catch {
        // Ignore storage restriction
      }
      if (!isTauriRuntime()) {
        setClockReport(
          buildPreviewClockReport(enabled, clockTrustedIdsRef.current),
        );
        notify(
          enabled
            ? "已将本机设为内网基准时间源（L1）"
            : "已取消内网基准时间源设置",
        );
        return;
      }
      try {
        await limesApi.setClockManualReference(enabled);
        await refreshClockProbe({ silent: false, manualOverride: enabled });
        notify(
          enabled
            ? "已将本机设为内网基准时间源（L1）"
            : "已取消内网基准时间源设置",
        );
      } catch (err) {
        notify(`更新基准时间源设置失败：${String(err)}`, "error");
      }
    },
    [notify, refreshClockProbe],
  );

  const handleToggleClockTrustDevice = useCallback(
    async (deviceId: string, trusted: boolean) => {
      const prev = clockTrustedIdsRef.current;
      const nextSet = new Set(prev);
      if (trusted) {
        nextSet.add(deviceId);
      } else {
        nextSet.delete(deviceId);
      }
      const next = Array.from(nextSet);
      setClockTrustedDeviceIds(next);
      clockTrustedIdsRef.current = next;
      try {
        localStorage.setItem(CLOCK_TRUSTED_DEVICES_KEY, JSON.stringify(next));
      } catch {
        // Ignore storage restriction
      }
      await refreshClockProbe({ silent: true, trustedOverride: next });
    },
    [refreshClockProbe],
  );

  const handleApplyClockOffset = useCallback(
    async (offsetMs: number, sourceLabel: string) => {
      setClockCalibrating(true);
      try {
        if (!isTauriRuntime()) {
          notify(`预览模式下未实际修改系统时间（参考源：${sourceLabel}）`);
          return;
        }
        const res = await limesApi.applyWindowsClockOffset(offsetMs);
        if (res.ok) {
          notify(`系统时间已校准（参考源：${sourceLabel}），正在复测...`);
          await refreshClockProbe({ silent: false });
        } else if (res.code === "cancelled") {
          notify("已取消管理员授权，系统时间未改动");
        } else {
          notify(res.message || "校准系统时间失败", "error");
        }
      } catch (err) {
        notify(`校准系统时间失败：${String(err)}`, "error");
      } finally {
        setClockCalibrating(false);
      }
    },
    [notify, refreshClockProbe],
  );

  return {
    clockReport,
    clockDriftOffsetMs,
    clockProbing,
    clockCalibrating,
    clockManualReference,
    clockTrustedDeviceIds,
    refreshClockProbe,
    handleToggleClockManualRef,
    handleToggleClockTrustDevice,
    handleApplyClockOffset,
  };
}
