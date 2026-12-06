import type { DevAccount, HeldKey, KeyRecordInfo, Review, SigningScheme } from "./native.js";

/** One command the wallet was asked to sign, and what came of it. */
export interface WalletLogEntry {
  readonly time: number;
  readonly network: string | null;
  readonly chain: string;
  readonly hash: string;
  readonly outcome: "signed" | "declined" | "refused" | "no key";
  readonly reason: string | null;
  /** Signed with no prompt: a development account on the local network. */
  readonly silent: boolean;
  /** Optional sender account from the reviewed command. */
  readonly sender?: string | null;
  /** Optional Pact code snippet from the reviewed command. */
  readonly code?: string | null;
}

/** Decides, per command, whether to sign what the wallet was asked. */
export type Approver = (
  reviews: readonly Review[],
  rawReviews?: readonly Review[],
) => Promise<readonly boolean[]>;

/** Called when a sign request needs one or more sealed stored keys to be unlocked first. */
export type UnlockRequester = (names: readonly string[]) => Promise<boolean>;

/** Per-command approval passed to Rust: `false` to decline, `true` to allow all held keys, or exact approved pubkeys. */
export type SignApproval = boolean | readonly string[];

/** The wallet worker's RPC methods: parameters and answer. */
export interface WalletMethods {
  start: [[local: string], null];
  allowNetwork: [[network: string, on: boolean], null | { error: string }];
  holdDevAccounts: [[accounts: readonly DevAccount[]], readonly HeldKey[] | { error: string }];
  unlock: [[record: string, passphrase: string], KeyRecordInfo | { error: string }];
  held: [[], readonly HeldKey[]];
  review: [[request: string], readonly Review[] | { error: string }];
  sign: [[request: string, approved: readonly SignApproval[]], string];
  seal: [[name: string, secret: string, passphrase: string, scheme: SigningScheme | undefined], string | { error: string }];
  keyRecord: [[record: string], KeyRecordInfo | { error: string }];
}

export type WalletMethod = keyof WalletMethods;

export type WalletRequest = {
  [M in WalletMethod]: { readonly id: number; readonly method: M; readonly params: WalletMethods[M][0] };
}[WalletMethod];

export interface WalletReply {
  readonly id: number;
  readonly result?: unknown;
  readonly failed?: string;
}
