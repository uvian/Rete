import { useEffect, useState } from "react";
import { isTauriRuntime, limesApi } from "./ipc";

const MAX_AVATAR_CACHE_ENTRIES = 160;

// Bounded FIFO/LRU cache: hash -> data URL (or null if missing/unreadable)
const avatarCache = new Map<string, string | null>();
const inflight = new Map<string, Promise<string | null>>();
const listeners = new Map<string, Set<() => void>>();

function notifyHash(hash: string) {
  const subs = listeners.get(hash);
  if (!subs) return;
  for (const fn of subs) fn();
}

function setCached(hash: string, value: string | null) {
  if (avatarCache.has(hash)) {
    avatarCache.delete(hash);
  } else if (avatarCache.size >= MAX_AVATAR_CACHE_ENTRIES) {
    const oldest = avatarCache.keys().next().value;
    if (oldest !== undefined) avatarCache.delete(oldest);
  }
  avatarCache.set(hash, value);
  notifyHash(hash);
}

/**
 * Seeds the in-memory avatar cache immediately (e.g. after cropping/saving
 * locally or in pure browser preview mode) to eliminate visual flicker.
 */
export function primeAvatarCache(hash: string, dataUrl: string): void {
  if (!hash || !dataUrl) return;
  setCached(hash, dataUrl);
}

/**
 * Clears any negative cache entry for a hash so it can be re-fetched once
 * a peer finishes pushing avatar bytes into local CAS.
 */
export function invalidateAvatarCache(hash: string): void {
  if (!hash) return;
  if (avatarCache.get(hash) === null) {
    avatarCache.delete(hash);
    notifyHash(hash);
  }
}

export function getCachedAvatar(hash: string | null | undefined): string | null | undefined {
  if (!hash) return undefined;
  return avatarCache.get(hash);
}

export function fetchAvatarByHash(hash: string): Promise<string | null> {
  if (!hash) return Promise.resolve(null);
  const existing = avatarCache.get(hash);
  if (existing !== undefined) {
    return Promise.resolve(existing);
  }
  const pending = inflight.get(hash);
  if (pending) return pending;

  if (!isTauriRuntime()) {
    return Promise.resolve(null);
  }

  const req = limesApi
    .readAvatarByHash(hash)
    .then((dataUrl) => {
      const normalized = dataUrl && dataUrl.startsWith("data:") ? dataUrl : null;
      // Only cache non-null permanently; if null, allow retry on next mount/update
      if (normalized) {
        setCached(hash, normalized);
      }
      return normalized;
    })
    .catch(() => null)
    .finally(() => {
      inflight.delete(hash);
    });

  inflight.set(hash, req);
  return req;
}

/**
 * React hook resolving a BLAKE3 `avatar_hash` to a cached data URL with
 * automatic deduplication across all `<Avatar />` instances.
 */
export function useAvatarSrc(hash: string | null | undefined): string | null {
  const [src, setSrc] = useState<string | null>(() => {
    if (!hash) return null;
    return avatarCache.get(hash) ?? null;
  });

  useEffect(() => {
    if (!hash) {
      setSrc(null);
      return;
    }

    let active = true;
    const syncFromCache = () => {
      if (!active) return;
      setSrc(avatarCache.get(hash) ?? null);
    };

    let subs = listeners.get(hash);
    if (!subs) {
      subs = new Set();
      listeners.set(hash, subs);
    }
    subs.add(syncFromCache);

    const cached = avatarCache.get(hash);
    if (cached !== undefined) {
      setSrc(cached);
    } else {
      setSrc(null);
      void fetchAvatarByHash(hash).then((resolved) => {
        if (active) setSrc(resolved);
      });
    }

    return () => {
      active = false;
      const set = listeners.get(hash);
      if (set) {
        set.delete(syncFromCache);
        if (set.size === 0) listeners.delete(hash);
      }
    };
  }, [hash]);

  return src;
}
