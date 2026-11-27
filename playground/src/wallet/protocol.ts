import type { RawInspected } from "../pact/protocol.ts";

/** A key the wallet holds open. */
export interface HeldKey {
  name: string;
  public: string;
  /** A development account's published key, which signs on the local network only. */
  dev: boolean;
}

/** What one command of a signing request asks, as the wallet reads its payload. */
export interface Review {
  network: string | null;
  chain: string;
  sender: string;
  gasLimit: number;
  gasPrice: string;
  maxFee: string;
  code: string;
  data: RawInspected;
  hash: string;
  signers: {
    public: string;
    /** The name of the key this wallet holds for it. */
    held: string | null;
    caps: { name: string; args: string[] }[];
    /** A signature scoped to nothing: valid for anything the code does. */
    unrestricted: boolean;
  }[];
  /** Signed with no prompt, asked, or refused by the wallet's gate. */
  verdict: "silent" | "ask" | { refused: string };
}

/** The wallet worker's methods: parameters and answer. */
export interface WalletMethods {
  start: [[local: string], null];
  allowNetwork: [[network: string, on: boolean], null | { error: string }];
  holdDevAccounts: [[accounts: string], HeldKey[] | { error: string }];
  unlock: [
    [record: string, passphrase: string],
    { name: string; public: string } | { error: string },
  ];
  held: [[], HeldKey[]];
  review: [[request: string], Review[] | { error: string }];
  sign: [[request: string, approved: boolean[]], string];
  seal: [[name: string, secret: string, passphrase: string], string];
  keyRecord: [[record: string], { name: string; public: string } | { error: string }];
}

export type WalletMethod = keyof WalletMethods;

export type WalletRequest = {
  [M in WalletMethod]: { id: number; method: M; params: WalletMethods[M][0] };
}[WalletMethod];
