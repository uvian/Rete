import { useEffect, useRef, useState } from "react";
import { X } from "lucide-react";
import { isTauriRuntime, limesApi } from "../../lib/ipc";
import type {
  AppSettingsDto,
  ShortcutStatusDto,
  UpdateAppSettingsPatch,
} from "../../types/limes";

type ShortcutFieldId =
  | "quick_lock"
  | "show_main"
  | "screenshot"
  | "hide_screenshot";

function mapCodeToShortcutKey(code: string): string | null {
  if (/^Key[A-Z]$/.test(code)) {
    return code.slice(3);
  }
  if (/^Digit[0-9]$/.test(code)) {
    return code.slice(5);
  }
  if (/^F([1-9]|1[0-2])$/.test(code)) {
    return code;
  }
  if (/^Numpad[0-9]$/.test(code)) {
    return `Num${code.slice(6)}`;
  }
  switch (code) {
    case "NumpadMultiply":
      return "Num*";
    case "NumpadAdd":
      return "Num+";
    case "NumpadSubtract":
      return "Num-";
    case "NumpadDivide":
      return "Num/";
    case "NumpadDecimal":
      return "Num.";
    case "NumpadEnter":
    case "Enter":
      return "Enter";
    case "Backquote":
      return "`";
    case "Minus":
      return "-";
    case "Equal":
      return "=";
    case "BracketLeft":
      return "[";
    case "BracketRight":
      return "]";
    case "Backslash":
      return "\\";
    case "Semicolon":
      return ";";
    case "Quote":
      return "'";
    case "Comma":
      return ",";
    case "Period":
      return ".";
    case "Slash":
      return "/";
    case "PrintScreen":
      return "PrintScreen";
    case "Pause":
      return "Pause";
    case "Insert":
      return "Insert";
    case "Delete":
      return "Delete";
    case "Home":
      return "Home";
    case "End":
      return "End";
    case "PageUp":
      return "PageUp";
    case "PageDown":
      return "PageDown";
    case "ArrowLeft":
      return "Left";
    case "ArrowUp":
      return "Up";
    case "ArrowRight":
      return "Right";
    case "ArrowDown":
      return "Down";
    case "Space":
      return "Space";
    case "Tab":
      return "Tab";
    default:
      return null;
  }
}

const MODIFIER_TOKEN_RE = /^(ctrl|control|alt|shift|super|win|meta|cmd)$/i;
const STANDALONE_KEY_RE =
  /^(f([1-9]|1[0-2])|printscreen|prtsc|print|sysrq|snapshot|pause|break|pausebreak)$/i;

function isStandaloneShortcutKey(key: string): boolean {
  return STANDALONE_KEY_RE.test(key.trim());
}

/**
 * Mirrors backend `tokenize_shortcut_combo` so keys containing `+` (`Num+`, `Ctrl++`)
 * parse cleanly without breaking on naive `split("+")`.
 */
function tokenizeShortcutCombo(raw: string): string[] | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const parts: string[] = [];
  let start = 0;
  let i = 0;
  while (i < trimmed.length) {
    if (trimmed[i] === "+") {
      const seg = trimmed.slice(start, i).trim();
      const rest = trimmed.slice(i + 1).trim();
      if (!seg) {
        if (!rest) {
          parts.push("+");
          return parts;
        }
        return null;
      }
      const upper = seg.toUpperCase();
      if (upper === "NUM" || upper === "NUMPAD" || upper === "KP") {
        if (!rest) {
          parts.push(`${seg}+`);
          return parts;
        }
        return null;
      }
      parts.push(seg);
      i += 1;
      while (i < trimmed.length && /\s/.test(trimmed[i])) i += 1;
      if (i === trimmed.length) return parts;
      start = i;
      continue;
    }
    i += 1;
  }
  const tail = trimmed.slice(start).trim();
  if (tail) parts.push(tail);
  return parts;
}

function normalizeShortcutTokenForDedup(token: string): string {
  const low = token.toLowerCase();
  const map: Record<string, string> = {
    control: "ctrl",
    super: "win",
    meta: "win",
    cmd: "win",
    numpadmultiply: "num*",
    numpadadd: "num+",
    numpadsubtract: "num-",
    numpaddivide: "num/",
    numpaddecimal: "num.",
    backquote: "`",
    grave: "`",
    tilde: "`",
    "~": "`",
    minus: "-",
    underscore: "-",
    equal: "=",
    equals: "=",
    plus: "=",
    "+": "=",
    bracketleft: "[",
    bracketright: "]",
    backslash: "\\",
    semicolon: ";",
    quote: "'",
    apostrophe: "'",
    comma: ",",
    period: ".",
    slash: "/",
    prtsc: "printscreen",
    print: "printscreen",
    sysrq: "printscreen",
    snapshot: "printscreen",
    break: "pause",
    pausebreak: "pause",
    ins: "insert",
    del: "delete",
    pgup: "pageup",
    pgdn: "pagedown",
    arrowleft: "left",
    arrowup: "up",
    arrowright: "right",
    arrowdown: "down",
    return: "enter",
    escape: "esc",
  };
  if (low in map) return map[low];
  if (/^numpad[0-9]$/.test(low)) return `num${low.slice(6)}`;
  return low;
}

function isPureModifierCode(code: string): boolean {
  return (
    code === "ControlLeft" ||
    code === "ControlRight" ||
    code === "AltLeft" ||
    code === "AltRight" ||
    code === "ShiftLeft" ||
    code === "ShiftRight" ||
    code === "MetaLeft" ||
    code === "MetaRight"
  );
}

function collectModifierLabels(e: {
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
}): string[] {
  const mods: string[] = [];
  if (e.ctrlKey) mods.push("Ctrl");
  if (e.altKey) mods.push("Alt");
  if (e.shiftKey) mods.push("Shift");
  if (e.metaKey) mods.push("Win");
  return mods;
}

function renderShortcutStatusBadge(status?: ShortcutStatusDto) {
  if (!status) return null;
  if (status.registered) {
    return (
      <span className="rounded bg-[#E8F8E7] px-1.5 py-0.5 text-[10px] font-medium text-[#1D7F14] dark:bg-[#1D3521] dark:text-[#6CD368]">
        已注册生效
      </span>
    );
  }
  if (!status.shortcut.trim() || status.conflict_reason === "未启用") {
    return (
      <span className="rounded bg-[var(--lm-surface)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--lm-text-muted)]">
        未启用
      </span>
    );
  }
  return (
    <span className="min-w-0 rounded bg-[#FFF3E5] px-1.5 py-0.5 text-[10px] font-medium text-[#C86600] [overflow-wrap:anywhere] dark:bg-[#3F2E1A] dark:text-[#FFB156]">
      冲突：{status.conflict_reason}
    </span>
  );
}

interface ShortcutRecorderInputProps {
  id: ShortcutFieldId;
  value: string;
  placeholder: string;
  ariaLabel: string;
  recording: boolean;
  onStartRecording: (id: ShortcutFieldId) => void;
  onStopRecording: (id: ShortcutFieldId) => void;
  onChange: (next: string) => void;
}

function ShortcutRecorderInput({
  id,
  value,
  placeholder,
  ariaLabel,
  recording,
  onStartRecording,
  onStopRecording,
  onChange,
}: ShortcutRecorderInputProps) {
  const inputRef = useRef<HTMLInputElement | null>(null);
  const snapshotValueRef = useRef<string>(value);
  const committedInKeyDownRef = useRef(false);
  const [liveMods, setLiveMods] = useState<string[]>([]);
  const [hint, setHint] = useState<string | null>(null);

  useEffect(() => {
    if (!recording) {
      committedInKeyDownRef.current = false;
      setLiveMods([]);
      setHint(null);
      return;
    }
    const handleWindowBlur = () => {
      committedInKeyDownRef.current = false;
      onChange(snapshotValueRef.current);
      setLiveMods([]);
      setHint(null);
      onStopRecording(id);
      inputRef.current?.blur();
    };
    window.addEventListener("blur", handleWindowBlur);
    return () => window.removeEventListener("blur", handleWindowBlur);
  }, [id, onChange, onStopRecording, recording]);

  const handleFocus = () => {
    snapshotValueRef.current = value;
    committedInKeyDownRef.current = false;
    setLiveMods([]);
    setHint(null);
    onStartRecording(id);
  };

  const handleBlur = () => {
    committedInKeyDownRef.current = false;
    setLiveMods([]);
    setHint(null);
    onStopRecording(id);
  };

  const commitCombo = (mods: string[], mainKey: string) => {
    const combo = mods.length > 0 ? [...mods, mainKey].join("+") : mainKey;
    snapshotValueRef.current = combo;
    committedInKeyDownRef.current = true;
    onChange(combo);
    setLiveMods([]);
    setHint(null);
    onStopRecording(id);
    inputRef.current?.blur();
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (!recording) return;
    e.preventDefault();
    e.stopPropagation();
    e.nativeEvent.stopPropagation();

    if (e.code === "Escape" && !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) {
      committedInKeyDownRef.current = true;
      onChange(snapshotValueRef.current);
      setLiveMods([]);
      setHint(null);
      onStopRecording(id);
      inputRef.current?.blur();
      return;
    }

    if (
      (e.code === "Backspace" || e.code === "Delete") &&
      !e.ctrlKey &&
      !e.altKey &&
      !e.shiftKey &&
      !e.metaKey
    ) {
      committedInKeyDownRef.current = true;
      snapshotValueRef.current = "";
      onChange("");
      setLiveMods([]);
      setHint(null);
      onStopRecording(id);
      inputRef.current?.blur();
      return;
    }

    const mods = collectModifierLabels(e);
    if (isPureModifierCode(e.code)) {
      setLiveMods(mods);
      setHint(null);
      return;
    }

    const mainKey = mapCodeToShortcutKey(e.code);
    if (!mainKey) {
      setHint("暂不支持该按键，支持字母、数字、小键盘、标点、方向键及 F1-F12");
      return;
    }
    if (mods.length === 0 && !isStandaloneShortcutKey(mainKey)) {
      setLiveMods([]);
      setHint("常规按键需配合 Ctrl / Alt / Shift / Win，F1-F12 / PrintScreen / Pause 可单键绑定");
      return;
    }

    commitCombo(mods, mainKey);
  };

  const handleKeyUp = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (!recording) return;
    e.preventDefault();
    e.stopPropagation();
    // On Windows WebView2, PrintScreen is often delivered only on keyup.
    if (
      !committedInKeyDownRef.current &&
      (e.code === "PrintScreen" || e.key === "PrintScreen")
    ) {
      commitCombo(collectModifierLabels(e), "PrintScreen");
      return;
    }
    setLiveMods(collectModifierLabels(e));
  };

  const displayValue = recording
    ? liveMods.length > 0
      ? `${liveMods.join("+")}+…`
      : ""
    : value;
  const displayPlaceholder = recording ? "请按下组合键…" : value ? placeholder : "未启用（点击录制）";

  return (
    <div className="flex shrink-0 flex-col items-end gap-1">
      <div className="relative flex items-center" data-shortcut-recorder="true">
        <input
          ref={inputRef}
          type="text"
          readOnly
          data-shortcut-recorder="true"
          aria-label={ariaLabel}
          value={displayValue}
          placeholder={displayPlaceholder}
          onFocus={handleFocus}
          onBlur={handleBlur}
          onKeyDown={handleKeyDown}
          onKeyUp={handleKeyUp}
          className={`h-8 w-52 cursor-pointer rounded-md border bg-[var(--lm-canvas-bg)] pr-7 pl-2.5 text-center font-mono text-xs transition select-none focus:outline-none ${
            recording
              ? "border-[var(--lm-brand)] text-[var(--lm-brand-text)] ring-2 ring-[var(--lm-brand)]/20 placeholder:font-sans placeholder:text-[var(--lm-brand-text)]"
              : value
                ? "border-[var(--lm-border)] text-[var(--lm-text-primary)] hover:border-[var(--lm-brand)]/60"
                : "border-[var(--lm-border)] text-[var(--lm-text-muted)] placeholder:font-sans hover:border-[var(--lm-brand)]/60"
          }`}
        />
        {!recording && value ? (
          <button
            type="button"
            title="清空快捷键（停用）"
            aria-label={`清空${ariaLabel}`}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => {
              snapshotValueRef.current = "";
              onChange("");
              setHint(null);
            }}
            className="absolute right-1.5 inline-flex h-5 w-5 items-center justify-center rounded text-[var(--lm-text-muted)] transition hover:bg-[var(--lm-hover)] hover:text-[var(--lm-text-primary)]"
          >
            <X size={12} strokeWidth={1.75} />
          </button>
        ) : null}
      </div>
      {hint ? (
        <span className="text-[10.5px] text-[#C86600] dark:text-[#FFB156]">
          {hint}
        </span>
      ) : null}
    </div>
  );
}

interface ShortcutsSettingsSectionProps {
  appSettings: AppSettingsDto;
  onUpdateSettings: (patch: UpdateAppSettingsPatch) => Promise<boolean>;
  onNotify: (msg: string, tone?: "info" | "error") => void;
}

export function ShortcutsSettingsSection({
  appSettings,
  onUpdateSettings,
  onNotify,
}: ShortcutsSettingsSectionProps) {
  const [savingShortcuts, setSavingShortcuts] = useState(false);
  const [shortcutStatuses, setShortcutStatuses] = useState<ShortcutStatusDto[]>([]);
  const [lockShortcutDraft, setLockShortcutDraft] = useState(
    appSettings.shortcut_quick_lock,
  );
  const [showMainShortcutDraft, setShowMainShortcutDraft] = useState(
    appSettings.shortcut_show_main,
  );
  const [screenshotShortcutDraft, setScreenshotShortcutDraft] = useState(
    appSettings.shortcut_screenshot,
  );
  const [hideScreenshotShortcutDraft, setHideScreenshotShortcutDraft] =
    useState(appSettings.shortcut_hide_screenshot);
  const [recordingShortcutId, setRecordingShortcutId] =
    useState<ShortcutFieldId | null>(null);

  useEffect(() => {
    setLockShortcutDraft(appSettings.shortcut_quick_lock);
    setShowMainShortcutDraft(appSettings.shortcut_show_main);
    setScreenshotShortcutDraft(appSettings.shortcut_screenshot);
    setHideScreenshotShortcutDraft(appSettings.shortcut_hide_screenshot);
  }, [
    appSettings.shortcut_quick_lock,
    appSettings.shortcut_show_main,
    appSettings.shortcut_screenshot,
    appSettings.shortcut_hide_screenshot,
  ]);

  const refreshShortcutStatus = async () => {
    if (!isTauriRuntime()) return;
    try {
      const list = await limesApi.getShortcutStatus();
      setShortcutStatuses(list);
    } catch {
      // Ignore
    }
  };

  useEffect(() => {
    void refreshShortcutStatus();
  }, [
    appSettings.shortcut_quick_lock,
    appSettings.shortcut_show_main,
    appSettings.shortcut_screenshot,
    appSettings.shortcut_hide_screenshot,
  ]);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    const suspended = recordingShortcutId !== null;
    void limesApi.setHotkeysSuspended(suspended).catch(() => {
      // Ignore transient IPC errors
    });
  }, [recordingShortcutId]);

  useEffect(() => {
    return () => {
      if (isTauriRuntime()) {
        void limesApi.setHotkeysSuspended(false).catch(() => {
          // Ignore on teardown
        });
      }
    };
  }, []);

  const handleSaveShortcuts = async () => {
    if (savingShortcuts) return;
    const entries: Array<{ label: string; raw: string }> = [
      { label: "一键安全锁屏", raw: lockShortcutDraft.trim() },
      { label: "唤起 / 显示主窗口", raw: showMainShortcutDraft.trim() },
      { label: "屏幕截图", raw: screenshotShortcutDraft.trim() },
      { label: "隐藏主窗截图", raw: hideScreenshotShortcutDraft.trim() },
    ];
    const seen = new Map<string, string>();
    for (const item of entries) {
      if (!item.raw) {
        // Empty shortcut disables this global hotkey (supported by backend).
        continue;
      }
      const parts = tokenizeShortcutCombo(item.raw);
      if (!parts || parts.length === 0) {
        onNotify(`「${item.label}」快捷键格式无效：${item.raw}`, "error");
        return;
      }
      const modParts = parts.filter((p) => MODIFIER_TOKEN_RE.test(p));
      const mainParts = parts.filter((p) => !MODIFIER_TOKEN_RE.test(p));
      if (mainParts.length !== 1) {
        onNotify(
          `「${item.label}」快捷键格式无效，需指定且仅指定一个主键`,
          "error",
        );
        return;
      }
      const mainKey = mainParts[0];
      if (modParts.length === 0 && !isStandaloneShortcutKey(mainKey)) {
        onNotify(
          `「${item.label}」常规按键需包含 Ctrl/Alt/Shift/Win 修饰键（F1-F12 / PrintScreen / Pause 可单键绑定）`,
          "error",
        );
        return;
      }
      const normalized = [
        ...new Set(modParts.map(normalizeShortcutTokenForDedup)),
      ]
        .sort()
        .concat(normalizeShortcutTokenForDedup(mainKey))
        .join("+");
      const dup = seen.get(normalized);
      if (dup) {
        onNotify(`「${item.label}」与「${dup}」快捷键重复`, "error");
        return;
      }
      seen.set(normalized, item.label);
    }
    setSavingShortcuts(true);
    try {
      const ok = await onUpdateSettings({
        shortcut_quick_lock: entries[0].raw,
        shortcut_show_main: entries[1].raw,
        shortcut_screenshot: entries[2].raw,
        shortcut_hide_screenshot: entries[3].raw,
      });
      if (ok) {
        await refreshShortcutStatus();
        onNotify("全局快捷键已更新并生效");
      }
    } finally {
      setSavingShortcuts(false);
    }
  };

  const statusById = new Map(shortcutStatuses.map((s) => [s.id, s]));
  const lockStatus = statusById.get("quick_lock");
  const showStatus = statusById.get("show_main_window");
  const screenshotStatus = statusById.get("screenshot");
  const hideScreenshotStatus = statusById.get("hide_screenshot");

  const localRows = [
    { label: "全局搜索（联系人、群聊、消息与文件）", keys: "Ctrl + K / Ctrl + F" },
    { label: "选择并发送文件", keys: "Ctrl + O" },
    { label: "切换到消息 / 通讯录 / 传输 / 工作台 / 设置", keys: "Alt + 1 ~ 5" },
  ];

  return (
    <div className="space-y-8">
      <section>
        <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
          全局快捷键
        </h2>
        <div className="space-y-3 rounded-lg border border-[var(--lm-border)] bg-[var(--lm-canvas-subtle)] p-4 text-xs">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2 text-[13px] font-medium text-[var(--lm-text-primary)]">
                <span>一键安全锁屏</span>
                {renderShortcutStatusBadge(lockStatus)}
              </div>
            </div>
            <ShortcutRecorderInput
              id="quick_lock"
              value={lockShortcutDraft}
              placeholder="Ctrl+Alt+Shift+L"
              ariaLabel="一键安全锁屏快捷键"
              recording={recordingShortcutId === "quick_lock"}
              onStartRecording={(id) => setRecordingShortcutId(id)}
              onStopRecording={(id) =>
                setRecordingShortcutId((prev) => (prev === id ? null : prev))
              }
              onChange={setLockShortcutDraft}
            />
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--lm-border-subtle)] pt-3">
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2 text-[13px] font-medium text-[var(--lm-text-primary)]">
                <span>唤起 / 显示主窗口</span>
                {renderShortcutStatusBadge(showStatus)}
              </div>
            </div>
            <ShortcutRecorderInput
              id="show_main"
              value={showMainShortcutDraft}
              placeholder="Ctrl+Alt+W"
              ariaLabel="唤起主窗口快捷键"
              recording={recordingShortcutId === "show_main"}
              onStartRecording={(id) => setRecordingShortcutId(id)}
              onStopRecording={(id) =>
                setRecordingShortcutId((prev) => (prev === id ? null : prev))
              }
              onChange={setShowMainShortcutDraft}
            />
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--lm-border-subtle)] pt-3">
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2 text-[13px] font-medium text-[var(--lm-text-primary)]">
                <span>屏幕截图</span>
                {renderShortcutStatusBadge(screenshotStatus)}
              </div>
            </div>
            <ShortcutRecorderInput
              id="screenshot"
              value={screenshotShortcutDraft}
              placeholder="Ctrl+Alt+A"
              ariaLabel="屏幕截图快捷键"
              recording={recordingShortcutId === "screenshot"}
              onStartRecording={(id) => setRecordingShortcutId(id)}
              onStopRecording={(id) =>
                setRecordingShortcutId((prev) => (prev === id ? null : prev))
              }
              onChange={setScreenshotShortcutDraft}
            />
          </div>

          <div className="flex flex-wrap items-center justify-between gap-3 border-t border-[var(--lm-border-subtle)] pt-3">
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2 text-[13px] font-medium text-[var(--lm-text-primary)]">
                <span>隐藏主窗截图</span>
                {renderShortcutStatusBadge(hideScreenshotStatus)}
              </div>
            </div>
            <ShortcutRecorderInput
              id="hide_screenshot"
              value={hideScreenshotShortcutDraft}
              placeholder="Ctrl+Alt+Shift+A"
              ariaLabel="隐藏主窗截图快捷键"
              recording={recordingShortcutId === "hide_screenshot"}
              onStartRecording={(id) => setRecordingShortcutId(id)}
              onStopRecording={(id) =>
                setRecordingShortcutId((prev) => (prev === id ? null : prev))
              }
              onChange={setHideScreenshotShortcutDraft}
            />
          </div>

          <div className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--lm-border-subtle)] pt-3">
            <span className="text-[11px] text-[var(--lm-text-muted)]">
              点击录制框按下组合键 · Esc 取消 · Backspace 清空停用
            </span>
            <button
              type="button"
              disabled={savingShortcuts}
              onClick={() => void handleSaveShortcuts()}
              className="inline-flex h-8 items-center rounded-md bg-[var(--lm-brand)] px-3.5 text-xs font-medium text-[var(--lm-brand-fg)] hover:bg-[var(--lm-brand-hover)] disabled:opacity-45"
            >
              {savingShortcuts ? "保存中..." : "保存并生效"}
            </button>
          </div>
        </div>
      </section>

      <section>
        <h2 className="mb-3 text-xs font-medium text-[var(--lm-text-secondary)]">
          应用内快捷键
        </h2>
        <div className="divide-y divide-[var(--lm-border-subtle)] border-t border-b border-[var(--lm-border-subtle)]">
          {localRows.map((row) => (
            <div
              key={row.label}
              className="flex items-center justify-between gap-4 py-3.5"
            >
              <span className="text-[13.5px] text-[var(--lm-text-primary)]">
                {row.label}
              </span>
              <kbd className="shrink-0 rounded-md border border-[var(--lm-border)] bg-[var(--lm-surface)] px-2.5 py-1 font-mono text-[11px] text-[var(--lm-text-secondary)]">
                {row.keys}
              </kbd>
            </div>
          ))}
        </div>
      </section>
    </div>
  );
}
