import { useState } from "react";
import {
  Activity,
  ArrowRight,
  BookMarked,
  ChevronDown,
  ChevronRight,
  ClipboardList,
  Dices,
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
  ConversationDto,
  GroupDto,
  NetworkStatusDto,
  PeerDto,
  QuickPhraseDto,
} from "../types/limes";
import { NetworkCapsule } from "./NetworkCapsule";
import type { CreateRaffleSubmitPayload } from "./CollabCards";
import { ClipboardHistoryPanel } from "./workbench/ClipboardHistoryPanel";
import { QuickPhrasesPanel } from "./workbench/QuickPhrasesPanel";
import { RaffleToolPanel } from "./workbench/RaffleToolPanel";
import { WebSharePanel } from "./workbench/WebSharePanel";

export type WorkbenchSection =
  | "overview"
  | "clipboard"
  | "phrases"
  | "raffle"
  | "webshare";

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
  networkStatus: NetworkStatusDto;
  onToggleRelay: (enabled: boolean) => Promise<void>;
  onRefreshDiscovery: () => Promise<void>;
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
}

const UPCOMING_TOOLS = [
  {
    icon: Scissors,
    title: "滚动长截屏（Session 7C）",
    desc: "支持自动/手动滚轮采集、固定顶栏智能剔除与无缝 NCC 长图拼接",
    shortcut: "即将上线",
  },
];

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
  networkStatus,
  onToggleRelay,
  onRefreshDiscovery,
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
}: ToolsPaneProps) {
  const [upcomingOpen, setUpcomingOpen] = useState(false);

  const navItems: Array<{
    id: WorkbenchSection;
    label: string;
    icon: typeof LayoutGrid;
    badge?: number;
  }> = [
    { id: "overview", label: "全部工具", icon: LayoutGrid },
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
    { id: "webshare", label: "扫码传文件", icon: QrCode },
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
          title="屏幕截图"
          desc="多屏窗口智能吸附、像素放大镜、5 种矢量标注、一键复制与识别文字。"
          meta="全局热键 Ctrl+Alt+A"
          onClick={() => onStartScreenshot(false)}
        />
        <ToolCard
          icon={Scissors}
          title="隐藏主窗截图"
          desc="自动隐藏 Limes 主窗口并等待画面刷新后截取桌面，完成后自动恢复窗口。"
          meta="全局热键 Ctrl+Alt+Shift+A"
          onClick={() => onStartScreenshot(true)}
        />
        <ToolCard
          icon={Pin}
          title="桌面贴图"
          desc="将本地图片或截图置顶悬浮在屏幕任意位置，支持滚轮缩放、透明度与 OCR。"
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
          icon={QrCode}
          title="扫码传文件"
          desc="开启临时局域网网页，手机扫码免装应用即可与电脑双向传文件。"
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
      </div>

      {/* Quiet Collapsible Upcoming Tools Section */}
      <div className="rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)]/80">
        <button
          type="button"
          onClick={() => setUpcomingOpen((v) => !v)}
          className="flex w-full items-center justify-between px-4 py-3 text-left transition hover:bg-[var(--lm-hover)]/50"
        >
          <div className="flex items-center gap-2">
            {upcomingOpen ? (
              <ChevronDown
                size={15}
                strokeWidth={1.75}
                className="text-[var(--lm-text-muted)]"
              />
            ) : (
              <ChevronRight
                size={15}
                strokeWidth={1.75}
                className="text-[var(--lm-text-muted)]"
              />
            )}
            <span className="text-xs font-medium text-[var(--lm-text-secondary)]">
              更多计划中工具
            </span>
            <span className="rounded-full bg-[var(--lm-surface)] px-2 py-0.5 text-[10.5px] text-[var(--lm-text-muted)] tabular-nums">
              {UPCOMING_TOOLS.length}
            </span>
          </div>
          <span className="text-[11px] text-[var(--lm-text-muted)]">
            {upcomingOpen ? "收起" : "展开查看"}
          </span>
        </button>

        {upcomingOpen ? (
          <div className="grid grid-cols-1 gap-2 border-t border-[var(--lm-border-subtle)] p-3 sm:grid-cols-2">
            {UPCOMING_TOOLS.map((item) => {
              const Icon = item.icon;
              return (
                <div
                  key={item.title}
                  className="flex items-start gap-2.5 rounded-lg bg-[var(--lm-surface)]/70 px-3 py-2.5"
                >
                  <span className="mt-0.5 inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-md bg-[var(--lm-surface-elevated)] text-[var(--lm-text-muted)]">
                    <Icon size={15} strokeWidth={1.75} />
                  </span>
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-1.5">
                      <span className="truncate text-xs font-medium text-[var(--lm-text-secondary)]">
                        {item.title}
                      </span>
                      {item.shortcut ? (
                        <kbd className="rounded bg-[var(--lm-surface-elevated)] px-1 py-0.5 font-mono text-[9.5px] text-[var(--lm-text-muted)]">
                          {item.shortcut}
                        </kbd>
                      ) : null}
                    </div>
                    <p className="mt-0.5 text-[11px] text-[var(--lm-text-muted)]">
                      {item.desc}
                    </p>
                  </div>
                </div>
              );
            })}
          </div>
        ) : null}
      </div>
    </div>
  );

  const activeWorkspace =
    activeSection === "overview" ? (
      overviewContent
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
    ) : (
      <WebSharePanel networkStatus={networkStatus} onNotify={onNotify} />
    );

  if (isCompact) {
    return (
      <div className="flex h-full min-w-0 flex-1 flex-col overflow-hidden bg-[var(--lm-canvas-subtle)]">
        <header className="shrink-0 border-b border-[var(--lm-border)] bg-[var(--lm-sidebar-bg)] px-3 py-2">
          <div className="grid grid-cols-2 gap-1.5">
            {navItems.map((item) => {
              const Icon = item.icon;
              const active = activeSection === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => onChangeSection(item.id)}
                  className={`inline-flex h-8 min-w-0 items-center justify-center gap-1.5 rounded-lg px-2 text-xs font-medium transition ${
                    item.id === "overview" ? "col-span-2" : ""
                  } ${
                    active
                      ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand)]"
                      : "bg-[var(--lm-surface)]/70 text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  }`}
                >
                  <Icon size={14} strokeWidth={1.75} className="shrink-0" />
                  <span className="truncate">{item.label}</span>
                  {item.badge !== undefined && item.badge > 0 ? (
                    <span className="shrink-0 rounded-full bg-[var(--lm-surface-elevated)] px-1.5 text-[10px] tabular-nums">
                      {item.badge}
                    </span>
                  ) : null}
                </button>
              );
            })}
          </div>
        </header>

        <main className="min-w-0 flex-1 overflow-y-auto p-4">
          {activeWorkspace}
        </main>

        <NetworkCapsule
          status={networkStatus}
          onToggleRelay={onToggleRelay}
          onRefreshDiscovery={onRefreshDiscovery}
        />
      </div>
    );
  }

  return (
    <div className="flex h-full min-w-0 flex-1 overflow-hidden">
      <aside className="flex h-full w-56 shrink-0 flex-col border-r border-[var(--lm-border)] bg-[var(--lm-sidebar-bg)]">
        <div className="flex h-13 shrink-0 items-center border-b border-[var(--lm-border-subtle)] px-4">
          <h1 className="text-sm font-semibold text-[var(--lm-text-primary)]">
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
                    ? "bg-[var(--lm-brand-soft)] font-medium text-[var(--lm-brand)]"
                    : "text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                }`}
              >
                <span className="flex min-w-0 items-center gap-2.5">
                  <Icon size={16} strokeWidth={1.75} className="shrink-0" />
                  <span className="truncate">{item.label}</span>
                </span>
                {item.badge !== undefined && item.badge > 0 ? (
                  <span
                    className={`shrink-0 rounded-full px-1.5 py-0.5 text-[10.5px] leading-none tabular-nums ${
                      active
                        ? "bg-[var(--lm-brand)]/15 text-[var(--lm-brand)]"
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

        <NetworkCapsule
          status={networkStatus}
          onToggleRelay={onToggleRelay}
          onRefreshDiscovery={onRefreshDiscovery}
        />
      </aside>

      <main className="min-w-0 flex-1 overflow-y-auto bg-[var(--lm-canvas-subtle)] p-6 lg:p-8">
        {activeWorkspace}
      </main>
    </div>
  );
}

function ToolCard({
  icon: Icon,
  title,
  desc,
  meta,
  onClick,
}: {
  icon: typeof LayoutGrid;
  title: string;
  desc: string;
  meta: string;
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
          <span className="inline-flex h-9 w-9 items-center justify-center rounded-lg bg-[var(--lm-brand-soft)] text-[var(--lm-brand)] transition group-hover:bg-[var(--lm-brand)] group-hover:text-white">
            <Icon size={18} strokeWidth={1.75} />
          </span>
          <ArrowRight
            size={14}
            strokeWidth={1.75}
            className="text-[var(--lm-text-muted)] transition group-hover:translate-x-0.5 group-hover:text-[var(--lm-brand)]"
          />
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
