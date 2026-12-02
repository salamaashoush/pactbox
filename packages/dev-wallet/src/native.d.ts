// The native module of @pact-toolbox/dev-wallet.
// Generated from kda-pact-bindings; regenerate rather than edit.

/** A keystore record's clear fields, read without its passphrase. */
export interface KeyRecordInfo {
  readonly name: string;
  readonly public: string;
}

/** A published development account for a local network. */
export interface DevAccount {
  readonly name: string;
  readonly account: string;
  readonly public: string;
  readonly secret: string;
}

/** A key currently held open in the development wallet. */
export interface HeldKey {
  readonly name: string;
  readonly public: string;
  readonly dev: boolean;
}

/** A Pact value structured for a value inspector. */
export type RawInspected = { readonly kind: "string" | "decimal" | "time" | "integer"; readonly value: string } | { readonly kind: "boolean"; readonly value: boolean } | { readonly kind: "null" } | { readonly kind: "list"; readonly items: readonly RawInspected[] } | { readonly kind: "object"; readonly entries: readonly { readonly key: string; readonly value: RawInspected }[]; readonly tag?: string } | { readonly kind: "other"; readonly text: string; readonly type?: string };

/** What one command of a signing request asks, as Rust reads its payload. */
export interface Review {
  readonly network: string | null;
  readonly chain: string;
  readonly sender: string;
  readonly gasLimit: number;
  readonly gasPrice: string;
  readonly maxFee: string;
  readonly code: string;
  readonly data: RawInspected;
  readonly nonce: string;
  readonly creationTime: string;
  readonly ttl: string;
  readonly hash: string;
  readonly signers: readonly { readonly public: string; readonly held: string | null; readonly caps: readonly { readonly name: string; readonly args: readonly string[] }[]; readonly unrestricted: boolean }[];
  readonly verdict: "silent" | "ask" | { readonly refused: string };
}

/** Seals a key (`secret` hex, or empty for a new random key) in the keystore record format. */
export declare function sealKey(name: string, secret: string, passphrase: string): string;

/** Reads a keystore record's name and public key without its passphrase. */
export declare function keyRecord(record: string): KeyRecordInfo;

/**
 * A development wallet holding local dev accounts and opened keystore records,
 * enforcing its network gate in Rust.
 */
export declare class DevWallet {
  constructor(local: string);
  allowNetwork(network: string, on: boolean): void;
  holdDevAccounts(accounts: readonly DevAccount[]): readonly HeldKey[];
  unlock(record: string, passphrase: string): KeyRecordInfo;
  held(): readonly HeldKey[];
  review(request: string): readonly Review[];
  sign(request: string, approved: readonly (boolean | readonly string[])[]): string;
}
