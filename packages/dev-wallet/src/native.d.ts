// The native module of @pactbox/dev-wallet.
// Generated from pactbox-bindings; regenerate rather than edit.

/** A scheme a key signs with here: Ed25519, Ed448, or SLH-DSA (post-quantum, on a network that allows it) at one of its parameter sets. */
export type SigningScheme = "ED25519" | "ED448" | "SLH-DSA-SHA2-128s" | "SLH-DSA-SHA2-192s" | "SLH-DSA-SHA2-256s";

/** A command signer's scheme: a signing scheme, or WebAuthn. */
export type SignatureScheme = SigningScheme | "WebAuthn";

/** A keystore record's clear fields, read without its passphrase, its key as a keyset holds it and its account. */
export interface KeyRecordInfo {
  readonly name: string;
  readonly public: string;
  readonly scheme: SigningScheme;
  readonly keysetKey: string;
  readonly account: string;
}

/** A published development account for a local network; its secret's length tells its scheme where none is named, and `keysetKey` is its key as a keyset holds it. */
export interface DevAccount {
  readonly name: string;
  readonly account: string;
  readonly public: string;
  readonly secret: string;
  readonly scheme?: SigningScheme;
  readonly keysetKey?: string;
}

/** A key currently held open in the development wallet: its public key in hex, scheme, key as a keyset holds it and principal account. */
export interface HeldKey {
  readonly name: string;
  readonly public: string;
  readonly scheme: SigningScheme;
  readonly keysetKey: string;
  readonly account: string;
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
  readonly signers: readonly { readonly public: string; readonly scheme: SignatureScheme; readonly held: string | null; readonly caps: readonly { readonly name: string; readonly args: readonly string[] }[]; readonly unrestricted: boolean }[];
  readonly verdict: "silent" | "ask" | { readonly refused: string };
}

/**
 * Seals a key (`secret` hex, whose length tells its scheme, or empty for a new random key
 * of `scheme`, Ed25519 unless given) in the keystore record format.
 */
export declare function sealKey(name: string, secret: string, passphrase: string, scheme: SigningScheme | undefined): string;

/** Reads a keystore record's name, public key and scheme without its passphrase. */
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
