/**
 * Adapts external Kadena wallet adapters (`@pact-toolbox/wallet-ecko`,
 * `@pact-toolbox/wallet-chainweaver`) to Playground's `QuicksignWallet`
 * interface so Deploy, Module Send, and Transfer work on `testnet06`,
 * `mainnet01`, and custom Chainweb networks.
 */

import type { Account, SignatureEntry, UnsignedCommand, Wallet } from "@pact-toolbox/wallet";
import { chainweaverWallet } from "@pact-toolbox/wallet-chainweaver";
import { eckoWallet } from "@pact-toolbox/wallet-ecko";
import * as wasmRuntime from "@pact-toolbox/wasm";

import type { QuicksignWallet } from "./signing.ts";

export type ExternalWalletId = "ecko" | "chainweaver";

export interface ExternalWalletSession {
  readonly id: ExternalWalletId;
  readonly name: string;
  readonly wallet: Wallet;
  readonly quicksign: QuicksignWallet;
  readonly networkId: string;
  readonly accounts: readonly Account[];
}

interface RawQuicksignRequest {
  readonly commandSigDatas?: readonly {
    readonly cmd: string;
    readonly sigs: readonly SignatureEntry[];
  }[];
  readonly cmdSigDatas?: readonly {
    readonly cmd: string;
    readonly sigs: readonly SignatureEntry[];
  }[];
}

/**
 * Wraps a connected `@pact-toolbox/wallet` `Wallet` as a `QuicksignWallet`.
 * Every signature returned by the external wallet is verified in Rust by
 * `wallet.sign(...)` before being re-encoded as KIP-15 quicksign JSON.
 */
export function toQuicksignWallet(wallet: Wallet): QuicksignWallet {
  return {
    id: wallet.id,
    name: wallet.name,
    async sign(requestJson: string): Promise<string> {
      const parsed = JSON.parse(requestJson) as RawQuicksignRequest;
      const items = parsed.commandSigDatas ?? parsed.cmdSigDatas ?? [];
      if (items.length === 0) {
        return JSON.stringify({ responses: [] });
      }
      const unsigned: UnsignedCommand[] = items.map((item) => ({
        cmd: item.cmd,
        hash: wasmRuntime.hash(item.cmd),
        sigs: item.sigs.map((s) => ({ pubKey: s.pubKey, sig: s.sig ?? null })),
      }));
      const signed = await wallet.sign(unsigned);
      const responses = signed.map((cmd, idx) => {
        const orig = unsigned[idx];
        const hasSig = cmd.sigs.some((s) => typeof s.sig === "string" && s.sig.length > 0);
        return {
          commandSigData: {
            cmd: cmd.cmd,
            sigs: cmd.sigs.map((s) => ({ pubKey: s.pubKey, sig: s.sig ?? null })),
          },
          outcome: hasSig
            ? { result: "success", hash: cmd.hash || orig?.hash || "" }
            : { result: "noSig" },
        };
      });
      return JSON.stringify({ responses });
    },
  };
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
    quicksign: toQuicksignWallet(wallet),
    networkId,
    accounts,
  };
}
