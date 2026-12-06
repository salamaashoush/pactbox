/** A keyset guard in Pact's JSON shape (matches `@pact-toolbox/wasm` and `@pact-toolbox/node`). */
export interface KeySet {
  readonly keys: readonly string[];
  readonly pred: string;
}

/** One signature slot on a Pact command. */
export interface SignatureEntry {
  readonly pubKey: string;
  readonly sig: string | null;
}

/** A Pact command, unsigned, partially signed, or fully signed. */
export interface UnsignedCommand {
  readonly cmd: string;
  readonly hash: string;
  readonly sigs: readonly SignatureEntry[];
}

/**
 * A scheme a key signs with: Ed25519, or SLH-DSA (post-quantum, on a network that allows it) at one of its
 * parameter sets.
 */
export type SigningScheme = "ED25519" | "SLH-DSA-SHA2-128s" | "SLH-DSA-SHA2-192s" | "SLH-DSA-SHA2-256s";

/** A secret key: hex, whose length tells its scheme, or with its scheme named. */
export type SecretKey = string | { readonly secretKey: string; readonly scheme?: SigningScheme };

/** A key and what follows from it: its scheme, the key as a keyset holds it, and its `k:` or `q:` account. */
export interface KeyDescriptor {
  /** The public key in hex, as a command's signer and a quicksign request name it. */
  readonly publicKey: string;
  readonly scheme: SigningScheme;
  /** The key as a keyset holds it: hex for Ed25519, `q` and hex for SLH-DSA. */
  readonly keysetKey: string;
  readonly account: string;
}

/** KIP-15 (`commandSigDatas`) or Chainweaver desktop (`cmdSigDatas`). */
export type QuicksignDialect = "kip15" | "chainweaver";

export interface QuicksignSigData {
  readonly cmd: string;
  readonly sigs: readonly SignatureEntry[];
}

export interface QuicksignRequest {
  readonly commandSigDatas?: readonly QuicksignSigData[];
  readonly cmdSigDatas?: readonly QuicksignSigData[];
}

export type QuicksignOutcome =
  | { readonly status: "signed"; readonly command: UnsignedCommand }
  | { readonly status: "failure"; readonly message: string }
  | { readonly status: "noSig" };

export interface DecodedPayloadSummary {
  readonly networkId: string | null;
  readonly chainId: string;
  readonly sender: string;
}

/**
 * The subset of `@pact-toolbox/wasm` or `@pact-toolbox/node` that wallet
 * adapters call so all command decoding, quicksign encoding, and signature
 * verification run in Rust.
 */
export interface WalletRuntime {
  quicksignRequest(commands: readonly UnsignedCommand[], dialect?: QuicksignDialect): QuicksignRequest;
  quicksignResponse(commands: readonly UnsignedCommand[], response: string | object): readonly QuicksignOutcome[];
  addSignatures(command: UnsignedCommand, sigs: readonly SignatureEntry[]): UnsignedCommand;
  decodePayload(cmd: string): DecodedPayloadSummary;
  signWithKey(command: UnsignedCommand, key: SecretKey): UnsignedCommand;
  publicKey(secret: SecretKey): string;
  keyPair(secret: SecretKey): KeyDescriptor;
  /** The default host of a network Chainweb runs publicly; `null` for any other. */
  serviceUrl(networkId: string): string | null;
  readonly WalletError?: new (message: string) => Error;
  readonly SignatureError?: new (message: string) => Error;
}

/**
 * A wallet account: KIP-37's `AccountInfo` plus the public keys this wallet
 * holds and can sign for. `publicKeys` are in hex, as signers name them; the
 * keyset holds an SLH-DSA key as `q` and hex, which `Transaction#signer`
 * takes as it is. `keys`, where the wallet knows them, give each key's scheme.
 */
export interface Account {
  readonly accountName: string;
  readonly label?: string;
  readonly networkId: string;
  readonly contract: string;
  readonly keyset: KeySet;
  readonly existsOnChains: readonly string[];
  readonly publicKeys: readonly string[];
  readonly keys?: readonly KeyDescriptor[];
}

/** KIP-39's active network metadata. */
export interface NetworkInfo {
  readonly networkName: string;
  readonly networkId: string;
  readonly urls: readonly string[];
}

export type WalletKind = "injected" | "local" | "remote" | "embedded";
export type WalletEvent = "accounts" | "network" | "disconnect";

/**
 * A wallet adapter speaking quicksign. `sign` adds signatures to commands the
 * wallet did not build and returns them with whatever it signed; every returned
 * signature is verified in Rust against the command's hash and signers before
 * it leaves the adapter.
 */
export interface Wallet {
  readonly id: string;
  readonly name: string;
  readonly icon?: string;
  readonly kind: WalletKind;
  detect(): Promise<boolean>;
  connect(networkId: string): Promise<readonly Account[]>;
  disconnect(): Promise<void>;
  accounts(): Promise<readonly Account[]>;
  network(): Promise<NetworkInfo>;
  sign(commands: readonly UnsignedCommand[]): Promise<readonly UnsignedCommand[]>;
  on(event: WalletEvent, listener: () => void): () => void;
}

/** Minimal storage contract (matches `localStorage`) for remembering the last wallet. */
export interface StorageLike {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

export interface DetectedWallet {
  readonly wallet: Wallet;
  readonly available: boolean;
}

/** Wallet rejection, connection failure, or protocol error. */
export class WalletError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "WalletError";
  }
}

/** Signature or payload tampering detected while verifying a wallet's response. */
export class SignatureError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "SignatureError";
  }
}
