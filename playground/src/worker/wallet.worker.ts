/// <reference lib="webworker" />
/**
 * The development wallet's keys, held open in a worker of their own: the
 * page never sees a secret, and terminating the worker (locking) forgets
 * every opened key and frees the memory Argon2id took. Each request is
 * `{ id, method, params }` and each answer `{ id, result }`.
 */
import { DevWallet, PactToolboxError, keyRecord, sealKey } from "../pact/wasm.ts";

import type { DevAccount } from "../pact/protocol.ts";
import type { WalletRequest } from "../wallet/protocol.ts";

declare const self: DedicatedWorkerGlobalScope;

let wallet: DevWallet | undefined;

function orError<T>(f: () => T): T | { error: string } {
  try {
    return f();
  } catch (error) {
    if (error instanceof PactToolboxError) return { error: error.message };
    throw error;
  }
}

function answer(request: WalletRequest): unknown {
  switch (request.method) {
    case "start":
      wallet = new DevWallet(request.params[0]);
      return null;
    case "seal":
      return sealKey(...request.params);
    case "keyRecord":
      return orError(() => keyRecord(request.params[0]));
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
      return orError(() => w.holdDevAccounts(JSON.parse(request.params[0]) as readonly DevAccount[]));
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

self.onmessage = (event: MessageEvent<WalletRequest>) => {
  const request = event.data;
  try {
    self.postMessage({ id: request.id, result: answer(request) });
  } catch (error) {
    self.postMessage({ id: request.id, failed: String(error) });
  }
};
