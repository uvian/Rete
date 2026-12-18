import { useEffect, useMemo, useState } from "react";
import {
  AlertTriangle,
  CalendarSearch,
  Check,
  File,
  FileUp,
  Folder,
  Forward,
  Image as ImageIcon,
  Megaphone,
  RefreshCw,
  Search,
  Send,
  Users,
  X,
} from "lucide-react";
import {
  formatBytes,
  formatShortTime,
  peerLabel,
} from "../lib/format";
import { limesApi } from "../lib/ipc";
import type {
  BroadcastResultDto,
  ConversationDto,
  DroppedItemInfoDto,
  GroupDto,
  GroupReadStatusDto,
  PeerDto,
} from "../types/limes";
import { Avatar } from "./ui/Avatar";

// ---------------------------------------------------------------------------
// 1. Group-less Batch Broadcast Modal (免建群批量群发)
// ---------------------------------------------------------------------------

interface BroadcastModalProps {
  peers: PeerDto[];
  onClose: () => void;
  onSent: () => Promise<void>;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

export function BroadcastModal({
  peers,
  onClose,
  onSent,
  onNotify,
}: BroadcastModalProps) {
  const candidates = useMemo(
    () => peers.filter((p) => !p.is_self && !p.is_blocked),
    [peers],
  );
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<string[]>([]);
  const [mode, setMode] = useState<"text" | "file">("text");
  const [text, setText] = useState("");
  const [filePath, setFilePath] = useState<string | null>(null);
  const [sending, setSending] = useState(false);
  const [result, setResult] = useState<BroadcastResultDto | null>(null);

  const visiblePeers = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return candidates;
    return candidates.filter(
      (p) =>
        peerLabel(p).toLowerCase().includes(q) ||
        p.department.toLowerCase().includes(q),
    );
  }, [candidates, query]);

  const toggle = (uid: string) => {
    setSelected((prev) =>
      prev.includes(uid) ? prev.filter((id) => id !== uid) : [...prev, uid],
    );
  };

  const handlePickFile = async () => {
    const picked = await limesApi.pickFiles(false);
    if (picked.length > 0) setFilePath(picked[0]);
  };

  const handleSend = async () => {
    if (selected.length === 0) return;
    setSending(true);
    try {
      const report =
        mode === "text"
          ? await limesApi.broadcastText(selected, text.trim())
          : await limesApi.broadcastFile(selected, filePath ?? "");
      setResult(report);
      await onSent();
      onNotify(`已完成向 ${report.outcomes.length} 位同事的免建群单聊群发`);
    } catch (err) {
      onNotify(`批量群发失败：${String(err)}`, "error");
    } finally {
      setSending(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/45 p-4 backdrop-blur-[1px]"
      onClick={onClose}
    >
      <div
        className="flex max-h-[82vh] w-full max-w-2xl flex-col overflow-hidden rounded-2xl border border-slate-200 bg-white shadow-2xl dark:border-slate-700 dark:bg-slate-900"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex h-14 shrink-0 items-center justify-between border-b border-slate-200 px-5 dark:border-slate-800">
          <div className="flex items-center gap-2">
            <Megaphone
              size={18}
              strokeWidth={1.75}
              className="text-indigo-600 dark:text-indigo-400"
            />
            <h2 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
              免建群批量群发（逐一独立 1v1 单聊投递）
            </h2>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-500 hover:bg-slate-100 dark:text-slate-400 dark:hover:bg-slate-800"
            aria-label="关闭"
          >
            <X size={16} strokeWidth={1.75} />
          </button>
        </div>

        <div className="grid flex-1 grid-cols-1 overflow-hidden md:grid-cols-2">
          {/* Left: Select colleagues */}
          <div className="flex flex-col border-r border-slate-200 p-4 dark:border-slate-800">
            <div className="mb-2 flex items-center justify-between">
              <span className="text-xs font-medium text-slate-700 dark:text-slate-300">
                选择接收同事（已选 {selected.length} 人）
              </span>
              <button
                type="button"
                onClick={() =>
                  setSelected(
                    selected.length === visiblePeers.length
                      ? []
                      : visiblePeers.map((p) => p.user_id),
                  )
                }
                className="text-xs font-medium text-indigo-600 hover:underline dark:text-indigo-400"
              >
                {selected.length === visiblePeers.length && visiblePeers.length > 0
                  ? "取消全选"
                  : "全选当前"}
              </button>
            </div>

            <div className="relative mb-2">
              <Search
                size={14}
                strokeWidth={1.75}
                className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-slate-400"
              />
              <input
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="按姓名或部门筛选..."
                className="h-8 w-full rounded-lg border border-slate-200 bg-slate-50 pr-2.5 pl-8 text-xs text-slate-900 focus:border-indigo-500 focus:bg-white focus:outline-none dark:border-slate-700 dark:bg-slate-800 dark:text-slate-100"
              />
            </div>

            <div className="flex-1 space-y-1 overflow-y-auto pr-1">
              {visiblePeers.length === 0 ? (
                <div className="py-8 text-center text-xs text-slate-400">
                  暂无可选同事
                </div>
              ) : (
                visiblePeers.map((peer) => {
                  const checked = selected.includes(peer.user_id);
                  return (
                    <button
                      key={peer.user_id}
                      type="button"
                      onClick={() => toggle(peer.user_id)}
                      className={`flex w-full items-center gap-2.5 rounded-lg px-2 py-2 text-left transition ${
                        checked
                          ? "bg-indigo-50 text-indigo-900 dark:bg-indigo-500/20 dark:text-indigo-100"
                          : "hover:bg-slate-100 dark:hover:bg-slate-800"
                      }`}
                    >
                      <span
                        className={`inline-flex h-4 w-4 shrink-0 items-center justify-center rounded border ${
                          checked
                            ? "border-indigo-600 bg-indigo-600 text-white"
                            : "border-slate-300 dark:border-slate-600"
                        }`}
                      >
                        {checked ? <Check size={11} strokeWidth={2.25} /> : null}
                      </span>
                      <Avatar
                        name={peerLabel(peer)}
                        size="sm"
                        online={peer.is_online}
                        presence={peer.presence}
                        showPresenceDot
                      />
                      <div className="min-w-0 flex-1">
                        <div className="truncate text-xs font-medium">
                          {peerLabel(peer)}
                        </div>
                        <div className="truncate text-[11px] text-slate-400">
                          {peer.department || (peer.is_online ? "在线" : "离线将自动补发")}
                        </div>
                      </div>
                    </button>
                  );
                })
              )}
            </div>
          </div>

          {/* Right: Compose content or report */}
          <div className="flex flex-col p-4">
            <div className="mb-3 flex items-center gap-1.5 rounded-lg bg-slate-100 p-1 dark:bg-slate-800">
              <button
                type="button"
                onClick={() => setMode("text")}
                className={`h-7 flex-1 rounded-md text-xs font-medium transition ${
                  mode === "text"
                    ? "bg-white text-slate-900 shadow-2xs dark:bg-slate-700 dark:text-slate-100"
                    : "text-slate-500 dark:text-slate-400"
                }`}
              >
                群发文字通知
              </button>
              <button
                type="button"
                onClick={() => setMode("file")}
                className={`h-7 flex-1 rounded-md text-xs font-medium transition ${
                  mode === "file"
                    ? "bg-white text-slate-900 shadow-2xs dark:bg-slate-700 dark:text-slate-100"
                    : "text-slate-500 dark:text-slate-400"
                }`}
              >
                群发文件
              </button>
            </div>

            {mode === "text" ? (
              <textarea
                value={text}
                onChange={(e) => setText(e.target.value)}
                rows={6}
                placeholder="输入通知正文（每位同事仅在各自单聊窗口收到，无需建临时群）..."
                className="flex-1 resize-none rounded-xl border border-slate-200 bg-slate-50 p-3 text-xs leading-relaxed text-slate-900 focus:border-indigo-500 focus:bg-white focus:outline-none dark:border-slate-700 dark:bg-slate-800 dark:text-slate-100"
              />
            ) : (
              <div className="flex flex-1 flex-col items-center justify-center rounded-xl border border-dashed border-slate-200 bg-slate-50/70 p-4 text-center dark:border-slate-700 dark:bg-slate-800/40">
                <FileUp
                  size={24}
                  strokeWidth={1.75}
                  className="mb-2 text-indigo-500"
                />
                {filePath ? (
                  <p className="mb-3 max-w-full truncate font-mono text-xs text-slate-700 dark:text-slate-200">
                    {filePath}
                  </p>
                ) : (
                  <p className="mb-3 text-xs text-slate-500 dark:text-slate-400">
                    选择一个本地文件，分别加入每位在线同事的独立传输队列
                  </p>
                )}
                <button
                  type="button"
                  onClick={() => void handlePickFile()}
                  className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-slate-200 bg-white px-3 text-xs font-medium text-slate-700 hover:bg-slate-50 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200"
                >
                  选择本地文件...
                </button>
              </div>
            )}

            {result ? (
              <div className="mt-3 max-h-36 overflow-y-auto rounded-xl border border-slate-200 bg-slate-50 p-2.5 text-xs dark:border-slate-700 dark:bg-slate-800/60">
                <div className="mb-1.5 font-semibold text-slate-700 dark:text-slate-200">
                  本次投递明细
                </div>
                <div className="space-y-1">
                  {result.outcomes.map((o) => (
                    <div
                      key={o.user_id}
                      className="flex items-center justify-between gap-2 text-[11px]"
                    >
                      <span className="truncate font-medium text-slate-700 dark:text-slate-200">
                        {o.display_name}
                      </span>
                      <span
                        className={
                          o.status === "failed"
                            ? "text-rose-600 dark:text-rose-400"
                            : "text-emerald-600 dark:text-emerald-400"
                        }
                      >
                        {o.detail ?? o.status}
                      </span>
                    </div>
                  ))}
                </div>
              </div>
            ) : null}
          </div>
        </div>

        <div className="flex h-14 shrink-0 items-center justify-end gap-2 border-t border-slate-200 px-5 dark:border-slate-800">
          <button
            type="button"
            onClick={onClose}
            className="inline-flex h-9 items-center justify-center rounded-lg border border-slate-200 bg-white px-4 text-xs font-medium text-slate-700 hover:bg-slate-50 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200"
          >
            关闭
          </button>
          <button
            type="button"
            disabled={
              sending ||
              selected.length === 0 ||
              (mode === "text" ? !text.trim() : !filePath)
            }
            onClick={() => void handleSend()}
            className="inline-flex h-9 items-center gap-1.5 rounded-lg bg-indigo-600 px-4 text-xs font-medium text-white transition hover:bg-indigo-700 disabled:opacity-50 dark:bg-indigo-500 dark:hover:bg-indigo-600"
          >
            <Send size={14} strokeWidth={1.75} />
            {sending ? "发送中..." : `独立发送给 ${selected.length} 人`}
          </button>
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// 2. Create Group Modal (新建去中心化群聊)
// ---------------------------------------------------------------------------

interface CreateGroupModalProps {
  peers: PeerDto[];
  onClose: () => void;
  onCreated: (group: GroupDto) => Promise<void>;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

export function CreateGroupModal({
  peers,
  onClose,
  onCreated,
  onNotify,
}: CreateGroupModalProps) {
  const candidates = useMemo(
    () => peers.filter((p) => !p.is_self && !p.is_blocked),
    [peers],
  );
  const [name, setName] = useState("");
  const [selected, setSelected] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);

  const toggle = (uid: string) =>
    setSelected((prev) =>
      prev.includes(uid) ? prev.filter((id) => id !== uid) : [...prev, uid],
    );

  const handleCreate = async () => {
    if (!name.trim()) return;
    setBusy(true);
    try {
      const grp = await limesApi.createGroup(name.trim(), selected);
      await onCreated(grp);
      onClose();
    } catch (err) {
      onNotify(`创建群聊失败：${String(err)}`, "error");
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/45 p-4 backdrop-blur-[1px]"
      onClick={onClose}
    >
      <div
        className="w-full max-w-md overflow-hidden rounded-2xl border border-slate-200 bg-white shadow-2xl dark:border-slate-700 dark:bg-slate-900"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex h-14 items-center justify-between border-b border-slate-200 px-5 dark:border-slate-800">
          <div className="flex items-center gap-2">
            <Users
              size={18}
              strokeWidth={1.75}
              className="text-indigo-600 dark:text-indigo-400"
            />
            <h2 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
              新建局域网群聊
            </h2>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-500 hover:bg-slate-100 dark:text-slate-400 dark:hover:bg-slate-800"
            aria-label="关闭"
          >
            <X size={16} strokeWidth={1.75} />
          </button>
        </div>

        <div className="space-y-4 p-5">
          <label className="block">
            <span className="mb-1.5 block text-xs font-medium text-slate-700 dark:text-slate-300">
              群聊名称
            </span>
            <input
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="例如：结构施工图协同组"
              maxLength={40}
              className="h-9 w-full rounded-lg border border-slate-200 bg-slate-50 px-3 text-xs text-slate-900 focus:border-indigo-500 focus:bg-white focus:outline-none dark:border-slate-700 dark:bg-slate-800 dark:text-slate-100"
            />
          </label>

          <div>
            <div className="mb-1.5 text-xs font-medium text-slate-700 dark:text-slate-300">
              邀请初始成员（已选 {selected.length} 人，含本人共 {selected.length + 1} 人）
            </div>
            <div className="max-h-56 space-y-1 overflow-y-auto rounded-xl border border-slate-200 p-2 dark:border-slate-700">
              {candidates.length === 0 ? (
                <div className="py-6 text-center text-xs text-slate-400">
                  当前未发现其他局域网同事，可先创建空群后续邀请
                </div>
              ) : (
                candidates.map((peer) => {
                  const checked = selected.includes(peer.user_id);
                  return (
                    <button
                      key={peer.user_id}
                      type="button"
                      onClick={() => toggle(peer.user_id)}
                      className={`flex w-full items-center gap-2.5 rounded-lg px-2 py-1.5 text-left text-xs transition ${
                        checked
                          ? "bg-indigo-50 text-indigo-900 dark:bg-indigo-500/20 dark:text-indigo-100"
                          : "hover:bg-slate-100 dark:hover:bg-slate-800"
                      }`}
                    >
                      <span
                        className={`inline-flex h-4 w-4 shrink-0 items-center justify-center rounded border ${
                          checked
                            ? "border-indigo-600 bg-indigo-600 text-white"
                            : "border-slate-300 dark:border-slate-600"
                        }`}
                      >
                        {checked ? <Check size={11} strokeWidth={2.25} /> : null}
                      </span>
                      <Avatar
                        name={peerLabel(peer)}
                        size="sm"
                        online={peer.is_online}
                        presence={peer.presence}
                        showPresenceDot
                      />
                      <span className="truncate font-medium">
                        {peerLabel(peer)}
                      </span>
                    </button>
                  );
                })
              )}
            </div>
          </div>
        </div>

        <div className="flex h-14 items-center justify-end gap-2 border-t border-slate-200 px-5 dark:border-slate-800">
          <button
            type="button"
            onClick={onClose}
            className="inline-flex h-9 items-center justify-center rounded-lg border border-slate-200 bg-white px-4 text-xs font-medium text-slate-700 hover:bg-slate-50 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200"
          >
            取消
          </button>
          <button
            type="button"
            disabled={busy || !name.trim()}
            onClick={() => void handleCreate()}
            className="inline-flex h-9 items-center justify-center rounded-lg bg-indigo-600 px-4 text-xs font-medium text-white hover:bg-indigo-700 disabled:opacity-50 dark:bg-indigo-500 dark:hover:bg-indigo-600"
          >
            {busy ? "创建中..." : "创建群聊"}
          </button>
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// 3. Group Announcement & Members Modal (群公告与成员管理)
// ---------------------------------------------------------------------------

interface GroupManageModalProps {
  group: GroupDto;
  selfUserId: string;
  peers: PeerDto[];
  initialTab?: "announcement" | "members";
  onClose: () => void;
  onUpdated: () => Promise<void>;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

export function GroupManageModal({
  group,
  selfUserId,
  peers,
  initialTab = "announcement",
  onClose,
  onUpdated,
  onNotify,
}: GroupManageModalProps) {
  const [tab, setTab] = useState<"announcement" | "members">(initialTab);
  const [announcement, setAnnouncement] = useState(group.announcement);
  const [selectedMembers, setSelectedMembers] = useState<string[]>(
    group.members.map((m) => m.user_id),
  );
  const [busy, setBusy] = useState(false);

  const isOwner = group.owner_uid === selfUserId;
  const selectablePeers = useMemo(
    () => peers.filter((p) => !p.is_self && !p.is_blocked),
    [peers],
  );

  const handlePublishAnnouncement = async () => {
    if (!announcement.trim()) return;
    setBusy(true);
    try {
      await limesApi.publishGroupAnnouncement(
        group.group_id,
        announcement.trim(),
      );
      await onUpdated();
      onNotify("已发布并置顶群公告，同步推送给群成员");
      onClose();
    } catch (err) {
      onNotify(`发布群公告失败：${String(err)}`, "error");
    } finally {
      setBusy(false);
    }
  };

  const handleSaveMembers = async () => {
    setBusy(true);
    try {
      await limesApi.updateGroupMembers(group.group_id, selectedMembers);
      await onUpdated();
      onNotify("群成员名单已更新并签名同步");
      onClose();
    } catch (err) {
      onNotify(`更新群成员失败：${String(err)}`, "error");
    } finally {
      setBusy(false);
    }
  };

  const handleSyncGroup = async () => {
    setBusy(true);
    try {
      const n = await limesApi.syncGroup(group.group_id);
      await onUpdated();
      onNotify(n > 0 ? `已向在线群友补齐 ${n} 条离线消息` : "当前群消息已是最新");
    } catch (err) {
      onNotify(`同步群记录失败：${String(err)}`, "error");
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/45 p-4 backdrop-blur-[1px]"
      onClick={onClose}
    >
      <div
        className="w-full max-w-lg overflow-hidden rounded-2xl border border-slate-200 bg-white shadow-2xl dark:border-slate-700 dark:bg-slate-900"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex h-14 items-center justify-between border-b border-slate-200 px-5 dark:border-slate-800">
          <div className="min-w-0">
            <h2 className="truncate text-sm font-semibold text-slate-900 dark:text-slate-100">
              {group.name}
            </h2>
            <p className="text-[11px] text-slate-500 dark:text-slate-400">
              {group.members.length} 位成员 · 成员版本 v{group.member_version}
            </p>
          </div>
          <div className="flex items-center gap-1.5">
            <button
              type="button"
              disabled={busy}
              onClick={() => void handleSyncGroup()}
              className="inline-flex h-8 items-center gap-1 rounded-lg border border-slate-200 px-2.5 text-xs font-medium text-slate-600 hover:bg-slate-50 dark:border-slate-700 dark:text-slate-300 dark:hover:bg-slate-800"
            >
              <RefreshCw size={13} strokeWidth={1.75} />
              补齐消息
            </button>
            <button
              type="button"
              onClick={onClose}
              className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-500 hover:bg-slate-100 dark:text-slate-400 dark:hover:bg-slate-800"
              aria-label="关闭"
            >
              <X size={16} strokeWidth={1.75} />
            </button>
          </div>
        </div>

        <div className="flex gap-1 border-b border-slate-200 px-5 pt-2 dark:border-slate-800">
          {(
            [
              { id: "announcement", label: "置顶群公告" },
              { id: "members", label: `群成员 (${group.members.length})` },
            ] as const
          ).map((t) => (
            <button
              key={t.id}
              type="button"
              onClick={() => setTab(t.id)}
              className={`border-b-2 px-3 pb-2.5 text-xs font-medium transition ${
                tab === t.id
                  ? "border-indigo-600 text-indigo-700 dark:border-indigo-400 dark:text-indigo-300"
                  : "border-transparent text-slate-500 hover:text-slate-800 dark:text-slate-400 dark:hover:text-slate-200"
              }`}
            >
              {t.label}
            </button>
          ))}
        </div>

        {tab === "announcement" ? (
          <div className="space-y-4 p-5">
            <textarea
              value={announcement}
              onChange={(e) => setAnnouncement(e.target.value)}
              rows={5}
              placeholder="输入群公告内容，发布后将置顶于聊天顶部并联动成员已读/未读回执..."
              className="w-full resize-none rounded-xl border border-slate-200 bg-slate-50 p-3 text-xs leading-relaxed text-slate-900 focus:border-indigo-500 focus:bg-white focus:outline-none dark:border-slate-700 dark:bg-slate-800 dark:text-slate-100"
            />
            <div className="flex justify-end gap-2">
              <button
                type="button"
                onClick={onClose}
                className="inline-flex h-9 items-center rounded-lg border border-slate-200 px-4 text-xs font-medium text-slate-700 hover:bg-slate-50 dark:border-slate-700 dark:text-slate-200 dark:hover:bg-slate-800"
              >
                取消
              </button>
              <button
                type="button"
                disabled={busy || !announcement.trim()}
                onClick={() => void handlePublishAnnouncement()}
                className="inline-flex h-9 items-center rounded-lg bg-indigo-600 px-4 text-xs font-medium text-white hover:bg-indigo-700 disabled:opacity-50 dark:bg-indigo-500"
              >
                {busy ? "发布中..." : "发布并置顶公告"}
              </button>
            </div>
          </div>
        ) : (
          <div className="space-y-4 p-5">
            <div className="max-h-60 space-y-1.5 overflow-y-auto">
              {group.members.map((m) => (
                <div
                  key={m.user_id}
                  className="flex items-center justify-between rounded-lg border border-slate-100 bg-slate-50 px-3 py-2 text-xs dark:border-slate-800 dark:bg-slate-800/50"
                >
                  <div className="flex items-center gap-2.5">
                    <Avatar name={m.display_name} size="sm" />
                    <span className="font-medium text-slate-800 dark:text-slate-200">
                      {m.display_name}
                    </span>
                    {m.role === "owner" ? (
                      <span className="rounded bg-indigo-100 px-1.5 py-0.5 text-[10px] font-medium text-indigo-700 dark:bg-indigo-500/20 dark:text-indigo-300">
                        群主
                      </span>
                    ) : null}
                  </div>
                  {isOwner && m.user_id !== selfUserId ? (
                    <button
                      type="button"
                      onClick={() =>
                        setSelectedMembers((prev) =>
                          prev.includes(m.user_id)
                            ? prev.filter((id) => id !== m.user_id)
                            : [...prev, m.user_id],
                        )
                      }
                      className={`text-[11px] font-medium ${
                        selectedMembers.includes(m.user_id)
                          ? "text-rose-600 hover:underline dark:text-rose-400"
                          : "text-emerald-600 hover:underline dark:text-emerald-400"
                      }`}
                    >
                      {selectedMembers.includes(m.user_id) ? "移出" : "撤销移出"}
                    </button>
                  ) : null}
                </div>
              ))}
            </div>

            {isOwner && selectablePeers.length > 0 ? (
              <div>
                <div className="mb-1.5 text-[11px] font-medium text-slate-500 dark:text-slate-400">
                  勾选邀请其他同事入群
                </div>
                <div className="flex flex-wrap gap-1.5">
                  {selectablePeers
                    .filter((p) => !group.members.some((m) => m.user_id === p.user_id))
                    .map((p) => {
                      const added = selectedMembers.includes(p.user_id);
                      return (
                        <button
                          key={p.user_id}
                          type="button"
                          onClick={() =>
                            setSelectedMembers((prev) =>
                              added
                                ? prev.filter((id) => id !== p.user_id)
                                : [...prev, p.user_id],
                            )
                          }
                          className={`inline-flex h-7 items-center gap-1 rounded-lg border px-2 text-xs transition ${
                            added
                              ? "border-indigo-500 bg-indigo-50 text-indigo-700 dark:border-indigo-400 dark:bg-indigo-500/20 dark:text-indigo-200"
                              : "border-slate-200 bg-white text-slate-600 hover:bg-slate-50 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-300"
                          }`}
                        >
                          {added ? <Check size={12} strokeWidth={2} /> : null}
                          {peerLabel(p)}
                        </button>
                      );
                    })}
                </div>
              </div>
            ) : null}

            {isOwner ? (
              <div className="flex justify-end gap-2">
                <button
                  type="button"
                  onClick={onClose}
                  className="inline-flex h-9 items-center rounded-lg border border-slate-200 px-4 text-xs font-medium text-slate-700 hover:bg-slate-50 dark:border-slate-700 dark:text-slate-200 dark:hover:bg-slate-800"
                >
                  关闭
                </button>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handleSaveMembers()}
                  className="inline-flex h-9 items-center rounded-lg bg-indigo-600 px-4 text-xs font-medium text-white hover:bg-indigo-700 disabled:opacity-50 dark:bg-indigo-500"
                >
                  {busy ? "保存中..." : "保存成员变更"}
                </button>
              </div>
            ) : null}
          </div>
        )}
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// 4. Forward Message Modal (转发)
// ---------------------------------------------------------------------------

interface ForwardModalProps {
  conversations: ConversationDto[];
  msgId: string;
  previewText: string;
  onClose: () => void;
  onForwarded: (count: number) => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

export function ForwardModal({
  conversations,
  msgId,
  previewText,
  onClose,
  onForwarded,
  onNotify,
}: ForwardModalProps) {
  const [selected, setSelected] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);

  const toggle = (id: string) =>
    setSelected((prev) =>
      prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id],
    );

  const handleConfirm = async () => {
    if (selected.length === 0) return;
    setBusy(true);
    try {
      const sent = await limesApi.forwardMessage(msgId, selected);
      onForwarded(sent);
      onClose();
    } catch (err) {
      onNotify(`转发失败：${String(err)}`, "error");
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/45 p-4 backdrop-blur-[1px]"
      onClick={onClose}
    >
      <div
        className="w-full max-w-md overflow-hidden rounded-2xl border border-slate-200 bg-white shadow-2xl dark:border-slate-700 dark:bg-slate-900"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex h-14 items-center justify-between border-b border-slate-200 px-5 dark:border-slate-800">
          <div className="flex items-center gap-2">
            <Forward
              size={17}
              strokeWidth={1.75}
              className="text-indigo-600 dark:text-indigo-400"
            />
            <h2 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
              转发消息给会话
            </h2>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-500 hover:bg-slate-100 dark:text-slate-400 dark:hover:bg-slate-800"
            aria-label="关闭"
          >
            <X size={16} strokeWidth={1.75} />
          </button>
        </div>

        <div className="space-y-3 p-5">
          <div className="rounded-xl bg-slate-50 px-3 py-2 text-xs text-slate-600 dark:bg-slate-800 dark:text-slate-300">
            <span className="line-clamp-2">{previewText}</span>
          </div>

          <div className="max-h-60 space-y-1 overflow-y-auto">
            {conversations.map((c) => {
              const checked = selected.includes(c.conv_id);
              return (
                <button
                  key={c.conv_id}
                  type="button"
                  onClick={() => toggle(c.conv_id)}
                  className={`flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left text-xs transition ${
                    checked
                      ? "bg-indigo-50 text-indigo-900 dark:bg-indigo-500/20 dark:text-indigo-100"
                      : "hover:bg-slate-100 dark:hover:bg-slate-800"
                  }`}
                >
                  <span
                    className={`inline-flex h-4 w-4 shrink-0 items-center justify-center rounded border ${
                      checked
                        ? "border-indigo-600 bg-indigo-600 text-white"
                        : "border-slate-300 dark:border-slate-600"
                    }`}
                  >
                    {checked ? <Check size={11} strokeWidth={2.25} /> : null}
                  </span>
                  <Avatar
                    name={c.title}
                    size="sm"
                    variant={
                      c.conv_type === "self_chat"
                        ? "self"
                        : c.conv_type === "group"
                          ? "group"
                          : "user"
                    }
                  />
                  <span className="truncate font-medium">{c.title}</span>
                </button>
              );
            })}
          </div>
        </div>

        <div className="flex h-14 items-center justify-end gap-2 border-t border-slate-200 px-5 dark:border-slate-800">
          <button
            type="button"
            onClick={onClose}
            className="inline-flex h-9 items-center rounded-lg border border-slate-200 px-4 text-xs font-medium text-slate-700 hover:bg-slate-50 dark:border-slate-700 dark:text-slate-200 dark:hover:bg-slate-800"
          >
            取消
          </button>
          <button
            type="button"
            disabled={busy || selected.length === 0}
            onClick={() => void handleConfirm()}
            className="inline-flex h-9 items-center rounded-lg bg-indigo-600 px-4 text-xs font-medium text-white hover:bg-indigo-700 disabled:opacity-50 dark:bg-indigo-500"
          >
            {busy ? "转发中..." : `确认转发 (${selected.length})`}
          </button>
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// 5. Drag-Drop Confirmation Modal (防误拖文件夹 / 大文件确认)
// ---------------------------------------------------------------------------

interface DropConfirmModalProps {
  targetTitle: string;
  items: DroppedItemInfoDto[];
  onCancel: () => void;
  onConfirm: () => Promise<void>;
}

export function DropConfirmModal({
  targetTitle,
  items,
  onCancel,
  onConfirm,
}: DropConfirmModalProps) {
  const [sending, setSending] = useState(false);
  const totalFiles = items.reduce((acc, i) => acc + i.file_count, 0);
  const totalBytes = items.reduce((acc, i) => acc + i.total_bytes, 0);
  const hasDir = items.some((i) => i.is_dir);

  const handleConfirm = async () => {
    setSending(true);
    try {
      await onConfirm();
    } finally {
      setSending(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/45 p-4 backdrop-blur-[1px]"
      onClick={onCancel}
    >
      <div
        className="w-full max-w-md overflow-hidden rounded-2xl border border-slate-200 bg-white shadow-2xl dark:border-slate-700 dark:bg-slate-900"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex h-14 items-center justify-between border-b border-slate-200 px-5 dark:border-slate-800">
          <div className="flex items-center gap-2">
            {hasDir ? (
              <AlertTriangle
                size={18}
                strokeWidth={1.75}
                className="text-amber-500"
              />
            ) : (
              <FileUp
                size={18}
                strokeWidth={1.75}
                className="text-indigo-600 dark:text-indigo-400"
              />
            )}
            <h2 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
              发送给「{targetTitle}」前确认
            </h2>
          </div>
          <button
            type="button"
            onClick={onCancel}
            className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-500 hover:bg-slate-100 dark:text-slate-400 dark:hover:bg-slate-800"
            aria-label="取消"
          >
            <X size={16} strokeWidth={1.75} />
          </button>
        </div>

        <div className="space-y-3 p-5">
          <div className="rounded-xl border border-indigo-200/80 bg-indigo-50/70 px-3.5 py-2.5 text-xs text-indigo-900 tabular-nums dark:border-indigo-500/30 dark:bg-indigo-500/15 dark:text-indigo-200">
            共 <span className="font-semibold">{totalFiles}</span> 个文件，总计{" "}
            <span className="font-semibold">{formatBytes(totalBytes)}</span>
            {hasDir ? "（包含文件夹，将保留目录结构流式直传，无需压缩）" : ""}
          </div>

          <div className="max-h-52 space-y-1.5 overflow-y-auto">
            {items.map((item) => (
              <div
                key={item.path}
                className="flex items-center justify-between gap-3 rounded-lg border border-slate-100 bg-slate-50 px-3 py-2 text-xs dark:border-slate-800 dark:bg-slate-800/50"
              >
                <div className="flex min-w-0 items-center gap-2">
                  {item.is_dir ? (
                    <Folder
                      size={16}
                      strokeWidth={1.75}
                      className="shrink-0 text-amber-500"
                    />
                  ) : item.is_image ? (
                    <ImageIcon
                      size={16}
                      strokeWidth={1.75}
                      className="shrink-0 text-indigo-500"
                    />
                  ) : (
                    <File
                      size={16}
                      strokeWidth={1.75}
                      className="shrink-0 text-slate-500"
                    />
                  )}
                  <span className="truncate font-medium text-slate-800 dark:text-slate-200">
                    {item.name}
                  </span>
                </div>
                <span className="shrink-0 text-[11px] text-slate-500 tabular-nums dark:text-slate-400">
                  {item.is_dir
                    ? `${item.file_count} 项 · ${formatBytes(item.total_bytes)}`
                    : formatBytes(item.total_bytes)}
                </span>
              </div>
            ))}
          </div>
        </div>

        <div className="flex h-14 items-center justify-end gap-2 border-t border-slate-200 px-5 dark:border-slate-800">
          <button
            type="button"
            onClick={onCancel}
            className="inline-flex h-9 items-center rounded-lg border border-slate-200 px-4 text-xs font-medium text-slate-700 hover:bg-slate-50 dark:border-slate-700 dark:text-slate-200 dark:hover:bg-slate-800"
          >
            取消
          </button>
          <button
            type="button"
            disabled={sending}
            onClick={() => void handleConfirm()}
            className="inline-flex h-9 items-center gap-1.5 rounded-lg bg-indigo-600 px-4 text-xs font-medium text-white hover:bg-indigo-700 disabled:opacity-50 dark:bg-indigo-500"
          >
            <Send size={14} strokeWidth={1.75} />
            {sending ? "加入传输队列..." : "确认发送"}
          </button>
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// 6. Ctrl+V Clipboard Image Preview Modal (防误发确认)
// ---------------------------------------------------------------------------

interface PasteImageModalProps {
  targetTitle: string;
  previewUrl: string;
  fileName: string;
  sizeBytes: number;
  onCancel: () => void;
  onConfirm: () => Promise<void>;
}

export function PasteImageModal({
  targetTitle,
  previewUrl,
  fileName,
  sizeBytes,
  onCancel,
  onConfirm,
}: PasteImageModalProps) {
  const [sending, setSending] = useState(false);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onCancel();
      if (e.key === "Enter" && !sending) {
        e.preventDefault();
        setSending(true);
        void onConfirm().finally(() => setSending(false));
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onCancel, onConfirm, sending]);

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/45 p-4 backdrop-blur-[1px]"
      onClick={onCancel}
    >
      <div
        className="w-full max-w-md overflow-hidden rounded-2xl border border-slate-200 bg-white shadow-2xl dark:border-slate-700 dark:bg-slate-900"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex h-14 items-center justify-between border-b border-slate-200 px-5 dark:border-slate-800">
          <div className="flex items-center gap-2">
            <ImageIcon
              size={18}
              strokeWidth={1.75}
              className="text-indigo-600 dark:text-indigo-400"
            />
            <h2 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
              发送剪贴板图片给「{targetTitle}」
            </h2>
          </div>
          <button
            type="button"
            onClick={onCancel}
            className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-500 hover:bg-slate-100 dark:text-slate-400 dark:hover:bg-slate-800"
            aria-label="取消"
          >
            <X size={16} strokeWidth={1.75} />
          </button>
        </div>

        <div className="p-5">
          <div className="flex max-h-72 items-center justify-center overflow-hidden rounded-xl border border-slate-200 bg-slate-100/70 p-2 dark:border-slate-700 dark:bg-slate-800/70">
            <img
              src={previewUrl}
              alt={fileName}
              className="max-h-64 rounded-lg object-contain"
            />
          </div>
          <div className="mt-2.5 flex items-center justify-between text-xs text-slate-500 tabular-nums dark:text-slate-400">
            <span className="truncate">{fileName}</span>
            <span className="shrink-0">{formatBytes(sizeBytes)}</span>
          </div>
        </div>

        <div className="flex h-14 items-center justify-end gap-2 border-t border-slate-200 px-5 dark:border-slate-800">
          <button
            type="button"
            onClick={onCancel}
            className="inline-flex h-9 items-center rounded-lg border border-slate-200 px-4 text-xs font-medium text-slate-700 hover:bg-slate-50 dark:border-slate-700 dark:text-slate-200 dark:hover:bg-slate-800"
          >
            取消 (Esc)
          </button>
          <button
            type="button"
            disabled={sending}
            onClick={() => {
              setSending(true);
              void onConfirm().finally(() => setSending(false));
            }}
            className="inline-flex h-9 items-center gap-1.5 rounded-lg bg-indigo-600 px-4 text-xs font-medium text-white hover:bg-indigo-700 disabled:opacity-50 dark:bg-indigo-500"
          >
            <Send size={14} strokeWidth={1.75} />
            {sending ? "发送中..." : "发送图片 (Enter)"}
          </button>
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// 7. Group Read Receipts Modal (群消息已读/未读名单)
// ---------------------------------------------------------------------------

interface GroupReadStatusModalProps {
  status: GroupReadStatusDto | null;
  loading: boolean;
  onClose: () => void;
}

export function GroupReadStatusModal({
  status,
  loading,
  onClose,
}: GroupReadStatusModalProps) {
  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/40 p-4 backdrop-blur-[1px]"
      onClick={onClose}
    >
      <div
        className="w-full max-w-md overflow-hidden rounded-2xl border border-slate-200 bg-white shadow-2xl dark:border-slate-700 dark:bg-slate-900"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex h-13 items-center justify-between border-b border-slate-200 px-5 dark:border-slate-800">
          <h2 className="text-sm font-semibold text-slate-900 dark:text-slate-100">
            群消息已读明细
          </h2>
          <button
            type="button"
            onClick={onClose}
            className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-slate-500 hover:bg-slate-100 dark:text-slate-400 dark:hover:bg-slate-800"
            aria-label="关闭"
          >
            <X size={16} strokeWidth={1.75} />
          </button>
        </div>

        {loading || !status ? (
          <div className="py-12 text-center text-xs text-slate-500">
            正在读取已读回执统计...
          </div>
        ) : (
          <div className="grid grid-cols-2 divide-x divide-slate-200 dark:divide-slate-800">
            <div className="p-4">
              <div className="mb-2 text-xs font-semibold text-emerald-700 tabular-nums dark:text-emerald-400">
                已读 ({status.read_count})
              </div>
              <div className="max-h-60 space-y-1.5 overflow-y-auto">
                {status.read_members.length === 0 ? (
                  <p className="text-[11px] text-slate-400">暂无已读成员</p>
                ) : (
                  status.read_members.map((m) => (
                    <div
                      key={m.user_id}
                      className="flex items-center justify-between gap-2 text-xs"
                    >
                      <span className="truncate text-slate-800 dark:text-slate-200">
                        {m.display_name}
                      </span>
                      <span className="shrink-0 text-[10px] text-slate-400 tabular-nums">
                        {m.read_at ? formatShortTime(m.read_at) : ""}
                      </span>
                    </div>
                  ))
                )}
              </div>
            </div>

            <div className="p-4">
              <div className="mb-2 text-xs font-semibold text-slate-600 tabular-nums dark:text-slate-400">
                未读 ({status.unread_count})
              </div>
              <div className="max-h-60 space-y-1.5 overflow-y-auto">
                {status.unread_members.length === 0 ? (
                  <p className="text-[11px] text-emerald-600 dark:text-emerald-400">
                    全部成员已读
                  </p>
                ) : (
                  status.unread_members.map((m) => (
                    <div
                      key={m.user_id}
                      className="truncate text-xs text-slate-600 dark:text-slate-300"
                    >
                      {m.display_name}
                    </div>
                  ))
                )}
              </div>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// 8. Global Search & Calendar Jump Placeholder Modal (Ctrl+K, Session 6B)
// ---------------------------------------------------------------------------

interface GlobalSearchPlaceholderModalProps {
  conversations: ConversationDto[];
  onSelectConversation: (convId: string) => void;
  onClose: () => void;
}

export function GlobalSearchPlaceholderModal({
  conversations,
  onSelectConversation,
  onClose,
}: GlobalSearchPlaceholderModalProps) {
  const [query, setQuery] = useState("");

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const matches = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return conversations.slice(0, 6);
    return conversations.filter((c) => c.title.toLowerCase().includes(q));
  }, [conversations, query]);

  return (
    <div
      className="fixed inset-0 z-50 flex items-start justify-center bg-slate-950/40 pt-20 p-4 backdrop-blur-[1px]"
      onClick={onClose}
    >
      <div
        className="w-full max-w-lg overflow-hidden rounded-2xl border border-slate-200 bg-white shadow-2xl dark:border-slate-700 dark:bg-slate-900"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex h-12 items-center gap-2.5 border-b border-slate-200 px-4 dark:border-slate-800">
          <Search size={16} strokeWidth={1.75} className="text-slate-400" />
          <input
            autoFocus
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="快速跳转会话...（FTS5 中文全文检索与日历跳转将于 Session 6B 接入）"
            className="flex-1 bg-transparent text-xs text-slate-900 placeholder:text-slate-400 focus:outline-none dark:text-slate-100"
          />
          <kbd className="rounded border border-slate-200 bg-slate-100 px-1.5 py-0.5 font-mono text-[10px] text-slate-500 dark:border-slate-700 dark:bg-slate-800">
            Esc
          </kbd>
        </div>

        <div className="p-3">
          <div className="mb-2 flex items-center justify-between px-1 text-[11px] font-medium text-slate-400">
            <span>会话快速跳转</span>
            <span className="inline-flex items-center gap-1 text-indigo-600 dark:text-indigo-400">
              <CalendarSearch size={12} strokeWidth={1.75} />
              全文 FTS5 & 日历检索：Session 6B
            </span>
          </div>
          <div className="max-h-60 space-y-1 overflow-y-auto">
            {matches.map((c) => (
              <button
                key={c.conv_id}
                type="button"
                onClick={() => {
                  onSelectConversation(c.conv_id);
                  onClose();
                }}
                className="flex w-full items-center justify-between rounded-lg px-2.5 py-2 text-left text-xs hover:bg-slate-100 dark:hover:bg-slate-800"
              >
                <span className="truncate font-medium text-slate-800 dark:text-slate-200">
                  {c.title}
                </span>
                <span className="ml-3 truncate text-[11px] text-slate-400">
                  {c.last_msg_preview || "打开会话"}
                </span>
              </button>
            ))}
          </div>
        </div>
      </div>
    </div>
  );
}
