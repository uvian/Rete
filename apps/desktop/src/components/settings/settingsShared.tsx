export const ACTION_BUTTON_CLASS =
  "inline-flex h-8 shrink-0 items-center justify-center rounded-md bg-[var(--lm-surface)] px-3.5 text-xs font-medium text-[var(--lm-text-primary)] transition hover:bg-[var(--lm-hover)] disabled:opacity-45";

export function Switch({
  checked,
  disabled,
  onChange,
  ariaLabel,
}: {
  checked: boolean;
  disabled?: boolean;
  onChange: (next: boolean) => void;
  ariaLabel: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={ariaLabel}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={`relative inline-flex h-5 w-9 shrink-0 items-center rounded-full transition-colors focus:outline-none disabled:opacity-45 ${
        checked
          ? "bg-[var(--lm-brand)]"
          : "bg-[#D0D3D9] dark:bg-[#3F434C]"
      }`}
    >
      <span
        className={`inline-block h-4 w-4 rounded-full shadow-xs transition-transform ${
          checked
            ? "translate-x-[18px] bg-[var(--lm-brand-fg)]"
            : "translate-x-[2px] bg-white"
        }`}
      />
    </button>
  );
}
