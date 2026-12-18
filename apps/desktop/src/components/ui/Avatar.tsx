import { Laptop, Users } from "lucide-react";
import { initialsOf, PRESENCE_META } from "../../lib/format";
import type { UiPresence } from "../../types/limes";

interface AvatarProps {
  name: string;
  size?: "sm" | "md" | "lg";
  variant?: "user" | "group" | "self";
  presence?: UiPresence;
  online?: boolean;
  showPresenceDot?: boolean;
}

const SIZE_CLASSES = {
  sm: "h-8 w-8 text-xs rounded-lg",
  md: "h-10 w-10 text-sm rounded-xl",
  lg: "h-12 w-12 text-base rounded-xl",
};

const PALETTES = [
  "bg-indigo-100 text-indigo-700 dark:bg-indigo-500/20 dark:text-indigo-300",
  "bg-slate-200 text-slate-700 dark:bg-slate-700 dark:text-slate-200",
  "bg-sky-100 text-sky-700 dark:bg-sky-500/20 dark:text-sky-300",
  "bg-teal-100 text-teal-700 dark:bg-teal-500/20 dark:text-teal-300",
  "bg-blue-100 text-blue-700 dark:bg-blue-500/20 dark:text-blue-300",
];

function paletteFor(name: string): string {
  let hash = 0;
  for (let i = 0; i < name.length; i += 1) {
    hash = (hash * 31 + name.charCodeAt(i)) | 0;
  }
  return PALETTES[Math.abs(hash) % PALETTES.length];
}

export function Avatar({
  name,
  size = "md",
  variant = "user",
  presence = "online",
  online = true,
  showPresenceDot = false,
}: AvatarProps) {
  const dotColor = online ? PRESENCE_META[presence].dotClass : "bg-slate-400";

  return (
    <div className="relative inline-flex shrink-0 items-center justify-center">
      <div
        className={`inline-flex items-center justify-center font-semibold select-none ${SIZE_CLASSES[size]} ${
          variant === "self"
            ? "bg-indigo-600 text-white dark:bg-indigo-500"
            : variant === "group"
              ? "bg-slate-700 text-white dark:bg-slate-600"
              : paletteFor(name)
        }`}
      >
        {variant === "self" ? (
          <Laptop size={size === "sm" ? 16 : 18} strokeWidth={1.75} />
        ) : variant === "group" ? (
          <Users size={size === "sm" ? 16 : 18} strokeWidth={1.75} />
        ) : (
          initialsOf(name)
        )}
      </div>

      {showPresenceDot ? (
        <span
          className={`absolute -right-0.5 -bottom-0.5 h-3 w-3 rounded-full border-2 border-white dark:border-slate-900 ${dotColor}`}
        />
      ) : null}
    </div>
  );
}
