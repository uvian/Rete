import { peerLabel } from "../../lib/format";
import type {
  GroupDto,
  GroupRole,
  PeerDto,
  UiPresence,
} from "../../types/limes";

export const MAX_MENTIONS = 64;

export interface TrackedMention {
  userId: string;
  displayName: string;
}

export interface MentionTrigger {
  start: number;
  end: number;
  query: string;
}

export type MentionCandidate =
  | {
      kind: "all";
      key: string;
      label: string;
      memberCount: number;
    }
  | {
      kind: "member";
      key: string;
      userId: string;
      displayName: string;
      role: GroupRole;
      avatarHash: string | null;
      online: boolean;
      presence: UiPresence;
      department: string;
    };

export type MentionSegment =
  | { type: "text"; value: string }
  | { type: "mention"; value: string; highlight: "self_or_all" | "other" };

const BOUNDARY_PUNCT_RE = /[\s\p{P}]/u;

function isTriggerBoundaryChar(ch: string | undefined): boolean {
  if (ch === undefined) return true;
  if (ch === "_") return false;
  return BOUNDARY_PUNCT_RE.test(ch);
}

function isTokenBoundaryChar(ch: string | undefined): boolean {
  if (ch === undefined) return true;
  if (ch === "_") return false;
  return !/[A-Za-z0-9]/.test(ch);
}

/**
 * Detects an active `@query` trigger ending at `caret`.
 * Only fires when `@` is at line start or preceded by whitespace/punctuation (excluding `_`),
 * preventing accidental triggers inside email addresses like `abc@foo.com`.
 */
export function detectMentionTrigger(
  text: string,
  caret: number,
): MentionTrigger | null {
  if (!text || caret <= 0 || caret > text.length) return null;

  for (let i = caret - 1; i >= 0; i -= 1) {
    const ch = text[i];
    if (ch === "@") {
      if (!isTriggerBoundaryChar(i > 0 ? text[i - 1] : undefined)) {
        return null;
      }
      const query = text.slice(i + 1, caret);
      if (query.length > 32) return null;
      return { start: i, end: caret, query };
    }
    if (/\s/.test(ch)) {
      return null;
    }
  }
  return null;
}

/**
 * Resolves candidate mention items for a group chat:
 * - Item 0 (when matching): 「所有人」 (`@所有人`) with total member count
 * - Following items: group members excluding `selfUserId`, online first then owner/name
 */
export function buildMentionCandidates(
  group: GroupDto | null,
  peersById: Map<string, PeerDto>,
  selfUserId: string,
  query: string,
): MentionCandidate[] {
  if (!group) return [];
  const q = query.trim().toLowerCase();
  const candidates: MentionCandidate[] = [];

  if (
    !q ||
    "所有人".includes(q) ||
    "all".includes(q) ||
    "everyone".includes(q)
  ) {
    candidates.push({
      kind: "all",
      key: "__mention_all__",
      label: "所有人",
      memberCount: group.members.length,
    });
  }

  const members: Extract<MentionCandidate, { kind: "member" }>[] = [];
  for (const m of group.members) {
    if (m.user_id === selfUserId) continue;
    const peer = peersById.get(m.user_id);
    const displayName = peer ? peerLabel(peer) : m.display_name;
    const department = peer?.department ?? "";
    const hay = `${displayName} ${m.display_name} ${peer?.display_name ?? ""} ${department}`.toLowerCase();
    if (q && !hay.includes(q)) continue;
    members.push({
      kind: "member",
      key: `member:${m.user_id}`,
      userId: m.user_id,
      displayName,
      role: m.role,
      avatarHash: peer?.avatar_hash ?? null,
      online: peer?.is_online ?? false,
      presence: peer?.presence ?? "online",
      department,
    });
  }

  members.sort((a, b) => {
    if (a.online !== b.online) return a.online ? -1 : 1;
    if (a.role !== b.role) return a.role === "owner" ? -1 : 1;
    return a.displayName.localeCompare(b.displayName, "zh-CN");
  });

  return [...candidates, ...members];
}

function escapeRegExp(raw: string): string {
  return raw.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function containsMentionToken(text: string, token: string): boolean {
  let idx = text.indexOf(token);
  while (idx >= 0) {
    if (isTokenBoundaryChar(idx > 0 ? text[idx - 1] : undefined)) {
      return true;
    }
    idx = text.indexOf(token, idx + token.length);
  }
  return false;
}

/**
 * Validates tracked mention mappings against the actual text being sent.
 * Only members whose `@昵称` still appears in `text` (longest-name-first to avoid prefix collisions)
 * are included, deduplicated and capped at 64.
 */
export function extractActiveMentions(
  text: string,
  tracked: readonly TrackedMention[],
  selfUserId: string,
): { mentions: string[]; mentionAll: boolean } {
  const mentionAll = containsMentionToken(text, "@所有人");

  if (tracked.length === 0) {
    return { mentions: [], mentionAll };
  }

  // Mask matched spans longest-first so `@张工` doesn't falsely trigger when only `@张工-结构` remains.
  let remaining = text;
  const sorted = [...tracked]
    .filter((entry) => entry.userId && entry.userId !== selfUserId && entry.displayName.trim())
    .sort((a, b) => b.displayName.length - a.displayName.length);

  const mentions: string[] = [];
  const seen = new Set<string>();
  for (const entry of sorted) {
    const token = `@${entry.displayName.trim()}`;
    if (!containsMentionToken(remaining, token)) continue;
    if (!seen.has(entry.userId)) {
      seen.add(entry.userId);
      mentions.push(entry.userId);
      if (mentions.length >= MAX_MENTIONS) break;
    }
    const re = new RegExp(escapeRegExp(token), "g");
    remaining = remaining.replace(re, (match, offset: number) => {
      if (isTokenBoundaryChar(offset > 0 ? remaining[offset - 1] : undefined)) {
        return "\u0000".repeat(match.length);
      }
      return match;
    });
  }

  return { mentions, mentionAll };
}

/**
 * When the caret sits immediately after a complete `@昵称 ` or `@所有人 ` tag,
 * returns the tag start index so a single `Backspace` deletes the whole mention pill cleanly.
 */
export function findDeletableMentionTagStart(
  text: string,
  caret: number,
  tracked: readonly TrackedMention[],
): number | null {
  if (caret <= 0 || caret > text.length) return null;
  const before = text.slice(0, caret);
  const candidates = new Set<string>(["@所有人 "]);
  for (const entry of tracked) {
    const name = entry.displayName.trim();
    if (name) candidates.add(`@${name} `);
  }
  const ordered = Array.from(candidates).sort((a, b) => b.length - a.length);
  for (const tag of ordered) {
    if (!before.endsWith(tag)) continue;
    const tagStart = caret - tag.length;
    if (isTriggerBoundaryChar(tagStart > 0 ? before[tagStart - 1] : undefined)) {
      return tagStart;
    }
  }
  return null;
}

/**
 * Splits message text into plain segments and highlighted `@` mention segments.
 * Returns `null` when there are no mentions to highlight (fast-path).
 */
export function splitTextWithMentions(
  text: string,
  mentions: readonly string[],
  mentionAll: boolean,
  selfUserId: string,
  peersById: Map<string, PeerDto>,
  group: GroupDto | null,
  selfDisplayName = "",
): MentionSegment[] | null {
  if (!text || (!mentionAll && mentions.length === 0)) return null;

  const tokenSpecs: Array<{
    token: string;
    highlight: "self_or_all" | "other";
  }> = [];
  const seenTokens = new Set<string>();

  if (mentionAll) {
    tokenSpecs.push({ token: "@所有人", highlight: "self_or_all" });
    seenTokens.add("@所有人");
  }

  const groupMemberNames = new Map<string, string>();
  if (group) {
    for (const m of group.members) {
      if (m.display_name.trim()) groupMemberNames.set(m.user_id, m.display_name.trim());
    }
  }

  const pushNameToken = (rawName: string | undefined, highlight: "self_or_all" | "other") => {
    const clean = rawName?.trim();
    if (!clean) return;
    const token = `@${clean}`;
    if (seenTokens.has(token)) {
      if (highlight === "self_or_all") {
        const hit = tokenSpecs.find((s) => s.token === token);
        if (hit) hit.highlight = "self_or_all";
      }
      return;
    }
    seenTokens.add(token);
    tokenSpecs.push({ token, highlight });
  };

  for (const uid of mentions) {
    const isSelfTarget = uid === selfUserId;
    const highlight: "self_or_all" | "other" = isSelfTarget ? "self_or_all" : "other";
    const peer = peersById.get(uid);
    if (peer) {
      pushNameToken(peer.remark, highlight);
      pushNameToken(peer.display_name, highlight);
    }
    pushNameToken(groupMemberNames.get(uid), highlight);
    if (isSelfTarget) {
      pushNameToken(selfDisplayName, highlight);
    }
  }

  if (tokenSpecs.length === 0) return null;
  tokenSpecs.sort((a, b) => b.token.length - a.token.length);

  const segments: MentionSegment[] = [];
  let cursor = 0;
  let matchedAny = false;

  while (cursor < text.length) {
    let bestIdx = -1;
    let bestSpec: (typeof tokenSpecs)[number] | null = null;

    for (const spec of tokenSpecs) {
      let searchFrom = cursor;
      while (searchFrom < text.length) {
        const idx = text.indexOf(spec.token, searchFrom);
        if (idx < 0) break;
        if (!isTokenBoundaryChar(idx > 0 ? text[idx - 1] : undefined)) {
          searchFrom = idx + 1;
          continue;
        }
        if (
          bestIdx < 0 ||
          idx < bestIdx ||
          (idx === bestIdx && spec.token.length > (bestSpec?.token.length ?? 0))
        ) {
          bestIdx = idx;
          bestSpec = spec;
        }
        break;
      }
    }

    if (bestIdx < 0 || !bestSpec) break;
    if (bestIdx > cursor) {
      segments.push({ type: "text", value: text.slice(cursor, bestIdx) });
    }
    segments.push({
      type: "mention",
      value: bestSpec.token,
      highlight: bestSpec.highlight,
    });
    matchedAny = true;
    cursor = bestIdx + bestSpec.token.length;
  }

  if (!matchedAny) return null;
  if (cursor < text.length) {
    segments.push({ type: "text", value: text.slice(cursor) });
  }
  return segments;
}
