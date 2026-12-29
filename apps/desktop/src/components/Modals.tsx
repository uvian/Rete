import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useDropZone, useDropZoneSuspended } from "../contexts/DropZoneContext";
import {
  isNoClipboardImageError,
  MAX_PASTE_IMAGE_BYTES,
  useClipboardPasteFiles,
} from "../hooks/useClipboardPasteFiles";
import { useEscapeClose } from "../lib/useEscapeClose";
import {
  AlertTriangle,
  AtSign,
  CalendarSearch,
  Camera,
  Check,
  FileText,
  FileUp,
  Folder,
  Forward,
  Image as ImageIcon,
  RefreshCw,
  Search,
  Send,
  Trash2,
  UploadCloud,
  Users,
  X,
} from "lucide-react";
import { formatBytes, formatShortTime, peerLabel } from "../lib/format";
import { isTauriRuntime, limesApi } from "../lib/ipc";
import type {
  BroadcastResultDto,
  ConversationDto,
  DroppedItemInfoDto,
  GroupDto,
  GroupReadStatusDto,
  PeerDto,
} from "../types/limes";
import { AvatarCropModal } from "./AvatarCropModal";
import type { AvatarPreviewTarget } from "./AvatarPreviewModal";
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
  const dropZoneSuspended = useDropZoneSuspended();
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
  useEscapeClose(true, onClose, !sending);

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
    if (sending) return;
    try {
      const picked = await limesApi.pickFiles(false);
      if (picked.length > 0) setFilePath(picked[0]);
    } catch (err) {
      onNotify(`选择文件失败：${String(err)}`, "error");
    }
  };

  const applyIncomingPaths = useCallback(
    async (paths: string[]) => {
      if (sending || paths.length === 0 || !isTauriRuntime()) return;
      if (mode !== "file") {
        onNotify("当前为文字模式，请切换到「群发文件」后再拖入文件");
        return;
      }
      try {
        const inspected = await limesApi.inspectDroppedPaths(paths);
        const files = inspected.filter((item) => !item.is_dir);
        if (files.length === 0) {
          onNotify("暂不支持群发文件夹，请拖入或粘贴单个文件", "error");
          return;
        }
        const chosen = files[0];
        setFilePath(chosen.path);
        if (files.length > 1) {
          onNotify(`批量群发每次支持 1 个文件，已自动选中「${chosen.name}」`);
        } else {
          onNotify(`已选中待群发文件「${chosen.name}」`);
        }
      } catch (err) {
        onNotify(`读取文件信息失败：${String(err)}`, "error");
      }
    },
    [mode, onNotify, sending],
  );

  const applyPastedTempImage = useCallback(
    async (
      bytes?: number[] | null,
      fileName?: string | null,
      silentIfMissing = false,
    ) => {
      if (sending || mode !== "file" || !isTauriRuntime()) return;
      try {
        const savedPath = await limesApi.saveClipboardImageTemp({
          bytes: bytes ?? null,
          fileName: fileName ?? null,
        });
        setFilePath(savedPath);
        const label = savedPath.split(/[\\/]/).pop() || "剪贴板图片";
        onNotify(`已保存剪贴板图片「${label}」并填入群发文件`);
      } catch (err) {
        if (silentIfMissing && isNoClipboardImageError(err)) return;
        onNotify(`保存剪贴板图片失败：${String(err)}`, "error");
      }
    },
    [mode, onNotify, sending],
  );

  const { isDragging: isModalDragging } = useDropZone({
    id: "broadcast-modal",
    priority: 100,
    enabled: isTauriRuntime() && !dropZoneSuspended,
    onDropPaths: (paths) => {
      void applyIncomingPaths(paths);
    },
  });

  useClipboardPasteFiles({
    enabled: isTauriRuntime() && mode === "file" && !sending && !dropZoneSuspended,
    ignoreOpenModals: false,
    preferFilePathsFirst: true,
    onPastePaths: async (paths) => {
      await applyIncomingPaths(paths);
    },
    onPasteImage: async (image) => {
      if (image.blob.size > MAX_PASTE_IMAGE_BYTES) {
        onNotify("剪贴板图片超过 20 MB，请保存为文件后选择", "error");
        return;
      }
      const buf = await image.blob.arrayBuffer();
      await applyPastedTempImage(
        Array.from(new Uint8Array(buf)),
        image.fileName,
        false,
      );
    },
    onTryNativeImageFallback: async () => {
      await applyPastedTempImage(null, null, true);
    },
  });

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
      onNotify(`已完成向 ${report.outcomes.length} 位同事的批量发送`);
    } catch (err) {
      onNotify(`批量群发失败：${String(err)}`, "error");
    } finally {
      setSending(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4"
      onClick={() => {
        if (!sending) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        className="flex max-h-[82vh] w-full max-w-2xl flex-col overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex h-13 shrink-0 items-center justify-between border-b border-[var(--lm-border)] px-5">
          <div className="flex items-center gap-2">
            <Send
              size={16}
              strokeWidth={1.75}
              className="text-[var(--lm-brand-text)]"
            />
            <h2 className="text-sm font-semibold text-[var(--lm-text-primary)]">
              批量群发
            </h2>
            <span className="hidden text-xs text-[var(--lm-text-muted)] sm:inline">
              无需建群，逐一私聊送达
            </span>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
            aria-label="关闭"
          >
            <X size={16} strokeWidth={1.75} />
          </button>
        </div>

        <div className="grid min-h-0 flex-1 grid-cols-1 overflow-y-auto md:grid-cols-2 md:overflow-hidden">
          <div className="flex min-h-0 flex-col border-b border-[var(--lm-border)] p-4 md:border-r md:border-b-0">
            <div className="mb-2 flex items-center justify-between">
              <span className="text-xs font-medium text-[var(--lm-text-secondary)]">
                选择同事（已选 {selected.length} 人）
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
                className="text-xs font-medium text-[var(--lm-brand-text)] hover:underline"
              >
                {selected.length === visiblePeers.length && visiblePeers.length > 0
                  ? "取消全选"
                  : "全选"}
              </button>
            </div>

            <div className="relative mb-2">
              <Search
                size={14}
                strokeWidth={1.75}
                className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-[var(--lm-text-muted)]"
              />
              <input
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="搜索姓名或部门..."
                className="h-8 w-full rounded-md bg-[var(--lm-surface)] pr-2.5 pl-8 text-xs text-[var(--lm-text-primary)] focus:ring-1 focus:ring-[var(--lm-brand)] focus:outline-none"
              />
            </div>

            <div className="flex-1 space-y-0.5 overflow-y-auto pr-1">
              {visiblePeers.length === 0 ? (
                <div className="py-8 text-center text-xs text-[var(--lm-text-muted)]">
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
                      className={`flex w-full items-center gap-2.5 rounded-md px-2 py-1.5 text-left transition ${
                        checked
                          ? "bg-[var(--lm-active-row)]"
                          : "hover:bg-[var(--lm-surface)]"
                      }`}
                    >
                      <span
                        className={`inline-flex h-4 w-4 shrink-0 items-center justify-center rounded border ${
                          checked
                            ? "border-[var(--lm-brand)] bg-[var(--lm-brand)] text-[var(--lm-brand-fg)]"
                            : "border-[var(--lm-border)]"
                        }`}
                      >
                        {checked ? <Check size={11} strokeWidth={2.25} /> : null}
                      </span>
                      <Avatar
                        name={peerLabel(peer)}
                        avatarHash={peer.avatar_hash}
                        size="sm"
                        online={peer.is_online}
                        presence={peer.presence}
                        showPresenceDot
                      />
                      <div className="min-w-0 flex-1">
                        <div className="truncate text-xs font-medium text-[var(--lm-text-primary)]">
                          {peerLabel(peer)}
                        </div>
                        <div className="truncate text-[11px] text-[var(--lm-text-muted)]">
                          {peer.department || (peer.is_online ? "在线" : "离线自动补发")}
                        </div>
                      </div>
                    </button>
                  );
                })
              )}
            </div>
          </div>

          <div className="flex flex-col p-4">
            <div className="mb-3 flex items-center gap-1 rounded-md bg-[var(--lm-surface)] p-1">
              <button
                type="button"
                onClick={() => setMode("text")}
                className={`h-7 flex-1 rounded text-xs font-medium transition ${
                  mode === "text"
                    ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-text-primary)] shadow-2xs"
                    : "text-[var(--lm-text-secondary)]"
                }`}
              >
                群发文字
              </button>
              <button
                type="button"
                onClick={() => setMode("file")}
                className={`h-7 flex-1 rounded text-xs font-medium transition ${
                  mode === "file"
                    ? "bg-[var(--lm-surface-elevated)] text-[var(--lm-text-primary)] shadow-2xs"
                    : "text-[var(--lm-text-secondary)]"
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
                className="flex-1 resize-none rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] p-3 text-xs leading-relaxed text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
              />
            ) : (
              <div
                className={`relative flex flex-1 flex-col items-center justify-center rounded-md border border-dashed p-4 text-center transition ${
                  isModalDragging && !sending
                    ? "border-2 border-[var(--lm-brand)] bg-[var(--lm-brand-soft)]"
                    : "border-[var(--lm-border)] bg-[var(--lm-surface)]"
                }`}
              >
                {isModalDragging && !sending ? (
                  <div className="pointer-events-none flex flex-col items-center">
                    <UploadCloud
                      size={26}
                      strokeWidth={1.75}
                      className="mb-2 text-[var(--lm-brand-text)]"
                    />
                    <p className="text-xs font-medium text-[var(--lm-text-primary)]">
                      松开鼠标设为待群发文件
                    </p>
                    <p className="mt-1 text-[11px] text-[var(--lm-text-secondary)]">
                      支持单个本地文件
                    </p>
                  </div>
                ) : (
                  <>
                    <FileUp
                      size={22}
                      strokeWidth={1.75}
                      className="mb-2 text-[var(--lm-brand-text)]"
                    />
                    {filePath ? (
                      <p
                        title={filePath}
                        className="mb-3 max-w-full truncate font-mono text-xs text-[var(--lm-text-primary)]"
                      >
                        {filePath}
                      </p>
                    ) : (
                      <p className="mb-3 text-xs text-[var(--lm-text-muted)]">
                        选择本地文件，分别加入每位在线同事的独立传输队列
                      </p>
                    )}
                    <button
                      type="button"
                      onClick={() => void handlePickFile()}
                      className="inline-flex h-8 items-center gap-1.5 rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-3 text-xs font-medium text-[var(--lm-text-primary)] hover:bg-[var(--lm-hover)]"
                    >
                      选择本地文件...
                    </button>
                    <p className="mt-2.5 text-[11px] text-[var(--lm-text-muted)]">
                      支持拖拽文件至此，或按 Ctrl+V 粘贴文件 / 截图
                    </p>
                  </>
                )}
              </div>
            )}

            {result ? (
              <div className="mt-3 max-h-36 overflow-y-auto rounded-md bg-[var(--lm-surface)] p-2.5 text-xs">
                <div className="mb-1.5 font-medium text-[var(--lm-text-primary)]">
                  本次投递明细
                </div>
                <div className="space-y-1">
                  {result.outcomes.map((o) => (
                    <div
                      key={o.user_id}
                      className="flex items-center justify-between gap-2 text-[11px]"
                    >
                      <span className="truncate text-[var(--lm-text-primary)]">
                        {o.display_name}
                      </span>
                      <span
                        className={
                          o.status === "failed"
                            ? "text-[#D83931] dark:text-[#FF827D]"
                            : "text-[#1D7F14] dark:text-[#6CD368]"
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

        <div className="flex h-13 shrink-0 items-center justify-end gap-2 border-t border-[var(--lm-border)] px-5">
          <button
            type="button"
            onClick={onClose}
            className="inline-flex h-8 items-center justify-center rounded-md border border-[var(--lm-border)] px-3.5 text-xs text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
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
            className="inline-flex h-8 items-center gap-1.5 rounded-md bg-[var(--lm-brand)] px-4 text-xs font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
          >
            <Send size={13} strokeWidth={1.75} />
            {sending ? "发送中..." : `独立发送给 ${selected.length} 人`}
          </button>
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// 2. Create Group Modal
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
  useEscapeClose(true, onClose, !busy);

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
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4"
      onClick={() => {
        if (!busy) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        className="w-full max-w-md overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex h-13 items-center justify-between border-b border-[var(--lm-border)] px-5">
          <div className="flex items-center gap-2">
            <Users
              size={16}
              strokeWidth={1.75}
              className="text-[var(--lm-brand-text)]"
            />
            <h2 className="text-sm font-semibold text-[var(--lm-text-primary)]">
              新建局域网群聊
            </h2>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
            aria-label="关闭"
          >
            <X size={16} strokeWidth={1.75} />
          </button>
        </div>

        <div className="space-y-4 p-5">
          <label className="block">
            <span className="mb-1.5 block text-xs font-medium text-[var(--lm-text-secondary)]">
              群聊名称
            </span>
            <input
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="例如：结构施工图协同组"
              maxLength={40}
              className="h-9 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-3 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none"
            />
          </label>

          <div>
            <div className="mb-1.5 text-xs font-medium text-[var(--lm-text-secondary)]">
              邀请初始成员（已选 {selected.length} 人）
            </div>
            <div className="max-h-56 space-y-0.5 overflow-y-auto rounded-md border border-[var(--lm-border)] p-1.5">
              {candidates.length === 0 ? (
                <div className="py-6 text-center text-xs text-[var(--lm-text-muted)]">
                  当前未发现其他局域网同事，可先建群后续邀请
                </div>
              ) : (
                candidates.map((peer) => {
                  const checked = selected.includes(peer.user_id);
                  return (
                    <button
                      key={peer.user_id}
                      type="button"
                      onClick={() => toggle(peer.user_id)}
                      className={`flex w-full items-center gap-2.5 rounded-md px-2 py-1.5 text-left text-xs transition ${
                        checked
                          ? "bg-[var(--lm-active-row)]"
                          : "hover:bg-[var(--lm-surface)]"
                      }`}
                    >
                      <span
                        className={`inline-flex h-4 w-4 shrink-0 items-center justify-center rounded border ${
                          checked
                            ? "border-[var(--lm-brand)] bg-[var(--lm-brand)] text-[var(--lm-brand-fg)]"
                            : "border-[var(--lm-border)]"
                        }`}
                      >
                        {checked ? <Check size={11} strokeWidth={2.25} /> : null}
                      </span>
                      <Avatar
                        name={peerLabel(peer)}
                        avatarHash={peer.avatar_hash}
                        size="sm"
                        online={peer.is_online}
                        presence={peer.presence}
                        showPresenceDot
                      />
                      <span className="truncate font-medium text-[var(--lm-text-primary)]">
                        {peerLabel(peer)}
                      </span>
                    </button>
                  );
                })
              )}
            </div>
          </div>
        </div>

        <div className="flex h-13 items-center justify-end gap-2 border-t border-[var(--lm-border)] px-5">
          <button
            type="button"
            onClick={onClose}
            className="inline-flex h-8 items-center justify-center rounded-md border border-[var(--lm-border)] px-3.5 text-xs text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
          >
            取消
          </button>
          <button
            type="button"
            disabled={busy || !name.trim()}
            onClick={() => void handleCreate()}
            className="inline-flex h-8 items-center justify-center rounded-md bg-[var(--lm-brand)] px-4 text-xs font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
          >
            {busy ? "创建中..." : "创建群聊"}
          </button>
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// 3. Group Announcement & Members Modal
// ---------------------------------------------------------------------------

interface GroupManageModalProps {
  group: GroupDto;
  selfUserId: string;
  peers: PeerDto[];
  initialTab?: "profile" | "announcement" | "members";
  onClose: () => void;
  onPreviewAvatar?: (target: AvatarPreviewTarget) => void;
  onUpdated: () => Promise<void>;
  onMentionMember?: (userId: string, displayName: string) => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

const utf8Encoder = new TextEncoder();
const MAX_GROUP_NAME_BYTES = 64;
const MAX_GROUP_DESC_BYTES = 512;

export function GroupManageModal({
  group,
  selfUserId,
  peers,
  initialTab = "profile",
  onClose,
  onPreviewAvatar,
  onUpdated,
  onMentionMember,
  onNotify,
}: GroupManageModalProps) {
  const [tab, setTab] = useState<"profile" | "announcement" | "members">(
    initialTab,
  );
  const [groupName, setGroupName] = useState(group.name);
  const [description, setDescription] = useState(group.description);
  const [pendingAvatar, setPendingAvatar] = useState<{
    bytes: number[];
    previewUrl: string;
  } | null>(null);
  const [clearAvatarPending, setClearAvatarPending] = useState(false);
  const [cropOpen, setCropOpen] = useState(false);
  const [announcement, setAnnouncement] = useState(group.announcement);
  const [selectedMembers, setSelectedMembers] = useState<string[]>(
    group.members.map((m) => m.user_id),
  );
  const [busy, setBusy] = useState(false);
  const lastSyncedProfileRef = useRef({
    groupId: group.group_id,
    name: group.name,
    description: group.description,
  });
  const profileDraftRef = useRef({
    groupName,
    description,
    pendingAvatar,
    clearAvatarPending,
  });
  useEscapeClose(true, onClose, !busy && !cropOpen);

  useEffect(() => {
    profileDraftRef.current = {
      groupName,
      description,
      pendingAvatar,
      clearAvatarPending,
    };
  }, [groupName, description, pendingAvatar, clearAvatarPending]);

  useEffect(() => {
    const prev = lastSyncedProfileRef.current;
    const isGroupSwitch = prev.groupId !== group.group_id;
    const draft = profileDraftRef.current;
    const hasUnsavedChanges =
      draft.groupName !== prev.name ||
      draft.description !== prev.description ||
      draft.pendingAvatar !== null ||
      draft.clearAvatarPending;

    if (isGroupSwitch || !hasUnsavedChanges) {
      setGroupName(group.name);
      setDescription(group.description);
      setPendingAvatar(null);
      setClearAvatarPending(false);
      lastSyncedProfileRef.current = {
        groupId: group.group_id,
        name: group.name,
        description: group.description,
      };
    }
  }, [group.group_id, group.name, group.description, group.avatar_hash]);

  const isOwner = group.owner_uid === selfUserId;
  const selectablePeers = useMemo(
    () => peers.filter((p) => !p.is_self && !p.is_blocked),
    [peers],
  );

  const trimmedName = groupName.trim();
  const trimmedDesc = description.trim();
  const nameByteLen = utf8Encoder.encode(trimmedName).length;
  const descByteLen = utf8Encoder.encode(trimmedDesc).length;
  const effectiveAvatarHash = clearAvatarPending ? null : group.avatar_hash;
  const hasVisibleAvatar = Boolean(pendingAvatar || effectiveAvatarHash);
  const profileDirty =
    trimmedName !== group.name ||
    trimmedDesc !== group.description ||
    pendingAvatar !== null ||
    (clearAvatarPending && Boolean(group.avatar_hash));
  const profileValid =
    trimmedName.length > 0 &&
    nameByteLen <= MAX_GROUP_NAME_BYTES &&
    descByteLen <= MAX_GROUP_DESC_BYTES;

  const handleSaveProfile = async () => {
    if (!isOwner || !profileDirty || !profileValid) return;
    setBusy(true);
    try {
      await limesApi.updateGroupProfile({
        groupId: group.group_id,
        name: trimmedName !== group.name ? trimmedName : null,
        description: trimmedDesc !== group.description ? trimmedDesc : null,
        avatarBytes: pendingAvatar ? pendingAvatar.bytes : null,
        clearAvatar: clearAvatarPending && !pendingAvatar ? true : null,
      });
      await onUpdated();
      onNotify("群资料已更新并同步");
      onClose();
    } catch (err) {
      onNotify(`保存群资料失败：${String(err)}`, "error");
    } finally {
      setBusy(false);
    }
  };

  const handlePublishAnnouncement = async () => {
    if (!announcement.trim()) return;
    setBusy(true);
    try {
      await limesApi.publishGroupAnnouncement(
        group.group_id,
        announcement.trim(),
      );
      await onUpdated();
      onNotify("已发布并置顶群公告");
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
      onNotify("群成员名单已更新");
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
      onNotify(n > 0 ? `已补齐 ${n} 条离线消息` : "当前群消息已是最新");
    } catch (err) {
      onNotify(`同步失败：${String(err)}`, "error");
    } finally {
      setBusy(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4"
      onClick={() => {
        if (!busy && !cropOpen) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        className="w-full max-w-lg overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex h-13 items-center justify-between border-b border-[var(--lm-border)] px-5">
          <div className="min-w-0">
            <h2 className="truncate text-sm font-semibold text-[var(--lm-text-primary)]">
              {group.name}
            </h2>
            <p className="text-[11px] text-[var(--lm-text-muted)]">
              {group.members.length} 人 · v{group.member_version}
            </p>
          </div>
          <div className="flex shrink-0 items-center gap-1.5">
            <button
              type="button"
              disabled={busy}
              onClick={() => void handleSyncGroup()}
              className="inline-flex h-7 shrink-0 items-center gap-1 whitespace-nowrap rounded-md border border-[var(--lm-border)] px-2.5 text-xs text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
            >
              <RefreshCw size={12} strokeWidth={1.75} />
              补齐消息
            </button>
            <button
              type="button"
              onClick={onClose}
              className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
              aria-label="关闭"
            >
              <X size={16} strokeWidth={1.75} />
            </button>
          </div>
        </div>

        <div className="flex gap-1 border-b border-[var(--lm-border)] px-5 pt-2">
          {(
            [
              { id: "profile", label: "群资料" },
              { id: "announcement", label: "群公告" },
              { id: "members", label: `群成员 (${group.members.length})` },
            ] as const
          ).map((t) => (
            <button
              key={t.id}
              type="button"
              onClick={() => setTab(t.id)}
              className={`border-b-2 px-3 pb-2 text-xs font-medium transition ${
                tab === t.id
                  ? "border-[var(--lm-brand)] text-[var(--lm-brand-text)]"
                  : "border-transparent text-[var(--lm-text-secondary)] hover:text-[var(--lm-text-primary)]"
              }`}
            >
              {t.label}
            </button>
          ))}
        </div>

        {tab === "profile" ? (
          <div className="space-y-4 p-5">
            <div className="flex items-center gap-4">
              {effectiveAvatarHash && !pendingAvatar && onPreviewAvatar ? (
                <button
                  type="button"
                  title="点击查看大图"
                  onClick={() =>
                    onPreviewAvatar({
                      avatarHash: effectiveAvatarHash,
                      displayName: group.name,
                      subtitle: group.description || null,
                    })
                  }
                  className="inline-flex shrink-0 rounded-full transition hover:ring-2 hover:ring-[var(--lm-brand)]/30 focus:outline-none"
                >
                  <Avatar
                    name={trimmedName || group.name}
                    avatarHash={effectiveAvatarHash}
                    size="lg"
                    variant="group"
                    online
                  />
                </button>
              ) : (
                <Avatar
                  name={trimmedName || group.name}
                  avatarHash={effectiveAvatarHash}
                  avatarSrc={pendingAvatar?.previewUrl ?? null}
                  size="lg"
                  variant="group"
                  online
                />
              )}

              <div className="min-w-0 flex-1 space-y-2">
                <div className="text-xs font-medium text-[var(--lm-text-primary)]">
                  群头像
                </div>
                {isOwner ? (
                  <div className="flex flex-wrap items-center gap-2">
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => setCropOpen(true)}
                      className="inline-flex h-8 items-center gap-1.5 rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-3 text-xs font-medium text-[var(--lm-text-primary)] transition hover:bg-[var(--lm-hover)] disabled:opacity-45"
                    >
                      <Camera size={14} strokeWidth={1.75} />
                      更换群头像
                    </button>
                    {hasVisibleAvatar ? (
                      <button
                        type="button"
                        disabled={busy}
                        onClick={() => {
                          setPendingAvatar(null);
                          setClearAvatarPending(true);
                        }}
                        className="inline-flex h-8 items-center gap-1.5 rounded-md border border-[var(--lm-border)] px-3 text-xs text-[var(--lm-text-secondary)] transition hover:bg-[var(--lm-hover)] hover:text-[#D83931] disabled:opacity-45"
                      >
                        <Trash2 size={14} strokeWidth={1.75} />
                        清除群头像
                      </button>
                    ) : null}
                  </div>
                ) : (
                  <p className="text-[11px] text-[var(--lm-text-muted)]">
                    {effectiveAvatarHash
                      ? "点击群头像可查看大图"
                      : "未设置自定义群头像"}
                  </p>
                )}
              </div>
            </div>

            <label className="block space-y-1.5">
              <div className="flex items-center justify-between gap-2">
                <span className="text-xs font-medium text-[var(--lm-text-secondary)]">
                  群名称
                </span>
                {isOwner ? (
                  <span
                    className={`text-[11px] tabular-nums ${
                      nameByteLen > MAX_GROUP_NAME_BYTES
                        ? "text-[#D83931]"
                        : "text-[var(--lm-text-muted)]"
                    }`}
                  >
                    {nameByteLen}/{MAX_GROUP_NAME_BYTES} 字节
                  </span>
                ) : null}
              </div>
              <input
                value={groupName}
                onChange={(e) => setGroupName(e.target.value)}
                readOnly={!isOwner}
                placeholder="请输入群名称"
                className="h-9 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-3 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none read-only:cursor-default"
              />
            </label>

            <label className="block space-y-1.5">
              <div className="flex items-center justify-between gap-2">
                <span className="text-xs font-medium text-[var(--lm-text-secondary)]">
                  群描述
                </span>
                {isOwner ? (
                  <span
                    className={`text-[11px] tabular-nums ${
                      descByteLen > MAX_GROUP_DESC_BYTES
                        ? "text-[#D83931]"
                        : "text-[var(--lm-text-muted)]"
                    }`}
                  >
                    {descByteLen}/{MAX_GROUP_DESC_BYTES} 字节
                  </span>
                ) : null}
              </div>
              <textarea
                value={description}
                onChange={(e) => setDescription(e.target.value)}
                readOnly={!isOwner}
                rows={4}
                placeholder={
                  isOwner ? "介绍一下群聊用途或协作范围..." : "暂无群描述"
                }
                className="w-full resize-none rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] p-3 text-xs leading-relaxed text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none read-only:cursor-default"
              />
            </label>

            <div className="flex items-center justify-between gap-2 pt-1">
              <span className="text-[11px] text-[var(--lm-text-muted)]">
                {isOwner
                  ? nameByteLen > MAX_GROUP_NAME_BYTES
                    ? "群名称超出 64 字节限制"
                    : descByteLen > MAX_GROUP_DESC_BYTES
                      ? "群描述超出 512 字节限制"
                      : "修改后将自动同步给所有群成员"
                  : "仅群主可修改群资料"}
              </span>
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  onClick={onClose}
                  className="inline-flex h-8 items-center rounded-md border border-[var(--lm-border)] px-3.5 text-xs text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                >
                  {isOwner ? "取消" : "关闭"}
                </button>
                {isOwner ? (
                  <button
                    type="button"
                    disabled={busy || !profileDirty || !profileValid}
                    onClick={() => void handleSaveProfile()}
                    className="inline-flex h-8 items-center rounded-md bg-[var(--lm-brand)] px-4 text-xs font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
                  >
                    {busy ? "保存中..." : "保存群资料"}
                  </button>
                ) : null}
              </div>
            </div>
          </div>
        ) : tab === "announcement" ? (
          <div className="space-y-4 p-5">
            <textarea
              value={announcement}
              onChange={(e) => setAnnouncement(e.target.value)}
              readOnly={!isOwner}
              maxLength={1000}
              rows={5}
              placeholder={
                isOwner
                  ? "输入群公告内容，发布后置顶于聊天顶部并联动成员已读回执..."
                  : "暂无群公告"
              }
              className="w-full resize-none rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] p-3 text-xs leading-relaxed text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:bg-[var(--lm-canvas-bg)] focus:outline-none read-only:cursor-default"
            />
            <div className="flex items-center justify-between gap-2">
              <span className="text-[11px] text-[var(--lm-text-muted)]">
                {isOwner ? `${announcement.length}/1000` : "仅群主可编辑并发布群公告"}
              </span>
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  onClick={onClose}
                  className="inline-flex h-8 items-center rounded-md border border-[var(--lm-border)] px-3.5 text-xs text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                >
                  {isOwner ? "取消" : "关闭"}
                </button>
                {isOwner ? (
                  <button
                    type="button"
                    disabled={busy || !announcement.trim()}
                    onClick={() => void handlePublishAnnouncement()}
                    className="inline-flex h-8 items-center rounded-md bg-[var(--lm-brand)] px-4 text-xs font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
                  >
                    {busy ? "发布中..." : "发布并置顶"}
                  </button>
                ) : null}
              </div>
            </div>
          </div>
        ) : (
          <div className="space-y-4 p-5">
            <div className="max-h-60 space-y-1 overflow-y-auto">
              {group.members.map((m) => {
                const peer = peers.find((p) => p.user_id === m.user_id);
                const memberName = peer ? peerLabel(peer) : m.display_name;
                return (
                <div
                  key={m.user_id}
                  className="flex items-center justify-between gap-2 rounded-md bg-[var(--lm-surface)] px-3 py-2 text-xs"
                >
                  <div className="flex min-w-0 items-center gap-2.5">
                    <Avatar
                      name={memberName}
                      avatarHash={peer?.avatar_hash ?? null}
                      size="sm"
                      online={peer?.is_online ?? false}
                      presence={peer?.presence ?? "online"}
                      showPresenceDot={Boolean(peer)}
                    />
                    <span className="truncate font-medium text-[var(--lm-text-primary)]">
                      {memberName}
                    </span>
                    {m.role === "owner" ? (
                      <span className="shrink-0 rounded bg-[var(--lm-brand-soft)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--lm-brand-text)]">
                        群主
                      </span>
                    ) : null}
                  </div>
                  <div className="flex shrink-0 items-center gap-2">
                    {onMentionMember && m.user_id !== selfUserId ? (
                      <button
                        type="button"
                        onClick={() => {
                          onMentionMember(m.user_id, memberName);
                          onClose();
                        }}
                        className="inline-flex h-6 shrink-0 items-center gap-0.5 rounded px-1.5 text-[11px] font-medium text-[var(--lm-brand-text)] transition hover:bg-[var(--lm-brand-soft)]"
                      >
                        <AtSign size={11} strokeWidth={1.75} />
                        提及 TA
                      </button>
                    ) : null}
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
                        className={`shrink-0 text-[11px] font-medium ${
                          selectedMembers.includes(m.user_id)
                            ? "text-[#D83931] hover:underline dark:text-[#FF827D]"
                            : "text-[#1D7F14] hover:underline dark:text-[#6CD368]"
                        }`}
                      >
                        {selectedMembers.includes(m.user_id) ? "移出" : "撤销"}
                      </button>
                    ) : null}
                  </div>
                </div>
                );
              })}
            </div>

            {isOwner && selectablePeers.length > 0 ? (
              <div>
                <div className="mb-1.5 text-[11px] text-[var(--lm-text-muted)]">
                  勾选邀请同事入群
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
                          className={`inline-flex h-7 items-center gap-1 rounded-md border px-2 text-xs transition ${
                            added
                              ? "border-[var(--lm-brand)] bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                              : "border-[var(--lm-border)] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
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
                  className="inline-flex h-8 items-center rounded-md border border-[var(--lm-border)] px-3.5 text-xs text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
                >
                  关闭
                </button>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void handleSaveMembers()}
                  className="inline-flex h-8 items-center rounded-md bg-[var(--lm-brand)] px-4 text-xs font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
                >
                  {busy ? "保存中..." : "保存成员"}
                </button>
              </div>
            ) : null}
          </div>
        )}
      </div>

      {cropOpen ? (
        <AvatarCropModal
          title="更换群头像"
          displayName={trimmedName || group.name}
          onConfirm={async (bytes, previewUrl) => {
            setPendingAvatar({ bytes, previewUrl });
            setClearAvatarPending(false);
          }}
          onClose={() => setCropOpen(false)}
          onNotify={onNotify}
        />
      ) : null}
    </div>
  );
}

// ---------------------------------------------------------------------------
// 4. Forward Message Modal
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
  useEscapeClose(true, onClose, !busy);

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
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4"
      onClick={() => {
        if (!busy) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        className="w-full max-w-md overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex h-13 items-center justify-between border-b border-[var(--lm-border)] px-5">
          <div className="flex items-center gap-2">
            <Forward
              size={16}
              strokeWidth={1.75}
              className="text-[var(--lm-brand-text)]"
            />
            <h2 className="text-sm font-semibold text-[var(--lm-text-primary)]">
              转发给
            </h2>
          </div>
          <button
            type="button"
            disabled={busy}
            onClick={onClose}
            className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] disabled:opacity-40"
            aria-label="关闭"
          >
            <X size={16} strokeWidth={1.75} />
          </button>
        </div>

        <div className="space-y-3 p-5">
          <div className="rounded-md bg-[var(--lm-surface)] px-3 py-2 text-xs text-[var(--lm-text-secondary)]">
            <span className="line-clamp-2 [overflow-wrap:anywhere]">{previewText}</span>
          </div>

          <div className="max-h-60 space-y-0.5 overflow-y-auto">
            {conversations.map((c) => {
              const checked = selected.includes(c.conv_id);
              return (
                <button
                  key={c.conv_id}
                  type="button"
                  onClick={() => toggle(c.conv_id)}
                  className={`flex w-full items-center gap-2.5 rounded-md px-2 py-1.5 text-left text-xs transition ${
                    checked
                      ? "bg-[var(--lm-active-row)]"
                      : "hover:bg-[var(--lm-surface)]"
                  }`}
                >
                  <span
                    className={`inline-flex h-4 w-4 shrink-0 items-center justify-center rounded border ${
                      checked
                        ? "border-[var(--lm-brand)] bg-[var(--lm-brand)] text-[var(--lm-brand-fg)]"
                        : "border-[var(--lm-border)]"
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
                  <span className="truncate font-medium text-[var(--lm-text-primary)]">
                    {c.title}
                  </span>
                </button>
              );
            })}
          </div>
        </div>

        <div className="flex h-13 items-center justify-end gap-2 border-t border-[var(--lm-border)] px-5">
          <button
            type="button"
            onClick={onClose}
            className="inline-flex h-8 items-center rounded-md border border-[var(--lm-border)] px-3.5 text-xs text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
          >
            取消
          </button>
          <button
            type="button"
            disabled={busy || selected.length === 0}
            onClick={() => void handleConfirm()}
            className="inline-flex h-8 items-center rounded-md bg-[var(--lm-brand)] px-4 text-xs font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
          >
            {busy ? "转发中..." : `确认转发 (${selected.length})`}
          </button>
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// 5. Drag-Drop Confirmation Modal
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
  useEscapeClose(true, onCancel, !sending);
  const totalFiles = items.reduce((acc, i) => acc + i.file_count, 0);
  const totalBytes = items.reduce((acc, i) => acc + i.total_bytes, 0);
  const hasDir = items.some((i) => i.is_dir);

  const handleConfirm = async () => {
    if (sending) return;
    setSending(true);
    try {
      await onConfirm();
    } catch {
      // Caller notifies user
    } finally {
      setSending(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4"
      onClick={() => {
        if (!sending) onCancel();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        className="w-full max-w-md overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex h-13 items-center justify-between gap-2 border-b border-[var(--lm-border)] px-5">
          <div className="flex min-w-0 items-center gap-2">
            {hasDir ? (
              <AlertTriangle
                size={16}
                strokeWidth={1.75}
                className="shrink-0 text-[#E37318] dark:text-[#FFB156]"
              />
            ) : (
              <FileUp
                size={16}
                strokeWidth={1.75}
                className="shrink-0 text-[var(--lm-brand-text)]"
              />
            )}
            <h2 className="min-w-0 truncate text-sm font-semibold text-[var(--lm-text-primary)]">
              发送给「{targetTitle}」
            </h2>
          </div>
          <button
            type="button"
            disabled={sending}
            onClick={onCancel}
            className="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] disabled:opacity-40"
            aria-label="取消"
          >
            <X size={16} strokeWidth={1.75} />
          </button>
        </div>

        <div className="space-y-3 p-5">
          <div className="rounded-md bg-[var(--lm-brand-soft)] px-3 py-2 text-xs text-[var(--lm-text-primary)] tabular-nums">
            共 <span className="font-semibold">{totalFiles}</span> 个文件，总计{" "}
            <span className="font-semibold">{formatBytes(totalBytes)}</span>
            {hasDir ? "（保留原目录结构）" : ""}
          </div>

          <div className="max-h-52 space-y-1 overflow-y-auto">
            {items.map((item) => (
              <div
                key={item.path}
                className="flex items-center justify-between gap-3 rounded-md bg-[var(--lm-surface)] px-3 py-2 text-xs"
              >
                <div className="flex min-w-0 items-center gap-2">
                  {item.is_dir ? (
                    <Folder
                      size={15}
                      strokeWidth={1.75}
                      className="shrink-0 text-[#E37318]"
                    />
                  ) : item.is_image ? (
                    <ImageIcon
                      size={15}
                      strokeWidth={1.75}
                      className="shrink-0 text-[var(--lm-brand-text)]"
                    />
                  ) : (
                    <FileText
                      size={15}
                      strokeWidth={1.75}
                      className="shrink-0 text-[var(--lm-text-secondary)]"
                    />
                  )}
                  <span className="truncate font-medium text-[var(--lm-text-primary)]">
                    {item.name}
                  </span>
                </div>
                <span className="shrink-0 text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                  {item.is_dir
                    ? `${item.file_count} 项 · ${formatBytes(item.total_bytes)}`
                    : formatBytes(item.total_bytes)}
                </span>
              </div>
            ))}
          </div>
        </div>

        <div className="flex h-13 items-center justify-end gap-2 border-t border-[var(--lm-border)] px-5">
          <button
            type="button"
            onClick={onCancel}
            className="inline-flex h-8 items-center rounded-md border border-[var(--lm-border)] px-3.5 text-xs text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
          >
            取消
          </button>
          <button
            type="button"
            disabled={sending}
            onClick={() => void handleConfirm()}
            className="inline-flex h-8 items-center gap-1.5 rounded-md bg-[var(--lm-brand)] px-4 text-xs font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
          >
            <Send size={13} strokeWidth={1.75} />
            {sending ? "发送中..." : "确认发送"}
          </button>
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// 6. Ctrl+V Clipboard Image Preview Modal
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
      if (e.key === "Escape") {
        if (!sending) onCancel();
        return;
      }
      if (e.key === "Enter" && !sending) {
        const activeTag = document.activeElement?.tagName;
        if (activeTag === "BUTTON") return;
        e.preventDefault();
        setSending(true);
        void onConfirm()
          .catch(() => {})
          .finally(() => setSending(false));
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onCancel, onConfirm, sending]);

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4"
      onClick={() => {
        if (!sending) onCancel();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        className="w-full max-w-md overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex h-13 items-center justify-between gap-2 border-b border-[var(--lm-border)] px-5">
          <div className="flex min-w-0 items-center gap-2">
            <ImageIcon
              size={16}
              strokeWidth={1.75}
              className="shrink-0 text-[var(--lm-brand-text)]"
            />
            <h2 className="min-w-0 truncate text-sm font-semibold text-[var(--lm-text-primary)]">
              发送图片给「{targetTitle}」
            </h2>
          </div>
          <button
            type="button"
            onClick={onCancel}
            className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
            aria-label="取消"
          >
            <X size={16} strokeWidth={1.75} />
          </button>
        </div>

        <div className="p-5">
          <div className="flex max-h-72 items-center justify-center overflow-hidden rounded-lg bg-[var(--lm-surface)] p-2">
            <img
              src={previewUrl}
              alt={fileName}
              className="max-h-64 rounded object-contain"
            />
          </div>
          <div className="mt-2.5 flex items-center justify-between text-xs text-[var(--lm-text-muted)] tabular-nums">
            <span className="truncate">{fileName}</span>
            <span className="shrink-0">{formatBytes(sizeBytes)}</span>
          </div>
        </div>

        <div className="flex h-13 items-center justify-end gap-2 border-t border-[var(--lm-border)] px-5">
          <button
            type="button"
            onClick={onCancel}
            className="inline-flex h-8 items-center rounded-md border border-[var(--lm-border)] px-3.5 text-xs text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
          >
            取消
          </button>
          <button
            type="button"
            disabled={sending}
            onClick={() => {
              if (sending) return;
              setSending(true);
              void onConfirm()
                .catch(() => {})
                .finally(() => setSending(false));
            }}
            className="inline-flex h-8 items-center gap-1.5 rounded-md bg-[var(--lm-brand)] px-4 text-xs font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
          >
            {sending ? "发送中..." : "发送图片 (Enter)"}
          </button>
        </div>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------
// 7. Group Read Receipts Modal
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
  useEscapeClose(true, onClose, true);
  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4"
      onClick={onClose}
    >
      <div
        role="dialog"
        aria-modal="true"
        className="w-full max-w-md overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex h-12 items-center justify-between border-b border-[var(--lm-border)] px-5">
          <h2 className="text-sm font-semibold text-[var(--lm-text-primary)]">
            消息已读状态
          </h2>
          <button
            type="button"
            onClick={onClose}
            className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
            aria-label="关闭"
          >
            <X size={16} strokeWidth={1.75} />
          </button>
        </div>

        {loading || !status ? (
          <div className="py-12 text-center text-xs text-[var(--lm-text-muted)]">
            正在读取已读统计...
          </div>
        ) : (
          <div className="grid grid-cols-1 divide-y divide-[var(--lm-border)] sm:grid-cols-2 sm:divide-x sm:divide-y-0">
            <div className="p-4">
              <div className="mb-2 text-xs font-medium text-[#1D7F14] tabular-nums dark:text-[#6CD368]">
                已读 ({status.read_count})
              </div>
              <div className="max-h-60 space-y-1.5 overflow-y-auto">
                {status.read_members.length === 0 ? (
                  <p className="text-[11px] text-[var(--lm-text-muted)]">
                    暂无已读
                  </p>
                ) : (
                  status.read_members.map((m) => (
                    <div
                      key={m.user_id}
                      className="flex items-center justify-between gap-2 text-xs"
                    >
                      <span className="truncate text-[var(--lm-text-primary)]">
                        {m.display_name}
                      </span>
                      <span className="shrink-0 text-[10px] text-[var(--lm-text-muted)] tabular-nums">
                        {m.read_at ? formatShortTime(m.read_at) : ""}
                      </span>
                    </div>
                  ))
                )}
              </div>
            </div>

            <div className="p-4">
              <div className="mb-2 text-xs font-medium text-[var(--lm-text-secondary)] tabular-nums">
                未读 ({status.unread_count})
              </div>
              <div className="max-h-60 space-y-1.5 overflow-y-auto">
                {status.unread_members.length === 0 ? (
                  <p className="text-[11px] text-[#1D7F14] dark:text-[#6CD368]">
                    全部已读
                  </p>
                ) : (
                  status.unread_members.map((m) => (
                    <div
                      key={m.user_id}
                      className="truncate text-xs text-[var(--lm-text-secondary)]"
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
// 8. Global Search Placeholder Modal (Ctrl+K)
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
      className="fixed inset-0 z-50 flex items-start justify-center bg-black/35 p-4 pt-20"
      onClick={onClose}
    >
      <div
        className="w-full max-w-lg overflow-hidden rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex h-12 items-center gap-2.5 border-b border-[var(--lm-border)] px-4">
          <Search
            size={15}
            strokeWidth={1.75}
            className="text-[var(--lm-text-muted)]"
          />
          <input
            autoFocus
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="搜索会话名称..."
            className="flex-1 bg-transparent text-xs text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:outline-none"
          />
          <kbd className="rounded bg-[var(--lm-surface)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--lm-text-muted)]">
            Esc
          </kbd>
        </div>

        <div className="p-2.5">
          <div className="mb-1.5 flex flex-wrap items-center justify-between gap-2 px-2 text-[11px] text-[var(--lm-text-muted)]">
            <span>最近会话</span>
            <span className="inline-flex items-center gap-1 text-[var(--lm-text-muted)]">
              <CalendarSearch size={12} strokeWidth={1.75} />
              按会话名快速切换
            </span>
          </div>
          <div className="max-h-60 space-y-0.5 overflow-y-auto">
            {matches.length === 0 ? (
              <div className="py-6 text-center text-xs text-[var(--lm-text-muted)]">
                未找到匹配的会话
              </div>
            ) : (
              matches.map((c) => (
              <button
                key={c.conv_id}
                type="button"
                onClick={() => {
                  onSelectConversation(c.conv_id);
                  onClose();
                }}
                className="flex w-full items-center justify-between rounded-md px-2.5 py-2 text-left text-xs hover:bg-[var(--lm-surface)]"
              >
                <span className="truncate font-medium text-[var(--lm-text-primary)]">
                  {c.title}
                </span>
                <span className="ml-3 truncate text-[11px] text-[var(--lm-text-muted)]">
                  {c.last_msg_preview || "打开会话"}
                </span>
              </button>
              ))
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
