import type { ReactNode } from "react";

interface TooltipProps {
  label: string;
  shortcut?: string;
  side?: "top" | "bottom" | "right" | "left";
  children: ReactNode;
}

const POSITION_MAP = {
  top: "bottom-full left-1/2 -translate-x-1/2 mb-2",
  bottom: "top-full left-1/2 -translate-x-1/2 mt-2",
  right: "left-full top-1/2 -translate-y-1/2 ml-2",
  left: "right-full top-1/2 -translate-y-1/2 mr-2",
};

export function Tooltip({
  label,
  shortcut,
  side = "top",
  children,
}: TooltipProps) {
  return (
    <span className="group/tip relative inline-flex items-center justify-center">
      {children}
      <span
        role="tooltip"
        className={`pointer-events-none absolute z-50 hidden whitespace-nowrap rounded-md border border-slate-700/80 bg-slate-900 px-2 py-1 text-[11px] font-medium text-slate-50 shadow-lg group-hover/tip:inline-flex group-focus-within/tip:inline-flex dark:border-slate-700 dark:bg-slate-800 ${POSITION_MAP[side]}`}
      >
        <span>{label}</span>
        {shortcut ? (
          <kbd className="ml-1.5 rounded bg-slate-700/90 px-1 py-0.5 font-mono text-[10px] text-slate-200 dark:bg-slate-700">
            {shortcut}
          </kbd>
        ) : null}
      </span>
    </span>
  );
}
