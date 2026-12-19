import type { CSSProperties } from "react";
import type { FontSizePreset, ThemeMode } from "../types/limes";

export interface AccentPreset {
  id: string;
  label: string;
  hex: string;
}

export const DEFAULT_ACCENT_COLOR = "#d94826";
export const DEFAULT_EMPTY_STATE_QUOTE = "It's been a long day, my friend.";

export const ACCENT_PRESETS: AccentPreset[] = [
  { id: "rete-vermilion", label: "瑞特朱红", hex: "#d94826" },
  { id: "classic-blue", label: "经典蓝", hex: "#3370ff" },
  { id: "teal-green", label: "青岚绿", hex: "#0e9f6e" },
  { id: "graphite", label: "石墨灰", hex: "#4e5969" },
  { id: "amber", label: "琥珀橙", hex: "#d97706" },
  { id: "indigo-violet", label: "黛紫", hex: "#6d5bd0" },
  { id: "crimson", label: "绯红", hex: "#d8434e" },
];

export interface FontPreset {
  id: string;
  label: string;
  sample: string;
  stack: string;
}

export const DEFAULT_FONT_STACK =
  '"PingFang SC", "Microsoft YaHei UI", "Segoe UI Variable", "Segoe UI", -apple-system, BlinkMacSystemFont, sans-serif';

export const FONT_PRESETS: FontPreset[] = [
  {
    id: "system",
    label: "系统默认",
    sample: "清晰现代办公体",
    stack: DEFAULT_FONT_STACK,
  },
  {
    id: "yahei",
    label: "微软雅黑",
    sample: "Windows 经典商务",
    stack: '"Microsoft YaHei UI", "Microsoft YaHei", "Segoe UI", sans-serif',
  },
  {
    id: "pingfang",
    label: "苹方 / 思源黑体",
    sample: "圆润易读无衬线",
    stack:
      '"PingFang SC", "Source Han Sans SC", "Noto Sans SC", "Microsoft YaHei UI", sans-serif',
  },
  {
    id: "mono_mix",
    label: "等宽混排",
    sample: "代码与数字对齐 0123",
    stack:
      '"Cascadia Mono", "JetBrains Mono", Consolas, "Microsoft YaHei UI", monospace',
  },
];

export interface FontSizeOption {
  id: FontSizePreset;
  label: string;
  px: number;
}

export const FONT_SIZE_OPTIONS: FontSizeOption[] = [
  { id: "compact", label: "紧凑", px: 12.5 },
  { id: "standard", label: "标准", px: 13.5 },
  { id: "comfortable", label: "舒适", px: 15 },
  { id: "large", label: "大号", px: 16.5 },
];

export interface WallpaperPreset {
  id: string; // e.g. "none", "preset:paper", "preset:grid"
  label: string;
  previewLight: CSSProperties;
  previewDark: CSSProperties;
}

export const WALLPAPER_PRESETS: WallpaperPreset[] = [
  {
    id: "none",
    label: "默认纯色",
    previewLight: { backgroundColor: "#ffffff" },
    previewDark: { backgroundColor: "#191a1d" },
  },
  {
    id: "preset:paper",
    label: "淡雅素纸",
    previewLight: {
      backgroundColor: "#f8f9fb",
      backgroundImage:
        "radial-gradient(rgba(31, 35, 41, 0.045) 1px, transparent 1px)",
      backgroundSize: "14px 14px",
    },
    previewDark: {
      backgroundColor: "#1a1c20",
      backgroundImage:
        "radial-gradient(rgba(232, 234, 237, 0.06) 1px, transparent 1px)",
      backgroundSize: "14px 14px",
    },
  },
  {
    id: "preset:grid",
    label: "工程方格",
    previewLight: {
      backgroundColor: "#f7f9fc",
      backgroundImage:
        "linear-gradient(to right, rgba(51, 112, 255, 0.06) 1px, transparent 1px), linear-gradient(to bottom, rgba(51, 112, 255, 0.06) 1px, transparent 1px)",
      backgroundSize: "24px 24px",
    },
    previewDark: {
      backgroundColor: "#181a1f",
      backgroundImage:
        "linear-gradient(to right, rgba(148, 163, 184, 0.08) 1px, transparent 1px), linear-gradient(to bottom, rgba(148, 163, 184, 0.08) 1px, transparent 1px)",
      backgroundSize: "24px 24px",
    },
  },
  {
    id: "preset:diagonal",
    label: "极简斜纹",
    previewLight: {
      backgroundColor: "#f8f9fa",
      backgroundImage:
        "repeating-linear-gradient(-45deg, transparent, transparent 14px, rgba(31, 35, 41, 0.032) 14px, rgba(31, 35, 41, 0.032) 15px)",
    },
    previewDark: {
      backgroundColor: "#1a1b1f",
      backgroundImage:
        "repeating-linear-gradient(-45deg, transparent, transparent 14px, rgba(255, 255, 255, 0.04) 14px, rgba(255, 255, 255, 0.04) 15px)",
    },
  },
  {
    id: "preset:mist",
    label: "青岚微光",
    previewLight: {
      backgroundColor: "#f3f7f9",
      backgroundImage:
        "radial-gradient(circle at 18% 20%, rgba(14, 159, 110, 0.10), transparent 48%), radial-gradient(circle at 82% 80%, rgba(51, 112, 255, 0.10), transparent 52%)",
    },
    previewDark: {
      backgroundColor: "#161b1e",
      backgroundImage:
        "radial-gradient(circle at 18% 20%, rgba(14, 159, 110, 0.14), transparent 48%), radial-gradient(circle at 82% 80%, rgba(76, 130, 255, 0.14), transparent 52%)",
    },
  },
  {
    id: "preset:warm",
    label: "暖砂浅笺",
    previewLight: {
      backgroundColor: "#faf8f4",
      backgroundImage:
        "radial-gradient(circle at 85% 18%, rgba(217, 119, 6, 0.08), transparent 45%), radial-gradient(circle at 15% 88%, rgba(180, 130, 80, 0.07), transparent 50%)",
    },
    previewDark: {
      backgroundColor: "#1c1a17",
      backgroundImage:
        "radial-gradient(circle at 85% 18%, rgba(217, 119, 6, 0.11), transparent 45%), radial-gradient(circle at 15% 88%, rgba(180, 130, 80, 0.08), transparent 50%)",
    },
  },
];

export function isValidHexColor(raw: string): boolean {
  return /^#[0-9a-fA-F]{6}$/.test(raw.trim());
}

function parseHexRgb(hex: string): [number, number, number] {
  const clean = isValidHexColor(hex) ? hex.trim() : DEFAULT_ACCENT_COLOR;
  return [
    parseInt(clean.slice(1, 3), 16),
    parseInt(clean.slice(3, 5), 16),
    parseInt(clean.slice(5, 7), 16),
  ];
}

function rgbToHex(r: number, g: number, b: number): string {
  const clamp = (n: number) =>
    Math.max(0, Math.min(255, Math.round(n)))
      .toString(16)
      .padStart(2, "0");
  return `#${clamp(r)}${clamp(g)}${clamp(b)}`;
}

function mixRgb(
  a: [number, number, number],
  b: [number, number, number],
  weightB: number,
): [number, number, number] {
  const w = Math.max(0, Math.min(1, weightB));
  return [
    a[0] * (1 - w) + b[0] * w,
    a[1] * (1 - w) + b[1] * w,
    a[2] * (1 - w) + b[2] * w,
  ];
}

export function resolveIsDark(mode: ThemeMode): boolean {
  if (mode === "dark") return true;
  if (mode === "light") return false;
  return (
    typeof window !== "undefined" &&
    (window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? false)
  );
}

export function resolveFontFamilyStack(fontFamily: string): string {
  const trimmed = fontFamily.trim();
  const preset = FONT_PRESETS.find((p) => p.id === trimmed);
  if (preset) return preset.stack;
  if (!trimmed) return DEFAULT_FONT_STACK;
  const escaped = trimmed.replace(/"/g, "");
  return `"${escaped}", ${DEFAULT_FONT_STACK}`;
}

export function resolveFontSizePx(size: FontSizePreset | string): number {
  const found = FONT_SIZE_OPTIONS.find((opt) => opt.id === size);
  return found ? found.px : 13.5;
}

export function getWallpaperPresetStyle(
  wallpaperRef: string,
  isDark: boolean,
): CSSProperties | null {
  if (!wallpaperRef || wallpaperRef === "none") return null;
  const found = WALLPAPER_PRESETS.find((p) => p.id === wallpaperRef);
  if (!found) return null;
  return isDark ? found.previewDark : found.previewLight;
}

export interface AppearanceTokensInput {
  accent_color: string;
  font_family: string;
  font_size: FontSizePreset | string;
}

const APPEARANCE_CACHE_KEY = "limes.desktop.appearance_cache";

export function loadCachedAppearance(): Partial<AppearanceTokensInput> {
  try {
    const raw = localStorage.getItem(APPEARANCE_CACHE_KEY);
    if (!raw) return {};
    return JSON.parse(raw) as Partial<AppearanceTokensInput>;
  } catch {
    return {};
  }
}

export function saveCachedAppearance(input: AppearanceTokensInput) {
  try {
    localStorage.setItem(APPEARANCE_CACHE_KEY, JSON.stringify(input));
  } catch {
    // Ignore storage quota errors
  }
}

function relativeLuminance(rgb: [number, number, number]): number {
  const toLinear = (c: number) => {
    const s = Math.max(0, Math.min(255, c)) / 255;
    return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
  };
  return 0.2126 * toLinear(rgb[0]) + 0.7152 * toLinear(rgb[1]) + 0.0722 * toLinear(rgb[2]);
}

function contrastRatio(
  a: [number, number, number],
  b: [number, number, number],
): number {
  const l1 = relativeLuminance(a);
  const l2 = relativeLuminance(b);
  const lighter = Math.max(l1, l2);
  const darker = Math.min(l1, l2);
  return (lighter + 0.05) / (darker + 0.05);
}

function ensureMinContrast(
  fg: [number, number, number],
  bg: [number, number, number],
  target: [number, number, number],
  minRatio: number,
): [number, number, number] {
  if (contrastRatio(fg, bg) >= minRatio) return fg;
  let candidate = fg;
  for (let step = 1; step <= 20; step += 1) {
    candidate = mixRgb(fg, target, step / 20);
    if (contrastRatio(candidate, bg) >= minRatio) return candidate;
  }
  return target;
}

/**
 * Applies theme mode, derived brand accent palette, font family, and chat font size
 * onto `document.documentElement` CSS variables so every component & popup updates live.
 */
export function applyAppearanceToDocument(
  themeMode: ThemeMode,
  appearance: AppearanceTokensInput,
): boolean {
  const isDark = resolveIsDark(themeMode);
  const root = document.documentElement;
  root.classList.toggle("dark", isDark);

  const baseRgb = parseHexRgb(appearance.accent_color);
  const white: [number, number, number] = [255, 255, 255];
  const black: [number, number, number] = [0, 0, 0];
  const darkInk: [number, number, number] = [31, 35, 41];
  const lightInk: [number, number, number] = [232, 234, 237];
  const darkCanvas: [number, number, number] = [25, 26, 29];

  const pickForeground = (bg: [number, number, number]): string => {
    const whiteContrast = contrastRatio(bg, white);
    const darkContrast = contrastRatio(bg, darkInk);
    return whiteContrast >= darkContrast ? "#ffffff" : "#1f2329";
  };

  if (isDark) {
    // Keep accent clearly visible against dark canvas (e.g. near-black custom HEX).
    const lifted = mixRgb(baseRgb, white, 0.16);
    const brandRgb = ensureMinContrast(lifted, darkCanvas, white, 3.2);
    const hoverRgb = ensureMinContrast(
      mixRgb(brandRgb, white, 0.08),
      darkCanvas,
      white,
      3.4,
    );
    const softCompositeRgb = mixRgb(darkCanvas, brandRgb, 0.16);
    const textRgb = ensureMinContrast(
      ensureMinContrast(brandRgb, darkCanvas, lightInk, 4.5),
      softCompositeRgb,
      lightInk,
      4.5,
    );
    // Restrained warm/neutral dark tints so vermilion and saturated hues stay calm and readable.
    const bubbleOutRgb = mixRgb(darkCanvas, baseRgb, 0.22);
    const activeRowRgb = mixRgb(darkCanvas, baseRgb, 0.18);

    root.style.setProperty("--lm-brand", rgbToHex(...brandRgb));
    root.style.setProperty("--lm-brand-hover", rgbToHex(...hoverRgb));
    root.style.setProperty("--lm-brand-fg", pickForeground(brandRgb));
    root.style.setProperty("--lm-brand-text", rgbToHex(...textRgb));
    root.style.setProperty(
      "--lm-brand-soft",
      `rgba(${Math.round(brandRgb[0])}, ${Math.round(brandRgb[1])}, ${Math.round(brandRgb[2])}, 0.16)`,
    );
    root.style.setProperty("--lm-active-row", rgbToHex(...activeRowRgb));
    root.style.setProperty("--lm-bubble-out", rgbToHex(...bubbleOutRgb));
  } else {
    // Avoid invisible solid fills when a user picks near-white custom HEX.
    const brandRgb =
      contrastRatio(baseRgb, white) < 1.35
        ? mixRgb(baseRgb, darkInk, 0.35)
        : baseRgb;
    const hoverRgb = mixRgb(brandRgb, black, 0.14);
    // Gentle light-mode tints keep vermilion and vivid presets refined for all-day office reading.
    const softRgb = mixRgb(white, brandRgb, 0.08);
    const activeRowRgb = mixRgb(white, brandRgb, 0.09);
    const bubbleOutRgb = mixRgb(white, brandRgb, 0.12);
    const textRgb = ensureMinContrast(brandRgb, softRgb, darkInk, 4.5);

    root.style.setProperty("--lm-brand", rgbToHex(...brandRgb));
    root.style.setProperty("--lm-brand-hover", rgbToHex(...hoverRgb));
    root.style.setProperty("--lm-brand-fg", pickForeground(brandRgb));
    root.style.setProperty("--lm-brand-text", rgbToHex(...textRgb));
    root.style.setProperty("--lm-brand-soft", rgbToHex(...softRgb));
    root.style.setProperty("--lm-active-row", rgbToHex(...activeRowRgb));
    root.style.setProperty("--lm-bubble-out", rgbToHex(...bubbleOutRgb));
  }

  root.style.setProperty(
    "--lm-font-family",
    resolveFontFamilyStack(appearance.font_family),
  );
  root.style.setProperty(
    "--lm-chat-font-size",
    `${resolveFontSizePx(appearance.font_size)}px`,
  );

  saveCachedAppearance(appearance);
  return isDark;
}
