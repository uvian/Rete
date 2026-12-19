import { useEffect, useMemo, useRef, useState } from "react";
import {
  Check,
  Copy,
  Dices,
  History,
  ListFilter,
  Send,
  Shuffle,
  Trash2,
  UserPlus,
  Users,
} from "lucide-react";
import { peerLabel } from "../../lib/format";
import {
  drawItems,
  fisherYatesShuffle,
  formatRaffleSummary,
  formatRaffleTimestamp,
  loadRaffleHistory,
  partitionIntoGroups,
  saveRaffleHistory,
  type RaffleHistoryItem,
  type RaffleMode,
} from "../../lib/raffle";
import type {
  ConversationDto,
  GroupDto,
  PeerDto,
} from "../../types/limes";
import {
  CreateRaffleModal,
  type CreateRaffleSubmitPayload,
} from "../CollabCards";
import { copyTextSafely } from "./ClipboardHistoryPanel";
import { AnchoredPopover } from "../ui/AnchoredPopover";

interface RaffleToolPanelProps {
  selfName: string;
  peers: PeerDto[];
  groups: GroupDto[];
  conversations: ConversationDto[];
  onSendResultToConversation: (convId: string, text: string) => Promise<void>;
  onCreateGroupRaffle: (payload: CreateRaffleSubmitPayload) => Promise<void>;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

export function RaffleToolPanel({
  selfName,
  peers,
  groups,
  conversations,
  onSendResultToConversation,
  onCreateGroupRaffle,
  onNotify,
}: RaffleToolPanelProps) {
  const [rawText, setRawText] = useState("");
  const [mode, setMode] = useState<RaffleMode>("draw");
  const [drawCountDraft, setDrawCountDraft] = useState("1");
  const [withReplacement, setWithReplacement] = useState(false);
  const [groupCountDraft, setGroupCountDraft] = useState("2");
  const [currentResult, setCurrentResult] = useState<RaffleHistoryItem | null>(
    null,
  );
  const [history, setHistory] = useState<RaffleHistoryItem[]>(loadRaffleHistory);
  const [groupMenuOpen, setGroupMenuOpen] = useState(false);
  const groupMenuBtnRef = useRef<HTMLButtonElement>(null);
  const [forwardConvId, setForwardConvId] = useState<string>(
    conversations[0]?.conv_id ?? "self",
  );
  const [sendingForward, setSendingForward] = useState(false);
  const [justRolled, setJustRolled] = useState(false);
  const [groupRaffleModalOpen, setGroupRaffleModalOpen] = useState(false);

  useEffect(() => {
    if (groups.length === 0 && groupMenuOpen) {
      setGroupMenuOpen(false);
    }
  }, [groups.length, groupMenuOpen]);

  useEffect(() => {
    if (
      conversations.length > 0 &&
      !conversations.some((c) => c.conv_id === forwardConvId)
    ) {
      setForwardConvId(conversations[0].conv_id);
    }
  }, [conversations, forwardConvId]);

  const candidates = useMemo(
    () =>
      rawText
        .split(/\r?\n/)
        .map((s) => s.trim())
        .filter(Boolean),
    [rawText],
  );

  const handleImportOnlinePeers = () => {
    const names = [
      selfName,
      ...peers
        .filter((p) => !p.is_self && !p.is_blocked && p.is_online)
        .map((p) => peerLabel(p)),
    ].filter(Boolean);
    const unique = Array.from(new Set(names));
    setRawText(unique.join("\n"));
    onNotify(`已导入 ${unique.length} 位在线同事`);
  };

  const handleImportGroup = (group: GroupDto) => {
    const names = group.members.map((m) => m.display_name).filter(Boolean);
    setRawText(names.join("\n"));
    setGroupMenuOpen(false);
    onNotify(`已导入群「${group.name}」的 ${names.length} 名成员`);
  };

  const handleDeduplicate = () => {
    const unique = Array.from(new Set(candidates));
    const removed = candidates.length - unique.length;
    setRawText(unique.join("\n"));
    onNotify(removed > 0 ? `已去除 ${removed} 条重复项` : "名单中无重复项");
  };

  const handleRun = () => {
    if (candidates.length === 0) {
      onNotify("请先输入或导入候选名单", "error");
      return;
    }
    if (mode === "group" && candidates.length < 2) {
      onNotify("平均分组至少需要 2 个候选项", "error");
      return;
    }

    const now = Date.now();
    let item: RaffleHistoryItem;
    if (mode === "draw") {
      const rawDraw = Number(drawCountDraft);
      const parsedDraw =
        Number.isFinite(rawDraw) && rawDraw >= 1 ? Math.floor(rawDraw) : 1;
      const maxDraw = withReplacement ? 100 : candidates.length;
      const safeCount = Math.max(1, Math.min(parsedDraw, maxDraw));
      if (safeCount !== parsedDraw || String(safeCount) !== drawCountDraft) {
        setDrawCountDraft(String(safeCount));
        if (parsedDraw > maxDraw) {
          onNotify(`已自动调整抽取数量为 ${safeCount}（不超过上限）`);
        }
      }
      const winners = drawItems(candidates, safeCount, withReplacement);
      item = {
        id: `raffle-${now}`,
        mode: "draw",
        createdAt: now,
        candidateCount: candidates.length,
        candidates,
        resultItems: winners,
        withReplacement,
        drawCount: safeCount,
      };
    } else if (mode === "order") {
      const ordered = fisherYatesShuffle(candidates);
      item = {
        id: `raffle-${now}`,
        mode: "order",
        createdAt: now,
        candidateCount: candidates.length,
        candidates,
        resultItems: ordered,
      };
    } else {
      const rawGroup = Number(groupCountDraft);
      const parsedGroup =
        Number.isFinite(rawGroup) && rawGroup >= 2 ? Math.floor(rawGroup) : 2;
      const safeGroups = Math.max(2, Math.min(parsedGroup, candidates.length));
      if (safeGroups !== parsedGroup || String(safeGroups) !== groupCountDraft) {
        setGroupCountDraft(String(safeGroups));
        if (parsedGroup > candidates.length) {
          onNotify(`已自动调整分组数量为 ${safeGroups} 组（不超过候选数）`);
        }
      }
      const teams = partitionIntoGroups(candidates, safeGroups);
      item = {
        id: `raffle-${now}`,
        mode: "group",
        createdAt: now,
        candidateCount: candidates.length,
        candidates,
        resultItems: teams.flat(),
        groups: teams,
        groupCount: teams.length,
      };
    }

    setCurrentResult(item);
    setJustRolled(true);
    window.setTimeout(() => setJustRolled(false), 380);
    setHistory((prev) => {
      const next = [item, ...prev].slice(0, 20);
      saveRaffleHistory(next);
      return next;
    });
  };

  const handleCopyItem = async (item: RaffleHistoryItem) => {
    try {
      await copyTextSafely(formatRaffleSummary(item));
      onNotify("已复制抽签结果");
    } catch (err) {
      onNotify(`复制失败：${String(err)}`, "error");
    }
  };

  const handleForwardItem = async (item: RaffleHistoryItem) => {
    if (!forwardConvId || sendingForward) return;
    setSendingForward(true);
    try {
      await onSendResultToConversation(
        forwardConvId,
        formatRaffleSummary(item),
      );
      const targetTitle =
        conversations.find((c) => c.conv_id === forwardConvId)?.title ?? "会话";
      onNotify(`已将结果发送到「${targetTitle}」`);
    } catch (err) {
      onNotify(`发送失败：${String(err)}`, "error");
    } finally {
      setSendingForward(false);
    }
  };

  return (
    <div className="mx-auto flex max-w-5xl flex-col gap-4 pb-6">
      {/* Title & Group Live Raffle Entry */}
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <h2 className="text-base font-semibold text-[var(--lm-text-primary)]">
            抓阄 / 随机抽签
          </h2>
          <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
            支持本地快速抓阄（值班、排序、分组），也可在群聊中发起实时互动抽签与盲盒签筒
          </p>
        </div>
        <button
          type="button"
          onClick={() => {
            if (groups.length === 0) {
              onNotify("暂无可用群聊，请先创建群聊后再发起群互动抓阄", "error");
              return;
            }
            setGroupRaffleModalOpen(true);
          }}
          className="inline-flex h-8 shrink-0 items-center gap-1.5 rounded-lg border border-[var(--lm-brand)]/40 bg-[var(--lm-brand-soft)] px-3 text-xs font-medium text-[var(--lm-brand-text)] transition hover:bg-[var(--lm-brand)] hover:text-[var(--lm-brand-fg)]"
        >
          <Users size={14} strokeWidth={1.75} />
          发起群互动抓阄
        </button>
      </div>

      {/* Main Two-Column Grid */}
      <div className="grid grid-cols-1 gap-4 lg:grid-cols-12">
        {/* Left: Candidates & Mode Settings */}
        <div className="flex flex-col gap-3 rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-4 lg:col-span-6">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="text-xs font-semibold text-[var(--lm-text-primary)]">
              候选名单（共 {candidates.length} 项）
            </span>
            <div className="flex flex-wrap items-center gap-1.5">
              <button
                ref={groupMenuBtnRef}
                type="button"
                disabled={groups.length === 0}
                onClick={() => setGroupMenuOpen((v) => !v)}
                className="inline-flex h-7 items-center gap-1 rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-2 text-[11px] font-medium text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] disabled:opacity-40"
              >
                <Users size={12} strokeWidth={1.75} />
                导入群成员
              </button>
              <AnchoredPopover
                open={groupMenuOpen && groups.length > 0}
                anchorRef={groupMenuBtnRef}
                onClose={() => setGroupMenuOpen(false)}
                align="end"
                side="bottom"
                className="max-h-48 w-48 overflow-y-auto rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-1 shadow-lg"
              >
                {groups.map((g) => (
                  <button
                    key={g.group_id}
                    type="button"
                    onClick={() => handleImportGroup(g)}
                    className="flex w-full items-center justify-between gap-2 rounded-md px-2.5 py-1.5 text-left text-xs text-[var(--lm-text-primary)] hover:bg-[var(--lm-hover)]"
                  >
                    <span className="truncate">{g.name}</span>
                    <span className="shrink-0 text-[10.5px] text-[var(--lm-text-muted)] tabular-nums">
                      {g.members.length}人
                    </span>
                  </button>
                ))}
              </AnchoredPopover>

              <button
                type="button"
                onClick={handleImportOnlinePeers}
                className="inline-flex h-7 items-center gap-1 rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-2 text-[11px] font-medium text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              >
                <UserPlus size={12} strokeWidth={1.75} />
                在线同事
              </button>

              {candidates.length > 1 ? (
                <button
                  type="button"
                  onClick={handleDeduplicate}
                  className="inline-flex h-7 items-center gap-1 rounded-md px-2 text-[11px] text-[var(--lm-text-muted)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                >
                  <ListFilter size={12} strokeWidth={1.75} />
                  去重
                </button>
              ) : null}

              {rawText ? (
                <button
                  type="button"
                  onClick={() => setRawText("")}
                  className="inline-flex h-7 items-center rounded-md px-2 text-[11px] text-[var(--lm-text-muted)] hover:bg-[var(--lm-hover)] hover:text-[#D83931]"
                >
                  清空
                </button>
              ) : null}
            </div>
          </div>

          <textarea
            value={rawText}
            onChange={(e) => setRawText(e.target.value)}
            rows={7}
            placeholder={"每行输入一个候选人或选项，支持直接粘贴多行名单，例如：\n张建国\n陈思雨\n李明\n王芳"}
            className="w-full resize-none rounded-lg border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] p-3 text-xs leading-relaxed text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:border-[var(--lm-brand)] focus:outline-none"
          />

          {/* Mode Tabs */}
          <div className="grid grid-cols-3 gap-1 rounded-lg bg-[var(--lm-surface)] p-1">
            {(
              [
                { id: "draw", label: "随机抽取" },
                { id: "order", label: "随机排序" },
                { id: "group", label: "平均分组" },
              ] as const
            ).map((tab) => (
              <button
                key={tab.id}
                type="button"
                onClick={() => setMode(tab.id)}
                className={`h-8 rounded-md text-xs font-medium transition ${
                  mode === tab.id
                    ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-text-primary)] shadow-2xs"
                    : "text-[var(--lm-text-secondary)] hover:text-[var(--lm-text-primary)]"
                }`}
              >
                {tab.label}
              </button>
            ))}
          </div>

          {/* Mode Options */}
          {mode === "draw" ? (
            <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg bg-[var(--lm-surface)]/70 px-3 py-2.5">
              <label className="flex items-center gap-2 text-xs text-[var(--lm-text-primary)]">
                <span>抽取数量</span>
                <input
                  type="number"
                  min={1}
                  max={withReplacement ? 100 : Math.max(1, candidates.length)}
                  value={drawCountDraft}
                  onChange={(e) => setDrawCountDraft(e.target.value)}
                  className="h-7 w-16 rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-2 text-center text-xs tabular-nums text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
                />
                <span className="text-[var(--lm-text-muted)]">人 / 项</span>
              </label>

              <label className="flex cursor-pointer items-center gap-1.5 text-xs text-[var(--lm-text-secondary)]">
                <input
                  type="checkbox"
                  checked={withReplacement}
                  onChange={(e) => setWithReplacement(e.target.checked)}
                  className="h-3.5 w-3.5 rounded accent-[var(--lm-brand)]"
                />
                允许重复抽中（放回）
              </label>
            </div>
          ) : mode === "group" ? (
            <div className="flex items-center justify-between gap-3 rounded-lg bg-[var(--lm-surface)]/70 px-3 py-2.5">
              <label className="flex items-center gap-2 text-xs text-[var(--lm-text-primary)]">
                <span>分为</span>
                <input
                  type="number"
                  min={2}
                  max={Math.max(2, candidates.length)}
                  value={groupCountDraft}
                  onChange={(e) => setGroupCountDraft(e.target.value)}
                  className="h-7 w-16 rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-2 text-center text-xs tabular-nums text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
                />
                <span className="text-[var(--lm-text-muted)]">个小组</span>
              </label>
              <span className="text-[11px] text-[var(--lm-text-muted)]">
                各组人数差不超过 1 人
              </span>
            </div>
          ) : (
            <div className="rounded-lg bg-[var(--lm-surface)]/70 px-3 py-2.5 text-xs text-[var(--lm-text-secondary)]">
              将全部 {candidates.length} 个候选项等概率随机打乱，生成汇报或值班顺位。
            </div>
          )}

          {/* Primary Action Button */}
          <button
            type="button"
            disabled={candidates.length === 0}
            onClick={handleRun}
            className="inline-flex h-9 w-full items-center justify-center gap-2 rounded-lg bg-[var(--lm-brand)] text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-40"
          >
            {mode === "order" ? (
              <Shuffle size={14} strokeWidth={1.75} />
            ) : (
              <Dices size={14} strokeWidth={1.75} />
            )}
            {mode === "draw"
              ? "开始抽签"
              : mode === "order"
                ? "生成随机顺序"
                : "开始随机分组"}
          </button>
        </div>

        {/* Right: Current Result & Share */}
        <div className="flex flex-col gap-3 rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-4 lg:col-span-6">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs font-semibold text-[var(--lm-text-primary)]">
              抽签结果
            </span>
            {currentResult ? (
              <span className="text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                {formatRaffleTimestamp(currentResult.createdAt)}
              </span>
            ) : null}
          </div>

          {!currentResult ? (
            <div className="flex flex-1 flex-col items-center justify-center rounded-lg border border-dashed border-[var(--lm-border)] bg-[var(--lm-canvas-subtle)]/50 p-6 text-center">
              <span className="mb-2.5 inline-flex h-10 w-10 items-center justify-center rounded-xl bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]">
                <Dices size={18} strokeWidth={1.75} />
              </span>
              <p className="text-xs font-medium text-[var(--lm-text-primary)]">
                等待开始抽签
              </p>
              <p className="mt-1 text-[11px] text-[var(--lm-text-muted)]">
                在左侧填入名单并选择模式后点击开始
              </p>
            </div>
          ) : (
            <div
              className={`flex flex-1 flex-col justify-between gap-3 transition-opacity duration-200 ${
                justRolled ? "opacity-70" : "opacity-100"
              }`}
            >
              <div className="max-h-64 space-y-2 overflow-y-auto rounded-lg bg-[var(--lm-canvas-subtle)] p-3">
                {currentResult.mode === "group" && currentResult.groups ? (
                  <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                    {currentResult.groups.map((team, idx) => (
                      <div
                        key={idx}
                        className="rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-2.5"
                      >
                        <div className="mb-1.5 flex items-center justify-between text-[11.5px] font-semibold text-[var(--lm-brand-text)]">
                          <span>第 {idx + 1} 组</span>
                          <span className="text-[10.5px] font-normal text-[var(--lm-text-muted)] tabular-nums">
                            {team.length} 项
                          </span>
                        </div>
                        <div className="flex flex-wrap gap-1">
                          {team.map((member, mIdx) => (
                            <span
                              key={`${idx}-${mIdx}`}
                              className="max-w-full rounded bg-[var(--lm-surface)] px-2 py-0.5 text-xs [overflow-wrap:anywhere] text-[var(--lm-text-primary)]"
                            >
                              {member}
                            </span>
                          ))}
                        </div>
                      </div>
                    ))}
                  </div>
                ) : (
                  <div className="space-y-1.5">
                    {currentResult.resultItems.map((entry, idx) => (
                      <div
                        key={`${idx}-${entry}`}
                        className="flex items-center gap-2.5 rounded-lg border border-[var(--lm-border-subtle)] bg-[var(--lm-surface-elevated)] px-3 py-2"
                      >
                        <span className="inline-flex h-5 w-5 shrink-0 items-center justify-center rounded-full bg-[var(--lm-brand-soft)] text-[11px] font-semibold text-[var(--lm-brand-text)] tabular-nums">
                          {idx + 1}
                        </span>
                        <span className="min-w-0 flex-1 text-[13px] font-medium [overflow-wrap:anywhere] text-[var(--lm-text-primary)]">
                          {entry}
                        </span>
                        {currentResult.mode === "draw" ? (
                          <Check
                            size={14}
                            strokeWidth={2}
                            className="shrink-0 text-[#1D7F14] dark:text-[#6CD368]"
                          />
                        ) : null}
                      </div>
                    ))}
                  </div>
                )}
              </div>

              {/* Copy & Direct Forward Bar */}
              <div className="space-y-2 border-t border-[var(--lm-border-subtle)] pt-3">
                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    onClick={() => void handleCopyItem(currentResult)}
                    className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface)] px-3 text-xs font-medium text-[var(--lm-text-primary)] hover:bg-[var(--lm-hover)]"
                  >
                    <Copy size={13} strokeWidth={1.75} />
                    复制结果
                  </button>

                  <select
                    value={forwardConvId}
                    onChange={(e) => setForwardConvId(e.target.value)}
                    aria-label="选择转发会话"
                    className="h-8 min-w-0 flex-1 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-2.5 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
                  >
                    {conversations.map((c) => (
                      <option key={c.conv_id} value={c.conv_id}>
                        {c.title}
                      </option>
                    ))}
                  </select>

                  <button
                    type="button"
                    disabled={sendingForward || conversations.length === 0}
                    onClick={() => void handleForwardItem(currentResult)}
                    className="inline-flex h-8 shrink-0 items-center gap-1.5 rounded-lg border border-[var(--lm-brand)]/40 bg-[var(--lm-brand-soft)] px-3 text-xs font-medium text-[var(--lm-brand-text)] transition hover:bg-[var(--lm-brand)] hover:text-[var(--lm-brand-fg)] disabled:opacity-40"
                  >
                    <Send size={13} strokeWidth={1.75} />
                    {sendingForward ? "发送中..." : "发到会话"}
                  </button>
                </div>
              </div>
            </div>
          )}
        </div>
      </div>

      {/* Recent Raffle History */}
      <div className="rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-4">
        <div className="mb-3 flex items-center justify-between">
          <div className="flex items-center gap-1.5 text-xs font-semibold text-[var(--lm-text-primary)]">
            <History
              size={14}
              strokeWidth={1.75}
              className="text-[var(--lm-text-muted)]"
            />
            近期抽签记录（{history.length}）
          </div>
          {history.length > 0 ? (
            <button
              type="button"
              onClick={() => {
                setHistory([]);
                saveRaffleHistory([]);
              }}
              className="inline-flex items-center gap-1 text-[11px] text-[var(--lm-text-muted)] hover:text-[#D83931]"
            >
              <Trash2 size={12} strokeWidth={1.75} />
              清空记录
            </button>
          ) : null}
        </div>

        {history.length === 0 ? (
          <p className="py-3 text-center text-xs text-[var(--lm-text-muted)]">
            暂无历史抽签记录
          </p>
        ) : (
          <div className="divide-y divide-[var(--lm-border-subtle)]">
            {history.slice(0, 8).map((item) => {
              const modeLabel =
                item.mode === "draw"
                  ? `抽取 ${item.resultItems.length} 项`
                  : item.mode === "order"
                    ? "随机排序"
                    : `平均分 ${item.groups?.length ?? 0} 组`;
              const preview =
                item.mode === "group" && item.groups
                  ? item.groups
                      .map((g, i) => `第${i + 1}组(${g.join("、")})`)
                      .join(" / ")
                  : item.resultItems.join("、");
              return (
                <div
                  key={item.id}
                  className="flex min-w-0 items-center justify-between gap-3 py-2.5"
                >
                  <button
                    type="button"
                    onClick={() => setCurrentResult(item)}
                    className="min-w-0 flex-1 text-left"
                  >
                    <div className="flex items-center gap-2 text-xs">
                      <span className="shrink-0 rounded bg-[var(--lm-surface)] px-1.5 py-0.5 text-[10.5px] font-medium text-[var(--lm-text-secondary)]">
                        {modeLabel}
                      </span>
                      <span className="min-w-0 truncate font-medium text-[var(--lm-text-primary)]">
                        {preview}
                      </span>
                    </div>
                    <div className="mt-0.5 text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                      {formatRaffleTimestamp(item.createdAt)} · 共 {item.candidateCount} 个候选项
                    </div>
                  </button>
                  <button
                    type="button"
                    onClick={() => void handleCopyItem(item)}
                    className="inline-flex h-7 shrink-0 items-center gap-1 rounded-md px-2 text-[11px] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                  >
                    <Copy size={12} strokeWidth={1.75} />
                    复制
                  </button>
                </div>
              );
            })}
          </div>
        )}
      </div>

      {groupRaffleModalOpen && groups.length > 0 ? (
        <CreateRaffleModal
          groups={groups}
          initialConvId={
            groups.find((g) => g.conv_id === forwardConvId)?.conv_id ??
            groups[0].conv_id
          }
          initialPoolLines={candidates}
          onClose={() => setGroupRaffleModalOpen(false)}
          onSubmit={onCreateGroupRaffle}
        />
      ) : null}
    </div>
  );
}
