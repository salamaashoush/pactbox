/**
 * Dedicated worker holding the development wallet's opened keys and Argon2id
 * wasm instance: the page never sees a secret, and terminating the worker
 * (locking) forgets every opened key and frees Argon2id's 64 MiB memory.
 */
import { loadNative } from "#native";

import { type NativeWalletState, dispatchWalletMethod } from "./dispatch.js";
import type { WalletMethod, WalletMethods, WalletRequest } from "./protocol.js";

interface WorkerScope {
  postMessage(message: unknown): void;
  onmessage: ((event: MessageEvent<WalletRequest>) => void) | null;
}

const workerSelf = globalThis as unknown as WorkerScope;
const state: NativeWalletState = { wallet: undefined };

async function answer(request: WalletRequest): Promise<unknown> {
  const native = await loadNative();
  return dispatchWalletMethod(
    native,
    state,
    request.method as WalletMethod,
    request.params as WalletMethods[WalletMethod][0],
  );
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
