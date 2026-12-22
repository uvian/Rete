export interface TypingUserEntry {
  uid: string;
  name: string;
  expiresAt: number;
}

export function formatTypingLabel(
  users: TypingUserEntry[],
  isGroup: boolean,
): string {
  if (users.length === 0) return "";
  if (!isGroup) return "正在输入…";
  const first = users[0]?.name || "成员";
  if (users.length === 1) return `${first} 正在输入…`;
  return `${first}等 ${users.length} 人正在输入…`;
}

/**
 * Three-dot wave indicator aligned vertically with caption text.
 * Automatically disables animation under `prefers-reduced-motion: reduce`.
 */
export function TypingDots({ className = "" }: { className?: string }) {
  return (
    <span
      aria-hidden="true"
      className={`inline-flex shrink-0 items-center gap-[2.5px] ${className}`}
    >
      <span className="lm-typing-dot h-[4px] w-[4px] rounded-full bg-current [animation-delay:0ms]" />
      <span className="lm-typing-dot h-[4px] w-[4px] rounded-full bg-current [animation-delay:160ms]" />
      <span className="lm-typing-dot h-[4px] w-[4px] rounded-full bg-current [animation-delay:320ms]" />
    </span>
  );
}
