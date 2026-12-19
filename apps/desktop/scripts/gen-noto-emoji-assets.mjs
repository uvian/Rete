import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const desktopRoot = path.resolve(__dirname, "..");
const emojiDataPath = path.join(desktopRoot, "src", "lib", "emojiData.ts");
const assetsDir = path.join(desktopRoot, "src", "assets", "emoji");
const outPath = path.join(desktopRoot, "src", "lib", "notoEmojiAssets.ts");

const NOTO_BASE_URL = "https://fonts.gstatic.com/s/e/notoemoji/latest";
const NOTO_LICENSE_URL =
  "https://raw.githubusercontent.com/googlefonts/noto-emoji/main/LICENSE";
const REFRESH = process.argv.includes("--refresh");

const src = fs.readFileSync(emojiDataPath, "utf8");
fs.mkdirSync(assetsDir, { recursive: true });

function normalizeEmojiKey(raw) {
  const cps = [...raw].map((c) => c.codePointAt(0));
  const hasZwj = cps.includes(0x200d);
  return String.fromCodePoint(...cps.filter((cp) => hasZwj || cp !== 0xfe0f));
}

function toCodeCandidates(raw) {
  const cps = [...raw].map((c) => c.codePointAt(0));
  const hasZwj = cps.includes(0x200d);
  const stripNonZwj = cps
    .filter((cp) => hasZwj || cp !== 0xfe0f)
    .map((cp) => cp.toString(16))
    .join("_");
  const full = cps.map((cp) => cp.toString(16)).join("_");
  const stripAll = cps
    .filter((cp) => cp !== 0xfe0f)
    .map((cp) => cp.toString(16))
    .join("_");
  return [...new Set([stripNonZwj, stripAll, full])];
}

function stripIllustratorBloat(svgText) {
  let out = svgText;
  // Normalize encoding declaration and strip DTD / Adobe Illustrator private binary blobs.
  out = out.replace(/encoding="iso-8859-1"/i, 'encoding="utf-8"');
  out = out.replace(/<!DOCTYPE\s+svg[\s\S]*?\]>/i, "");
  out = out.replace(/<i:aipgf\b[\s\S]*?<\/i:aipgf>/gi, "");
  out = out.replace(/<i:aipgfRef\b[^>]*\/>/gi, "");
  out = out.replace(/<metadata\b[\s\S]*?<\/metadata>/gi, "");
  out = out.replace(/<switch\b[^>]*>([\s\S]*?)<\/switch>/gi, (_m, inner) =>
    inner.replace(/<foreignObject\b[\s\S]*?<\/foreignObject>/gi, ""),
  );
  // Strip unused Adobe entity namespace attributes that become invalid once DTD is removed.
  out = out.replace(/\s+xmlns:(x|i|graph)="&[^"]+;"/gi, "");
  out = out.replace(/\s+i:[a-zA-Z0-9_-]+="[^"]*"/gi, "");
  return out;
}

function validateOfflineSvg(svgText, code) {
  if (!svgText.includes("<svg")) {
    throw new Error(`Downloaded asset for ${code} is not valid SVG`);
  }
  const urls = svgText.match(/https?:\/\/[^\s"'<>)]+/gi) ?? [];
  const disallowed = urls.filter(
    (u) =>
      !u.startsWith("http://www.w3.org/") &&
      !u.startsWith("https://www.w3.org/") &&
      !u.startsWith("http://ns.adobe.com/") &&
      !u.startsWith("http://purl.org/"),
  );
  if (disallowed.length > 0) {
    throw new Error(
      `SVG ${code} contains unexpected external URLs: ${disallowed.join(", ")}`,
    );
  }
}

async function fetchWithRetry(url, attempts = 3) {
  let lastErr;
  for (let i = 0; i < attempts; i += 1) {
    try {
      const res = await fetch(url, { signal: AbortSignal.timeout(15000) });
      if (res.status === 404) return null;
      if (!res.ok) throw new Error(`HTTP ${res.status} for ${url}`);
      return await res.text();
    } catch (err) {
      lastErr = err;
      await new Promise((r) => setTimeout(r, 300 * (i + 1)));
    }
  }
  throw lastErr;
}

const rawEmojis = new Set();

// 1. All EMOJI_LIST entries
for (const m of src.matchAll(/char:\s*"([^"]+)"/g)) {
  rawEmojis.add(m[1]);
}

// 2. QUICK_REACTION_EMOJIS and default recent emojis
const quickMatch = src.match(/QUICK_REACTION_EMOJIS[\s\S]*?\[([\s\S]*?)\]/);
if (quickMatch) {
  for (const m of quickMatch[1].matchAll(/"([^"]+)"/g)) {
    rawEmojis.add(m[1]);
  }
}
for (const m of src.matchAll(/return\s+\[([^\]]+)\];/g)) {
  for (const item of m[1].matchAll(/"([^"]+)"/g)) {
    rawEmojis.add(item[1]);
  }
}

const tasks = [];
const seenKeys = new Set();
for (const raw of rawEmojis) {
  const key = normalizeEmojiKey(raw);
  if (seenKeys.has(key)) continue;
  seenKeys.add(key);
  tasks.push({ key, raw, candidates: toCodeCandidates(raw) });
}

async function resolveAndSave(task) {
  // Reuse already-cached local SVG unless --refresh was passed.
  if (!REFRESH) {
    for (const code of task.candidates) {
      const localPath = path.join(assetsDir, `${code}.svg`);
      if (fs.existsSync(localPath)) {
        const rawText = fs.readFileSync(localPath, "utf8");
        const text = stripIllustratorBloat(rawText);
        if (text !== rawText) {
          fs.writeFileSync(localPath, text, "utf8");
        }
        validateOfflineSvg(text, code);
        return { key: task.key, code, downloaded: false, bytes: Buffer.byteLength(text, "utf8") };
      }
    }
  }

  for (const code of task.candidates) {
    const url = `${NOTO_BASE_URL}/${code}/emoji.svg`;
    const rawSvgText = await fetchWithRetry(url);
    if (!rawSvgText) continue;
    const svgText = stripIllustratorBloat(rawSvgText);
    validateOfflineSvg(svgText, code);
    const localPath = path.join(assetsDir, `${code}.svg`);
    fs.writeFileSync(localPath, svgText, "utf8");
    return { key: task.key, code, downloaded: true, bytes: Buffer.byteLength(svgText, "utf8") };
  }

  throw new Error(
    `Missing Google Noto Color Emoji SVG for ${task.raw} (tried: ${task.candidates.join(", ")})`,
  );
}

// Fetch with bounded concurrency (12)
const results = [];
const missing = [];
const CONCURRENCY = 12;
for (let i = 0; i < tasks.length; i += CONCURRENCY) {
  const batch = tasks.slice(i, i + CONCURRENCY);
  const settled = await Promise.allSettled(batch.map(resolveAndSave));
  for (let j = 0; j < settled.length; j += 1) {
    const s = settled[j];
    if (s.status === "fulfilled") {
      results.push(s.value);
    } else {
      missing.push({ raw: batch[j].raw, error: String(s.reason) });
    }
  }
}

if (missing.length > 0) {
  console.error("Failed fetching Noto Color Emoji SVGs:", missing);
  process.exit(1);
}

// Ensure Apache 2.0 LICENSE is stored locally alongside the bundled assets.
const licensePath = path.join(assetsDir, "LICENSE");
if (REFRESH || !fs.existsSync(licensePath)) {
  const licenseText = await fetchWithRetry(NOTO_LICENSE_URL);
  if (licenseText) {
    fs.writeFileSync(licensePath, licenseText, "utf8");
  }
}

results.sort((a, b) => a.code.localeCompare(b.code));
const totalBytes = results.reduce((sum, r) => sum + r.bytes, 0);
const downloadedCount = results.filter((r) => r.downloaded).length;

const lines = [
  "// AUTO-GENERATED by scripts/gen-noto-emoji-assets.mjs from src/lib/emojiData.ts.",
  "// 100% offline local Google Noto Color Emoji (Apache 2.0) SVG imports.",
  "",
];

for (const { code } of results) {
  const ident = `e_${code}`;
  lines.push(`import ${ident} from "../assets/emoji/${code}.svg";`);
}

lines.push(
  "",
  "export function normalizeEmojiKey(raw: string): string {",
  '  if (!raw) return "";',
  '  const hasZwj = raw.includes("\\u200d");',
  '  return hasZwj ? raw : raw.replace(/\\ufe0f/g, "");',
  "}",
  "",
  "export const NOTO_EMOJI_SRC_BY_KEY: Record<string, string> = {",
);

for (const { key, code } of results) {
  const ident = `e_${code}`;
  lines.push(`  ${JSON.stringify(key)}: ${ident},`);
}

lines.push(
  "};",
  "",
  "export function getEmojiSvgSrc(emoji: string): string | null {",
  "  const key = normalizeEmojiKey(emoji.trim());",
  "  return NOTO_EMOJI_SRC_BY_KEY[key] ?? null;",
  "}",
  "",
  "function escapeRegex(s: string): string {",
  '  return s.replace(/[.*+?^${}()|[\\]\\\\]/g, "\\\\$&");',
  "}",
  "",
  "const SORTED_EMOJI_KEYS = Object.keys(NOTO_EMOJI_SRC_BY_KEY).sort(",
  "  (a, b) => b.length - a.length,",
  ");",
  "",
  "/**",
  " * Longest-match regex covering every bundled offline emoji (with or without optional U+FE0F).",
  " */",
  "export const BUNDLED_EMOJI_REGEX = new RegExp(",
  '  SORTED_EMOJI_KEYS.map((k) => `${escapeRegex(k)}\\ufe0f?`).join("|"),',
  '  "gu",',
  ");",
  "",
);

fs.writeFileSync(outPath, lines.join("\n"), "utf8");
console.log(
  `Generated ${outPath} with ${results.length} offline Noto Color Emoji SVGs ` +
    `(downloaded=${downloadedCount}, total=${(totalBytes / 1024).toFixed(1)} KiB, 0 missing).`,
);
