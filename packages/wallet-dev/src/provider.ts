import { type DevWallet, type Review, TESTNET } from "@pact-toolbox/dev-wallet";
import {
  type Account,
  type KadenaProvider,
  type KadenaProviderInfo,
  type NetworkInfo,
  type WalletKind,
  announceKadenaProvider,
} from "@pact-toolbox/wallet";
import { accountsForDevWallet, prioritizeAccount } from "./accounts.js";

export interface DevWalletNetwork {
  readonly networkId: string;
  readonly networkName?: string;
  readonly urls?: readonly string[];
  readonly chainId?: number;
}

/** The page a provider is handed to, as approval prompts name it. */
export interface DevWalletApp {
  readonly origin: string;
  readonly appName?: string;
}

export interface DevWalletConnectRequest extends DevWalletApp {
  readonly networkId: string;
  readonly accounts: readonly Account[];
}

export interface DevWalletSignRequest extends DevWalletApp {
  readonly reviews: readonly Review[];
}

export interface DevWalletConnection extends DevWalletApp {
  readonly networkId: string;
  readonly accounts: readonly Account[];
}

export interface DevWalletProviderOptions {
  /** Network base URLs reported by `kda_getNetwork`. */
  readonly urls?: readonly string[];
  readonly networkName?: string;
  /** The network the host is on; `kda_getNetwork` reports it until `setNetwork` changes it. */
  readonly network?: DevWalletNetwork;
  readonly origin?: string;
  readonly appName?: string;
  /** Account label or name listed first to the page. */
  readonly activeAccount?: string;
  /**
   * Asks which accounts the page may see. With it, the page sees and signs
   * with the chosen accounts only, and nothing before it connects.
   */
  readonly onConnectRequest?: (req: DevWalletConnectRequest) => Promise<readonly Account[] | null>;
  /** Asks before every signature, development accounts on the local network included. */
  readonly onSignRequest?: (req: DevWalletSignRequest) => Promise<boolean>;
  readonly onConnectionChange?: (connection: DevWalletConnection | undefined) => void;
  /** Storage key keeping the page's granted accounts across reloads. */
  readonly persistKey?: string;
  /** Storage behind `persistKey`; defaults to `localStorage`. */
  readonly storage?: Storage | null;
}

export interface DevWalletProvider extends KadenaProvider {
  readonly isPactDevWallet: true;
  /** The page's granted accounts, or `undefined` before it connects. */
  connection(): DevWalletConnection | undefined;
  /** Moves the page to another network, dropping accounts the wallet cannot sign for there. */
  setNetwork(network: DevWalletNetwork): void;
  /** Lists `account` first when the page was granted it, and tells the page. */
  setActiveAccount(account: string | undefined): void;
  dispose(): void;
}

interface Session {
  readonly networkId: string;
  readonly accountOrder: readonly string[];
}

function readSession(storage: Storage | null, key: string | undefined): Session | undefined {
  if (storage === null || key === undefined) return undefined;
  try {
    const raw = storage.getItem(key);
    if (!raw) return undefined;
    const parsed = JSON.parse(raw) as Partial<Session>;
    if (typeof parsed.networkId !== "string" || !Array.isArray(parsed.accountOrder)) return undefined;
    return {
      networkId: parsed.networkId,
      accountOrder: parsed.accountOrder.filter((a): a is string => typeof a === "string"),
    };
  } catch {
    return undefined;
  }
}

function refusal(devWallet: DevWallet, networkId: string): string {
  if (networkId === "mainnet01") {
    return "The development wallet does not sign for mainnet01; connect eckoWALLET or Chainweaver instead.";
  }
  if (networkId === TESTNET) {
    return `Signing for ${TESTNET} is disabled in the development wallet. Turn on testnet signing first.`;
  }
  return `Network ${networkId} is not enabled in the development wallet (local network: ${devWallet.localNetwork}).`;
}

function requestedNetwork(args: { readonly networkId?: string; readonly data?: unknown }): string | undefined {
  if (typeof args.networkId === "string" && args.networkId.length > 0) return args.networkId;
  const data = args.data as { networkId?: unknown } | null | undefined;
  return typeof data?.networkId === "string" && data.networkId.length > 0 ? data.networkId : undefined;
}

function quicksignPayload(data: unknown): string {
  const list = (data as { commandSigDatas?: unknown } | null | undefined)?.commandSigDatas;
  if (!Array.isArray(list)) throw new Error("kda_requestQuickSign requires data.commandSigDatas");
  return JSON.stringify({ commandSigDatas: list });
}

function connectResult(accounts: readonly Account[]): object {
  const first = accounts[0];
  return {
    status: "success",
    accounts,
    ...(first !== undefined
      ? { account: { account: first.accountName, publicKey: first.publicKeys[0] ?? "" } }
      : {}),
  };
}

/**
 * A `DevWallet` as a Kadena browser provider (`window.kadena`, KIP-15
 * quicksign). One provider serves one page; the host hands it to that page
 * with `injectDevWalletProvider`. Signing stays in the wallet, where Rust
 * refuses mainnet and any network not turned on.
 */
export function createDevWalletProvider(
  devWallet: DevWallet,
  options: DevWalletProviderOptions = {},
): DevWalletProvider {
  const gated = options.onConnectRequest !== undefined;
  const app: DevWalletApp = {
    origin: options.origin ?? globalThis.location?.origin ?? "local",
    ...(options.appName !== undefined ? { appName: options.appName } : {}),
  };
  const storage: Storage | null =
    options.persistKey === undefined
      ? null
      : options.storage !== undefined
        ? options.storage
        : (globalThis.localStorage ?? null);
  const listeners = new Map<string, Set<(...args: unknown[]) => void>>();
  let network = options.network;
  let activeAccount = options.activeAccount;
  let session = readSession(storage, options.persistKey);
  let connected = false;

  function emit(event: string, ...args: unknown[]): void {
    for (const fn of [...(listeners.get(event) ?? [])]) {
      try {
        fn(...args);
      } catch {
        // A page's listener throwing must not stop the others.
      }
    }
  }

  function live(networkId: string): readonly Account[] {
    return prioritizeAccount(accountsForDevWallet(devWallet, networkId), activeAccount);
  }

  function granted(s: Session): readonly Account[] {
    const byName = new Map(live(s.networkId).map((a) => [a.accountName, a]));
    const accounts = s.accountOrder.map((n) => byName.get(n)).filter((a): a is Account => a !== undefined);
    return prioritizeAccount(accounts, activeAccount);
  }

  function connection(): DevWalletConnection | undefined {
    if (!connected || session === undefined) return undefined;
    return { ...app, networkId: session.networkId, accounts: granted(session) };
  }

  function saveSession(next: Session | undefined): void {
    session = next;
    if (storage !== null && options.persistKey !== undefined) {
      try {
        if (next === undefined) storage.removeItem(options.persistKey);
        else storage.setItem(options.persistKey, JSON.stringify(next));
      } catch {
        // Storage may be full or unavailable in a private window.
      }
    }
    options.onConnectionChange?.(connection());
  }

  function accountsOf(networkId: string): readonly Account[] {
    if (!connected || session === undefined) return [];
    return gated ? granted(session) : live(networkId);
  }

  async function connect(networkId: string): Promise<readonly Account[]> {
    if (!devWallet.isNetworkAllowed(networkId)) throw new Error(refusal(devWallet, networkId));
    const available = live(networkId);
    if (session !== undefined && session.networkId === networkId) {
      const restored = granted(session);
      if (restored.length > 0) {
        connected = true;
        options.onConnectionChange?.(connection());
        return restored;
      }
    }
    let chosen = available;
    if (options.onConnectRequest !== undefined) {
      const picked = await options.onConnectRequest({ ...app, networkId, accounts: available });
      const byName = new Map(available.map((a) => [a.accountName, a]));
      chosen = (picked ?? []).map((a) => byName.get(a.accountName)).filter((a): a is Account => a !== undefined);
      if (chosen.length === 0) throw new Error("Connection request rejected by user");
    }
    connected = true;
    saveSession({ networkId, accountOrder: chosen.map((a) => a.accountName) });
    return chosen;
  }

  async function sign(quicksignJson: string): Promise<string> {
    if (gated && (!connected || session === undefined)) {
      throw new Error("Not connected: call kda_connect and approve accounts before signing");
    }
    let allowedPublicKeys: Set<string> | undefined;
    if (gated && session !== undefined) {
      const names = new Set(session.accountOrder);
      allowedPublicKeys = new Set(
        accountsForDevWallet(devWallet, session.networkId)
          .filter((a) => names.has(a.accountName))
          .flatMap((a) => a.publicKeys),
      );
      for (const rec of await devWallet.records()) {
        if (names.has(`k:${rec.public}`)) allowedPublicKeys.add(rec.public);
      }
    }
    const onSignRequest = options.onSignRequest;
    return devWallet.sign(quicksignJson, {
      ...(allowedPublicKeys !== undefined ? { allowedPublicKeys } : {}),
      ...(onSignRequest !== undefined
        ? {
            requireApproval: true,
            approver: async (effective, raw) => {
              if (!(await onSignRequest({ ...app, reviews: raw ?? effective }))) {
                throw new Error("Signing request rejected by user");
              }
              return effective.map(() => true);
            },
          }
        : {}),
    });
  }

  function networkInfo(requested: string | undefined): NetworkInfo {
    const networkId =
      network?.networkId ?? requested ?? session?.networkId ?? devWallet.localNetwork;
    return {
      networkId,
      networkName: network?.networkName ?? options.networkName ?? networkId,
      urls: network?.urls ?? options.urls ?? [],
    };
  }

  const stopWatching = devWallet.onChange(() => {
    if (!connected) return;
    options.onConnectionChange?.(connection());
    emit("res_accountChange");
  });

  return {
    isKadena: true,
    isPactDevWallet: true,
    async request<T = unknown>(args: {
      readonly method: string;
      readonly networkId?: string;
      readonly data?: unknown;
    }): Promise<T> {
      const requested = requestedNetwork(args);
      const current = session?.networkId ?? requested ?? network?.networkId ?? devWallet.localNetwork;
      switch (args.method) {
        case "kda_connect":
          return connectResult(await connect(requested ?? current)) as T;
        case "kda_disconnect":
          connected = false;
          saveSession(undefined);
          emit("res_disconnect");
          return { status: "success" } as T;
        case "kda_checkStatus":
          if (!connected) return { status: "fail", message: "Not connected" } as T;
          return connectResult(accountsOf(current)) as T;
        case "kda_requestAccount": {
          const first = accountsOf(current)[0];
          if (first === undefined) {
            return { status: "fail", message: "No accounts available for this network" } as T;
          }
          return {
            status: "success",
            wallet: { account: first.accountName, publicKey: first.publicKeys[0] ?? "" },
          } as T;
        }
        case "kda_getAccounts":
          return { status: "success", accounts: accountsOf(current) } as T;
        case "kda_getNetwork": {
          const info = networkInfo(requested);
          return {
            id: info.networkId,
            networkId: info.networkId,
            name: info.networkName,
            url: info.urls[0] ?? "",
            urls: info.urls,
          } as T;
        }
        case "kda_requestQuickSign":
          return JSON.parse(await sign(quicksignPayload(args.data))) as T;
        default:
          throw new Error(`Unsupported Kadena provider method: ${args.method}`);
      }
    },
    on(event: string, listener: (...args: unknown[]) => void): void {
      let set = listeners.get(event);
      if (set === undefined) {
        set = new Set();
        listeners.set(event, set);
      }
      set.add(listener);
    },
    off(event: string, listener: (...args: unknown[]) => void): void {
      listeners.get(event)?.delete(listener);
    },
    connection,
    setNetwork(next: DevWalletNetwork): void {
      const changed = next.networkId !== (network?.networkId ?? session?.networkId);
      network = next;
      if (changed && session !== undefined) {
        const reachable = new Set(live(next.networkId).map((a) => a.accountName));
        saveSession({
          networkId: next.networkId,
          accountOrder: session.accountOrder.filter((n) => reachable.has(n)),
        });
      }
      emit("res_networkChange", {
        id: next.networkId,
        networkId: next.networkId,
        name: next.networkName ?? next.networkId,
        url: next.urls?.[0] ?? "",
        urls: next.urls ?? [],
        ...(next.chainId !== undefined ? { chainId: String(next.chainId) } : {}),
      });
      if (!changed || !connected) return;
      // A network the wallet does not sign on, or where none of the app's
      // accounts is, ends the connection: the app would show the old
      // network's accounts and balances as if they were still its.
      if (!devWallet.isNetworkAllowed(next.networkId) || (session?.accountOrder.length ?? 0) === 0) {
        connected = false;
        options.onConnectionChange?.(connection());
        emit("res_disconnect");
        return;
      }
      emit("res_accountChange");
    },
    setActiveAccount(account: string | undefined): void {
      activeAccount = account;
      if (session !== undefined && account !== undefined) {
        const match = live(session.networkId).find((a) => a.label === account || a.accountName === account);
        if (match !== undefined && session.accountOrder.includes(match.accountName)) {
          saveSession({
            ...session,
            accountOrder: [match.accountName, ...session.accountOrder.filter((n) => n !== match.accountName)],
          });
        }
      }
      if (connected) emit("res_accountChange");
    },
    dispose(): void {
      stopWatching();
      listeners.clear();
      if (connected) {
        connected = false;
        options.onConnectionChange?.(undefined);
      }
    },
  };
}

export interface InjectDevWalletProviderOptions extends DevWalletProviderOptions {
  readonly id?: string;
  readonly name?: string;
  readonly icon?: string;
  readonly rdns?: string;
  readonly uuid?: string;
  readonly kind?: WalletKind;
  readonly targetWindow?: Window;
  readonly installGlobal?: boolean;
}

/**
 * Announces a development wallet provider on a window through the
 * `kadena:announceProvider` / `kadena:requestProvider` handshake, and sets
 * `window.kadena` when no extension holds it. Pass a `DevWallet` to serve it
 * with `options`, or a provider the host already made.
 */
export function injectDevWalletProvider(
  source: DevWallet | DevWalletProvider,
  options: InjectDevWalletProviderOptions = {},
): () => void {
  const provider =
    "request" in source ? source : createDevWalletProvider(source, options);
  const id = options.id ?? "dev";
  const info: KadenaProviderInfo = {
    uuid: options.uuid ?? globalThis.crypto.randomUUID(),
    id,
    name: options.name ?? "Development wallet",
    ...(options.icon !== undefined ? { icon: options.icon } : {}),
    rdns: options.rdns ?? `io.kadena.pact-toolbox.${id}`,
    kind: options.kind ?? "embedded",
  };
  const detach = announceKadenaProvider(
    { info, provider },
    {
      ...(options.targetWindow !== undefined ? { targetWindow: options.targetWindow } : {}),
      installGlobal: options.installGlobal ?? true,
    },
  );
  return () => {
    detach();
    provider.dispose();
  };
}
