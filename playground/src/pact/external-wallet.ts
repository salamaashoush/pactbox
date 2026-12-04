/**
 * External Kadena wallets (`@pact-toolbox/wallet-ecko`,
 * `@pact-toolbox/wallet-chainweaver`) for Deploy, Module Send, and Transfer
 * on `testnet06`, `mainnet01`, and custom Chainweb networks.
 */

import type { Account, Wallet } from "@pact-toolbox/wallet";
import { chainweaverWallet } from "@pact-toolbox/wallet-chainweaver";
import { eckoWallet } from "@pact-toolbox/wallet-ecko";
import * as wasmRuntime from "@pact-toolbox/wasm";

export type ExternalWalletId = "ecko" | "chainweaver";

export interface ExternalWalletSession {
  readonly id: ExternalWalletId;
  readonly name: string;
  readonly wallet: Wallet;
  readonly networkId: string;
  readonly accounts: readonly Account[];
}

/** Creates an external wallet adapter wired to `@pact-toolbox/wasm`'s Rust runtime. */
export function createExternalWallet(id: ExternalWalletId): Wallet {
  if (id === "ecko") {
    return eckoWallet({ runtime: wasmRuntime });
  }
  return chainweaverWallet({ runtime: wasmRuntime });
}

/** Connects an external wallet to `networkId` and returns an active signing session. */
export async function connectExternalWallet(
  id: ExternalWalletId,
  networkId: string,
): Promise<ExternalWalletSession> {
  const wallet = createExternalWallet(id);
  const available = await wallet.detect();
  if (!available) {
    throw new Error(
      id === "ecko"
        ? "eckoWALLET browser extension not detected."
        : "Chainweaver desktop wallet not reachable at http://127.0.0.1:9467.",
    );
  }
  const accounts = await wallet.connect(networkId);
  return {
    id,
    name: wallet.name,
    wallet,
    networkId,
    accounts,
  };
}
