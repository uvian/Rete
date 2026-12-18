import {
  BellRing,
  CalendarSearch,
  Camera,
  FolderSync,
  Lock,
  Monitor,
  Moon,
  Pin,
  QrCode,
  ScanText,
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
      title: "接收路径修改与数据目录一键搬家",
      desc: "修改默认文件接收目录、将 DataDir 一键安全搬迁至 D 盘、查看 CAS 占用与加密备份恢复。",
      tag: "Session 6B",
    },
    {
      icon: Lock,
      title: "客户端访问密码锁屏与 24 位恢复码",
      desc: `离线 Argon2id 访问密码、闲置自动锁屏、老板键一键锁屏（当前锁屏状态：${appLock.enabled ? "已开启" : "未启用"}）。`,
      tag: "Session 6B",
    },
    {
      icon: BellRing,
      title: "震动独立置顶弹窗与自动回复",
      desc: "自定义文案即时呼唤置顶提醒、离开/忙碌自动回复（防循环冷却）、系统通知与防窥屏隐私模式。",
      tag: "Session 6B",
    },
    {
      icon: Shield,
      title: "团队暗号隔离、扫码配对与设备吊销",
      desc: "配置团队暗号 (network_id) 隔离跨部门广播、生成一次性配对二维码、管理我的设备并吊销遗失设备。",
      tag: "Session 6B",
    },
    {
      icon: CalendarSearch,
      title: "FTS5 中文全文检索与日历日期跳转",
      desc: "Ctrl+K 毫秒级检索联系人、群聊、中文聊天记录与文件，按日历高亮日期一键定位上下文。",
      tag: "Session 6B",
    },
  ];

  return (
    <div className="flex h-full flex-1 overflow-hidden">
      <aside className="flex h-full w-64 shrink-0 flex-col border-r border-slate-200 bg-white dark:border-slate-800 dark:bg-slate-900/70">
        <div className="flex h-14 items-center border-b border-slate-200 px-4 dark:border-slate-800">
          <h1 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
            设置中心
          </h1>
        </div>
        <div className="flex-1 space-y-1 p-2 text-xs">
          <div className="flex h-9 items-center gap-2 rounded-lg bg-indigo-50 px-3 font-medium text-indigo-700 dark:bg-indigo-500/15 dark:text-indigo-200">
            <SlidersHorizontal size={15} strokeWidth={1.75} />
            外观与工作台总览
          </div>
          <div className="px-3 pt-3 text-[11px] font-medium text-slate-400">
            Session 6B 预留模块
          </div>
          {upcomingModules.map((m) => (
            <div
              key={m.title}
              className="flex h-8 items-center justify-between rounded-lg px-3 text-slate-500 dark:text-slate-400"
            >
              <span className="truncate">{m.title.slice(0, 10)}...</span>
              <span className="rounded bg-slate-100 px-1.5 py-0.5 text-[10px] dark:bg-slate-800">
                6B
              </span>
            </div>
          ))}
        </div>
        <NetworkCapsule
          status={networkStatus}
          onToggleRelay={onToggleRelay}
          onRefreshDiscovery={onRefreshDiscovery}
        />
      </aside>

      <main className="flex-1 overflow-y-auto bg-slate-50/70 p-8 dark:bg-slate-950/60">
        <div className="mx-auto max-w-3xl space-y-6">
          <div>
            <h2 className="text-lg font-semibold text-slate-900 dark:text-slate-100">
              外观主题与本机环境
            </h2>
            <p className="mt-1 text-xs text-slate-500 dark:text-slate-400">
              Session 6A 已就绪基础主题切换与引擎状态概览；完整设置中心与数据迁移将在 Session 6B 补齐。
            </p>
          </div>

          {/* Theme Switcher */}
          <div className="rounded-2xl border border-slate-200 bg-white p-5 shadow-2xs dark:border-slate-800 dark:bg-slate-900">
            <div className="mb-3 text-xs font-semibold text-slate-800 dark:text-slate-200">
              界面配色模式（Slate / Indigo 办公视觉体系）
            </div>
            <div className="grid grid-cols-3 gap-3">
              {(
                [
                  { id: "light", label: "精致浅色（默认）", icon: Sun },
                  { id: "dark", label: "沉稳深色", icon: Moon },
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
                    className={`flex h-11 items-center justify-center gap-2 rounded-xl border text-xs font-medium transition ${
                      active
                        ? "border-indigo-500 bg-indigo-50 text-indigo-700 dark:border-indigo-400 dark:bg-indigo-500/20 dark:text-indigo-200"
                        : "border-slate-200 bg-slate-50 text-slate-700 hover:bg-slate-100 dark:border-slate-700 dark:bg-slate-800/60 dark:text-slate-300 dark:hover:bg-slate-800"
                    }`}
                  >
                    <Icon size={16} strokeWidth={1.75} />
                    {opt.label}
                  </button>
                );
              })}
            </div>
          </div>

          {/* Current Runtime Summary */}
          <div className="rounded-2xl border border-slate-200 bg-white p-5 shadow-2xs dark:border-slate-800 dark:bg-slate-900">
            <div className="mb-3 text-xs font-semibold text-slate-800 dark:text-slate-200">
              当前桌面节点运行时信息
            </div>
            <div className="grid grid-cols-2 gap-3 text-xs">
              <div className="rounded-xl bg-slate-50 p-3 dark:bg-slate-800/60">
                <div className="text-[11px] text-slate-500 dark:text-slate-400">
                  数据目录 (DataDir)
                </div>
                <div className="mt-1 truncate font-mono text-slate-800 dark:text-slate-200">
                  {selfProfile.data_dir}
                </div>
              </div>
              <div className="rounded-xl bg-slate-50 p-3 dark:bg-slate-800/60">
                <div className="text-[11px] text-slate-500 dark:text-slate-400">
                  账户角色与设备名
                </div>
                <div className="mt-1 truncate text-slate-800 dark:text-slate-200">
                  {selfProfile.device_name} ·{" "}
                  {selfProfile.has_master_user_key ? "主控桌面端" : "配对附属设备"}
                </div>
              </div>
            </div>
          </div>

          {/* Reserved Session 6B cards */}
          <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
            {upcomingModules.map((mod) => {
              const Icon = mod.icon;
              return (
                <div
                  key={mod.title}
                  className="rounded-2xl border border-slate-200/90 bg-white p-4 dark:border-slate-800 dark:bg-slate-900/80"
                >
                  <div className="mb-2 flex items-center justify-between">
                    <span className="inline-flex h-8 w-8 items-center justify-center rounded-lg bg-slate-100 text-slate-600 dark:bg-slate-800 dark:text-slate-300">
                      <Icon size={16} strokeWidth={1.75} />
                    </span>
                    <span className="rounded-md border border-slate-200 bg-slate-50 px-2 py-0.5 text-[10px] font-medium text-slate-500 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-400">
                      {mod.tag} 预留入口
                    </span>
                  </div>
                  <div className="text-xs font-semibold text-slate-900 dark:text-slate-100">
                    {mod.title}
                  </div>
                  <p className="mt-1 text-[11px] leading-relaxed text-slate-500 dark:text-slate-400">
                    {mod.desc}
                  </p>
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
      title: "纯离线本地 OCR (PP-OCRv4)",
      desc: "基于 ONNX Runtime 与纯 Rust 图像前/后处理，零外网依赖毫秒级识别中英文与表格文本，10 分钟空闲自动释放内存。",
      phase: "Session 7A",
    },
    {
      icon: QrCode,
      title: "iOS 扫码局域网临时互传",
      desc: "按需启停轻量局域网 HTTP 服务，携带 128-bit 一次性随机 Token 与 15 分钟自动过期，iPhone 扫码即可双向传文件。",
      phase: "Session 7A",
    },
    {
      icon: Camera,
      title: "Win32 原生超级截图与滚动长截屏",
      desc: "多显示器 Per-Monitor V2 DPI 感知、DWM 窗口吸附、全套矢量标注（含中文文字与自动序号）与 NCC 抗重复滚动长截屏。",
      phase: "Session 7B / 7C",
    },
    {
      icon: Pin,
      title: "轻量桌面贴图 (Pin to Screen)",
      desc: "纯 Win32 透明置顶浮窗（单张 < 5MB，不增 WebView2 进程），支持滚轮缩放、半透明调节与右键一键复制 / OCR。",
      phase: "Session 7B",
    },
  ];

  return (
    <div className="flex h-full flex-1 overflow-hidden">
      <aside className="flex h-full w-64 shrink-0 flex-col border-r border-slate-200 bg-white dark:border-slate-800 dark:bg-slate-900/70">
        <div className="flex h-14 items-center border-b border-slate-200 px-4 dark:border-slate-800">
          <h1 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
            效率工具套件
          </h1>
        </div>
        <div className="flex-1 p-4 text-xs leading-relaxed text-slate-500 dark:text-slate-400">
          效率工具将在 Session 7 阶段作为原生零外网插件集成到此工作台入口中。
        </div>
        <NetworkCapsule
          status={networkStatus}
          onToggleRelay={onToggleRelay}
          onRefreshDiscovery={onRefreshDiscovery}
        />
      </aside>

      <main className="flex-1 overflow-y-auto bg-slate-50/70 p-8 dark:bg-slate-950/60">
        <div className="mx-auto max-w-3xl space-y-6">
          <div>
            <h2 className="text-lg font-semibold text-slate-900 dark:text-slate-100">
              办公效率工具（预留导航入口）
            </h2>
            <p className="mt-1 text-xs text-slate-500 dark:text-slate-400">
              所有工具均坚持 100% 局域网离线可用与低内存原生渲染原则。
            </p>
          </div>

          <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
            {tools.map((item) => {
              const Icon = item.icon;
              return (
                <div
                  key={item.title}
                  className="rounded-2xl border border-slate-200 bg-white p-5 shadow-2xs dark:border-slate-800 dark:bg-slate-900"
                >
                  <div className="mb-3 flex items-center justify-between">
                    <span className="inline-flex h-10 w-10 items-center justify-center rounded-xl bg-indigo-50 text-indigo-600 dark:bg-indigo-500/15 dark:text-indigo-300">
                      <Icon size={20} strokeWidth={1.75} />
                    </span>
                    <span className="rounded-md border border-slate-200 bg-slate-50 px-2 py-0.5 text-[11px] font-medium text-slate-600 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-400">
                      {item.phase}
                    </span>
                  </div>
                  <h3 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
                    {item.title}
                  </h3>
                  <p className="mt-1.5 text-xs leading-relaxed text-slate-500 dark:text-slate-400">
                    {item.desc}
                  </p>
                </div>
              );
            })}
          </div>
        </div>
      </main>
    </div>
  );
}
