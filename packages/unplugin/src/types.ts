/** Fine-grained controls for the injected development wallet in dev mode. */
export interface DevWalletPluginOptions {
  /** Show interactive connect and transaction signing approval dialogs (defaults to `true`). */
  readonly interactive?: boolean;
  /** Show the floating Dev Wallet launcher pill and drawer (defaults to `true`). */
  readonly overlay?: boolean;
}

/** Common options accepted by every `@pactbox/unplugin` bundler adapter. */
export interface PactboxPluginOptions {
  /** Directory inside (or at) the Pact project containing `pact.toml`. Defaults to bundler root or `process.cwd()`. */
  readonly root?: string;
  /** Local network name in `pact.toml` to run in development; or target network name for production builds. */
  readonly network?: string;
  /** Allow building a production bundle against a local network (for preview / E2E builds only). */
  readonly allowLocal?: boolean;
  /** Path to the `pact` CLI script or binary (optional; defaults to `@pactbox/toolchain`'s bundled `pact` bin). */
  readonly pactBin?: string;
  /** Configure or disable automatic dev-wallet injection in development mode (defaults to `true`). */
  readonly devWallet?: boolean | DevWalletPluginOptions;
  /** Logger callback for `pact dev` output lines. Defaults to `console.log`. */
  readonly log?: (line: string) => void;
}

export interface DevAccountEntry {
  readonly name: string;
  readonly account: string;
  readonly public: string;
  readonly secret: string;
  readonly scheme?: string;
  readonly keysetKey?: string;
}

export interface DevJson {
  readonly endpoint: string;
  readonly explorer?: string;
  readonly "network-id": string;
  readonly chains: readonly number[];
  readonly namespace: string | null;
  readonly graphql?: string;
  readonly accounts: readonly DevAccountEntry[];
}

export interface DevDeployedEvent {
  readonly revision: number;
  readonly modules: readonly string[];
}

export interface DevFailedEvent {
  readonly file: string | null;
  readonly line: number | null;
  readonly column: number | null;
  readonly message: string;
}

export interface DevLock {
  readonly pid: number;
  readonly port: number;
  readonly endpoint: string;
  readonly root?: string;
}

export const VIRTUAL_NETWORK_ID = "virtual:pactbox/network";
export const VIRTUAL_DEV_WALLET_ID = "virtual:pactbox/dev-wallet";
export const RESOLVED_NETWORK_ID = `\0${VIRTUAL_NETWORK_ID}`;
export const RESOLVED_DEV_WALLET_ID = `\0${VIRTUAL_DEV_WALLET_ID}`;
