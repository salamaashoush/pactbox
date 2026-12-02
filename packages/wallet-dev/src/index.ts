import { type DevWallet, TESTNET } from "@pact-toolbox/dev-wallet";
import {
  type Account,
  type NetworkInfo,
  type UnsignedCommand,
  type Wallet,
  type WalletEvent,
  WalletEvents,
  type WalletRuntime,
  applyQuicksignResponse,
  makeWalletError,
  resolveRuntime,
} from "@pact-toolbox/wallet";

export interface DevWalletAdapterOptions {
  /** Network base URLs reported by `network()`. */
  readonly urls?: readonly string[];
  readonly networkName?: string;
  readonly runtime?: WalletRuntime;
}

/**
 * Wraps a `@pact-toolbox/dev-wallet` instance as a standard `@pact-toolbox/wallet`
 * `Wallet` adapter. Every returned signature is still verified in Rust through
 * the runtime's `quicksignResponse`.
 */
export function devWalletAdapter(devWallet: DevWallet, options: DevWalletAdapterOptions = {}): Wallet {
  const events = new WalletEvents();
  let connectedNetwork: string | undefined;
  let unsubChange: (() => void) | undefined;
  let lastAccountKey = "";

  function currentAccounts(networkId: string): readonly Account[] {
    const isLocal = networkId === devWallet.localNetwork;
    const isAllowedRemote =
      !isLocal &&
      (typeof devWallet.isNetworkAllowed === "function"
        ? devWallet.isNetworkAllowed(networkId)
        : networkId === TESTNET && devWallet.testnet);
    if (!isLocal && !isAllowedRemote) {
      return [];
    }
    const devByPub = new Map(devWallet.devAccounts.map((a) => [a.public, a]));
    return devWallet.held
      .filter((k) => !k.dev || (isLocal && (devByPub.size === 0 || devByPub.has(k.public))))
      .map((k) => ({
        accountName: (k.dev ? devByPub.get(k.public)?.account : undefined) ?? `k:${k.public}`,
        label: k.name,
        networkId,
        contract: "coin",
        keyset: { keys: [k.public], pred: "keys-all" },
        existsOnChains: [],
        publicKeys: [k.public],
      }));
  }

  function snapshotKey(accounts: readonly Account[]): string {
    return accounts.map((a) => `${a.networkId}:${a.accountName}:${a.label ?? ""}`).join("|");
  }

  return {
    id: "dev",
    name: "Development wallet",
    kind: "embedded",
    detect(): Promise<boolean> {
      return Promise.resolve(true);
    },
    connect(networkId: string): Promise<readonly Account[]> {
      connectedNetwork = networkId;
      const accounts = currentAccounts(networkId);
      lastAccountKey = snapshotKey(accounts);
      unsubChange ??= devWallet.onChange(() => {
        if (connectedNetwork === undefined) return;
        const nextKey = snapshotKey(currentAccounts(connectedNetwork));
        if (nextKey !== lastAccountKey) {
          lastAccountKey = nextKey;
          events.emit("accounts");
        }
      });
      return Promise.resolve(accounts);
    },
    disconnect(): Promise<void> {
      connectedNetwork = undefined;
      lastAccountKey = "";
      unsubChange?.();
      unsubChange = undefined;
      events.emit("disconnect");
      return Promise.resolve();
    },
    accounts(): Promise<readonly Account[]> {
      if (connectedNetwork === undefined) return Promise.resolve([]);
      return Promise.resolve(currentAccounts(connectedNetwork));
    },
    network(): Promise<NetworkInfo> {
      const networkId = connectedNetwork ?? devWallet.localNetwork;
      return Promise.resolve({
        networkName: options.networkName ?? networkId,
        networkId,
        urls: options.urls ?? [],
      });
    },
    async sign(commands: readonly UnsignedCommand[]): Promise<readonly UnsignedCommand[]> {
      if (commands.length === 0) return [];
      const rt = await resolveRuntime(options.runtime);
      const req = rt.quicksignRequest(commands, "kip15");
      let response: string;
      try {
        response = await devWallet.sign(JSON.stringify(req));
      } catch (error) {
        if (error instanceof Error && error.name === "WalletError") throw error;
        throw makeWalletError(error instanceof Error ? error.message : String(error), rt);
      }
      return applyQuicksignResponse(rt, commands, response);
    },
    on(event: WalletEvent, listener: () => void): () => void {
      return events.on(event, listener);
    },
  };
}

export {
  PLAYGROUND_WALLET_CHANNEL,
  attachDevWalletBridge,
  playgroundWallet,
  type BridgeConnectRequest,
  type BridgeConnection,
  type BridgeNetworkState,
  type BridgeSignRequest,
  type BridgeTransport,
  type DevWalletBridgeHandle,
  type DevWalletBridgeOptions,
  type PlaygroundWalletOptions,
} from "./bridge.js";

export {
  createDevWalletProvider,
  createPlaygroundProvider,
  injectDevWalletProvider,
  injectPlaygroundProvider,
  type DevWalletProviderOptions,
  type InjectDevWalletProviderOptions,
  type InjectPlaygroundProviderOptions,
  type PlaygroundProviderOptions,
} from "./provider.js";
