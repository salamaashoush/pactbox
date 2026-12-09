import type { DevWallet } from "@pactbox/dev-wallet";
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
} from "@pactbox/wallet";
import { accountsForDevWallet } from "./accounts.js";
import type { DevWalletConnectRequest, DevWalletSignRequest } from "./provider.js";

export interface DevWalletAdapterOptions {
  /** Network base URLs reported by `network()`. */
  readonly urls?: readonly string[];
  readonly networkName?: string;
  readonly runtime?: WalletRuntime;
  /** Origin shown to approval callbacks; defaults to `location.origin` or `"local"`. */
  readonly origin?: string;
  /** App name shown to approval callbacks. */
  readonly appName?: string;
  /** Force interactive approval even for local development accounts. */
  readonly requireApproval?: boolean;
  /** Optional interactive connection approval callback; restricts visible & signable accounts to those chosen. */
  readonly onConnectRequest?: (req: DevWalletConnectRequest) => Promise<readonly Account[] | null>;
  /** Optional interactive signing approval callback called before every signature. */
  readonly onSignRequest?: (req: DevWalletSignRequest) => Promise<boolean>;
}

/**
 * Wraps a `@pactbox/dev-wallet` instance as a standard `@pactbox/wallet`
 * `Wallet` adapter. Every returned signature is still verified in Rust through
 * the runtime's `quicksignResponse`.
 */
export function devWalletAdapter(devWallet: DevWallet, options: DevWalletAdapterOptions = {}): Wallet {
  const events = new WalletEvents();
  const app = {
    origin: options.origin ?? globalThis.location?.origin ?? "local",
    ...(options.appName !== undefined ? { appName: options.appName } : {}),
  };
  let connectedNetwork: string | undefined;
  let grantedAccountNames: readonly string[] | undefined;
  let unsubChange: (() => void) | undefined;
  let lastAccountKey = "";

  function visibleAccounts(networkId: string): readonly Account[] {
    const all = accountsForDevWallet(devWallet, networkId);
    if (grantedAccountNames === undefined) return all;
    const byName = new Map(all.map((a) => [a.accountName, a]));
    return grantedAccountNames.map((n) => byName.get(n)).filter((a): a is Account => a !== undefined);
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
    async connect(networkId: string): Promise<readonly Account[]> {
      const available = accountsForDevWallet(devWallet, networkId);
      let chosen = available;
      if (options.onConnectRequest !== undefined) {
        const picked = await options.onConnectRequest({ ...app, networkId, accounts: available });
        const byName = new Map(available.map((a) => [a.accountName, a]));
        chosen = (picked ?? []).map((a) => byName.get(a.accountName)).filter((a): a is Account => a !== undefined);
        if (chosen.length === 0) {
          throw makeWalletError("Connection request rejected by user", await resolveRuntime(options.runtime));
        }
        grantedAccountNames = chosen.map((a) => a.accountName);
      } else {
        grantedAccountNames = undefined;
      }
      connectedNetwork = networkId;
      lastAccountKey = snapshotKey(chosen);
      unsubChange ??= devWallet.onChange(() => {
        if (connectedNetwork === undefined) return;
        const nextKey = snapshotKey(visibleAccounts(connectedNetwork));
        if (nextKey !== lastAccountKey) {
          lastAccountKey = nextKey;
          events.emit("accounts");
        }
      });
      return chosen;
    },
    disconnect(): Promise<void> {
      connectedNetwork = undefined;
      grantedAccountNames = undefined;
      lastAccountKey = "";
      unsubChange?.();
      unsubChange = undefined;
      events.emit("disconnect");
      return Promise.resolve();
    },
    accounts(): Promise<readonly Account[]> {
      if (connectedNetwork === undefined) return Promise.resolve([]);
      return Promise.resolve(visibleAccounts(connectedNetwork));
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
      let allowedPublicKeys: Set<string> | undefined;
      if (grantedAccountNames !== undefined && connectedNetwork !== undefined) {
        const names = new Set(grantedAccountNames);
        allowedPublicKeys = new Set(
          accountsForDevWallet(devWallet, connectedNetwork)
            .filter((a) => names.has(a.accountName))
            .flatMap((a) => a.publicKeys),
        );
        for (const rec of await devWallet.records()) {
          if (names.has(rec.account)) allowedPublicKeys.add(rec.public);
        }
      }
      const onSignRequest = options.onSignRequest;
      let response: string;
      try {
        response = await devWallet.sign(JSON.stringify(req), {
          ...(allowedPublicKeys !== undefined ? { allowedPublicKeys } : {}),
          ...(options.requireApproval === true || onSignRequest !== undefined ? { requireApproval: true } : {}),
          ...(onSignRequest !== undefined
            ? {
                approver: async (effective, raw) => {
                  if (!(await onSignRequest({ ...app, reviews: raw ?? effective }))) {
                    throw new Error("Signing request rejected by user");
                  }
                  return effective.map(() => true);
                },
              }
            : {}),
        });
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

export { accountsForDevWallet, prioritizeAccount } from "./accounts.js";
export {
  createDevWalletProvider,
  injectDevWalletProvider,
  type DevWalletApp,
  type DevWalletConnectRequest,
  type DevWalletConnection,
  type DevWalletNetwork,
  type DevWalletProvider,
  type DevWalletProviderOptions,
  type DevWalletSignRequest,
  type InjectDevWalletProviderOptions,
} from "./provider.js";
