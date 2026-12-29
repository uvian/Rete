import { useEffect, useState, type CSSProperties } from "react";
import { FolderSync, Users } from "lucide-react";
import { useAvatarSrc } from "../../lib/avatarCache";
import { initialsOf } from "../../lib/format";
import type { UiPresence } from "../../types/limes";

interface PresenceBadgeProps {
  presence: UiPresence;
  size?: number;
  className?: string;
}

/**
 * Crisp vector presence indicator shared across Avatars and status selectors.
 * - `do_not_disturb` renders the traditional red prohibition / no-entry sign (红底白横杠禁止标志).
 * - `invisible` renders a restrained muted gray ring for selector menus.
 */
export function PresenceBadge({
  presence,
  size = 10,
  className = "",
}: PresenceBadgeProps) {
  if (presence === "do_not_disturb") {
    return (
      <svg
        width={size}
        height={size}
        viewBox="0 0 16 16"
        aria-hidden="true"
        className={`shrink-0 ${className}`}
      >
        <circle cx="8" cy="8" r="8" fill="#D83931" />
        <rect x="3.2" y="6.6" width="9.6" height="2.8" rx="1.4" fill="#FFFFFF" />
      </svg>
    );
  }

  if (presence === "invisible") {
    return (
      <svg
        width={size}
        height={size}
        viewBox="0 0 16 16"
        aria-hidden="true"
        className={`shrink-0 ${className}`}
      >
        <circle
          cx="8"
          cy="8"
          r="6"
          fill="none"
          stroke="#8F959E"
          strokeWidth="2.4"
        />
      </svg>
    );
  }

  const fill =
    presence === "online"
      ? "#2EA121"
      : presence === "busy"
        ? "#F54A45"
        : "#FF8800";

  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      aria-hidden="true"
      className={`shrink-0 ${className}`}
    >
      <circle cx="8" cy="8" r="8" fill={fill} />
    </svg>
  );
}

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
    badgeSize: 11,
    cutoutMask:
      "radial-gradient(circle 7px at calc(100% - 5.5px) calc(100% - 5.5px), transparent 7px, #000 7.5px)",
  },
  md: {
    badgeSize: 11,
    cutoutMask:
      "radial-gradient(circle 7px at calc(100% - 5.5px) calc(100% - 5.5px), transparent 7px, #000 7.5px)",
  },
  lg: {
    badgeSize: 13,
    cutoutMask:
      "radial-gradient(circle 8.5px at calc(100% - 6.5px) calc(100% - 6.5px), transparent 8.5px, #000 9px)",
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
  const canHaveAvatar = variant === "user" || variant === "group";
  const cachedSrc = useAvatarSrc(canHaveAvatar ? avatarHash : null);
  const effectiveSrc = canHaveAvatar ? (avatarSrc ?? cachedSrc) : null;
  const [broken, setBroken] = useState(false);

  useEffect(() => {
    setBroken(false);
  }, [effectiveSrc]);

  const showImage = Boolean(effectiveSrc && !broken);
  // Invisible or offline user avatars directly turn gray without an active status dot.
  const isGrayedOut =
    variant === "user" && (!online || presence === "invisible");
  const showActiveBadge = showPresenceDot && !isGrayedOut;

  const dotSpec = DOT_SPEC[size];
  const maskStyle: CSSProperties | undefined = showActiveBadge
    ? {
        maskImage: dotSpec.cutoutMask,
        WebkitMaskImage: dotSpec.cutoutMask,
      }
    : undefined;

  return (
    <div className="relative inline-flex shrink-0 items-center justify-center">
      <div
        style={maskStyle}
        className={`inline-flex items-center justify-center overflow-hidden rounded-full font-medium tracking-tight transition-[filter,opacity,background-color] duration-150 select-none ${SIZE_CLASSES[size]} ${
          showImage
            ? "bg-[var(--lm-surface)]"
            : variant === "self"
              ? "bg-[var(--lm-brand)] text-[var(--lm-brand-fg)]"
              : variant === "group"
                ? "bg-[#0097A7] text-white dark:bg-[#0D8A99]"
                : isGrayedOut
                  ? "bg-[#9AA0A6] text-white dark:bg-[#5F6368] dark:text-[#E5E7EB]"
                  : paletteFor(name)
        }`}
      >
        {showImage && effectiveSrc ? (
          <img
            src={effectiveSrc}
            alt={name}
            draggable={false}
            onError={() => setBroken(true)}
            className={`h-full w-full object-cover transition-[filter,opacity] duration-150 ${
              isGrayedOut ? "grayscale opacity-75" : ""
            }`}
          />
        ) : variant === "self" ? (
          <FolderSync size={size === "sm" ? 15 : 17} strokeWidth={1.75} />
        ) : variant === "group" ? (
          <Users size={size === "sm" ? 15 : 17} strokeWidth={1.75} />
        ) : (
          initialsOf(name)
        )}
      </div>

      {showActiveBadge ? (
        <span className="pointer-events-none absolute right-0 bottom-0 inline-flex items-center justify-center">
          <PresenceBadge presence={presence} size={dotSpec.badgeSize} />
        </span>
      ) : null}
    </div>
  );
}
