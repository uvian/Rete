import { Fragment, memo, useMemo } from "react";
import { BUNDLED_EMOJI_REGEX, getEmojiSvgSrc } from "../../lib/notoEmojiAssets";

interface EmojiGlyphProps {
  emoji: string;
  /** Pixel size (e.g. 14, 18, 20) or `"em"` for inline text aligned to surrounding font size. */
  size?: number | "em";
  className?: string;
  title?: string;
  selectable?: boolean;
}

/**
 * Renders a single emoji using our 100% offline bundled Google Noto Color Emoji SVG (borderless, crisp at any DPI),
 * keeping standard Unicode text in `alt` for accessibility & clipboard copy and falling back cleanly
 * for any uncommon Unicode emoji outside the bundled set.
 */
export const EmojiGlyph = memo(function EmojiGlyph({
  emoji,
  size = 18,
  className = "",
  title,
  selectable = true,
}: EmojiGlyphProps) {
  const src = getEmojiSvgSrc(emoji);
  const isInlineEm = size === "em";

  if (!src) {
    return (
      <span
        title={title}
        style={
          isInlineEm
            ? { fontSize: "1em" }
            : { fontSize: `${size}px`, lineHeight: 1 }
        }
        className={`inline-block leading-none ${className}`}
      >
        {emoji}
      </span>
    );
  }

  return (
    <img
      src={src}
      alt={emoji}
      title={title}
      draggable={false}
      decoding="async"
      width={isInlineEm ? undefined : size}
      height={isInlineEm ? undefined : size}
      style={
        isInlineEm
          ? { width: "1.2em", height: "1.2em" }
          : { width: `${size}px`, height: `${size}px` }
      }
      className={
        isInlineEm
          ? `mx-[0.06em] inline-block align-[-0.22em] ${selectable ? "select-text" : "select-none"} ${className}`
          : `inline-block shrink-0 align-middle select-none ${className}`
      }
    />
  );
});

interface EmojiTextProps {
  text: string;
  selectable?: boolean;
}

/**
 * Parses inline Unicode emojis in plain text and renders matched emojis with offline `<EmojiGlyph />`
 * while preserving plain Unicode text segments verbatim (zero extra DOM nodes when no emoji exists).
 */
export const EmojiText = memo(function EmojiText({
  text,
  selectable = true,
}: EmojiTextProps) {
  const parts = useMemo(() => {
    if (!text) return null;
    // Fast-path ASCII-only strings (no emoji can be pure ASCII).
    let hasNonAscii = false;
    for (let i = 0; i < text.length; i += 1) {
      if (text.charCodeAt(i) > 127) {
        hasNonAscii = true;
        break;
      }
    }
    if (!hasNonAscii) return null;

    const nodes: Array<{ type: "text"; value: string } | { type: "emoji"; value: string }> = [];
    let lastIndex = 0;
    for (const match of text.matchAll(BUNDLED_EMOJI_REGEX)) {
      const idx = match.index ?? 0;
      if (idx > lastIndex) {
        nodes.push({ type: "text", value: text.slice(lastIndex, idx) });
      }
      nodes.push({ type: "emoji", value: match[0] });
      lastIndex = idx + match[0].length;
    }
    if (nodes.length === 0) return null;
    if (lastIndex < text.length) {
      nodes.push({ type: "text", value: text.slice(lastIndex) });
    }
    return nodes;
  }, [text]);

  if (!parts) {
    return <>{text}</>;
  }

  return (
    <>
      {parts.map((part, idx) =>
        part.type === "emoji" ? (
          <EmojiGlyph
            key={`em-${idx}`}
            emoji={part.value}
            size="em"
            selectable={selectable}
          />
        ) : (
          <Fragment key={`tx-${idx}`}>{part.value}</Fragment>
        ),
      )}
    </>
  );
});
