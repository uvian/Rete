import { isTauriRuntime, limesApi } from "./ipc";

const MAX_THUMB_CACHE_ENTRIES = 300;
const MAX_CONCURRENT_THUMB_LOADS = 4;

const thumbCache = new Map<string, string>();
const inflight = new Map<string, Promise<string | null>>();

interface QueueTask {
  key: string;
  path: string;
  maxDim: number;
  resolve: (value: string | null) => void;
}

const queue: QueueTask[] = [];
let activeCount = 0;

function cacheKey(path: string, maxDim: number): string {
  return `${maxDim}::${path}`;
}

function storeThumb(key: string, dataUrl: string) {
  if (thumbCache.has(key)) {
    thumbCache.delete(key);
  } else if (thumbCache.size >= MAX_THUMB_CACHE_ENTRIES) {
    const oldest = thumbCache.keys().next().value;
    if (oldest !== undefined) thumbCache.delete(oldest);
  }
  thumbCache.set(key, dataUrl);
}

function pumpQueue() {
  while (activeCount < MAX_CONCURRENT_THUMB_LOADS && queue.length > 0) {
    const task = queue.shift();
    if (!task) break;
    activeCount += 1;
    void limesApi
      .readImageThumbnail(task.path, task.maxDim)
      .then((dataUrl) => {
        if (dataUrl) storeThumb(task.key, dataUrl);
        task.resolve(dataUrl || null);
      })
      .catch(() => {
        task.resolve(null);
      })
      .finally(() => {
        activeCount -= 1;
        inflight.delete(task.key);
        pumpQueue();
      });
  }
}

export function getCachedThumbnail(
  path: string | null | undefined,
  maxDim = 360,
): string | null {
  if (!path) return null;
  return thumbCache.get(cacheKey(path, maxDim)) ?? null;
}

export function loadImageThumbnail(
  path: string,
  maxDim = 360,
): Promise<string | null> {
  if (!path || !isTauriRuntime()) return Promise.resolve(null);
  const key = cacheKey(path, maxDim);
  const hit = thumbCache.get(key);
  if (hit) return Promise.resolve(hit);

  const pending = inflight.get(key);
  if (pending) return pending;

  const promise = new Promise<string | null>((resolve) => {
    queue.push({ key, path, maxDim, resolve });
    pumpQueue();
  });
  inflight.set(key, promise);
  return promise;
}
