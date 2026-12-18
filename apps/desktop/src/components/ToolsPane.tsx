import { Pin, QrCode, ScanText, Scissors } from "lucide-react";
import type { NetworkStatusDto } from "../types/limes";
import { NetworkCapsule } from "./NetworkCapsule";

interface ToolsPaneProps {
  isCompact: boolean;
  networkStatus: NetworkStatusDto;
  onToggleRelay: (enabled: boolean) => Promise<void>;
  onRefreshDiscovery: () => Promise<void>;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

const OFFICE_TOOLS = [
  {
    icon: Scissors,
    title: "屏幕截图与长截屏",
    desc: "支持窗口智能吸附、矢量标注、马赛克与滚动长截屏拼接，一键复制或发给同事。",
    shortcut: "Ctrl+Alt+A",
  },
  {
    icon: Pin,
    title: "桌面贴图",
    desc: "将图纸局部或参考信息置顶悬浮于桌面，支持滚轮缩放与透明度调节。",
  },
  {
    icon: ScanText,
    title: "离线文字识别 (OCR)",
    desc: "纯本地识别截图与图片中的中英文及表格文字，断网可用，识别后自动释放内存。",
  },
  {
    icon: QrCode,
    title: "手机扫码临时互传",
    desc: "开启一次性局域网网页，无需安装客户端，手机扫码即可与电脑高速互传文件。",
  },
];

export function ToolsPane({
  isCompact,
  networkStatus,
  onToggleRelay,
  onRefreshDiscovery,
  onNotify,
}: ToolsPaneProps) {
  const listContent = (
    <div className="mx-auto max-w-2xl space-y-5">
      <div>
        <h2 className="text-base font-semibold text-[var(--lm-text-primary)]">
          效率工具
        </h2>
        <p className="mt-1 text-xs text-[var(--lm-text-muted)]">
          纯离线本地运行，专为日常办公与局域网协作设计。
        </p>
      </div>

      <div className="divide-y divide-[var(--lm-border-subtle)] rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)]">
        {OFFICE_TOOLS.map((item) => {
          const Icon = item.icon;
          return (
            <div
              key={item.title}
              className="flex flex-wrap items-start justify-between gap-3 px-4 py-4 sm:flex-nowrap sm:px-5"
            >
              <div className="flex min-w-0 items-start gap-3">
                <span className="mt-0.5 inline-flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-[var(--lm-brand-soft)] text-[var(--lm-brand)]">
                  <Icon size={18} strokeWidth={1.75} />
                </span>
                <div className="min-w-0">
                  <div className="flex flex-wrap items-center gap-2">
                    <h3 className="text-[13.5px] font-medium text-[var(--lm-text-primary)]">
                      {item.title}
                    </h3>
                    {item.shortcut ? (
                      <kbd className="rounded bg-[var(--lm-surface)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--lm-text-muted)]">
                        {item.shortcut}
                      </kbd>
                    ) : null}
                  </div>
                  <p className="mt-1 text-xs leading-relaxed text-[var(--lm-text-muted)]">
                    {item.desc}
                  </p>
                </div>
              </div>
              <button
                type="button"
                onClick={() => onNotify(`「${item.title}」即将上线`)}
                className="inline-flex h-7 shrink-0 items-center rounded-md bg-[var(--lm-surface)] px-2.5 text-[11px] font-medium text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              >
                即将上线
              </button>
            </div>
          );
        })}
      </div>
    </div>
  );

  if (isCompact) {
    return (
      <div className="flex h-full min-w-0 flex-1 flex-col overflow-hidden bg-[var(--lm-canvas-subtle)]">
        <header className="flex h-13 shrink-0 items-center border-b border-[var(--lm-border)] bg-[var(--lm-sidebar-bg)] px-4">
          <h1 className="text-sm font-semibold text-[var(--lm-text-primary)]">
            工作台
          </h1>
        </header>
        <main className="flex-1 overflow-y-auto p-4">{listContent}</main>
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
      <aside className="flex h-full w-60 shrink-0 flex-col border-r border-[var(--lm-border)] bg-[var(--lm-sidebar-bg)]">
        <div className="flex h-13 shrink-0 items-center border-b border-[var(--lm-border-subtle)] px-5">
          <h1 className="text-sm font-semibold text-[var(--lm-text-primary)]">
            工作台
          </h1>
        </div>
        <div className="flex-1 p-4 text-xs leading-relaxed text-[var(--lm-text-muted)]">
          集成离线文字识别、屏幕截图、桌面贴图与手机扫码互传，全程无需联网。
        </div>
        <NetworkCapsule
          status={networkStatus}
          onToggleRelay={onToggleRelay}
          onRefreshDiscovery={onRefreshDiscovery}
        />
      </aside>

      <main className="min-w-0 flex-1 overflow-y-auto bg-[var(--lm-canvas-subtle)] p-8">
        {listContent}
      </main>
    </div>
  );
}
