import type { DevAccount, DevWallet as NativeDevWallet, HeldKey, KeyRecordInfo, Review, SigningScheme } from "./native.js";
import type { SignApproval, WalletMethod, WalletMethods } from "./protocol.js";

export interface NativeWalletModule {
  DevWallet: new (local: string) => NativeDevWallet;
  sealKey(name: string, secret: string, passphrase: string, scheme: SigningScheme | undefined): string;
  keyRecord(record: string): KeyRecordInfo;
}

export interface NativeWalletState {
  wallet: (NativeDevWallet & { free?: () => void }) | undefined;
}

export function dropNativeWallet(state: NativeWalletState): void {
  const current = state.wallet;
  state.wallet = undefined;
  current?.free?.();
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
 * Shared RPC dispatcher between the dedicated Web Worker (`worker.ts`) and the
 * inline backend (`backend.ts`), ensuring identical error handling and teardown.
 */
export function dispatchWalletMethod<M extends WalletMethod>(
  native: NativeWalletModule,
  state: NativeWalletState,
  method: M,
  params: WalletMethods[M][0],
): WalletMethods[M][1] {
  switch (method) {
    case "start":
      dropNativeWallet(state);
      state.wallet = new native.DevWallet(params[0] as string) as NativeDevWallet & { free?: () => void };
      return null as WalletMethods[M][1];
    case "seal":
      return orError(() =>
        native.sealKey(...(params as [string, string, string, SigningScheme | undefined])),
      ) as WalletMethods[M][1];
    case "keyRecord":
      return orError(() => native.keyRecord(params[0] as string)) as WalletMethods[M][1];
  }
  if (state.wallet === undefined) {
    throw new Error("the wallet was not started");
  }
  const w = state.wallet;
  switch (method) {
    case "allowNetwork":
      return orError(() => {
        w.allowNetwork(...(params as [string, boolean]));
        return null;
      }) as WalletMethods[M][1];
    case "holdDevAccounts":
      return orError(() => w.holdDevAccounts(params[0] as readonly DevAccount[])) as WalletMethods[M][1];
    case "unlock":
      return orError(() => w.unlock(...(params as [string, string]))) as WalletMethods[M][1];
    case "held":
      return w.held() as WalletMethods[M][1];
    case "review":
      return orError(() => w.review(params[0] as string)) as WalletMethods[M][1];
    case "sign":
      return w.sign(...(params as [string, readonly SignApproval[]])) as WalletMethods[M][1];
    default:
      throw new Error(`unknown wallet method: ${String(method)}`);
  }
}

export type { HeldKey, KeyRecordInfo, Review };
