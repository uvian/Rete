import { useMemo, useState } from "react";
import {
  BookMarked,
  Copy,
  Edit3,
  MessageSquarePlus,
  Plus,
  Search,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import type { QuickPhraseDto } from "../../types/limes";
import { Tooltip } from "../ui/Tooltip";
import { useEscapeClose } from "../../lib/useEscapeClose";
import { copyTextSafely } from "./ClipboardHistoryPanel";

interface QuickPhrasesPanelProps {
  phrases: QuickPhraseDto[];
  activeConvTitle: string | null;
  onSavePhrase: (payload: {
    phraseId?: string | null;
    category: string;
    title: string;
    content: string;
  }) => Promise<void>;
  onDeletePhrase: (phraseId: string) => Promise<void>;
  onSeedDefaults: () => Promise<void>;
  onUsePhrase: (phrase: QuickPhraseDto) => void;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

const SUGGESTED_CATEGORIES = ["常用", "标准回复", "工作路径", "常用信息"];

export function QuickPhrasesPanel({
  phrases,
  activeConvTitle,
  onSavePhrase,
  onDeletePhrase,
  onSeedDefaults,
  onUsePhrase,
  onNotify,
}: QuickPhrasesPanelProps) {
  const [selectedCat, setSelectedCat] = useState("全部");
  const [query, setQuery] = useState("");
  const [editorOpen, setEditorOpen] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [categoryInput, setCategoryInput] = useState("常用");
  const [titleInput, setTitleInput] = useState("");
  const [contentInput, setContentInput] = useState("");
  const [saving, setSaving] = useState(false);
  const [seeding, setSeeding] = useState(false);
  const [deletingIds, setDeletingIds] = useState<Set<string>>(() => new Set());

  useEscapeClose(editorOpen && !saving, () => setEditorOpen(false));

  const categories = useMemo(() => {
    const set = new Set<string>();
    for (const p of phrases) {
      if (p.category) set.add(p.category);
    }
    return ["全部", ...Array.from(set).sort()];
  }, [phrases]);

  const allCategoryChoices = useMemo(() => {
    const set = new Set<string>(SUGGESTED_CATEGORIES);
    for (const p of phrases) {
      if (p.category) set.add(p.category);
    }
    return Array.from(set);
  }, [phrases]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return phrases.filter((p) => {
      if (selectedCat !== "全部" && p.category !== selectedCat) return false;
      if (!q) return true;
      return (
        p.title.toLowerCase().includes(q) ||
        p.content.toLowerCase().includes(q) ||
        p.category.toLowerCase().includes(q)
      );
    });
  }, [phrases, selectedCat, query]);

  const openCreate = () => {
    setEditingId(null);
    setCategoryInput(selectedCat !== "全部" ? selectedCat : "常用");
    setTitleInput("");
    setContentInput("");
    setEditorOpen(true);
  };

  const openEdit = (p: QuickPhraseDto) => {
    setEditingId(p.phrase_id);
    setCategoryInput(p.category || "常用");
    setTitleInput(p.title);
    setContentInput(p.content);
    setEditorOpen(true);
  };

  const handleSubmit = async () => {
    if (!contentInput.trim() || saving) return;
    setSaving(true);
    try {
      await onSavePhrase({
        phraseId: editingId,
        category: categoryInput.trim() || "常用",
        title: titleInput.trim(),
        content: contentInput.trim(),
      });
      setEditorOpen(false);
    } finally {
      setSaving(false);
    }
  };

  const handleSeed = async () => {
    if (seeding) return;
    setSeeding(true);
    try {
      await onSeedDefaults();
    } finally {
      setSeeding(false);
    }
  };

  const handleDelete = async (phraseId: string) => {
    if (deletingIds.has(phraseId)) return;
    setDeletingIds((prev) => new Set(prev).add(phraseId));
    try {
      await onDeletePhrase(phraseId);
    } finally {
      setDeletingIds((prev) => {
        const next = new Set(prev);
        next.delete(phraseId);
        return next;
      });
    }
  };

  const handleCopy = async (content: string) => {
    try {
      await copyTextSafely(content);
      onNotify("已复制到剪贴板");
    } catch (err) {
      onNotify(`复制失败：${String(err)}`, "error");
    }
  };

  return (
    <div className="mx-auto flex h-full max-w-4xl flex-col gap-4">
      {/* Header */}
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <h2 className="text-base font-semibold text-[var(--lm-text-primary)]">
            常用短语库
          </h2>
          <p className="mt-0.5 text-xs text-[var(--lm-text-muted)]">
            按分类维护常用回复、共享路径与单位模板，在聊天输入栏可一键调出插入
          </p>
        </div>

        <button
          type="button"
          onClick={openCreate}
          className="inline-flex h-8 shrink-0 items-center gap-1.5 rounded-lg bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)]"
        >
          <Plus size={14} strokeWidth={2} />
          新建短语
        </button>
      </div>

      {/* Inline Create / Edit Panel */}
      {editorOpen ? (
        <div className="rounded-xl border border-[var(--lm-brand)]/40 bg-[var(--lm-surface-elevated)] p-4 shadow-xs">
          <div className="mb-3 flex items-center justify-between">
            <span className="text-xs font-semibold text-[var(--lm-text-primary)]">
              {editingId ? "编辑常用短语" : "新建常用短语"}
            </span>
            <button
              type="button"
              onClick={() => setEditorOpen(false)}
              className="inline-flex h-6 w-6 items-center justify-center rounded text-[var(--lm-text-muted)] hover:bg-[var(--lm-hover)]"
              aria-label="关闭"
            >
              <X size={14} strokeWidth={1.75} />
            </button>
          </div>

          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <div>
              <label className="mb-1 block text-[11px] font-medium text-[var(--lm-text-secondary)]">
                分类
              </label>
              <input
                value={categoryInput}
                onChange={(e) => setCategoryInput(e.target.value)}
                maxLength={24}
                placeholder="例如：标准回复、工作路径"
                className="h-8 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-2.5 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
              />
              <div className="mt-1.5 flex flex-wrap gap-1">
                {allCategoryChoices.map((cat) => (
                  <button
                    key={cat}
                    type="button"
                    onClick={() => setCategoryInput(cat)}
                    className={`rounded px-1.5 py-0.5 text-[10.5px] transition ${
                      categoryInput === cat
                        ? "bg-[var(--lm-brand-soft)] font-medium text-[var(--lm-brand-text)]"
                        : "bg-[var(--lm-surface)] text-[var(--lm-text-muted)] hover:text-[var(--lm-text-primary)]"
                    }`}
                  >
                    {cat}
                  </button>
                ))}
              </div>
            </div>

            <div>
              <label className="mb-1 block text-[11px] font-medium text-[var(--lm-text-secondary)]">
                标题（可选，便于快速识别）
              </label>
              <input
                value={titleInput}
                onChange={(e) => setTitleInput(e.target.value)}
                maxLength={48}
                placeholder="例如：图纸归档目录、收到核对"
                className="h-8 w-full rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] px-2.5 text-xs text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
              />
            </div>
          </div>

          <div className="mt-3">
            <label className="mb-1 block text-[11px] font-medium text-[var(--lm-text-secondary)]">
              短语正文
            </label>
            <textarea
              value={contentInput}
              onChange={(e) => setContentInput(e.target.value)}
              rows={3}
              placeholder="输入可一键复用的回复话术、共享文件夹路径或标准说明..."
              className="w-full resize-none rounded-md border border-[var(--lm-border)] bg-[var(--lm-canvas-bg)] p-2.5 text-xs leading-relaxed text-[var(--lm-text-primary)] focus:border-[var(--lm-brand)] focus:outline-none"
            />
          </div>

          <div className="mt-3 flex items-center justify-end gap-2">
            <button
              type="button"
              onClick={() => setEditorOpen(false)}
              className="inline-flex h-8 items-center rounded-md border border-[var(--lm-border)] px-3 text-xs text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)]"
            >
              取消
            </button>
            <button
              type="button"
              disabled={saving || !contentInput.trim()}
              onClick={() => void handleSubmit()}
              className="inline-flex h-8 items-center rounded-md bg-[var(--lm-brand)] px-4 text-xs font-medium text-[var(--lm-brand-fg)] transition hover:bg-[var(--lm-brand-hover)] disabled:opacity-40"
            >
              {saving ? "保存中..." : "保存短语"}
            </button>
          </div>
        </div>
      ) : null}

      {/* Filter & Search Bar */}
      <div className="flex flex-wrap items-center gap-2.5">
        <div className="relative min-w-[200px] flex-1">
          <Search
            size={14}
            strokeWidth={1.75}
            className="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-[var(--lm-text-muted)]"
          />
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="搜索短语标题、正文或分类..."
            className="h-9 w-full rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] pr-3 pl-8.5 text-xs text-[var(--lm-text-primary)] placeholder:text-[var(--lm-text-muted)] focus:border-[var(--lm-brand)] focus:outline-none"
          />
        </div>

        <div className="flex flex-wrap items-center gap-1">
          {categories.map((cat) => (
            <button
              key={cat}
              type="button"
              onClick={() => setSelectedCat(cat)}
              className={`h-8 rounded-lg px-3 text-xs font-medium transition ${
                selectedCat === cat
                  ? "bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]"
                  : "border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
              }`}
            >
              {cat}
            </button>
          ))}
        </div>
      </div>

      {/* Phrase Cards */}
      {filtered.length === 0 ? (
        <div className="flex flex-1 flex-col items-center justify-center rounded-xl border border-dashed border-[var(--lm-border)] bg-[var(--lm-surface-elevated)]/60 p-8 text-center">
          <span className="mb-3 inline-flex h-11 w-11 items-center justify-center rounded-xl bg-[var(--lm-brand-soft)] text-[var(--lm-brand-text)]">
            <BookMarked size={20} strokeWidth={1.75} />
          </span>
          <p className="text-sm font-medium text-[var(--lm-text-primary)]">
            {phrases.length === 0 ? "常用短语库为空" : "没有找到匹配的短语"}
          </p>
          <p className="mt-1 max-w-xs text-xs text-[var(--lm-text-muted)]">
            {phrases.length === 0
              ? "把高频回复、单位地址、固定共享路径存进来，聊天时点一下即可插入。"
              : "可切换其他分类或清空搜索词查看全部。"}
          </p>
          {phrases.length === 0 ? (
            <div className="mt-4 flex flex-wrap items-center justify-center gap-2">
              <button
                type="button"
                onClick={openCreate}
                className="inline-flex h-8 items-center gap-1.5 rounded-lg bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)]"
              >
                <Plus size={14} strokeWidth={2} />
                新建第一条
              </button>
              <button
                type="button"
                disabled={seeding}
                onClick={() => void handleSeed()}
                className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] px-3.5 text-xs font-medium text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)] disabled:opacity-45"
              >
                <Sparkles size={13} strokeWidth={1.75} />
                {seeding ? "导入中..." : "导入办公示例模板"}
              </button>
            </div>
          ) : null}
        </div>
      ) : (
        <div className="grid grid-cols-1 gap-2.5 pb-4 sm:grid-cols-2">
          {filtered.map((item) => (
            <div
              key={item.phrase_id}
              className="flex min-w-0 flex-col justify-between gap-2.5 rounded-xl border border-[var(--lm-border)] bg-[var(--lm-surface-elevated)] p-3.5 transition hover:border-[var(--lm-brand)]/40"
            >
              <div className="min-w-0">
                <div className="flex items-center justify-between gap-2">
                  <span className="truncate text-[13px] font-semibold text-[var(--lm-text-primary)]">
                    {item.title || "未命名短语"}
                  </span>
                  <span className="shrink-0 rounded-full bg-[var(--lm-surface)] px-2 py-0.5 text-[10.5px] font-medium text-[var(--lm-text-secondary)]">
                    {item.category}
                  </span>
                </div>
                <p className="mt-1.5 line-clamp-3 text-xs leading-relaxed whitespace-pre-wrap [overflow-wrap:anywhere] text-[var(--lm-text-secondary)]">
                  {item.content}
                </p>
              </div>

              <div className="flex items-center justify-between gap-2 border-t border-[var(--lm-border-subtle)] pt-2">
                <span className="text-[11px] text-[var(--lm-text-muted)] tabular-nums">
                  已使用 {item.use_count} 次
                </span>
                <div className="flex items-center gap-1">
                  <Tooltip label="复制内容" side="top">
                    <button
                      type="button"
                      onClick={() => void handleCopy(item.content)}
                      className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                      aria-label="复制"
                    >
                      <Copy size={13} strokeWidth={1.75} />
                    </button>
                  </Tooltip>
                  <Tooltip
                    label={
                      activeConvTitle
                        ? `插入到「${activeConvTitle}」输入框`
                        : "插入到当前聊天"
                    }
                    side="top"
                  >
                    <button
                      type="button"
                      onClick={() => onUsePhrase(item)}
                      className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-brand-soft)] hover:text-[var(--lm-brand-text)]"
                      aria-label="插入到聊天"
                    >
                      <MessageSquarePlus size={13} strokeWidth={1.75} />
                    </button>
                  </Tooltip>
                  <Tooltip label="编辑" side="top">
                    <button
                      type="button"
                      onClick={() => openEdit(item)}
                      className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-secondary)] hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
                      aria-label="编辑"
                    >
                      <Edit3 size={13} strokeWidth={1.75} />
                    </button>
                  </Tooltip>
                  <Tooltip label="删除" side="top">
                    <button
                      type="button"
                      disabled={deletingIds.has(item.phrase_id)}
                      onClick={() => void handleDelete(item.phrase_id)}
                      className="inline-flex h-7 w-7 items-center justify-center rounded-md text-[var(--lm-text-muted)] hover:bg-[#FEECEB] hover:text-[#D83931] disabled:opacity-40 dark:hover:bg-[#422325] dark:hover:text-[#FF827D]"
                      aria-label="删除"
                    >
                      <Trash2 size={13} strokeWidth={1.75} />
                    </button>
                  </Tooltip>
                </div>
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
