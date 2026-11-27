import type { WalletEvent } from "./types.js";

/** Tiny typed event emitter shared by wallet adapters. */
export class WalletEvents {
  readonly #listeners = new Map<WalletEvent, Set<() => void>>();

  on(event: WalletEvent, listener: () => void): () => void {
    let set = this.#listeners.get(event);
    if (set === undefined) {
      set = new Set();
      this.#listeners.set(event, set);
    }
    set.add(listener);
    return () => {
      set.delete(listener);
    };
  }

  emit(event: WalletEvent): void {
    const set = this.#listeners.get(event);
    if (set === undefined) return;
    for (const listener of [...set]) listener();
  }
}
