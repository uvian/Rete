/**
 * Pure offline, unbiased cryptographic raffle / draw utilities using
 * `crypto.getRandomValues` + rejection sampling + Fisher-Yates shuffle.
 */

export type RaffleMode = "draw" | "order" | "group";

export interface RaffleHistoryItem {
  id: string;
  mode: RaffleMode;
  createdAt: number;
  candidateCount: number;
  candidates: string[];
  /** For `draw`: selected winners; for `order`: full shuffled order; for `group`: flat fallback */
  resultItems: string[];
  /** For `group`: balanced groups */
  groups?: string[][];
  withReplacement?: boolean;
  drawCount?: number;
  groupCount?: number;
}

const RAFFLE_HISTORY_STORAGE_KEY = "limes.desktop.raffle_history.v1";
const MAX_RAFFLE_HISTORY = 20;

/**
 * Generates an unbiased uniform integer in `[0, maxExclusive)` using
 * `crypto.getRandomValues` and rejection sampling to eliminate modulo bias.
 */
export function secureRandomInt(maxExclusive: number): number {
  if (!Number.isInteger(maxExclusive) || maxExclusive <= 0) {
    throw new Error("maxExclusive must be a positive integer");
  }
  if (maxExclusive === 1) return 0;

  const uint32Range = 0x1_0000_0000;
  const limit = uint32Range - (uint32Range % maxExclusive);
  const buf = new Uint32Array(1);
  let value = 0;
  do {
    crypto.getRandomValues(buf);
    value = buf[0];
  } while (value >= limit);
  return value % maxExclusive;
}

/**
 * Returns a new unbiased randomly permuted copy of `items` (Fisher-Yates).
 */
export function fisherYatesShuffle<T>(items: readonly T[]): T[] {
  const arr = [...items];
  for (let i = arr.length - 1; i > 0; i--) {
    const j = secureRandomInt(i + 1);
    const tmp = arr[i];
    arr[i] = arr[j];
    arr[j] = tmp;
  }
  return arr;
}

/**
 * Draws `count` items from `candidates`, with or without replacement.
 */
export function drawItems(
  candidates: readonly string[],
  count: number,
  withReplacement: boolean,
): string[] {
  if (candidates.length === 0 || count <= 0) return [];
  if (withReplacement) {
    const out: string[] = [];
    for (let i = 0; i < count; i++) {
      out.push(candidates[secureRandomInt(candidates.length)]);
    }
    return out;
  }
  const n = Math.min(count, candidates.length);
  return fisherYatesShuffle(candidates).slice(0, n);
}

/**
 * Shuffles `candidates` and partitions them evenly into `groupCount` balanced teams.
 */
export function partitionIntoGroups(
  candidates: readonly string[],
  groupCount: number,
): string[][] {
  if (candidates.length === 0) return [];
  const k = Math.max(2, Math.min(groupCount, candidates.length));
  const shuffled = fisherYatesShuffle(candidates);
  const groups: string[][] = Array.from({ length: k }, () => []);
  shuffled.forEach((item, idx) => {
    groups[idx % k].push(item);
  });
  return groups;
}

export function formatRaffleTimestamp(ts: number): string {
  const d = new Date(ts);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
}

export function formatRaffleSummary(item: RaffleHistoryItem): string {
  const time = formatRaffleTimestamp(item.createdAt);
  const lines: string[] = [];
  if (item.mode === "draw") {
    const modeTag = item.withReplacement ? "可重复抽取" : "不放回抽取";
    lines.push(`【抓阄结果 · 随机抽取 ${item.resultItems.length} 项（${modeTag}）】`);
    lines.push(`时间：${time} | 候选池：共 ${item.candidateCount} 项`);
    lines.push("");
    item.resultItems.forEach((winner, idx) => {
      lines.push(`${idx + 1}. ${winner}`);
    });
  } else if (item.mode === "order") {
    lines.push(`【抓阄结果 · 随机排顺序】`);
    lines.push(`时间：${time} | 共 ${item.candidateCount} 项`);
    lines.push("");
    item.resultItems.forEach((entry, idx) => {
      lines.push(`第 ${idx + 1} 顺位：${entry}`);
    });
  } else {
    const groups = item.groups ?? [];
    lines.push(`【抓阄结果 · 随机平均分 ${groups.length} 组】`);
    lines.push(`时间：${time} | 共 ${item.candidateCount} 项`);
    lines.push("");
    groups.forEach((members, idx) => {
      lines.push(`第 ${idx + 1} 组（${members.length} 项）：${members.join("、")}`);
    });
  }
  const previewPool =
    item.candidates.length <= 12
      ? item.candidates.join("、")
      : `${item.candidates.slice(0, 12).join("、")} 等 ${item.candidates.length} 项`;
  lines.push("");
  lines.push(`参与项：${previewPool}`);
  return lines.join("\n");
}

export function loadRaffleHistory(): RaffleHistoryItem[] {
  try {
    const raw = localStorage.getItem(RAFFLE_HISTORY_STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (Array.isArray(parsed)) {
      return parsed.slice(0, MAX_RAFFLE_HISTORY) as RaffleHistoryItem[];
    }
  } catch {
    // Ignore storage read failure
  }
  return [];
}

export function saveRaffleHistory(items: RaffleHistoryItem[]): void {
  try {
    localStorage.setItem(
      RAFFLE_HISTORY_STORAGE_KEY,
      JSON.stringify(items.slice(0, MAX_RAFFLE_HISTORY)),
    );
  } catch {
    // Ignore storage write failure
  }
}
