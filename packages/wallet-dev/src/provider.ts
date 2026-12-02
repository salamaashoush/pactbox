import { type DevWallet, TESTNET } from "@pact-toolbox/dev-wallet";
import {
  type Account,
  type KadenaProvider,
  type KadenaProviderInfo,
  type NetworkInfo,
  type WalletKind,
  announceKadenaProvider,
} from "@pact-toolbox/wallet";
import {
  type BridgeNetworkState,
  type BridgeTransport,
  PLAYGROUND_WALLET_CHANNEL,
  type PlaygroundWalletOptions,
} from "./bridge.js";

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

function accountsForDevWallet(devWallet: DevWallet, networkId: string): readonly Account[] {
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
  const keys = devWallet.held.filter(
    (k) => (!k.dev && (isLocal || isAllowedRemote)) || (k.dev && isLocal && (devByPub.size === 0 || devByPub.has(k.public))),
  );
  const sorted = [...keys].sort((a, b) => {
    const rank = (k: typeof a) => (!k.dev ? 0 : !k.name.startsWith("sender") ? 1 : 2);
    return rank(a) - rank(b);
  });
  return sorted.map((k) => ({
    accountName: (k.dev ? devByPub.get(k.public)?.account : undefined) ?? `k:${k.public}`,
    label: k.name,
    networkId,
    contract: "coin",
    keyset: { keys: [k.public], pred: "keys-all" },
    existsOnChains: [],
    publicKeys: [k.public],
  }));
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

function buildKadenaProvider(backend: ProviderBackend): KadenaProvider {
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
          connectedNetwork = requestedNet;
          ensureSubscribed();
          const accounts = await backend.connect(requestedNet);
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
 * `pact dev` `DevWallet` through the `attachDevWalletBridge` `postMessage` /
 * `BroadcastChannel` channel.
 */
export function createPlaygroundProvider(options: PlaygroundProviderOptions = {}): KadenaProvider {
  const channel = options.channel ?? PLAYGROUND_WALLET_CHANNEL;
  const requestTimeoutMs = options.requestTimeoutMs ?? 120_000;
  let seq = 0;
  const pending = new Map<
    string,
    { resolve: (value: unknown) => void; reject: (err: Error) => void; timer: ReturnType<typeof setTimeout> }
  >();
  const eventSubscribers = new Set<
    (
      event: "accounts" | "network" | "disconnect",
      payload?: { readonly network?: BridgeNetworkState },
    ) => void
  >();
  let transport: BridgeTransport | undefined;

  function ensureTransport(): BridgeTransport {
    if (transport !== undefined) return transport;
    if (options.transport !== undefined) {
      transport = options.transport;
    } else {
      const win = options.sourceWindow ?? (typeof globalThis.window !== "undefined" ? globalThis.window : undefined);
      if (win === undefined) {
        throw new Error("Playground dev wallet bridge requires a window context");
      }
      const target =
        options.target ??
        (win.parent && win.parent !== win
          ? win.parent
          : win.opener && win.opener !== win
            ? (win.opener as Window)
            : undefined);
      const targetOrigin = options.targetOrigin ?? "*";

      if (target !== undefined) {
        transport = {
          postMessage(message: unknown) {
            target.postMessage(message, targetOrigin);
          },
          onMessage(listener: (message: unknown) => void) {
            const handler = (event: MessageEvent): void => listener(event.data);
            win.addEventListener("message", handler);
            return () => win.removeEventListener("message", handler);
          },
        };
      } else if ((options.broadcast ?? true) && typeof BroadcastChannel !== "undefined") {
        const bc = new BroadcastChannel(channel);
        transport = {
          postMessage(message: unknown) {
            bc.postMessage(message);
          },
          onMessage(listener: (message: unknown) => void) {
            const handler = (event: MessageEvent): void => listener(event.data);
            bc.addEventListener("message", handler);
            return () => bc.removeEventListener("message", handler);
          },
        };
      } else {
        throw new Error("Playground dev wallet bridge is not available");
      }
    }

    transport.onMessage((msg) => {
      if (typeof msg !== "object" || msg === null) return;
      const rec = msg as Record<string, unknown>;
      if (rec.channel !== channel) return;
      if (rec.kind === "reply" && typeof rec.id === "string") {
        const entry = pending.get(rec.id);
        if (entry === undefined) return;
        pending.delete(rec.id);
        clearTimeout(entry.timer);
        if (typeof rec.error === "string") entry.reject(new Error(rec.error));
        else entry.resolve(rec.result);
      } else if (
        rec.kind === "event" &&
        (rec.event === "accounts" || rec.event === "network" || rec.event === "disconnect")
      ) {
        const net =
          typeof rec.network === "object" && rec.network !== null
            ? (rec.network as BridgeNetworkState)
            : undefined;
        for (const fn of eventSubscribers) fn(rec.event, net !== undefined ? { network: net } : undefined);
      }
    });
    return transport;
  }

  function resolvedAppName(): string | undefined {
    if (options.appName) return options.appName;
    try {
      const title = options.sourceWindow?.document?.title?.trim();
      return title && title.length > 0 ? title : undefined;
    } catch {
      return undefined;
    }
  }

  function call<T>(
    method: "connect" | "disconnect" | "accounts" | "network" | "sign",
    params: unknown,
  ): Promise<T> {
    const active = ensureTransport();
    const id = `kp-${String(++seq)}-${Math.random().toString(36).slice(2, 8)}`;
    return new Promise<T>((resolve, reject) => {
      const timer = setTimeout(() => {
        pending.delete(id);
        reject(new Error(`Playground wallet request '${method}' timed out`));
      }, requestTimeoutMs);
      pending.set(id, {
        resolve: resolve as (value: unknown) => void,
        reject,
        timer,
      });
      active.postMessage({ channel, kind: "request", id, method, params });
    });
  }

  return buildKadenaProvider({
    localNetwork: "development",
    connect: (networkId) => {
      const appName = resolvedAppName();
      return call<readonly Account[]>("connect", appName !== undefined ? { networkId, appName } : networkId);
    },
    disconnect: async (networkId) => {
      const appName = resolvedAppName();
      try {
        await call("disconnect", { ...(networkId !== undefined ? { networkId } : {}), ...(appName !== undefined ? { appName } : {}) });
      } catch {
        // Ignore disconnect errors if host bridge is gone.
      }
    },
    accounts: (networkId) => {
      const appName = resolvedAppName();
      return call<readonly Account[]>("accounts", appName !== undefined ? { networkId, appName } : networkId);
    },
    network: (networkId) => call<NetworkInfo>("network", networkId),
    signQuicksign: (quicksignJson) => {
      const appName = resolvedAppName();
      return call<string>("sign", appName !== undefined ? { quicksignJson, appName } : quicksignJson);
    },
    onChange(listener) {
      ensureTransport();
      eventSubscribers.add(listener);
      return () => {
        eventSubscribers.delete(listener);
      };
    },
  });
}

function isKadenaProvider(value: DevWallet | KadenaProvider): value is KadenaProvider {
  return (value as Partial<KadenaProvider>).isKadena === true && typeof (value as Partial<KadenaProvider>).request === "function";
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
  const provider = isKadenaProvider(source) ? source : createDevWalletProvider(source, options);
  const id = options.id ?? "dev";
  const info: KadenaProviderInfo = {
    uuid: options.uuid ?? `pact-toolbox:${id}`,
    id,
    name: options.name ?? "Development wallet",
    ...(options.icon !== undefined ? { icon: options.icon } : {}),
    rdns: options.rdns ?? `io.kadena.pact-toolbox.${id}`,
    kind: options.kind ?? "embedded",
  };
  return announceKadenaProvider(
    { info, provider },
    {
      ...(options.targetWindow !== undefined ? { targetWindow: options.targetWindow } : {}),
      installGlobal: options.installGlobal ?? true,
    },
  );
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
    uuid: options.uuid ?? "pact-toolbox:playground",
    kind: options.kind ?? "embedded",
    ...(options.targetWindow !== undefined ? { targetWindow: options.targetWindow } : {}),
    installGlobal: options.installGlobal ?? true,
  });
}
