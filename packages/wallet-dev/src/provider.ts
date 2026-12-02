import type { DevWallet } from "@pact-toolbox/dev-wallet";
import {
  type Account,
  type KadenaProvider,
  type KadenaProviderInfo,
  type NetworkInfo,
  type WalletKind,
  announceKadenaProvider,
} from "@pact-toolbox/wallet";
import { accountsForDevWallet } from "./accounts.js";
import type { PlaygroundWalletOptions } from "./bridge.js";
import { BridgeClient, type BridgeNetworkState, randomBridgeId } from "./client.js";

export interface DevWalletProviderOptions {
  /** Network base URLs reported by `kda_getNetwork`. */
  readonly urls?: readonly string[];
  readonly networkName?: string;
}

export interface PlaygroundProviderOptions extends Omit<PlaygroundWalletOptions, "id" | "name" | "runtime"> {
  /** Window listening for bridge replies (defaults to `globalThis.window`). */
  readonly sourceWindow?: Window;
  /** Human-readable dApp name forwarded to the host wallet's connect & signing modals. */
  readonly appName?: string;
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

export interface InjectPlaygroundProviderOptions extends PlaygroundProviderOptions {
  readonly id?: string;
  readonly name?: string;
  readonly icon?: string;
  readonly rdns?: string;
  readonly uuid?: string;
  readonly kind?: WalletKind;
  readonly targetWindow?: Window;
  readonly installGlobal?: boolean;
}

interface ProviderBackend {
  readonly localNetwork: string;
  connect(networkId: string): Promise<readonly Account[]>;
  disconnect?(networkId?: string): Promise<void>;
  accounts(networkId: string): Promise<readonly Account[]>;
  network(networkId: string): Promise<NetworkInfo>;
  signQuicksign(quicksignJson: string): Promise<string>;
  onChange(
    listener: (
      event: "accounts" | "network" | "disconnect",
      payload?: { readonly network?: BridgeNetworkState },
    ) => void,
  ): () => void;
  dispose?(): void;
}

interface DisposableKadenaProvider extends KadenaProvider {
  readonly _dispose?: () => void;
}

function generateProviderUuid(): string {
  if (typeof globalThis.crypto !== "undefined" && typeof globalThis.crypto.randomUUID === "function") {
    return globalThis.crypto.randomUUID();
  }
  return randomBridgeId("uuid");
}

function extractQuicksignPayload(data: unknown): string {
  if (typeof data === "string") return data;
  if (data !== null && typeof data === "object") {
    const rec = data as Record<string, unknown>;
    const list = rec.commandSigDatas ?? rec.cmdSigDatas;
    if (Array.isArray(list)) {
      return JSON.stringify({ commandSigDatas: list });
    }
  }
  throw new Error("kda_requestQuickSign requires data.commandSigDatas");
}

function buildKadenaProvider(backend: ProviderBackend): DisposableKadenaProvider {
  const listeners = new Map<string, Set<(...args: unknown[]) => void>>();
  let connectedNetwork: string | undefined;
  let unsubBackend: (() => void) | undefined;

  function emit(event: string, ...args: unknown[]): void {
    const set = listeners.get(event);
    if (set === undefined) return;
    for (const fn of [...set]) {
      try {
        fn(...args);
      } catch {
        // Isolate subscriber errors.
      }
    }
  }

  function ensureSubscribed(): void {
    if (unsubBackend !== undefined) return;
    unsubBackend = backend.onChange((ev, payload) => {
      if (ev === "network") {
        const nextNet = payload?.network;
        const netId = nextNet?.networkId ?? connectedNetwork ?? backend.localNetwork;
        if (connectedNetwork !== undefined && nextNet?.networkId) {
          connectedNetwork = nextNet.networkId;
        }
        emit("res_networkChange", {
          id: netId,
          networkId: netId,
          name: nextNet?.networkName ?? netId,
          url: nextNet?.urls?.[0] ?? "",
          urls: nextNet?.urls ?? [],
          ...(nextNet?.chainId !== undefined ? { chainId: String(nextNet.chainId) } : {}),
        });
        return;
      }
      if (connectedNetwork === undefined) return;
      if (ev === "accounts") emit("res_accountChange");
      else if (ev === "disconnect") {
        connectedNetwork = undefined;
        emit("res_disconnect");
      }
    });
  }

  return {
    isKadena: true,
    isPactDevWallet: true,
    async request<T = unknown>(args: {
      readonly method: string;
      readonly networkId?: string;
      readonly data?: unknown;
    }): Promise<T> {
      const requestedNet =
        (typeof args.networkId === "string" && args.networkId.length > 0 ? args.networkId : undefined) ??
        (args.data !== null &&
        typeof args.data === "object" &&
        typeof (args.data as { networkId?: unknown }).networkId === "string"
          ? (args.data as { networkId: string }).networkId
          : undefined) ??
        connectedNetwork ??
        backend.localNetwork;

      switch (args.method) {
        case "kda_connect": {
          const accounts = await backend.connect(requestedNet);
          connectedNetwork = requestedNet;
          ensureSubscribed();
          const first = accounts[0];
          return {
            status: "success",
            accounts,
            ...(first !== undefined
              ? {
                  account: {
                    account: first.accountName,
                    publicKey: first.publicKeys[0] ?? "",
                  },
                }
              : {}),
          } as T;
        }
        case "kda_disconnect": {
          const prevNet = connectedNetwork;
          connectedNetwork = undefined;
          unsubBackend?.();
          unsubBackend = undefined;
          await backend.disconnect?.(prevNet);
          emit("res_disconnect");
          return { status: "success" } as T;
        }
        case "kda_checkStatus": {
          if (connectedNetwork === undefined) {
            return { status: "fail", message: "Not connected" } as T;
          }
          const accounts = await backend.accounts(connectedNetwork);
          const first = accounts[0];
          return {
            status: "success",
            accounts,
            ...(first !== undefined
              ? {
                  account: {
                    account: first.accountName,
                    publicKey: first.publicKeys[0] ?? "",
                  },
                }
              : {}),
          } as T;
        }
        case "kda_requestAccount": {
          const net = connectedNetwork ?? requestedNet;
          const accounts = await backend.accounts(net);
          const first = accounts[0];
          if (first === undefined) {
            return { status: "fail", message: "No accounts available for this network" } as T;
          }
          return {
            status: "success",
            wallet: {
              account: first.accountName,
              publicKey: first.publicKeys[0] ?? "",
            },
          } as T;
        }
        case "kda_getAccounts":
        case "kadena_getAccounts_v2": {
          const net = connectedNetwork ?? requestedNet;
          const accounts = await backend.accounts(net);
          return { status: "success", accounts } as T;
        }
        case "kda_getNetwork": {
          const info = await backend.network(requestedNet);
          return {
            id: info.networkId,
            networkId: info.networkId,
            name: info.networkName,
            url: info.urls[0] ?? "",
            urls: info.urls,
          } as T;
        }
        case "kda_requestQuickSign": {
          const payload = extractQuicksignPayload(args.data);
          const raw = await backend.signQuicksign(payload);
          return JSON.parse(raw) as T;
        }
        default:
          throw new Error(`Unsupported Kadena provider method: ${args.method}`);
      }
    },
    on(event: string, listener: (...args: unknown[]) => void): void {
      ensureSubscribed();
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
    _dispose(): void {
      connectedNetwork = undefined;
      unsubBackend?.();
      unsubBackend = undefined;
      listeners.clear();
      backend.dispose?.();
    },
  };
}

/**
 * Wraps an in-process `DevWallet` as a standard Kadena browser provider
 * (`isKadena: true`, KIP-15 `kda_requestQuickSign`, `kda_connect`, etc.).
 */
export function createDevWalletProvider(
  devWallet: DevWallet,
  options: DevWalletProviderOptions = {},
): KadenaProvider {
  return buildKadenaProvider({
    localNetwork: devWallet.localNetwork,
    connect: (networkId) => Promise.resolve(accountsForDevWallet(devWallet, networkId)),
    accounts: (networkId) => Promise.resolve(accountsForDevWallet(devWallet, networkId)),
    network: (networkId) =>
      Promise.resolve({
        networkName: options.networkName ?? networkId,
        networkId,
        urls: options.urls ?? [],
      }),
    signQuicksign: (json) => devWallet.sign(json),
    onChange: (listener) => devWallet.onChange(() => listener("accounts")),
  });
}

/**
 * Creates a standard `KadenaProvider` that talks to a host Playground or
 * `pact dev` `DevWallet` through `attachDevWalletBridge`.
 */
export function createPlaygroundProvider(options: PlaygroundProviderOptions = {}): KadenaProvider {
  const client = new BridgeClient({
    ...(options.channel !== undefined ? { channel: options.channel } : {}),
    ...(options.sourceWindow !== undefined ? { sourceWindow: options.sourceWindow } : {}),
    ...(options.target !== undefined ? { target: options.target } : {}),
    ...(options.targetOrigin !== undefined ? { targetOrigin: options.targetOrigin } : {}),
    ...(options.broadcast !== undefined ? { broadcast: options.broadcast } : {}),
    ...(options.transport !== undefined ? { transport: options.transport } : {}),
    ...(options.requestTimeoutMs !== undefined ? { requestTimeoutMs: options.requestTimeoutMs } : {}),
  });

  function resolvedAppName(): string | undefined {
    if (options.appName) return options.appName;
    try {
      const title = options.sourceWindow?.document?.title?.trim();
      return title && title.length > 0 ? title : undefined;
    } catch {
      return undefined;
    }
  }

  return buildKadenaProvider({
    localNetwork: "development",
    connect: (networkId) => {
      const appName = resolvedAppName();
      return client.call<readonly Account[]>(
        "connect",
        appName !== undefined ? { networkId, appName } : networkId,
      );
    },
    disconnect: async (networkId) => {
      const appName = resolvedAppName();
      try {
        await client.call(
          "disconnect",
          {
            ...(networkId !== undefined ? { networkId } : {}),
            ...(appName !== undefined ? { appName } : {}),
          },
          1500,
        );
      } catch {
        // Ignore disconnect errors if host bridge is gone.
      }
    },
    accounts: (networkId) => {
      const appName = resolvedAppName();
      return client.call<readonly Account[]>(
        "accounts",
        appName !== undefined ? { networkId, appName } : networkId,
      );
    },
    network: (networkId) => client.call<NetworkInfo>("network", networkId),
    signQuicksign: (quicksignJson) => {
      const appName = resolvedAppName();
      return client.call<string>(
        "sign",
        appName !== undefined ? { quicksignJson, appName } : quicksignJson,
      );
    },
    onChange(listener) {
      return client.subscribe(listener);
    },
    dispose() {
      client.dispose("Provider detached");
    },
  });
}

function isKadenaProvider(value: DevWallet | KadenaProvider): value is KadenaProvider {
  return (
    (value as Partial<KadenaProvider>).isKadena === true &&
    typeof (value as Partial<KadenaProvider>).request === "function"
  );
}

/**
 * Announces an in-process `DevWallet` (or an existing `KadenaProvider`) onto a
 * window using the EIP-6963-style `kadena:announceProvider` /
 * `kadena:requestProvider` handshake, and installs `window.kadena` when no
 * external browser extension already occupies it.
 */
export function injectDevWalletProvider(
  source: DevWallet | KadenaProvider,
  options: InjectDevWalletProviderOptions = {},
): () => void {
  const provider: DisposableKadenaProvider = isKadenaProvider(source)
    ? (source as DisposableKadenaProvider)
    : createDevWalletProvider(source, options);
  const id = options.id ?? "dev";
  const info: KadenaProviderInfo = {
    uuid: options.uuid ?? generateProviderUuid(),
    id,
    name: options.name ?? "Development wallet",
    ...(options.icon !== undefined ? { icon: options.icon } : {}),
    rdns: options.rdns ?? `io.kadena.pact-toolbox.${id}`,
    kind: options.kind ?? "embedded",
  };
  const detachAnnounce = announceKadenaProvider(
    { info, provider },
    {
      ...(options.targetWindow !== undefined ? { targetWindow: options.targetWindow } : {}),
      installGlobal: options.installGlobal ?? true,
    },
  );
  return () => {
    detachAnnounce();
    provider._dispose?.();
  };
}

/**
 * Announces the bridged Playground Dev Wallet onto `targetWindow` using the
 * standard `kadena:announceProvider` / `window.kadena` protocol.
 */
export function injectPlaygroundProvider(options: InjectPlaygroundProviderOptions = {}): () => void {
  const sourceWindow = options.sourceWindow ?? options.targetWindow;
  const provider = createPlaygroundProvider({
    ...options,
    ...(sourceWindow !== undefined ? { sourceWindow } : {}),
  });
  return injectDevWalletProvider(provider, {
    id: options.id ?? "playground",
    name: options.name ?? "Playground Dev Wallet",
    ...(options.icon !== undefined ? { icon: options.icon } : {}),
    rdns: options.rdns ?? "io.kadena.playground",
    ...(options.uuid !== undefined ? { uuid: options.uuid } : {}),
    kind: options.kind ?? "embedded",
    ...(options.targetWindow !== undefined ? { targetWindow: options.targetWindow } : {}),
    installGlobal: options.installGlobal ?? true,
  });
}
