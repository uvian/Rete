import { useId } from "react";

interface BrandLogoProps {
  size?: "sm" | "md" | "lg";
  className?: string;
}

const SIZE_MAP = {
  sm: { box: "h-7 w-7 rounded-lg", svg: 20 },
  md: { box: "h-10 w-10 rounded-xl", svg: 28 },
  lg: { box: "h-12 w-12 rounded-2xl", svg: 34 },
};

/**
 * Centralized Rete brand logo component.
 * Renders the geometric 4-node mesh "R" emblem inside a theme-reactive badge
 * backed by `--lm-brand` / `--lm-brand-fg`.
 */
export function BrandLogo({ size = "md", className = "" }: BrandLogoProps) {
  const spec = SIZE_MAP[size];
  const maskId = useId();

  return (
    <span
      className={`inline-flex shrink-0 items-center justify-center bg-[var(--lm-brand)] text-[var(--lm-brand-fg)] shadow-xs select-none ${spec.box} ${className}`}
      aria-label="Rete"
    >
      <svg
        width={spec.svg}
        height={spec.svg}
        viewBox="0 0 24 24"
        fill="none"
        xmlns="http://www.w3.org/2000/svg"
        aria-hidden="true"
      >
        <defs>
          <mask id={maskId}>
            <rect width="24" height="24" fill="white" />
            <circle cx="16.35" cy="9.1" r="1.32" fill="black" />
          </mask>
        </defs>
        <g mask={`url(#${maskId})`}>
          <path
            d="M6.95 5.3V18.7M6.95 5.3H12.55A3.8 3.8 0 0 1 12.55 12.9H6.95M11.65 12.9L16.85 18.7"
            stroke="currentColor"
            strokeWidth="2.3"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
          <circle cx="6.95" cy="5.3" r="2.2" fill="currentColor" />
          <circle cx="16.35" cy="9.1" r="2.88" fill="currentColor" />
          <circle cx="6.95" cy="18.7" r="2.2" fill="currentColor" />
          <circle cx="16.85" cy="18.7" r="2.2" fill="currentColor" />
        </g>
      </svg>
    </span>
  );
}
