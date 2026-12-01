import { loadNative } from "#native";

import type { DevWallet as NativeDevWallet } from "./native.js";
import type { WalletMethod, WalletMethods, WalletReply } from "./protocol.js";

/** Transport to the Rust `DevWallet` instance (worker in browsers, inline in Node/tests). */
export interface WalletBackend {
  call<M extends WalletMethod>(method: M, ...params: WalletMethods[M][0]): Promise<WalletMethods[M][1]>;
  /** Drops the current Rust wallet instance (terminating the worker when worker-backed). */
  reset(): void;
  /** Permanently tears down the backend without restarting it. */
  destroy(): void;
}

/**
 * Worker-backed transport: runs Argon2id and holds open secrets in a dedicated
 * Web Worker so locking terminates the worker and frees its 64 MiB memory.
 */
export function workerBackend(
  spawn: () => Worker = () => new Worker(new URL("./worker.js", import.meta.url), { type: "module" }),
): WalletBackend {
  let nextId = 0;
  const waiting = new Map<number, { resolve: (value: unknown) => void; reject: (error: Error) => void }>();
  let worker: Worker | undefined;
  let destroyed = false;

  function failAll(reason: string): void {
    const err = new Error(reason);
    for (const entry of waiting.values()) entry.reject(err);
    waiting.clear();
  }

  function stop(reason = "the wallet locked"): void {
    worker?.terminate();
    worker = undefined;
    failAll(reason);
  }

  function ensure(): Worker {
    if (worker !== undefined) return worker;
    const spawned = spawn();
    spawned.onmessage = (event: MessageEvent<WalletReply>) => {
      const reply = event.data;
      const entry = waiting.get(reply.id);
      if (entry === undefined) return;
      waiting.delete(reply.id);
      if (reply.failed !== undefined) entry.reject(new Error(reply.failed));
      else entry.resolve(reply.result);
    };
    spawned.onerror = (event: ErrorEvent) => {
      const message = event?.message ? `wallet worker failed: ${event.message}` : "wallet worker failed";
      if (worker === spawned) {
        worker = undefined;
      }
      spawned.terminate();
      failAll(message);
    };
    spawned.onmessageerror = () => {
      if (worker === spawned) {
        worker = undefined;
      }
      spawned.terminate();
      failAll("wallet worker returned an unreadable message");
    };
    worker = spawned;
    return spawned;
  }

  return {
    call<M extends WalletMethod>(method: M, ...params: WalletMethods[M][0]): Promise<WalletMethods[M][1]> {
      if (destroyed) {
        return Promise.reject(new Error("the wallet was destroyed"));
      }
      const id = nextId++;
      let w: Worker;
      try {
        w = ensure();
      } catch (error) {
        return Promise.reject(error instanceof Error ? error : new Error(String(error)));
      }
      return new Promise((resolve, reject) => {
        waiting.set(id, { resolve: resolve as (value: unknown) => void, reject });
        try {
          w.postMessage({ id, method, params });
        } catch (error) {
          waiting.delete(id);
          reject(error instanceof Error ? error : new Error(String(error)));
        }
      });
    },
    reset(): void {
      if (destroyed) return;
      stop("the wallet locked");
    },
    destroy(): void {
      destroyed = true;
      stop("the wallet was destroyed");
    },
  };
}

function orError<T>(f: () => T): T | { error: string } {
  try {
    return f();
  } catch (error) {
    if (error instanceof Error && "tag" in error) return { error: error.message };
    throw error;
  }
}

/**
 * In-process transport for Node, tests, and environments without Web Workers.
 * Uses the exact same Rust `DevWallet` wasm module without touching the compiler.
 */
export function inlineBackend(): WalletBackend {
  let wallet: NativeDevWallet | undefined;

  function dropWallet(): void {
    const current = wallet as (NativeDevWallet & { free?: () => void }) | undefined;
    wallet = undefined;
    current?.free?.();
  }

  return {
    async call<M extends WalletMethod>(method: M, ...params: WalletMethods[M][0]): Promise<WalletMethods[M][1]> {
      const native = await loadNative();
      switch (method) {
        case "start":
          dropWallet();
          wallet = new native.DevWallet(params[0] as string);
          return null as WalletMethods[M][1];
        case "seal":
          return native.sealKey(...(params as [string, string, string])) as WalletMethods[M][1];
        case "keyRecord":
          return orError(() => native.keyRecord(params[0] as string)) as WalletMethods[M][1];
      }
      if (wallet === undefined) throw new Error("the wallet was not started");
      const w = wallet;
      switch (method) {
        case "allowNetwork":
          return orError(() => {
            w.allowNetwork(...(params as [string, boolean]));
            return null;
          }) as WalletMethods[M][1];
        case "holdDevAccounts":
          return orError(() => w.holdDevAccounts(params[0] as readonly import("./native.js").DevAccount[])) as WalletMethods[M][1];
        case "unlock":
          return orError(() => w.unlock(...(params as [string, string]))) as WalletMethods[M][1];
        case "held":
          return w.held() as WalletMethods[M][1];
        case "review":
          return orError(() => w.review(params[0] as string)) as WalletMethods[M][1];
        case "sign":
          return w.sign(...(params as [string, readonly boolean[]])) as WalletMethods[M][1];
        default:
          throw new Error(`unknown wallet method: ${String(method)}`);
      }
    },
    reset(): void {
      dropWallet();
    },
    destroy(): void {
      dropWallet();
    },
  };
}
