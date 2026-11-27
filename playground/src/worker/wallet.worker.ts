/// <reference lib="webworker" />
/**
 * The development wallet's keys, held open in a worker of their own: the
 * page never sees a secret, and terminating the worker (locking) forgets
 * every opened key and frees the memory Argon2id took. Each request is
 * `{ id, method, params }` and each answer `{ id, result }`.
 */
import { DevWallet, init, keyRecord, sealKey } from "../pact/wasm.ts";

import type { WalletRequest } from "../wallet/protocol.ts";

declare const self: DedicatedWorkerGlobalScope;

let wallet: DevWallet | undefined;
const ready = init();

function answer(request: WalletRequest): unknown {
  switch (request.method) {
    case "start":
      wallet = new DevWallet(request.params[0]);
      return null;
    case "seal":
      return sealKey(...request.params);
    case "keyRecord":
      return JSON.parse(keyRecord(request.params[0]));
  }
  if (wallet === undefined) throw new Error("the wallet was not started");
  switch (request.method) {
    case "allowNetwork":
      return JSON.parse(wallet.allowNetwork(...request.params));
    case "holdDevAccounts":
      return JSON.parse(wallet.holdDevAccounts(request.params[0]));
    case "unlock":
      return JSON.parse(wallet.unlock(...request.params));
    case "held":
      return JSON.parse(wallet.held());
    case "review":
      return JSON.parse(wallet.review(request.params[0]));
    case "sign":
      return wallet.sign(request.params[0], JSON.stringify(request.params[1]));
  }
}

self.onmessage = (event: MessageEvent<WalletRequest>) => {
  const request = event.data;
  void ready.then(() => {
    try {
      self.postMessage({ id: request.id, result: answer(request) });
    } catch (error) {
      self.postMessage({ id: request.id, failed: String(error) });
    }
  });
};
