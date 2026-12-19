import reteLogoSrc from "../../assets/brand/rete-logo.png";

interface BrandLogoProps {
  size?: "sm" | "md" | "lg";
  className?: string;
}

const SIZE_MAP = {
  sm: { box: "h-7 w-7", px: 28 },
  md: { box: "h-10 w-10", px: 40 },
  lg: { box: "h-12 w-12", px: 48 },
};

/**
 * Centralized Rete brand logo component.
 * Renders the high-resolution transparent-background 3D folded ribbon "R" squircle asset
 * locally bundled for 100% offline clarity across light and dark themes.
 */
export function BrandLogo({ size = "md", className = "" }: BrandLogoProps) {
  const spec = SIZE_MAP[size];

  return (
    <span
      className={`inline-flex shrink-0 items-center justify-center select-none ${spec.box} ${className}`}
      aria-label="Rete"
    >
      <img
        src={reteLogoSrc}
        alt="Rete"
        width={spec.px}
        height={spec.px}
        draggable={false}
        decoding="async"
        className="h-full w-full object-contain drop-shadow-[0_1px_2px_rgba(15,23,42,0.12)] dark:drop-shadow-[0_2px_6px_rgba(0,0,0,0.45)]"
      />
    </span>
  );
}
