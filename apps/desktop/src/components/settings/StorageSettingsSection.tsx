import { useEffect, useState } from "react";
import type {
  AppSettingsDto,
  UpdateAppSettingsPatch,
} from "../../types/limes";
import { ACTION_BUTTON_CLASS, Switch } from "./settingsShared";

interface StorageSettingsSectionProps {
  appSettings: AppSettingsDto;
  onUpdateSettings: (patch: UpdateAppSettingsPatch) => Promise<boolean>;
  onOpenStorageBackupModal: () => void;
  onOpenStorageLocationModal: () => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

export function StorageSettingsSection({
  appSettings,
  onUpdateSettings,
  onOpenStorageBackupModal,
  onOpenStorageLocationModal,
  onNotify,
}: StorageSettingsSectionProps) {
  const [autoAcceptLimitInput, setAutoAcceptLimitInput] = useState(
    String(appSettings.desktop_auto_accept_max_mb),
  );

  useEffect(() => {
    setAutoAcceptLimitInput(String(appSettings.desktop_auto_accept_max_mb));
  }, [appSettings.desktop_auto_accept_max_mb]);

  return (
    <section>
      <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
        存储与数据迁移
      </h2>
      <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
        <div className="flex items-center justify-between gap-4 py-4">
          <div className="min-w-0">
            <div className="text-[13.5px] text-[var(--lm-text-primary)]">
              存储空间与记录备份
            </div>
            <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
              查看本地存储占用、清理缓存、备份与导出聊天记录
            </p>
          </div>
          <button
            type="button"
            onClick={onOpenStorageBackupModal}
            className={ACTION_BUTTON_CLASS}
          >
            管理
          </button>
        </div>

        <div className="flex items-center justify-between gap-4 py-4">
          <div className="min-w-0">
            <div className="text-[13.5px] text-[var(--lm-text-primary)]">
              文件接收目录与数据搬家
            </div>
            <p className="mt-0.5 truncate font-mono text-xs text-[var(--lm-text-muted)] select-all">
              接收：{appSettings.effective_recv_dir}
            </p>
            <p className="mt-0.5 truncate font-mono text-[11px] text-[var(--lm-text-muted)] select-all">
              数据：{appSettings.data_dir}
            </p>
          </div>
          <button
            type="button"
            onClick={onOpenStorageLocationModal}
            className={ACTION_BUTTON_CLASS}
          >
            更改 / 搬家
          </button>
        </div>

        <div className="flex items-center justify-between gap-4 py-4">
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-1.5 text-[13.5px] text-[var(--lm-text-primary)]">
              <span>自动接收小于</span>
              <input
                type="number"
                min={1}
                max={10240}
                step={1}
                value={autoAcceptLimitInput}
                disabled={appSettings.desktop_auto_accept_all}
                onChange={(e) => setAutoAcceptLimitInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    e.currentTarget.blur();
                  }
                }}
                onBlur={() => {
                  const v = Number(autoAcceptLimitInput);
                  if (Number.isInteger(v) && v >= 1 && v <= 10240) {
                    if (v !== appSettings.desktop_auto_accept_max_mb) {
                      void onUpdateSettings({
                        desktop_auto_accept_max_mb: v,
                      });
                    }
                  } else {
                    onNotify("请输入 1 至 10240 之间的整数", "error");
                    setAutoAcceptLimitInput(
                      String(appSettings.desktop_auto_accept_max_mb),
                    );
                  }
                }}
                aria-label="自动接收文件大小阈值（MB）"
                className="h-7 w-16 [appearance:textfield] rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-1.5 text-center text-xs font-medium text-[var(--lm-text-primary)] tabular-nums focus:border-[var(--lm-brand)] focus:outline-none disabled:opacity-50 [&::-webkit-inner-spin-button]:appearance-none [&::-webkit-outer-spin-button]:appearance-none"
              />
              <span>MB 的文件</span>
            </div>
            <p className="mt-1 text-xs text-[var(--lm-text-muted)]">
              {appSettings.desktop_auto_accept_all
                ? "已开启「全部自动接收」（仍强制检查目标盘剩余空间保护）"
                : "超过阈值的大文件或文件夹将先询问确认接收或另存为"}
            </p>
          </div>
          <div className="flex shrink-0 items-center gap-2">
            <span className="text-[11px] text-[var(--lm-text-muted)]">
              全部自动
            </span>
            <Switch
              checked={appSettings.desktop_auto_accept_all}
              onChange={(next) =>
                void onUpdateSettings({ desktop_auto_accept_all: next })
              }
              ariaLabel="全部自动接收文件开关"
            />
          </div>
        </div>
      </div>
    </section>
  );
}
