interface BrandLogoProps {
  size?: "sm" | "md" | "lg";
  className?: string;
}

const SIZE_MAP = {
  sm: { box: "h-7 w-7 rounded-lg", svg: 16 },
  md: { box: "h-10 w-10 rounded-xl", svg: 22 },
  lg: { box: "h-12 w-12 rounded-2xl", svg: 26 },
};

/**
 * Centralized Limes brand logo component.
 * Keep all in-app brand marks routed through this single component so replacing
 * the final brand emblem alongside `.ico` / tray icons only requires updating one place.
 */
export function BrandLogo({ size = "md", className = "" }: BrandLogoProps) {
  const spec = SIZE_MAP[size];

  return (
    <span
      className={`inline-flex shrink-0 items-center justify-center bg-[var(--lm-brand)] text-[var(--lm-brand-fg)] shadow-xs select-none ${spec.box} ${className}`}
      aria-label="Limes"
    >
      <svg
        width={spec.svg}
        height={spec.svg}
        viewBox="0 0 24 24"
        fill="none"
        xmlns="http://www.w3.org/2000/svg"
        aria-hidden="true"
      >
        <path
          d="M6.5 5.25V16.25C6.5 17.6307 7.61929 18.75 9 18.75H17.5"
          stroke="currentColor"
          strokeWidth="2.4"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
        <circle cx="16.5" cy="8.5" r="2.5" fill="currentColor" fillOpacity="0.92" />
      </svg>
    </span>
  );
}
