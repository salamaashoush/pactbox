import { native } from "#native";

import { type Fetch, type Result, type Signer, drive } from "./client.js";
import { guarded } from "./errors.js";
import type { AccountRef, AccountSpec, ChainAccount, CrossChainState, Guard } from "./native.js";
import type { Clock, Network } from "./network.js";
import type { PactDecimal } from "./values.js";

export interface AccountOptions {
  readonly fetch?: Fetch;
  /** Signs the commands whose keys the host holds: a wallet, or `signWithKey` in scripts. */
  readonly sign?: Signer;
  readonly signal?: AbortSignal;
  /** Optional clock override (ms since the POSIX epoch). */
  readonly clock?: Clock;
}

export interface TransferSpec {
  readonly from: string;
  /** The key that signs for `from`. */
  readonly publicKey: string;
  readonly to: string;
  /** Creates `to` where it does not exist; a k: account's own key by default. */
  readonly toGuard?: Guard;
  readonly amount: PactDecimal;
  readonly chain: string;
  /** Transfers across chains, to this one. */
  readonly toChain?: string;
  /** Pays gas for the continuation; the network's gas station, or the development operator `sign` signs for, by default. */
  readonly payer?: AccountRef;
  /** Called with a cross-chain transfer's progress, to keep for `resume`. */
  readonly onState?: (state: CrossChainState) => void;
}

export interface CrossChainResult {
  readonly start: Result;
  readonly finish: Result;
}

export interface Accounts {
  /** The account on each of `chains`: its balance and guard, or `null` where it does not exist. */
  details(account: string, chains: readonly string[]): Promise<readonly ChainAccount[]>;
  /** Creates an account; gas is paid by `payer`, by default the development network's operator, which `sign` signs for. */
  create(
    account: string,
    options: { readonly chain: string; readonly guard?: Guard; readonly payer?: AccountRef },
  ): Promise<Result>;
  transfer(spec: TransferSpec & { readonly toChain?: undefined }): Promise<Result>;
  transfer(spec: TransferSpec & { readonly toChain: string }): Promise<CrossChainResult>;
  /** Finishes a cross-chain transfer from the state it reported. */
  resume(
    state: CrossChainState,
    options?: { readonly payer?: AccountRef; readonly onState?: (state: CrossChainState) => void },
  ): Promise<CrossChainResult>;
  /**
   * Funds an account for testing, creating it where it does not exist:
   * from the development network's operator, testnet06's faucet (at most
   * 100 a request), or `from`. `sign` signs for the operator and for
   * `from`: the runtime holds no key of its own.
   */
  fund(
    account: string,
    options: { readonly chain: string; readonly amount?: PactDecimal; readonly guard?: Guard; readonly from?: AccountRef },
  ): Promise<Result>;
}

/** Coin accounts on `network`, each operation a flow the Rust side decides. */
export function accounts(network: Network, options: AccountOptions = {}): Accounts {
  const send: Fetch = options.fetch ?? ((url, init) => fetch(url, init));
  const clock: Clock = options.clock ?? network.clock ?? Date.now;
  const run = async (spec: AccountSpec, onState?: (state: CrossChainState) => void): Promise<unknown> => {
    const flow = guarded(() => new native.AccountFlow(network.url, network.id, { ...spec, nowMs: clock() }));
    let last = "";
    const report = (): void => {
      if (!onState) return;
      const state = guarded(() => flow.state());
      const encoded = JSON.stringify(state);
      if (encoded !== last) {
        last = encoded;
        onState(state);
      }
    };
    const observed = {
      next: (now: number) => {
        report();
        return flow.next(now);
      },
      answer: flow.answer.bind(flow),
      fail: flow.fail.bind(flow),
      signed: flow.signed.bind(flow),
    };
    let failed = false;
    try {
      return await drive(observed, send, options.signal, options.sign, clock);
    } catch (e) {
      failed = true;
      throw e;
    } finally {
      try {
        report();
      } catch (e) {
        if (!failed) throw e;
      } finally {
        (flow as { free?: () => void }).free?.();
      }
    }
  };
  return {
    details: async (account, chains) =>
      (await run({ kind: "details", account, chains })) as readonly ChainAccount[],
    create: async (account, o) => (await run({ kind: "create", account, ...o })) as Result,
    transfer: (async ({ onState, ...spec }: TransferSpec) => run({ kind: "transfer", ...spec }, onState)) as Accounts["transfer"],
    resume: async (state, o = {}) => {
      const { onState, ...rest } = o;
      return (await run({ kind: "resume", state, ...rest }, onState)) as CrossChainResult;
    },
    fund: async (account, o) => (await run({ kind: "fund", account, amount: "100.0", ...o })) as Result,
  };
}
