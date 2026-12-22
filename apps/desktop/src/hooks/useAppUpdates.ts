import { useCallback, useState } from "react";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import type { UpdateStatusDto } from "../types/limes";
import { buildPreviewUpdateStatus } from "./useBrowserPreviewData";

export function useAppUpdates({
  notify,
  runWithGuard,
}: {
  notify: (message: string, tone?: "info" | "error") => void;
  runWithGuard: <T>(
    key: string,
    task: () => Promise<T>,
  ) => Promise<T | undefined>;
}) {
  const [updateStatus, setUpdateStatus] = useState<UpdateStatusDto | null>(null);
  const [dismissedUpdateVersion, setDismissedUpdateVersion] = useState<
    string | null
  >(null);

  const refreshUpdateStatus = useCallback(async () => {
    if (!isTauriRuntime()) {
      setUpdateStatus((prev) => prev ?? buildPreviewUpdateStatus());
      return;
    }
    try {
      const st = await limesApi.getUpdateStatus();
      setUpdateStatus(st);
    } catch {
      // Ignore transient update status error
    }
  }, []);

  const handleCheckUpdates = useCallback(async () => {
    if (!isTauriRuntime()) {
      notify("当前已是最新版本");
      return;
    }
    await runWithGuard("update-check", async () => {
      try {
        const st = await limesApi.checkLanUpdates();
        setUpdateStatus(st);
        if (st.available_update) {
          setDismissedUpdateVersion(null);
          notify(`发现局域网新版本 v${st.available_update.version}`);
        } else {
          notify("未发现更新版本，当前已是最新");
        }
      } catch (err) {
        notify(`检查更新失败：${String(err)}`, "error");
      }
    });
  }, [notify, runWithGuard]);

  const handleDownloadUpdate = useCallback(async () => {
    if (!isTauriRuntime()) {
      notify("获取更新需在桌面客户端中运行");
      return;
    }
    await runWithGuard("update-download", async () => {
      try {
        const st = await limesApi.downloadAvailableUpdate();
        setUpdateStatus(st);
        if (st.download_phase === "ready_to_install") {
          notify("安装包已就绪并通过安全校验，可立即重启更新");
        }
      } catch (err) {
        notify(`获取更新失败：${String(err)}`, "error");
        void refreshUpdateStatus();
      }
    });
  }, [notify, refreshUpdateStatus, runWithGuard]);

  const handleCancelUpdateDownload = useCallback(async () => {
    if (!isTauriRuntime()) return;
    await runWithGuard("update-cancel", async () => {
      try {
        const st = await limesApi.cancelUpdateDownload();
        setUpdateStatus(st);
        notify("已暂停获取更新，下次可继续下载");
      } catch (err) {
        notify(`暂停失败：${String(err)}`, "error");
      }
    });
  }, [notify, runWithGuard]);

  const handleApplyUpdate = useCallback(async () => {
    if (!isTauriRuntime()) {
      notify("重启更新需在桌面客户端中运行");
      return;
    }
    await runWithGuard("update-apply", async () => {
      try {
        await limesApi.applyVerifiedUpdate();
      } catch (err) {
        notify(`启动安装程序失败：${String(err)}`, "error");
        void refreshUpdateStatus();
      }
    });
  }, [notify, refreshUpdateStatus, runWithGuard]);

  const handleImportRelease = useCallback(
    async (packagePath: string, manifestPath: string): Promise<boolean> => {
      if (!isTauriRuntime()) {
        notify("导入安装包需在桌面客户端中运行");
        return false;
      }
      const res = await runWithGuard("update-import", async () => {
        try {
          const st = await limesApi.importSignedRelease(packagePath, manifestPath);
          setUpdateStatus(st);
          notify(
            st.shared_release
              ? `v${st.shared_release.version} 已通过安全校验并开启局域网分享`
              : "已通过安全校验并开启分享",
          );
          return true;
        } catch (err) {
          notify(String(err), "error");
          return false;
        }
      });
      return res ?? false;
    },
    [notify, runWithGuard],
  );

  const handleClearSharedRelease = useCallback(async () => {
    if (!isTauriRuntime()) return;
    await runWithGuard("update-clear-share", async () => {
      try {
        const st = await limesApi.clearSharedRelease();
        setUpdateStatus(st);
        notify("已停止局域网安装包分享");
      } catch (err) {
        notify(`停止分享失败：${String(err)}`, "error");
      }
    });
  }, [notify, runWithGuard]);

  const activeUpdateBanner =
    updateStatus?.available_update &&
    dismissedUpdateVersion !== updateStatus.available_update.version
      ? updateStatus.available_update
      : null;

  return {
    updateStatus,
    setUpdateStatus,
    setDismissedUpdateVersion,
    activeUpdateBanner,
    refreshUpdateStatus,
    handleCheckUpdates,
    handleDownloadUpdate,
    handleCancelUpdateDownload,
    handleApplyUpdate,
    handleImportRelease,
    handleClearSharedRelease,
  };
}
