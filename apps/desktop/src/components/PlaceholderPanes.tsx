import {
  Bell,
  CalendarSearch,
  FolderSync,
  Lock,
  Monitor,
  Moon,
  Pin,
  QrCode,
  ScanText,
  Scissors,
  Shield,
  SlidersHorizontal,
  Sun,
} from "lucide-react";
import type {
  AppLockStatusDto,
  NetworkStatusDto,
  SelfProfileDto,
  ThemeMode,
} from "../types/limes";
import { NetworkCapsule } from "./NetworkCapsule";

interface SettingsPlaceholderPaneProps {
  selfProfile: SelfProfileDto;
  appLock: AppLockStatusDto;
  themeMode: ThemeMode;
  onSelectTheme: (mode: ThemeMode) => void;
  networkStatus: NetworkStatusDto;
  onToggleRelay: (enabled: boolean) => Promise<void>;
  onRefreshDiscovery: () => Promise<void>;
}

export function SettingsPlaceholderPane({
  selfProfile,
  appLock,
  themeMode,
  onSelectTheme,
  networkStatus,
  onToggleRelay,
  onRefreshDiscovery,
}: SettingsPlaceholderPaneProps) {
  const upcomingModules = [
    {
      icon: FolderSync,
      title: "接收路径修改与数据目录搬家",
      desc: "自定义文件接收目录、DataDir 一键迁移、CAS 清理与加密备份恢复。",
      tag: "Session 6B",
    },
    {
      icon: Lock,
      title: "访问密码锁屏与 24 位恢复码",
      desc: `离线 Argon2id 访问密码、闲置自动锁屏与老板键（当前：${appLock.enabled ? "已开启" : "未启用"}）。`,
      tag: "Session 6B",
    },
    {
      icon: Bell,
      title: "震动置顶弹窗与离开自动回复",
      desc: "自定义文案即时呼唤置顶提醒、离开/忙碌防循环自动回复与通知预览保护。",
      tag: "Session 6B",
    },
    {
      icon: Shield,
      title: "团队暗号隔离与我的设备管理",
      desc: "配置团队暗号 (network_id)、生成一次性扫码配对二维码及吊销遗失设备。",
      tag: "Session 6B",
    },
    {
      icon: CalendarSearch,
      title: "FTS5 中文全文检索与日历跳转",
      desc: "Ctrl+K 统一检索消息、联系人与文件，按日历高亮日期一键定位上下文。",
      tag: "Session 6B",
    },
  ];

  return (
    <div className="flex h-full flex-1 overflow-hidden">
      <aside className="flex h-full w-60 shrink-0 flex-col border-r border-[var(--lm-border)] bg-[var(--lm-sidebar-bg)]">
        <div className="flex h-13 items-center border-b border-[var(--lm-border-subtle)] px-4">
          <h1 className="text-sm font-semibold text-[var(--lm-text-primary)]">
            系统设置
          </h1>
        </div>
        <div className="flex-1 space-y-0.5 p-2 text-xs">
          <div className="flex h-9 items-center gap-2 rounded-md bg-[var(--lm-brand-soft)] px-3 font-medium text-[var(--lm-brand)]">
            <SlidersHorizontal size={15} strokeWidth={1.75} />
            外观与常规
          </div>
          <div className="px-3 pt-3 pb-1 text-[11px] text-[var(--lm-text-muted)]">
            Session 6B 预留项
          </div>
          {upcomingModules.map((m) => (
            <div
              key={m.title}
              className="flex h-8 items-center justify-between rounded-md px-3 text-[var(--lm-text-secondary)]"
            >
              <span className="truncate">{m.title}</span>
            </div>
          ))}
        </div>
        <NetworkCapsule
          status={networkStatus}
          onToggleRelay={onToggleRelay}
          onRefreshDiscovery={onRefreshDiscovery}
        />
      </aside>

      <main className="flex-1 overflow-y-auto bg-[var(--lm-canvas-subtle)] p-8">
        <div className="mx-auto max-w-2xl space-y-5">
          <div>
            <h2 className="text-base font-semibold text-[var(--lm-text-primary)]">
              外观与运行环境
            </h2>
            <p className="mt-1 text-xs text-[var(--lm-text-muted)]">
              当前为 Session 6A 主工作台版本；数据迁移、锁屏与完整设置中心将在 Session 6B 接入。
            </p>
          </div>

          <div className="rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-5">
            <div className="mb-3 text-xs font-semibold text-[var(--lm-text-primary)]">
              外观主题
            </div>
            <div className="grid grid-cols-3 gap-2.5">
              {(
                [
                  { id: "light", label: "浅色模式（默认）", icon: Sun },
                  { id: "dark", label: "深色模式", icon: Moon },
                  { id: "system", label: "跟随系统", icon: Monitor },
                ] as const
              ).map((opt) => {
                const Icon = opt.icon;
                const active = themeMode === opt.id;
                return (
                  <button
                    key={opt.id}
                    type="button"
                    onClick={() => onSelectTheme(opt.id)}
                    className={`flex h-10 items-center justify-center gap-2 rounded-lg border text-xs font-medium transition ${
                      active
                        ? "border-[var(--lm-brand)] bg-[var(--lm-brand-soft)] text-[var(--lm-brand)]"
                        : "border-[var(--lm-border)] bg-transparent text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                    }`}
                  >
                    <Icon size={15} strokeWidth={1.75} />
                    {opt.label}
                  </button>
                );
              })}
            </div>
          </div>

          <div className="rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-5">
            <div className="mb-3 text-xs font-semibold text-[var(--lm-text-primary)]">
              本地节点信息
            </div>
            <div className="grid grid-cols-2 gap-3 text-xs">
              <div className="rounded-lg bg-[var(--lm-surface)] p-3">
                <div className="text-[11px] text-[var(--lm-text-muted)]">
                  数据目录 (DataDir)
                </div>
                <div className="mt-1 truncate font-mono text-[var(--lm-text-primary)]">
                  {selfProfile.data_dir}
                </div>
              </div>
              <div className="rounded-lg bg-[var(--lm-surface)] p-3">
                <div className="text-[11px] text-[var(--lm-text-muted)]">
                  本机设备
                </div>
                <div className="mt-1 truncate text-[var(--lm-text-primary)]">
                  {selfProfile.device_name} ·{" "}
                  {selfProfile.has_master_user_key ? "主控桌面端" : "附属设备"}
                </div>
              </div>
            </div>
          </div>

          <div className="divide-y divide-[var(--lm-border-subtle)] rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)]">
            {upcomingModules.map((mod) => {
              const Icon = mod.icon;
              return (
                <div
                  key={mod.title}
                  className="flex items-start justify-between gap-4 px-5 py-3.5"
                >
                  <div className="flex items-start gap-3">
                    <span className="mt-0.5 inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-md bg-[var(--lm-surface)] text-[var(--lm-text-secondary)]">
                      <Icon size={16} strokeWidth={1.75} />
                    </span>
                    <div>
                      <div className="text-[13px] font-medium text-[var(--lm-text-primary)]">
                        {mod.title}
                      </div>
                      <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
                        {mod.desc}
                      </p>
                    </div>
                  </div>
                  <span className="shrink-0 rounded bg-[var(--lm-surface)] px-2 py-0.5 text-[11px] text-[var(--lm-text-muted)]">
                    {mod.tag}
                  </span>
                </div>
              );
            })}
          </div>
        </div>
      </main>
    </div>
  );
}

interface ToolsPlaceholderPaneProps {
  networkStatus: NetworkStatusDto;
  onToggleRelay: (enabled: boolean) => Promise<void>;
  onRefreshDiscovery: () => Promise<void>;
}

export function ToolsPlaceholderPane({
  networkStatus,
  onToggleRelay,
  onRefreshDiscovery,
}: ToolsPlaceholderPaneProps) {
  const tools = [
    {
      icon: ScanText,
      title: "离线 OCR 文字识别 (PP-OCRv4)",
      desc: "纯本地 ONNX 模型毫秒级识别中英文与表格文字，零外网依赖，空闲 10 分钟自动释放内存。",
      phase: "Session 7A",
    },
    {
      icon: QrCode,
      title: "iOS 扫码局域网临时互传",
      desc: "按需开启一次性 128-bit Token 局域网网页，iPhone 扫码即可免安装双向传文件。",
      phase: "Session 7A",
    },
    {
      icon: Scissors,
      title: "Win32 原生超级截图与滚动长截屏",
      desc: "多屏 DPI 感知、DWM 窗口吸附、全套矢量标注及 NCC 抗重复滚动长截屏。",
      phase: "Session 7B / 7C",
    },
    {
      icon: Pin,
      title: "桌面贴图 (Pin to Screen)",
      desc: "纯 Win32 透明置顶浮窗（单张 < 5MB），支持滚轮缩放、半透明调节与右键 OCR。",
      phase: "Session 7B",
    },
  ];

  return (
    <div className="flex h-full flex-1 overflow-hidden">
      <aside className="flex h-full w-60 shrink-0 flex-col border-r border-[var(--lm-border)] bg-[var(--lm-sidebar-bg)]">
        <div className="flex h-13 items-center border-b border-[var(--lm-border-subtle)] px-4">
          <h1 className="text-sm font-semibold text-[var(--lm-text-primary)]">
            办公工作台
          </h1>
        </div>
        <div className="flex-1 p-4 text-xs leading-relaxed text-[var(--lm-text-muted)]">
          离线 OCR、原生截图与 iOS 扫码临时互传将于 Session 7 阶段集成于此。
        </div>
        <NetworkCapsule
          status={networkStatus}
          onToggleRelay={onToggleRelay}
          onRefreshDiscovery={onRefreshDiscovery}
        />
      </aside>

      <main className="flex-1 overflow-y-auto bg-[var(--lm-canvas-subtle)] p-8">
        <div className="mx-auto max-w-2xl space-y-5">
          <div>
            <h2 className="text-base font-semibold text-[var(--lm-text-primary)]">
              效率工具（预留入口）
            </h2>
            <p className="mt-1 text-xs text-[var(--lm-text-muted)]">
              所有工具坚持 100% 局域网离线运行与低内存原生渲染。
            </p>
          </div>

          <div className="divide-y divide-[var(--lm-border-subtle)] rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)]">
            {tools.map((item) => {
              const Icon = item.icon;
              return (
                <div
                  key={item.title}
                  className="flex items-start justify-between gap-4 px-5 py-4"
                >
                  <div className="flex items-start gap-3">
                    <span className="mt-0.5 inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-[var(--lm-brand-soft)] text-[var(--lm-brand)]">
                      <Icon size={18} strokeWidth={1.75} />
                    </span>
                    <div>
                      <h3 className="text-[13px] font-medium text-[var(--lm-text-primary)]">
                        {item.title}
                      </h3>
                      <p className="mt-0.5 text-xs leading-relaxed text-[var(--lm-text-muted)]">
                        {item.desc}
                      </p>
                    </div>
                  </div>
                  <span className="shrink-0 rounded bg-[var(--lm-surface)] px-2 py-0.5 text-[11px] text-[var(--lm-text-muted)]">
                    {item.phase}
                  </span>
                </div>
              );
            })}
          </div>
        </div>
      </main>
    </div>
  );
}
