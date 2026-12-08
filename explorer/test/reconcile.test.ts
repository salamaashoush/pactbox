import { describe, expect, test } from "bun:test";

import { reconcileKeyedList, reconcileSnapshot } from "../src/state/reconcile.ts";

interface MockBlock {
  readonly hash: string;
  readonly height: number;
  readonly chainId: number;
}

describe("keyed store reconciliation", () => {
  test("preserves exact object references for unchanged blocks when new blocks arrive", () => {
    const b1: MockBlock = { hash: "h1", height: 10, chainId: 0 };
    const b2: MockBlock = { hash: "h2", height: 10, chainId: 1 };

    // Initial seed does not flash rows as added
    const seeded = reconcileKeyedList<MockBlock>([], [b1, b2], (b) => b.hash, {
      limit: 10,
      sort: (a, b) => (b.height !== a.height ? b.height - a.height : a.chainId - b.chainId),
      seed: true,
    });
    expect(seeded.items).toEqual([b1, b2]);
    expect(seeded.addedKeys.size).toBe(0);

    // Live update arrives with a new block plus duplicate payloads for h1/h2
    const b3: MockBlock = { hash: "h3", height: 11, chainId: 0 };
    const b1Clone: MockBlock = { hash: "h1", height: 10, chainId: 0 };
    const b2Clone: MockBlock = { hash: "h2", height: 10, chainId: 1 };

    const updated = reconcileKeyedList(seeded.items, [b3, b1Clone, b2Clone], (b) => b.hash, {
      limit: 10,
      sort: (a, b) => (b.height !== a.height ? b.height - a.height : a.chainId - b.chainId),
    });

    expect(updated.items.length).toBe(3);
    expect(updated.items[0]).toBe(b3);
    // Crucial: existing row identities remain strictly identical (`===`) so <For> never tears down DOM rows!
    expect(updated.items[1]).toBe(b1);
    expect(updated.items[2]).toBe(b2);
    expect(updated.addedKeys.has("h3")).toBe(true);
    expect(updated.addedKeys.has("h1")).toBe(false);
    expect(updated.addedKeys.has("h2")).toBe(false);
  });

  test("respects limit and allows custom merge when status transitions", () => {
    type TxItem = { readonly hash: string; readonly status: "pending" | "success" };
    const pending: TxItem = { hash: "tx1", status: "pending" };
    const mined: TxItem = { hash: "tx1", status: "success" };

    const res = reconcileSnapshot<TxItem>([pending], [mined], (t) => t.hash, {
      merge: (prev, next) => (prev.status !== next.status ? next : prev),
    });
    expect(res.items[0]).toBe(mined);
    expect(res.addedKeys.size).toBe(0);
  });
});
