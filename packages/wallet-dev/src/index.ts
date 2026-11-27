import type { DevWallet } from "@pact-toolbox/dev-wallet";
import {
  type Account,
  type NetworkInfo,
  type UnsignedCommand,
  type Wallet,
  type WalletEvent,
  WalletEvents,
  type WalletRuntime,
  applyQuicksignResponse,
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

  function currentAccounts(networkId: string): readonly Account[] {
    const isLocal = networkId === devWallet.localNetwork;
    return devWallet.held
      .filter((k) => isLocal || !k.dev)
      .map((k) => ({
        accountName: `k:${k.public}`,
        label: k.name,
        networkId,
        contract: "coin",
        keyset: { keys: [k.public], pred: "keys-all" },
        existsOnChains: [],
        publicKeys: [k.public],
      }));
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
      unsubChange ??= devWallet.onChange(() => events.emit("accounts"));
      return Promise.resolve(currentAccounts(networkId));
    },
    disconnect(): Promise<void> {
      connectedNetwork = undefined;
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
      const response = await devWallet.sign(JSON.stringify(req));
      return applyQuicksignResponse(rt, commands, response);
    },
    on(event: WalletEvent, listener: () => void): () => void {
      return events.on(event, listener);
    },
  };
}
