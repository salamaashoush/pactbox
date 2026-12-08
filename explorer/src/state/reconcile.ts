/**
 * Pure keyed reconciliation helpers.
 *
 * Preserves existing object references by key whenever a list refreshes or
 * receives pushed items so Barq's `<For>` never tears down unchanged DOM rows.
 */

export interface ReconcileResult<T> {
  readonly items: readonly T[];
  readonly addedKeys: ReadonlySet<string>;
}

/**
 * Merges incoming items (newest-first) with an existing list while keeping
 * stable object references for keys already present.
 *
 * When `seed` is true (initial population), `addedKeys` is empty so existing
 * history does not flash with the live-insert emerald wash.
 */
export function reconcileKeyedList<T>(
  prev: readonly T[],
  incoming: readonly T[],
  getKey: (item: T) => string,
  options?: {
    readonly limit?: number;
    readonly merge?: (prevItem: T, nextItem: T) => T;
    readonly sort?: (a: T, b: T) => number;
    readonly seed?: boolean;
  },
): ReconcileResult<T> {
  const prevMap = new Map<string, T>();
  for (const item of prev) {
    prevMap.set(getKey(item), item);
  }

  const combined = new Map<string, T>();
  const addedKeys = new Set<string>();
  const isSeed = options?.seed ?? prev.length === 0;

  for (const item of incoming) {
    const key = getKey(item);
    const existing = prevMap.get(key);
    if (existing !== undefined) {
      combined.set(key, options?.merge ? options.merge(existing, item) : existing);
    } else {
      combined.set(key, item);
      if (!isSeed) addedKeys.add(key);
    }
  }

  for (const item of prev) {
    const key = getKey(item);
    if (!combined.has(key)) {
      combined.set(key, item);
    }
  }

  const next = Array.from(combined.values());
  if (options?.sort) {
    next.sort(options.sort);
  }
  const limit = options?.limit;
  const items = limit !== undefined && next.length > limit ? next.slice(0, limit) : next;
  return { items, addedKeys };
}

/**
 * Replaces a page of items (e.g., from a fresh query) while keeping object
 * references identical for any key already in `prev`.
 */
export function reconcileSnapshot<T>(
  prev: readonly T[],
  snapshot: readonly T[],
  getKey: (item: T) => string,
  options?: {
    readonly merge?: (prevItem: T, nextItem: T) => T;
    readonly seed?: boolean;
  },
): ReconcileResult<T> {
  const prevMap = new Map<string, T>();
  for (const item of prev) {
    prevMap.set(getKey(item), item);
  }

  const isSeed = options?.seed ?? prev.length === 0;
  const addedKeys = new Set<string>();
  const seen = new Set<string>();
  const items: T[] = [];

  for (const item of snapshot) {
    const key = getKey(item);
    if (seen.has(key)) continue;
    seen.add(key);
    const existing = prevMap.get(key);
    if (existing !== undefined) {
      items.push(options?.merge ? options.merge(existing, item) : existing);
    } else {
      items.push(item);
      if (!isSeed) addedKeys.add(key);
    }
  }

  return { items, addedKeys };
}
