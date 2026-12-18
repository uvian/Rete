import { FolderSync, Users } from "lucide-react";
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
  sm: "h-8 w-8 text-[11px]",
  md: "h-9 w-9 text-xs",
  lg: "h-12 w-12 text-sm",
};

// Authentic enterprise corporate avatar palette (Feishu / DingTalk restrained hues)
const PALETTES = [
  "bg-[#3370FF] text-white",
  "bg-[#00A870] text-white",
  "bg-[#0097A7] text-white",
  "bg-[#E37318] text-white",
  "bg-[#4E5969] text-white",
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
  const dotColor = online ? PRESENCE_META[presence].dotClass : "bg-[#BBBFD0]";

  return (
    <div className="relative inline-flex shrink-0 items-center justify-center">
      <div
        className={`inline-flex items-center justify-center rounded-full font-medium tracking-tight select-none ${SIZE_CLASSES[size]} ${
          variant === "self"
            ? "bg-[#3370FF] text-white dark:bg-[#3A75F5]"
            : variant === "group"
              ? "bg-[#0097A7] text-white dark:bg-[#0D8A99]"
              : paletteFor(name)
        }`}
      >
        {variant === "self" ? (
          <FolderSync size={size === "sm" ? 15 : 17} strokeWidth={1.75} />
        ) : variant === "group" ? (
          <Users size={size === "sm" ? 15 : 17} strokeWidth={1.75} />
        ) : (
          initialsOf(name)
        )}
      </div>

      {showPresenceDot ? (
        <span
          className={`absolute right-0 bottom-0 h-2.5 w-2.5 rounded-full border-2 border-[var(--lm-sidebar-bg)] ${dotColor}`}
        />
      ) : null}
    </div>
  );
}
