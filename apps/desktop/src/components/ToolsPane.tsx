import { useEffect, useRef } from "react";
import {
  Activity,
  ArrowRight,
  BookMarked,
  ClipboardList,
  Clock,
  Dices,
  HardDrive,
  LayoutGrid,
  Megaphone,
  Pin,
  QrCode,
  ScanText,
  Scissors,
  Terminal,
} from "lucide-react";
import type {
  ClipboardEntryDto,
  ClipboardMonitorStatusDto,
  ClockProbeResponseDto,
  ConversationDto,
  GroupDto,
  LiveTransferProgress,
  NetworkStatusDto,
  PeerDto,
  QuickPhraseDto,
  TransferDto,
} from "../types/limes";
import type { CreateRaffleSubmitPayload } from "./CollabCards";
import { ClipboardHistoryPanel } from "./workbench/ClipboardHistoryPanel";
import {
  ClockSyncPanel,
  formatClockDriftCompact,
} from "./workbench/ClockSyncPanel";
import { QuickPhrasesPanel } from "./workbench/QuickPhrasesPanel";
import { RaffleToolPanel } from "./workbench/RaffleToolPanel";
import { ShareCabinetPanel } from "./workbench/ShareCabinetPanel";
import { WebSharePanel } from "./workbench/WebSharePanel";

export type WorkbenchSection =
  | "overview"
  | "share"
  | "clipboard"
  | "phrases"
  | "raffle"
  | "webshare"
  | "clock";

interface ToolsPaneProps {
  isCompact: boolean;
  activeSection: WorkbenchSection;
  onChangeSection: (section: WorkbenchSection) => void;
  selfName: string;
  peers: PeerDto[];
  groups: GroupDto[];
  conversations: ConversationDto[];
  activeConvTitle: string | null;
  clipboardEntries: ClipboardEntryDto[];
  clipboardStatus: ClipboardMonitorStatusDto;
  quickPhrases: QuickPhraseDto[];
  transfers: TransferDto[];
  liveProgress: Record<string, LiveTransferProgress>;
  shareRefreshSignal: number;
  networkStatus: NetworkStatusDto;
  onRefreshTransfers: () => Promise<void>;
  onOpenTransferCenter: () => void;
  onRevealFile: (path: string) => Promise<void>;
  onOpenFile: (path: string) => Promise<void>;
  onRefreshClipboard: (
    query?: string,
    kind?: "all" | "text" | "image",
  ) => Promise<void>;
  onUpdateClipboardStatus: (patch: {
    paused?: boolean;
    ignoreSensitive?: boolean;
  }) => Promise<void>;
  onCopyClipboardEntry: (entry: ClipboardEntryDto) => Promise<void>;
  onInsertTextToChat: (text: string) => void;
  onSendClipboardImageToChat: (entryId: string) => Promise<void>;
  onToggleClipboardPin: (entryId: string, pinned: boolean) => Promise<void>;
  onDeleteClipboardEntry: (entryId: string) => Promise<void>;
  onClearClipboardHistory: (keepPinned: boolean) => Promise<void>;
  onSaveQuickPhrase: (payload: {
    phraseId?: string | null;
    category: string;
    title: string;
    content: string;
  }) => Promise<void>;
  onDeleteQuickPhrase: (phraseId: string) => Promise<void>;
  onSeedDefaultPhrases: () => Promise<void>;
  onUseQuickPhrase: (phrase: QuickPhraseDto) => void;
  onSendRaffleResult: (convId: string, text: string) => Promise<void>;
  onCreateGroupRaffle: (payload: CreateRaffleSubmitPayload) => Promise<void>;
  onOpenBroadcast: () => void;
  onOpenManualIp: () => void;
  onOpenNetworkDiagnostic: () => void;
  onOpenImageOcr: () => void;
  onStartScreenshot: (hideMain: boolean) => void;
  onPinLocalImage: () => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
  clockReport: ClockProbeResponseDto | null;
  clockDriftOffsetMs: number | null;
  clockProbing: boolean;
  clockCalibrating: boolean;
  clockManualReference: boolean;
  clockTrustedDeviceIds: string[];
  onRefreshClockProbe: () => Promise<void>;
  onToggleClockManualRef: (enabled: boolean) => Promise<void>;
  onToggleClockTrustDevice: (deviceId: string, trusted: boolean) => Promise<void>;
  onApplyClockOffset: (offsetMs: number, sourceLabel: string) => Promise<void>;
}

export function ToolsPane({
  isCompact,
  activeSection,
  onChangeSection,
  selfName,
  peers,
  groups,
  conversations,
  activeConvTitle,
  clipboardEntries,
  clipboardStatus,
  quickPhrases,
  transfers,
  liveProgress,
  shareRefreshSignal,
  networkStatus,
  onRefreshTransfers,
  onOpenTransferCenter,
  onRevealFile,
  onOpenFile,
  onRefreshClipboard,
  onUpdateClipboardStatus,
  onCopyClipboardEntry,
  onInsertTextToChat,
  onSendClipboardImageToChat,
  onToggleClipboardPin,
  onDeleteClipboardEntry,
  onClearClipboardHistory,
  onSaveQuickPhrase,
  onDeleteQuickPhrase,
  onSeedDefaultPhrases,
  onUseQuickPhrase,
  onSendRaffleResult,
  onCreateGroupRaffle,
  onOpenBroadcast,
  onOpenManualIp,
  onOpenNetworkDiagnostic,
  onOpenImageOcr,
  onStartScreenshot,
  onPinLocalImage,
  onNotify,
  clockReport,
  clockDriftOffsetMs,
  clockProbing,
  clockCalibrating,
  clockManualReference,
  clockTrustedDeviceIds,
  onRefreshClockProbe,
  onToggleClockManualRef,
  onToggleClockTrustDevice,
  onApplyClockOffset,
}: ToolsPaneProps) {
  const mainScrollRef = useRef<HTMLElement | null>(null);
  useEffect(() => {
    mainScrollRef.current?.scrollTo({ top: 0 });
  }, [activeSection]);

  const clockDriftLabel =
    clockDriftOffsetMs !== null
      ? formatClockDriftCompact(clockDriftOffsetMs)
      : null;

  const navItems: Array<{
    id: WorkbenchSection;
    label: string;
    icon: typeof LayoutGrid;
    badge?: number;
    amberBadge?: string | null;
  }> = [
    { id: "overview", label: "全部工具", icon: LayoutGrid },
    { id: "share", label: "文件共享柜", icon: HardDrive },
    {
      id: "clipboard",
      label: "剪贴板历史",
      icon: ClipboardList,
      badge: clipboardStatus.total_count,
    },
    {
      id: "phrases",
      label: "常用短语",
      icon: BookMarked,
      badge: quickPhrases.length,
    },
    { id: "raffle", label: "抓阄抽签", icon: Dices },
    { id: "webshare", label: "扫码互传", icon: QrCode },
    {
      id: "clock",
      label: "局域网校时",
      icon: Clock,
      amberBadge: clockDriftLabel,
    },
  ];

  const overviewContent = (
    <div className="mx-auto max-w-4xl space-y-6 pb-6">
      <div>
        <h2 className="text-base font-semibold text-[var(--lm-text-primary)]">
          全部工具
        </h2>
        <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
          日常高频本地办公工具与局域网协作入口
        </p>
      </div>

      {/* Ready-to-use Core Productivity Grid */}
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
        <ToolCard
          icon={Scissors}
          title="屏幕截图与滚动长截屏"
          desc="多屏窗口智能吸附、滚动长图无缝拼接、5 种矢量标注、一键复制与识别文字。"
          meta="全局热键 Ctrl+Alt+A"
          onClick={() => onStartScreenshot(false)}
        />
        <ToolCard
          icon={Scissors}
          title="隐藏主窗截图"
          desc="自动隐藏 Rete 主窗口并等待画面刷新后截取桌面，完成后自动恢复窗口。"
          meta="全局热键 Ctrl+Alt+Shift+A"
          onClick={() => onStartScreenshot(true)}
        />
        <ToolCard
          icon={Pin}
          title="桌面贴图"
          desc="将本地图片或截图置顶悬浮在屏幕任意位置，支持滚轮缩放、透明度与文字识别。"
          meta="无边框置顶 · 支持右键菜单"
          onClick={onPinLocalImage}
        />
        <ToolCard
          icon={ClipboardList}
          title="剪贴板历史"
          desc="自动保存最近 100 条本机文字与图片，支持中英文秒搜与一键回填。"
          meta={
            clipboardStatus.paused
              ? `已暂停 · ${clipboardStatus.total_count} 条`
              : `记录中 · ${clipboardStatus.total_count} 条`
          }
          onClick={() => onChangeSection("clipboard")}
        />
        <ToolCard
          icon={BookMarked}
          title="常用短语库"
          desc="按分类整理标准回复与常用路径，在聊天输入栏随时调出插入。"
          meta={`已保存 ${quickPhrases.length} 条`}
          onClick={() => onChangeSection("phrases")}
        />
        <ToolCard
          icon={Dices}
          title="抓阄抽签"
          desc="本地快速抽人、排顺序、平均分组，或发起群聊实时报名抽签与盲盒签筒。"
          meta="本地工具 + 群聊互动"
          onClick={() => onChangeSection("raffle")}
        />
        <ToolCard
          icon={HardDrive}
          title="文件共享柜"
          desc="免系统设置，将本地文件夹设为局域网只读共享，供同事按需搜索与高速下载。"
          meta="只读访问 · 支持口令与范围控制"
          onClick={() => onChangeSection("share")}
        />
        <ToolCard
          icon={QrCode}
          title="扫码互传"
          desc="开启临时局域网网页，手机扫码免装应用即可与电脑双向传文件与文字。"
          meta="按需启停 · 自动过期"
          onClick={() => onChangeSection("webshare")}
        />
        <ToolCard
          icon={ScanText}
          title="图片文字识别"
          desc="离线提取本地图片中的中英文内容，支持选区复制与一键复制全部。"
          meta="支持聊天图片右键识别"
          onClick={onOpenImageOcr}
        />
        <ToolCard
          icon={Megaphone}
          title="批量群发"
          desc="免建临时群，将同一条通知或文件分别私聊送达多位同事。"
          meta="支持文字与文件"
          onClick={onOpenBroadcast}
        />
        <ToolCard
          icon={Terminal}
          title="指定 IP 直连"
          desc="跨网段或未开启组播时，直接输入同事局域网 IP 发送消息或文件。"
          meta="端口 47682"
          onClick={onOpenManualIp}
        />
        <ToolCard
          icon={Activity}
          title="网络与端口诊断"
          desc="检查本机网卡、局域网发现端口与防火墙状态，快速定位连通问题。"
          meta={
            networkStatus.is_bridge
              ? `双网段桥接 · ${networkStatus.nics.length} 网卡`
              : `${networkStatus.nics.length} 个活动网卡`
          }
          onClick={onOpenNetworkDiagnostic}
        />
        <ToolCard
          icon={Clock}
          title="局域网校时"
          desc="只读监测本机与局域网设备时钟偏差，支持受控一键校准与设为 L1 基准源。"
          meta={
            clockDriftLabel
              ? `检测到显著偏差 ${clockDriftLabel}`
              : clockReport
                ? `本机 L${clockReport.local_authority.stratum} · ${clockReport.peers.length} 台在线`
                : "默认只读监测 · 按需授权校准"
          }
          amberBadge={clockDriftLabel}
          onClick={() => onChangeSection("clock")}
        />
      </div>
    </div>
  );

  const activeWorkspace =
    activeSection === "overview" ? (
      overviewContent
    ) : activeSection === "share" ? (
      <ShareCabinetPanel
        peers={peers}
        groups={groups}
        transfers={transfers}
        liveProgress={liveProgress}
        refreshSignal={shareRefreshSignal}
        onRefreshTransfers={onRefreshTransfers}
        onOpenTransferCenter={onOpenTransferCenter}
        onRevealFile={onRevealFile}
        onOpenFile={onOpenFile}
        onNotify={onNotify}
      />
    ) : activeSection === "clipboard" ? (
      <ClipboardHistoryPanel
        entries={clipboardEntries}
        status={clipboardStatus}
        activeConvTitle={activeConvTitle}
        onRefresh={onRefreshClipboard}
        onUpdateStatus={onUpdateClipboardStatus}
        onCopyEntry={onCopyClipboardEntry}
        onInsertTextToChat={onInsertTextToChat}
        onSendImageToChat={onSendClipboardImageToChat}
        onTogglePin={onToggleClipboardPin}
        onDeleteEntry={onDeleteClipboardEntry}
        onClearHistory={onClearClipboardHistory}
      />
    ) : activeSection === "phrases" ? (
      <QuickPhrasesPanel
        phrases={quickPhrases}
        activeConvTitle={activeConvTitle}
        onSavePhrase={onSaveQuickPhrase}
        onDeletePhrase={onDeleteQuickPhrase}
        onSeedDefaults={onSeedDefaultPhrases}
        onUsePhrase={onUseQuickPhrase}
        onNotify={onNotify}
      />
    ) : activeSection === "raffle" ? (
      <RaffleToolPanel
        selfName={selfName}
        peers={peers}
        groups={groups}
        conversations={conversations}
        onSendResultToConversation={onSendRaffleResult}
        onCreateGroupRaffle={onCreateGroupRaffle}
        onNotify={onNotify}
      />
    ) : activeSection === "webshare" ? (
      <WebSharePanel networkStatus={networkStatus} onNotify={onNotify} />
    ) : (
      <ClockSyncPanel
        report={clockReport}
        probing={clockProbing}
        calibrating={clockCalibrating}
        manualReference={clockManualReference}
        trustedDeviceIds={clockTrustedDeviceIds}
        onRefresh={onRefreshClockProbe}
        onToggleManualReference={onToggleClockManualRef}
        onToggleTrustDevice={onToggleClockTrustDevice}
        onApplyOffset={onApplyClockOffset}
      />
    );

  const activeNavLabel =
    navItems.find((item) => item.id === activeSection)?.label ?? "工作台";

  if (isCompact) {
    return (
      <div className="flex h-full min-w-0 flex-1 flex-col overflow-hidden bg-[var(--lm-canvas-subtle)]">
        <header className="shrink-0 border-b border-[var(--lm-divider)] bg-[var(--lm-sidebar-bg)]">
          <div className="flex h-12 items-center px-4">
            <h1 className="truncate text-sm font-semibold text-[var(--lm-text-primary)] select-none">
              工作台 · {activeNavLabel}
            </h1>
          </div>
          <div className="grid grid-cols-2 gap-1.5 px-3 pb-2.5">
            {navItems.map((item, idx) => {
              const Icon = item.icon;
              const active = activeSection === item.id;
              const isOddTail =
                navItems.length % 2 === 1 && idx === navItems.length - 1;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => onChangeSection(item.id)}
                  className={`inline-flex h-8 min-w-0 items-center justify-center gap-1.5 rounded-lg px-2 text-xs font-medium transition ${
                    isOddTail ? "col-span-2 " : ""
                  }${
                    active
                      ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                      : "bg-[var(--lm-surface)]/70 text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  }`}
                >
                  <Icon size={14} strokeWidth={1.75} className="shrink-0" />
                  <span className="truncate">{item.label}</span>
                  {item.amberBadge ? (
                    <span
                      className="shrink-0 rounded-full border border-amber-300/80 bg-amber-50 px-1.5 text-[10px] font-medium text-amber-700 tabular-nums dark:border-amber-500/35 dark:bg-amber-500/15 dark:text-amber-300"
                      title={`检测到可信源时钟偏差 ${item.amberBadge}`}
                    >
                      {item.amberBadge}
                    </span>
                  ) : item.badge !== undefined && item.badge > 0 ? (
                    <span className="shrink-0 rounded-full bg-[var(--lm-surface-elevated)] px-1.5 text-[10px] tabular-nums">
                      {item.badge}
                    </span>
                  ) : null}
                </button>
              );
            })}
          </div>
        </header>

        <main
          ref={mainScrollRef}
          className="min-w-0 flex-1 overflow-y-auto p-4"
        >
          {activeWorkspace}
        </main>
      </div>
    );
  }

  return (
    <div className="flex h-full min-w-0 flex-1 overflow-hidden">
      <aside className="flex h-full w-56 shrink-0 flex-col border-r border-[var(--lm-divider)] bg-[var(--lm-sidebar-bg)]">
        <div className="flex h-12 shrink-0 items-center border-b border-[var(--lm-divider)] px-4">
          <h1 className="text-sm font-semibold text-[var(--lm-text-primary)] select-none">
            工作台
          </h1>
        </div>

        <nav className="flex-1 space-y-1 p-2.5" aria-label="工作台导航">
          {navItems.map((item) => {
            const Icon = item.icon;
            const active = activeSection === item.id;
            return (
              <button
                key={item.id}
                type="button"
                onClick={() => onChangeSection(item.id)}
                className={`flex h-9 w-full items-center justify-between gap-2 rounded-lg px-3 text-left text-[13px] transition ${
                  active
                    ? "bg-[var(--lm-brand-soft)] font-medium text-[var(--lm-brand-text)]"
                    : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                }`}
              >
                <span className="flex min-w-0 items-center gap-2.5">
                  <Icon size={16} strokeWidth={1.75} className="shrink-0" />
                  <span className="truncate">{item.label}</span>
                </span>
                {item.amberBadge ? (
                  <span
                    className="shrink-0 rounded-full border border-amber-300/80 bg-amber-50 px-1.5 py-0.5 text-[10px] leading-none font-medium text-amber-700 tabular-nums dark:border-amber-500/35 dark:bg-amber-500/15 dark:text-amber-300"
                    title={`检测到可信源时钟偏差 ${item.amberBadge}`}
                  >
                    {item.amberBadge}
                  </span>
                ) : item.badge !== undefined && item.badge > 0 ? (
                  <span
                    className={`shrink-0 rounded-full px-1.5 py-0.5 text-[10.5px] leading-none tabular-nums ${
                      active
                        ? "bg-[var(--lm-brand)]/15 text-[var(--lm-brand-text)]"
                        : "bg-[var(--lm-surface)] text-[var(--lm-text-muted)]"
                    }`}
                  >
                    {item.badge}
                  </span>
                ) : null}
              </button>
            );
          })}
        </nav>
      </aside>

      <div className="flex min-w-0 flex-1 flex-col overflow-hidden bg-[var(--lm-canvas-subtle)]">
        <header className="flex h-12 shrink-0 items-center border-b border-[var(--lm-divider)] bg-[var(--lm-sidebar-bg)] px-6">
          <span className="truncate text-sm font-semibold text-[var(--lm-text-primary)] select-none">
            {activeNavLabel}
          </span>
        </header>

        <main
          ref={mainScrollRef}
          className="min-w-0 flex-1 overflow-y-auto p-6 lg:p-8"
        >
          {activeWorkspace}
        </main>
      </div>
    </div>
  );
}

function ToolCard({
  icon: Icon,
  title,
  desc,
  meta,
  amberBadge,
  onClick,
}: {
  icon: typeof LayoutGrid;
  title: string;
  desc: string;
  meta: string;
  amberBadge?: string | null;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      className="group flex min-w-0 flex-col justify-between gap-3 rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-4 text-left transition hover:border-[var(--lm-brand)]/45 hover:shadow-xs"
    >
      <div className="min-w-0">
        <div className="flex items-center justify-between gap-2">
          <span className="inline-flex h-9 w-9 items-center justify-center rounded-lg bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)] transition group-hover:bg-[var(--lm-brand)] group-hover:text-[var(--lm-brand-fg)]">
            <Icon size={18} strokeWidth={1.75} />
          </span>
          <div className="flex items-center gap-1.5">
            {amberBadge ? (
              <span className="inline-flex items-center rounded-full border border-amber-300/80 bg-amber-50 px-2 py-0.5 text-[10.5px] font-medium text-amber-700 tabular-nums dark:border-amber-500/35 dark:bg-amber-500/15 dark:text-amber-300">
                偏差 {amberBadge}
              </span>
            ) : null}
            <ArrowRight
              size={14}
              strokeWidth={1.75}
              className="text-[var(--lm-text-muted)] transition group-hover:translate-x-0.5 group-hover:text-[var(--lm-brand-text)]"
            />
          </div>
        </div>
        <h3 className="mt-3 text-[13.5px] font-semibold text-[var(--lm-text-primary)]">
          {title}
        </h3>
        <p className="mt-1 text-xs leading-relaxed text-[var(--lm-text-muted)]">
          {desc}
        </p>
      </div>

      <div className="border-t border-[var(--lm-border-subtle)] pt-2.5 text-[11px] font-medium text-[var(--lm-text-secondary)]">
        {meta}
      </div>
    </button>
  );
}
