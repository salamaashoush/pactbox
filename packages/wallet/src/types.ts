import type * as Runtime from "@pact-toolbox/wasm";
import type {
  DecodedPayload,
  KeyPair,
  KeySet,
  QuicksignDialect,
  QuicksignOutcome,
  QuicksignRequest,
  SecretKey,
  SignatureEntry,
  SigningScheme,
  UnsignedCommand,
} from "@pact-toolbox/wasm";

export type {
  DecodedPayload,
  KeySet,
  QuicksignDialect,
  QuicksignOutcome,
  QuicksignRequest,
  SecretKey,
  SignatureEntry,
  SigningScheme,
  UnsignedCommand,
};

/** Public key descriptor derived from the runtime's `KeyPair` without the secret. */
export type KeyDescriptor = Omit<KeyPair, "secretKey">;

/**
 * The subset of `@pact-toolbox/wasm` or `@pact-toolbox/node` that wallet
 * adapters call so all command decoding, quicksign encoding, and signature
 * verification run in Rust.
 */
export type WalletRuntime = Pick<
  typeof Runtime,
  | "quicksignRequest"
  | "quicksignResponse"
  | "addSignatures"
  | "decodePayload"
  | "signWithKey"
  | "publicKey"
  | "keyPair"
  | "serviceUrl"
> & {
  readonly WalletError?: new (message: string) => Error;
  readonly SignatureError?: new (message: string) => Error;
};

/**
 * A wallet account: KIP-37's `AccountInfo` plus the public keys this wallet
 * holds and can sign for. `publicKeys` are in hex, as signers name them; the
 * keyset (when known by the provider) holds an SLH-DSA key as `q` and hex,
 * which `Transaction#signer` takes as it is. `keys`, where the wallet knows
 * them, give each key's scheme.
 */
export interface Account {
  readonly accountName: string;
  readonly label?: string;
  readonly networkId: string;
  readonly contract: string;
  readonly keyset?: KeySet;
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

/**
 * Fallback error used when no Pact runtime (`@pact-toolbox/wasm` or
 * `@pact-toolbox/node`) has been loaded yet; once a runtime is available,
 * `makeWalletError` throws the runtime's own `WalletError`.
 */
export class WalletError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "WalletError";
  }
}
