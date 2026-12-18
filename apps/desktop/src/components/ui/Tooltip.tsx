import type { ReactNode } from "react";

interface TooltipProps {
  label: string;
  shortcut?: string;
  side?: "top" | "bottom" | "right" | "left";
  className?: string;
  children: ReactNode;
}

const POSITION_MAP = {
  top: "bottom-full left-1/2 -translate-x-1/2 mb-1.5",
  bottom: "top-full left-1/2 -translate-x-1/2 mt-1.5",
  right: "left-full top-1/2 -translate-y-1/2 ml-2",
  left: "right-full top-1/2 -translate-y-1/2 mr-2",
};

export function Tooltip({
  label,
  shortcut,
  side = "top",
  className = "",
  children,
}: TooltipProps) {
  return (
    <span
      className={`group/tip relative inline-flex items-center justify-center ${className}`}
    >
      {children}
      <span
        role="tooltip"
        className={`pointer-events-none absolute z-50 hidden whitespace-nowrap rounded-md bg-[#1F2329] px-2 py-1 text-[11px] font-normal text-white shadow-md group-hover/tip:inline-flex dark:border dark:border-[#3A3D45] dark:bg-[#2B2D33] ${POSITION_MAP[side]}`}
      >
        <span>{label}</span>
        {shortcut ? (
          <kbd className="ml-1.5 rounded bg-white/15 px-1 py-0 font-mono text-[10px] text-white/85">
            {shortcut}
          </kbd>
        ) : null}
      </span>
    </span>
  );
}
