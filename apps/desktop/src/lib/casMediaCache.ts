import { useEffect, useState } from "react";
import { isTauriRuntime, limesApi } from "./ipc";

const MAX_CAS_MEDIA_ENTRIES = 160;
const casMediaCache = new Map<string, string>();
const inflightRequests = new Map<string, Promise<string | null>>();

function setCached(hash: string, dataUrl: string) {
  if (casMediaCache.has(hash)) {
    casMediaCache.delete(hash);
  }
  casMediaCache.set(hash, dataUrl);
  while (casMediaCache.size > MAX_CAS_MEDIA_ENTRIES) {
    const oldest = casMediaCache.keys().next().value;
    if (!oldest) break;
    casMediaCache.delete(oldest);
  }
}

export function getCachedCasMedia(hash: string | null | undefined): string | null {
  if (!hash) return null;
  return casMediaCache.get(hash) ?? null;
}

export function loadCasMedia(hash: string): Promise<string | null> {
  const existing = casMediaCache.get(hash);
  if (existing) return Promise.resolve(existing);

  const pending = inflightRequests.get(hash);
  if (pending) return pending;

  if (!isTauriRuntime()) {
    return Promise.resolve(null);
  }

  const req = limesApi
    .readCasMediaByHash(hash)
    .then((dataUrl) => {
      if (dataUrl) {
        setCached(hash, dataUrl);
      }
      return dataUrl;
    })
    .catch(() => null)
    .finally(() => {
      inflightRequests.delete(hash);
    });

  inflightRequests.set(hash, req);
  return req;
}

export function useCasMediaSrc(hash: string | null | undefined): string | null {
  const [src, setSrc] = useState<string | null>(() => getCachedCasMedia(hash));

  useEffect(() => {
    if (!hash) {
      setSrc(null);
      return;
    }
    const cached = getCachedCasMedia(hash);
    if (cached) {
      setSrc(cached);
      return;
    }
    let active = true;
    void loadCasMedia(hash).then((url) => {
      if (active) setSrc(url);
    });
    return () => {
      active = false;
    };
  }, [hash]);

  return src;
}
