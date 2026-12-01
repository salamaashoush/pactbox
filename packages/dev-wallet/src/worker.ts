/**
 * Dedicated worker holding the development wallet's opened keys and Argon2id
 * wasm instance: the page never sees a secret, and terminating the worker
 * (locking) forgets every opened key and frees Argon2id's 64 MiB memory.
 */
import { loadNative } from "#native";

import type { DevWallet as NativeDevWallet } from "./native.js";
import type { WalletRequest } from "./protocol.js";

interface WorkerScope {
  postMessage(message: unknown): void;
  onmessage: ((event: MessageEvent<WalletRequest>) => void) | null;
}

const workerSelf = globalThis as unknown as WorkerScope;

let wallet: NativeDevWallet | undefined;

function orError<T>(f: () => T): T | { error: string } {
  try {
    return f();
  } catch (error) {
    if (error instanceof Error && "tag" in error) return { error: error.message };
    throw error;
  }
}

async function answer(request: WalletRequest): Promise<unknown> {
  const native = await loadNative();
  switch (request.method) {
    case "start":
      (wallet as (NativeDevWallet & { free?: () => void }) | undefined)?.free?.();
      wallet = new native.DevWallet(request.params[0]);
      return null;
    case "seal":
      return native.sealKey(...request.params);
    case "keyRecord":
      return orError(() => native.keyRecord(request.params[0]));
  }
  if (wallet === undefined) throw new Error("the wallet was not started");
  const w = wallet;
  switch (request.method) {
    case "allowNetwork":
      return orError(() => {
        w.allowNetwork(...request.params);
        return null;
      });
    case "holdDevAccounts":
      return orError(() => w.holdDevAccounts(request.params[0]));
    case "unlock":
      return orError(() => w.unlock(...request.params));
    case "held":
      return w.held();
    case "review":
      return orError(() => w.review(request.params[0]));
    case "sign":
      return w.sign(request.params[0], request.params[1]);
  }
}

const isWorkerScope =
  typeof (globalThis as { WorkerGlobalScope?: unknown }).WorkerGlobalScope !== "undefined"
    ? globalThis instanceof ((globalThis as unknown as { WorkerGlobalScope: new () => unknown }).WorkerGlobalScope)
    : typeof (globalThis as { window?: unknown }).window === "undefined" &&
      typeof workerSelf.postMessage === "function";

if (isWorkerScope) {
  workerSelf.onmessage = (event: MessageEvent<WalletRequest>) => {
    const request = event.data;
    void answer(request).then(
      (result) => workerSelf.postMessage({ id: request.id, result }),
      (error: unknown) => workerSelf.postMessage({ id: request.id, failed: String(error) }),
    );
  };
}
