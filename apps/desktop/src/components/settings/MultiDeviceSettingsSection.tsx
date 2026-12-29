import { useEffect, useState } from "react";
import { Info, Monitor, RefreshCw, Smartphone } from "lucide-react";
import { isTauriRuntime, limesApi } from "../../lib/ipc";
import type {
  MultiDeviceFileMode,
  MultiDeviceFilePolicyDto,
  MyDeviceDto,
} from "../../types/limes";
import { ACTION_BUTTON_CLASS, Switch } from "./settingsShared";

function sortOwnDevicesForPolicy(devices: MyDeviceDto[]): MyDeviceDto[] {
  return devices
    .filter((d) => !d.is_revoked)
    .slice()
    .sort((a, b) => {
      const rankA = a.device_type === "desktop" ? 0 : 1;
      const rankB = b.device_type === "desktop" ? 0 : 1;
      if (rankA !== rankB) return rankA - rankB;
      if (a.issued_at !== b.issued_at) return a.issued_at - b.issued_at;
      return a.device_id.localeCompare(b.device_id);
    });
}

function getAutoReceiveOverride(
  map: Record<string, boolean>,
  deviceId: string,
  fallback: boolean,
): boolean {
  const lower = deviceId.trim().toLowerCase();
  for (const [k, v] of Object.entries(map)) {
    if (k.trim().toLowerCase() === lower) {
      return v;
    }
  }
  return fallback;
}

function deleteDeviceOverride(
  map: Record<string, boolean>,
  deviceId: string,
): Record<string, boolean> {
  const lower = deviceId.trim().toLowerCase();
  const next: Record<string, boolean> = {};
  for (const [k, v] of Object.entries(map)) {
    if (k.trim().toLowerCase() !== lower) {
      next[k] = v;
    }
  }
  return next;
}

function buildPreviewMultiDeviceState(): {
  devices: MyDeviceDto[];
  policy: MultiDeviceFilePolicyDto;
} {
  const now = Date.now();
  const dev1 = "000000000000000000000000000000000000000000000000000000000000000a";
  const dev2 = "000000000000000000000000000000000000000000000000000000000000000b";
  const dev3 = "000000000000000000000000000000000000000000000000000000000000000c";
  return {
    devices: [
      {
        device_id: dev1,
        device_name: "WORKSTATION-01",
        device_type: "desktop",
        is_current: true,
        is_online: true,
        is_revoked: false,
        connection_kind: "direct",
        address: "192.168.10.12:47682",
        issued_at: now - 30 * 86400_000,
        last_seen_at: now,
      },
      {
        device_id: dev2,
        device_name: "HOME-LAPTOP",
        device_type: "desktop",
        is_current: false,
        is_online: true,
        is_revoked: false,
        connection_kind: "relayed",
        address: "192.168.20.18:47682",
        issued_at: now - 14 * 86400_000,
        last_seen_at: now - 120_000,
      },
      {
        device_id: dev3,
        device_name: "Pixel-Android",
        device_type: "android",
        is_current: false,
        is_online: false,
        is_revoked: false,
        connection_kind: "offline",
        address: null,
        issued_at: now - 5 * 86400_000,
        last_seen_at: now - 3600_000,
      },
    ],
    policy: {
      mode: "primary_device",
      primary_device_id: null,
      effective_primary_device_id: dev1,
      per_device_auto_receive: { [dev2]: true },
      updated_at_ms: now - 60_000,
    },
  };
}

interface MultiDeviceSettingsSectionProps {
  refreshTick: number;
  onOpenDevicesModal: () => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

export function MultiDeviceSettingsSection({
  refreshTick,
  onOpenDevicesModal,
  onNotify,
}: MultiDeviceSettingsSectionProps) {
  const [ownDevices, setOwnDevices] = useState<MyDeviceDto[]>([]);
  const [multiDevicePolicy, setMultiDevicePolicy] =
    useState<MultiDeviceFilePolicyDto | null>(null);
  const [multiDeviceLoading, setMultiDeviceLoading] = useState(false);
  const [multiDeviceSaving, setMultiDeviceSaving] = useState(false);

  const loadMultiDeviceSection = async () => {
    if (!isTauriRuntime()) {
      setOwnDevices((prev) => {
        if (prev.length > 0) return prev;
        return buildPreviewMultiDeviceState().devices;
      });
      setMultiDevicePolicy((prev) => prev ?? buildPreviewMultiDeviceState().policy);
      return;
    }
    setMultiDeviceLoading(true);
    try {
      const [devices, policy] = await Promise.all([
        limesApi.listMyDevices(),
        limesApi.getMultiDeviceFilePolicy(),
      ]);
      setOwnDevices(devices);
      setMultiDevicePolicy(policy);
    } catch (err) {
      onNotify(`获取多设备文件接收策略失败：${String(err)}`, "error");
    } finally {
      setMultiDeviceLoading(false);
    }
  };

  useEffect(() => {
    void loadMultiDeviceSection();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [refreshTick]);

  const activeOwnDevices = sortOwnDevicesForPolicy(ownDevices);
  const effectivePrimaryId =
    (multiDevicePolicy?.effective_primary_device_id &&
    activeOwnDevices.some(
      (d) =>
        d.device_id.toLowerCase() ===
        multiDevicePolicy.effective_primary_device_id?.toLowerCase(),
    )
      ? multiDevicePolicy.effective_primary_device_id
      : activeOwnDevices[0]?.device_id) ?? null;

  const persistMultiDevicePolicy = async (
    nextMode: MultiDeviceFileMode,
    nextPrimaryDeviceId: string | null,
    nextOverrides: Record<string, boolean>,
  ) => {
    if (multiDeviceSaving) return;
    if (!isTauriRuntime()) {
      const nextEffective =
        nextPrimaryDeviceId ?? activeOwnDevices[0]?.device_id ?? null;
      setMultiDevicePolicy({
        mode: nextMode,
        primary_device_id: nextPrimaryDeviceId,
        effective_primary_device_id: nextEffective,
        per_device_auto_receive: nextOverrides,
        updated_at_ms: Date.now(),
      });
      onNotify("已更新多设备文件接收策略");
      return;
    }
    setMultiDeviceSaving(true);
    try {
      const updated = await limesApi.updateMultiDeviceFilePolicy({
        mode: nextMode,
        primary_device_id: nextPrimaryDeviceId,
        per_device_auto_receive: nextOverrides,
      });
      setMultiDevicePolicy(updated);
      onNotify("已更新多设备文件接收策略");
    } catch (err) {
      onNotify(`保存多设备文件接收策略失败：${String(err)}`, "error");
    } finally {
      setMultiDeviceSaving(false);
    }
  };

  const handleChangeMultiDeviceMode = (nextMode: MultiDeviceFileMode) => {
    if (!multiDevicePolicy || multiDevicePolicy.mode === nextMode) return;
    void persistMultiDevicePolicy(
      nextMode,
      multiDevicePolicy.primary_device_id,
      multiDevicePolicy.per_device_auto_receive,
    );
  };

  const handleSelectPrimaryDevice = (targetDeviceId: string) => {
    if (!multiDevicePolicy) return;
    if (
      effectivePrimaryId &&
      effectivePrimaryId.toLowerCase() === targetDeviceId.toLowerCase()
    ) {
      return;
    }
    let nextOverrides = deleteDeviceOverride(
      multiDevicePolicy.per_device_auto_receive,
      targetDeviceId,
    );
    if (effectivePrimaryId) {
      nextOverrides = deleteDeviceOverride(nextOverrides, effectivePrimaryId);
    }
    void persistMultiDevicePolicy(
      "primary_device",
      targetDeviceId,
      nextOverrides,
    );
  };

  const handleToggleSecondaryAutoReceive = (
    deviceId: string,
    enabled: boolean,
  ) => {
    if (!multiDevicePolicy) return;
    const nextOverrides = {
      ...deleteDeviceOverride(
        multiDevicePolicy.per_device_auto_receive,
        deviceId,
      ),
      [deviceId]: enabled,
    };
    void persistMultiDevicePolicy(
      multiDevicePolicy.mode,
      multiDevicePolicy.primary_device_id,
      nextOverrides,
    );
  };

  return (
    <section>
      <div className="mb-3 flex items-center justify-between gap-2">
        <h2 className="text-xs font-medium text-[var(--lm-text-secondary)]">
          多设备文件接收
        </h2>
        {activeOwnDevices.length >= 3 ? (
          <button
            type="button"
            disabled={multiDeviceLoading || multiDeviceSaving}
            onClick={() => void loadMultiDeviceSection()}
            className="inline-flex h-6 items-center gap-1 rounded px-2 text-[11px] text-[var(--lm-text-muted)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] disabled:opacity-45"
            aria-label="刷新设备列表"
          >
            <RefreshCw
              size={12}
              strokeWidth={1.75}
              className={multiDeviceLoading ? "animate-spin" : ""}
            />
            <span>刷新</span>
          </button>
        ) : null}
      </div>

      <div className="border-t border-b border-[var(--lm-border-subtle)] py-4">
        {multiDeviceLoading && activeOwnDevices.length === 0 ? (
          <p className="text-xs text-[var(--lm-text-muted)]">
            正在读取账号设备与接收策略...
          </p>
        ) : activeOwnDevices.length <= 2 ? (
          <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-[var(--lm-border-subtle)] bg-[var(--lm-surface)]/65 px-3.5 py-3">
            <div className="flex min-w-0 flex-1 items-start gap-2.5">
              <Info
                size={16}
                strokeWidth={1.75}
                className="mt-0.5 shrink-0 text-[var(--lm-text-muted)]"
              />
              <p className="text-xs leading-relaxed text-[var(--lm-text-secondary)]">
                {`当前仅绑定 ${activeOwnDevices.length} 台设备，文件默认点对点直发；绑定 3 台及以上设备后可配置默认接收主设备与接收方式`}
              </p>
            </div>
            <button
              type="button"
              onClick={onOpenDevicesModal}
              className={ACTION_BUTTON_CLASS}
            >
              管理设备
            </button>
          </div>
        ) : (
          <div className="space-y-4">
            <div
              role="radiogroup"
              aria-label="多设备文件接收模式"
              className="grid grid-cols-1 gap-1 rounded-lg bg-[var(--lm-surface)] p-1 sm:grid-cols-2"
            >
              {(
                [
                  {
                    id: "primary_device" as const,
                    label: "默认接收主设备",
                  },
                  {
                    id: "ask_all" as const,
                    label: "所有设备均询问接收",
                  },
                ] as const
              ).map((opt) => {
                const selected =
                  (multiDevicePolicy?.mode ?? "primary_device") === opt.id;
                return (
                  <button
                    key={opt.id}
                    type="button"
                    role="radio"
                    aria-checked={selected}
                    disabled={multiDeviceSaving}
                    onClick={() => handleChangeMultiDeviceMode(opt.id)}
                    className={`inline-flex h-8 items-center justify-center rounded-md px-3 text-xs font-medium transition disabled:opacity-50 ${
                      selected
                        ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-text-primary)] shadow-xs"
                        : "text-[var(--lm-text-secondary)] hover:text-[var(--lm-text-primary)]"
                    }`}
                  >
                    {opt.label}
                  </button>
                );
              })}
            </div>

            {(multiDevicePolicy?.mode ?? "primary_device") === "ask_all" ? (
              <div className="flex items-start gap-2.5 rounded-lg border border-[var(--lm-border-subtle)] bg-[var(--lm-surface)]/50 px-3.5 py-3">
                <Info
                  size={15}
                  strokeWidth={1.75}
                  className="mt-0.5 shrink-0 text-[var(--lm-text-muted)]"
                />
                <p className="text-xs leading-relaxed text-[var(--lm-text-secondary)]">
                  新文件到达时，所有在线设备都会收到确认提醒；任意一台设备点击接收或下载后，其余设备将自动关闭提醒。
                </p>
              </div>
            ) : (
              <div className="space-y-4">
                <div>
                  <div className="mb-1.5 flex items-center justify-between gap-2">
                    <span className="text-xs font-medium text-[var(--lm-text-primary)]">
                      默认接收主设备
                    </span>
                    <span className="text-[11px] text-[var(--lm-text-muted)]">
                      默认选择首个加入的桌面端
                    </span>
                  </div>
                  <p className="mb-2 text-[11px] leading-relaxed text-[var(--lm-text-muted)]">
                    仅决定文件默认落盘设备，任意已配对设备均可建群与聊天
                  </p>
                  <div className="space-y-1.5">
                    {activeOwnDevices.map((dev) => {
                      const isPrimary =
                        effectivePrimaryId !== null &&
                        dev.device_id.toLowerCase() ===
                          effectivePrimaryId.toLowerCase();
                      const DeviceIcon =
                        dev.device_type === "android" ? Smartphone : Monitor;
                      return (
                        <button
                          key={dev.device_id}
                          type="button"
                          disabled={multiDeviceSaving}
                          onClick={() => handleSelectPrimaryDevice(dev.device_id)}
                          className={`flex w-full items-center justify-between gap-3 rounded-lg border px-3 py-2.5 text-left transition disabled:opacity-60 ${
                            isPrimary
                              ? "border-[var(--lm-brand)]/50 bg-[var(--lm-brand-soft)]/55"
                              : "border-[var(--lm-border-subtle)] bg-[var(--lm-surface-elevated)] hover:bg-[var(--lm-hover)]/55"
                          }`}
                        >
                          <div className="flex min-w-0 flex-1 items-center gap-2.5">
                            <span
                              className={`inline-flex h-4 w-4 shrink-0 items-center justify-center rounded-full border transition ${
                                isPrimary
                                  ? "border-[var(--lm-brand)]"
                                  : "border-[var(--lm-border)]"
                              }`}
                            >
                              {isPrimary ? (
                                <span className="h-2 w-2 rounded-full bg-[var(--lm-brand)]" />
                              ) : null}
                            </span>
                            <DeviceIcon
                              size={16}
                              strokeWidth={1.75}
                              className={`shrink-0 ${
                                isPrimary
                                  ? "text-[var(--lm-brand-text)]"
                                  : "text-[var(--lm-text-secondary)]"
                              }`}
                            />
                            <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5">
                              <span className="truncate text-[13px] font-medium text-[var(--lm-text-primary)]">
                                {dev.device_name}
                              </span>
                              {dev.is_current ? (
                                <span className="shrink-0 rounded bg-[var(--lm-surface)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--lm-text-secondary)]">
                                  本机
                                </span>
                              ) : null}
                              <span className="inline-flex shrink-0 items-center gap-1 text-[11px] text-[var(--lm-text-muted)]">
                                <span
                                  className={`h-1.5 w-1.5 rounded-full ${
                                    dev.is_online
                                      ? "bg-[#2EA121]"
                                      : "bg-[#9AA0A6]"
                                  }`}
                                />
                                {dev.is_online ? "在线" : "离线"}
                              </span>
                            </div>
                          </div>
                          {isPrimary ? (
                            <span className="shrink-0 whitespace-nowrap rounded bg-[var(--lm-brand-soft)] px-2 py-0.5 text-[10.5px] font-medium text-[var(--lm-brand-text)]">
                              默认接收主设备
                            </span>
                          ) : null}
                        </button>
                      );
                    })}
                  </div>
                </div>

                <div className="border-t border-[var(--lm-border-subtle)] pt-4">
                  <div className="mb-2">
                    <div className="text-xs font-medium text-[var(--lm-text-primary)]">
                      副设备主动接收
                    </div>
                    <p className="mt-0.5 text-[11px] leading-relaxed text-[var(--lm-text-muted)]">
                      开启后小于阈值自动下载、超过阈值询问；关闭后仅同步记录并按需点击下载
                    </p>
                  </div>
                  <div className="divide-y divide-[var(--lm-border-subtle)] overflow-hidden rounded-lg border border-[var(--lm-border-subtle)] bg-[var(--lm-surface-elevated)]">
                    {activeOwnDevices
                      .filter(
                        (dev) =>
                          !effectivePrimaryId ||
                          dev.device_id.toLowerCase() !==
                            effectivePrimaryId.toLowerCase(),
                      )
                      .map((dev) => {
                        const enabled = getAutoReceiveOverride(
                          multiDevicePolicy?.per_device_auto_receive ?? {},
                          dev.device_id,
                          false,
                        );
                        const DeviceIcon =
                          dev.device_type === "android" ? Smartphone : Monitor;
                        return (
                          <div
                            key={dev.device_id}
                            className="flex items-center justify-between gap-3 px-3 py-2.5"
                          >
                            <div className="flex min-w-0 flex-1 items-start gap-2.5">
                              <DeviceIcon
                                size={16}
                                strokeWidth={1.75}
                                className="mt-0.5 shrink-0 text-[var(--lm-text-secondary)]"
                              />
                              <div className="min-w-0">
                                <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5">
                                  <span className="truncate text-[13px] text-[var(--lm-text-primary)]">
                                    {dev.device_name}
                                  </span>
                                  {dev.is_current ? (
                                    <span className="shrink-0 rounded bg-[var(--lm-surface)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--lm-text-secondary)]">
                                      本机
                                    </span>
                                  ) : null}
                                  <span className="inline-flex shrink-0 items-center gap-1 text-[11px] text-[var(--lm-text-muted)]">
                                    <span
                                      className={`h-1.5 w-1.5 rounded-full ${
                                        dev.is_online
                                          ? "bg-[#2EA121]"
                                          : "bg-[#9AA0A6]"
                                      }`}
                                    />
                                    {dev.is_online ? "在线" : "离线"}
                                  </span>
                                </div>
                                <p className="mt-0.5 text-[11px] text-[var(--lm-text-muted)]">
                                  允许主动接收文件 ·{" "}
                                  {enabled
                                    ? "小于阈值自动下载，超过阈值询问"
                                    : "仅同步记录，按需点击下载"}
                                </p>
                              </div>
                            </div>
                            <Switch
                              checked={enabled}
                              disabled={multiDeviceSaving}
                              onChange={(next) =>
                                handleToggleSecondaryAutoReceive(
                                  dev.device_id,
                                  next,
                                )
                              }
                              ariaLabel={`允许 ${dev.device_name} 主动接收文件`}
                            />
                          </div>
                        );
                      })}
                  </div>
                </div>
              </div>
            )}
          </div>
        )}
      </div>
    </section>
  );
}
