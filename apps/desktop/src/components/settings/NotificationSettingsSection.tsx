import {
  AppWindow,
  Bell,
  BellOff,
  BellRing,
  MessageSquare,
} from "lucide-react";
import { isTauriRuntime, limesApi } from "../../lib/ipc";
import type {
  AppSettingsDto,
  NotifyStyle,
  UpdateAppSettingsPatch,
} from "../../types/limes";
import { ACTION_BUTTON_CLASS, Switch } from "./settingsShared";

interface NotificationSettingsSectionProps {
  appSettings: AppSettingsDto;
  onUpdateSettings: (patch: UpdateAppSettingsPatch) => Promise<boolean>;
  onOpenAutoReplyModal: () => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

export function NotificationSettingsSection({
  appSettings,
  onUpdateSettings,
  onOpenAutoReplyModal,
  onNotify,
}: NotificationSettingsSectionProps) {
  const effectiveStyle: NotifyStyle = !appSettings.desktop_notify
    ? "silent"
    : appSettings.notify_style;

  const styleOptions: Array<{
    id: NotifyStyle;
    label: string;
    badge?: string;
    desc: string;
    icon: typeof Bell;
  }> = [
    {
      id: "popup",
      label: "桌面通知卡片",
      badge: "默认",
      desc: "右下角弹出消息卡片，同时闪烁任务栏与托盘未读提醒",
      icon: MessageSquare,
    },
    {
      id: "taskbar_only",
      label: "仅任务栏闪烁",
      badge: "隐私推荐",
      desc: "不弹桌面浮窗，无论窗口最小化还是收纳到托盘，均在任务栏闪烁几次后保持高亮，打开查看后停止",
      icon: AppWindow,
    },
    {
      id: "tray_only",
      label: "仅托盘图标闪烁",
      badge: "极简隐私",
      desc: "不弹窗、不闪任务栏，仅在系统托盘轻微闪烁提示未读",
      icon: Bell,
    },
    {
      id: "silent",
      label: "静默模式",
      desc: "关闭桌面视觉提醒，仅保留应用内未读红点",
      icon: BellOff,
    },
  ];

  return (
    <div className="space-y-8">
      <section>
        <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
          消息提醒与防窥屏
        </h2>
        <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
          <div className="space-y-3 py-4">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div className="min-w-0">
                <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                  新消息提醒方式
                </div>
                <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                  当前停留在对应会话时不重复打扰；忙碌或勿扰状态下自动降级提醒
                </p>
              </div>
              <button
                type="button"
                disabled={effectiveStyle === "silent"}
                onClick={() => {
                  if (isTauriRuntime()) {
                    void limesApi
                      .previewDesktopNotification(effectiveStyle)
                      .then(() => {
                        if (effectiveStyle === "taskbar_only") {
                          onNotify(
                            "已触发任务栏闪烁测试（Windows 对前台活动窗口可能弱化闪烁；将窗口最小化或关闭到托盘后，收到新消息会在任务栏闪烁几次并保持高亮）",
                          );
                        }
                      })
                      .catch((e) => onNotify(String(e), "error"));
                  } else {
                    onNotify("桌面通知预览需在客户端中运行");
                  }
                }}
                className={`${ACTION_BUTTON_CLASS} gap-1.5`}
              >
                <Bell size={13} strokeWidth={1.75} />
                测试提醒
              </button>
            </div>

            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              {styleOptions.map((opt) => {
                const Icon = opt.icon;
                const active = effectiveStyle === opt.id;
                return (
                  <button
                    key={opt.id}
                    type="button"
                    onClick={() =>
                      void onUpdateSettings({
                        notify_style: opt.id,
                        desktop_notify: opt.id !== "silent",
                      })
                    }
                    className={`flex items-start gap-2.5 rounded-lg border p-3 text-left transition ${
                      active
                        ? "border-[var(--lm-brand)] bg-[var(--lm-brand-soft)]"
                        : "border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] hover:bg-[var(--lm-surface)]"
                    }`}
                  >
                    <span
                      className={`mt-0.5 inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-md ${
                        active
                          ? "bg-[var(--lm-brand)] text-[var(--lm-brand-fg)]"
                          : "bg-[var(--lm-surface)] text-[var(--lm-text-secondary)]"
                      }`}
                    >
                      <Icon size={15} strokeWidth={1.75} />
                    </span>
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-1.5">
                        <span
                          className={`text-xs font-medium ${
                            active
                              ? "text-[var(--lm-brand-text)]"
                              : "text-[var(--lm-text-primary)]"
                          }`}
                        >
                          {opt.label}
                        </span>
                        {opt.badge ? (
                          <span
                            className={`rounded px-1.5 py-0 text-[10px] leading-4 font-medium ${
                              active
                                ? "bg-[var(--lm-brand)]/15 text-[var(--lm-brand-text)]"
                                : "bg-[var(--lm-surface)] text-[var(--lm-text-muted)]"
                            }`}
                          >
                            {opt.badge}
                          </span>
                        ) : null}
                      </div>
                      <p className="mt-1 text-[11px] leading-relaxed text-[var(--lm-text-muted)]">
                        {opt.desc}
                      </p>
                    </div>
                  </button>
                );
              })}
            </div>
          </div>

          <div className="flex items-center justify-between gap-4 py-4">
            <div className="min-w-0">
              <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                新消息与提醒提示音
              </div>
              <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                未开启免打扰的会话收到消息或紧急提醒时播放提示音
              </p>
            </div>
            <Switch
              checked={appSettings.notify_sound}
              onChange={(next) =>
                void onUpdateSettings({ notify_sound: next })
              }
              ariaLabel="新消息提示音"
            />
          </div>

          <div className="flex items-center justify-between gap-4 py-4">
            <div className="min-w-0">
              <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                防窥屏：隐藏弹窗消息正文
              </div>
              <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                锁屏或开启防窥屏时，通知卡片仅提示发件人与新消息，不展示正文内容
              </p>
            </div>
            <Switch
              checked={appSettings.hide_preview}
              onChange={(next) =>
                void onUpdateSettings({ hide_preview: next })
              }
              ariaLabel="隐藏通知消息正文"
            />
          </div>
        </div>
      </section>

      <section>
        <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
          紧急提醒与自动回复
        </h2>
        <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
          <div className="flex items-center justify-between gap-4 py-4">
            <div className="min-w-0">
              <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                允许接收震动强提醒弹窗
              </div>
              <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                主窗口收起至系统托盘时也能弹出置顶提醒卡片
              </p>
            </div>
            <Switch
              checked={appSettings.allow_nudge}
              onChange={(next) =>
                void onUpdateSettings({ allow_nudge: next })
              }
              ariaLabel="允许接收震动强提醒弹窗"
            />
          </div>

          <div className="flex items-center justify-between gap-4 py-4">
            <div className="min-w-0">
              <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                忙碌 / 勿扰时自动静默降级
              </div>
              <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                投屏汇报或开启勿扰时，拦截置顶弹窗与响铃避免打扰
              </p>
            </div>
            <Switch
              checked={appSettings.nudge_silence_when_busy}
              disabled={!appSettings.allow_nudge}
              onChange={(next) =>
                void onUpdateSettings({ nudge_silence_when_busy: next })
              }
              ariaLabel="忙碌或勿扰静默降级"
            />
          </div>

          <div className="flex items-center justify-between gap-4 py-4">
            <div className="min-w-0">
              <div className="text-[13.5px] text-[var(--lm-text-primary)]">
                提醒卡片微抖动与效果预览
              </div>
              <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                控制置顶提醒卡片弹出时的轻微抖动动效
              </p>
            </div>
            <div className="flex shrink-0 items-center gap-3">
              <button
                type="button"
                disabled={!appSettings.allow_nudge}
                onClick={() => {
                  if (isTauriRuntime()) {
                    void limesApi
                      .previewNudgePopup()
                      .catch((e) => onNotify(String(e), "error"));
                  } else {
                    onNotify("震动置顶卡片预览需在桌面端运行");
                  }
                }}
                className={`${ACTION_BUTTON_CLASS} gap-1`}
              >
                <BellRing size={13} strokeWidth={1.75} />
                预览卡片
              </button>
              <Switch
                checked={appSettings.nudge_shake}
                disabled={!appSettings.allow_nudge}
                onChange={(next) =>
                  void onUpdateSettings({ nudge_shake: next })
                }
                ariaLabel="提醒卡片微抖动"
              />
            </div>
          </div>

          <div className="flex items-center justify-between gap-4 py-4">
            <div className="min-w-0">
              <div className="flex items-center gap-2 text-[13.5px] text-[var(--lm-text-primary)]">
                <span>离开 / 忙碌自动回复</span>
                {appSettings.auto_reply_enabled ? (
                  <span className="rounded bg-[var(--lm-brand-soft)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--lm-brand-text)]">
                    已开启
                  </span>
                ) : null}
              </div>
              <p className="mt-0.5 truncate text-xs text-[var(--lm-text-muted)]">
                {appSettings.auto_reply_enabled && appSettings.auto_reply_message
                  ? appSettings.auto_reply_message
                  : "处于「离开」「忙碌」或「勿扰」时自动向来信同事回复说明"}
              </p>
            </div>
            <button
              type="button"
              onClick={onOpenAutoReplyModal}
              className={ACTION_BUTTON_CLASS}
            >
              设置
            </button>
          </div>
        </div>
      </section>
    </div>
  );
}
