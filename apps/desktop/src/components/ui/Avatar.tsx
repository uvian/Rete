import { useEffect, useState, type CSSProperties } from "react";
import { FolderSync, Users } from "lucide-react";
import { useAvatarSrc } from "../../lib/avatarCache";
import { initialsOf, PRESENCE_META } from "../../lib/format";
import type { UiPresence } from "../../types/limes";

interface AvatarProps {
  name: string;
  size?: "sm" | "md" | "lg";
  variant?: "user" | "group" | "self";
  avatarHash?: string | null;
  avatarSrc?: string | null;
  presence?: UiPresence;
  online?: boolean;
  showPresenceDot?: boolean;
}

const SIZE_CLASSES = {
  sm: "h-8 w-8 text-[11px]",
  md: "h-9 w-9 text-xs",
  lg: "h-12 w-12 text-sm",
};

const DOT_SPEC = {
  sm: {
    sizeClass: "h-2.5 w-2.5",
    cutoutMask:
      "radial-gradient(circle 6.5px at calc(100% - 5px) calc(100% - 5px), transparent 6.5px, #000 7px)",
  },
  md: {
    sizeClass: "h-2.5 w-2.5",
    cutoutMask:
      "radial-gradient(circle 6.5px at calc(100% - 5px) calc(100% - 5px), transparent 6.5px, #000 7px)",
  },
  lg: {
    sizeClass: "h-3 w-3",
    cutoutMask:
      "radial-gradient(circle 8px at calc(100% - 6px) calc(100% - 6px), transparent 8px, #000 8.5px)",
  },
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
  avatarHash = null,
  avatarSrc = null,
  presence = "online",
  online = true,
  showPresenceDot = false,
}: AvatarProps) {
  const cachedSrc = useAvatarSrc(variant === "user" ? avatarHash : null);
  const effectiveSrc = variant === "user" ? (avatarSrc ?? cachedSrc) : null;
  const [broken, setBroken] = useState(false);

  useEffect(() => {
    setBroken(false);
  }, [effectiveSrc]);

  const showImage = Boolean(effectiveSrc && !broken);
  const dotColor = online ? PRESENCE_META[presence].dotClass : "bg-[#BBBFD0]";
  const dotSpec = DOT_SPEC[size];
  const maskStyle: CSSProperties | undefined = showPresenceDot
    ? {
        maskImage: dotSpec.cutoutMask,
        WebkitMaskImage: dotSpec.cutoutMask,
      }
    : undefined;

  return (
    <div className="relative inline-flex shrink-0 items-center justify-center">
      <div
        style={maskStyle}
        className={`inline-flex items-center justify-center overflow-hidden rounded-full font-medium tracking-tight select-none ${SIZE_CLASSES[size]} ${
          showImage
            ? "bg-[var(--lm-surface)]"
            : variant === "self"
              ? "bg-[var(--lm-brand)] text-white"
              : variant === "group"
                ? "bg-[#0097A7] text-white dark:bg-[#0D8A99]"
                : paletteFor(name)
        }`}
      >
        {showImage && effectiveSrc ? (
          <img
            src={effectiveSrc}
            alt={name}
            draggable={false}
            onError={() => setBroken(true)}
            className="h-full w-full object-cover"
          />
        ) : variant === "self" ? (
          <FolderSync size={size === "sm" ? 15 : 17} strokeWidth={1.75} />
        ) : variant === "group" ? (
          <Users size={size === "sm" ? 15 : 17} strokeWidth={1.75} />
        ) : (
          initialsOf(name)
        )}
      </div>

      {showPresenceDot ? (
        <span
          className={`pointer-events-none absolute right-0 bottom-0 rounded-full ${dotSpec.sizeClass} ${dotColor}`}
        />
      ) : null}
    </div>
  );
}
