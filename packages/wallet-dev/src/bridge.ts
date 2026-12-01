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

export const PLAYGROUND_WALLET_CHANNEL = "pact-toolbox:dev-wallet-bridge:v1";

type BridgeMethod = "ping" | "connect" | "accounts" | "network" | "sign";

interface BridgeRequest {
  readonly channel: string;
  readonly kind: "request";
  readonly id: string;
  readonly method: BridgeMethod;
  readonly params?: unknown;
}

interface BridgeReply {
  readonly channel: string;
  readonly kind: "reply";
  readonly id: string;
  readonly result?: unknown;
  readonly error?: string;
}

interface BridgeNotification {
  readonly channel: string;
  readonly kind: "event";
  readonly event: "accounts" | "network" | "disconnect";
}

export interface BridgeTransport {
  postMessage(message: unknown): void;
  onMessage(listener: (message: unknown) => void): () => void;
}

export interface DevWalletBridgeOptions {
  /** Custom channel discriminator; defaults to `PLAYGROUND_WALLET_CHANNEL`. */
  readonly channel?: string;
  /** Host window receiving `postMessage` requests; defaults to `globalThis.window`. */
  readonly hostWindow?: Window;
  /** Optional explicit list of allowed origins; `"null"` (srcdoc iframe) is allowed when `allowSrcdoc` is true. */
  readonly allowedOrigins?: readonly string[];
  /** Allow `srcdoc` iframes whose origin is `"null"`; defaults to `true`. */
  readonly allowSrcdoc?: boolean;
  /** Also listen on a same-origin `BroadcastChannel` for sibling tabs; defaults to `true`. */
  readonly broadcast?: boolean;
  /** Optional explicit transport (used in tests or custom MessagePorts). */
  readonly transport?: BridgeTransport;
  /** Network base URLs reported by `network()`. */
  readonly urls?: readonly string[];
  readonly networkName?: string;
  /** Display name returned to connected dApps. */
  readonly walletName?: string;
}

export interface PlaygroundWalletOptions {
  readonly id?: string;
  readonly name?: string;
  readonly channel?: string;
  /** Host window to post RPC messages to; defaults to `window.parent` (iframe) or `window.opener`. */
  readonly target?: Window;
  readonly targetOrigin?: string;
  /** Also try same-origin `BroadcastChannel` when not embedded in an iframe; defaults to `true`. */
  readonly broadcast?: boolean;
  /** Optional explicit transport (used in tests or custom MessagePorts). */
  readonly transport?: BridgeTransport;
  /** Detection ping timeout in milliseconds; defaults to `350`. */
  readonly detectTimeoutMs?: number;
  /** RPC call timeout in milliseconds; defaults to `120_000` (allows user review time in signing modals). */
  readonly requestTimeoutMs?: number;
  readonly runtime?: WalletRuntime;
}

function accountsFor(devWallet: DevWallet, networkId: string): readonly Account[] {
  const isLocal = networkId === devWallet.localNetwork;
  const isTestnet = networkId === TESTNET;
  if (!isLocal && !(isTestnet && devWallet.testnet)) {
    return [];
  }
  const devByPub = new Map(devWallet.devAccounts.map((a) => [a.public, a]));
  const keys = devWallet.held.filter((k) => (!k.dev && (isLocal || isTestnet)) || (k.dev && isLocal && devByPub.has(k.public)));
  // Put user keys & named dev accounts (alice, bob) ahead of generic sender00..09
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

function isBridgeRequest(msg: unknown, channel: string): msg is BridgeRequest {
  if (typeof msg !== "object" || msg === null) return false;
  const rec = msg as Record<string, unknown>;
  return rec.channel === channel && rec.kind === "request" && typeof rec.id === "string" && typeof rec.method === "string";
}

function isBridgeReply(msg: unknown, channel: string): msg is BridgeReply {
  if (typeof msg !== "object" || msg === null) return false;
  const rec = msg as Record<string, unknown>;
  return rec.channel === channel && rec.kind === "reply" && typeof rec.id === "string";
}

function isBridgeEvent(msg: unknown, channel: string): msg is BridgeNotification {
  if (typeof msg !== "object" || msg === null) return false;
  const rec = msg as Record<string, unknown>;
  return rec.channel === channel && rec.kind === "event" && typeof rec.event === "string";
}

/**
 * Exposes a host `DevWallet` over `postMessage` (and optional same-origin
 * `BroadcastChannel`) so preview iframes and local dApps can connect and
 * request signatures through the host's approval modal.
 */
export function attachDevWalletBridge(
  devWallet: DevWallet,
  options: DevWalletBridgeOptions = {},
): () => void {
  const channel = options.channel ?? PLAYGROUND_WALLET_CHANNEL;
  const allowSrcdoc = options.allowSrcdoc ?? true;
  const walletName = options.walletName ?? "Playground Dev Wallet";
  const peers = new Set<{ post(msg: unknown): void }>();
  const cleanups: (() => void)[] = [];

  async function handle(req: BridgeRequest, reply: (msg: BridgeReply) => void): Promise<void> {
    try {
      switch (req.method) {
        case "ping":
          reply({
            channel,
            kind: "reply",
            id: req.id,
            result: { ok: true, name: walletName, localNetwork: devWallet.localNetwork },
          });
          return;
        case "connect":
        case "accounts": {
          const networkId =
            typeof req.params === "string" && req.params.length > 0
              ? req.params
              : devWallet.localNetwork;
          reply({
            channel,
            kind: "reply",
            id: req.id,
            result: accountsFor(devWallet, networkId),
          });
          return;
        }
        case "network": {
          const networkId =
            typeof req.params === "string" && req.params.length > 0
              ? req.params
              : devWallet.localNetwork;
          const info: NetworkInfo = {
            networkName: options.networkName ?? networkId,
            networkId,
            urls: options.urls ?? [],
          };
          reply({ channel, kind: "reply", id: req.id, result: info });
          return;
        }
        case "sign": {
          if (typeof req.params !== "string") {
            throw new Error("sign requires a KIP-15 quicksign JSON string");
          }
          const response = await devWallet.sign(req.params);
          reply({ channel, kind: "reply", id: req.id, result: response });
          return;
        }
        default:
          reply({
            channel,
            kind: "reply",
            id: req.id,
            error: `unknown bridge method: ${String(req.method)}`,
          });
      }
    } catch (error) {
      reply({
        channel,
        kind: "reply",
        id: req.id,
        error: error instanceof Error ? error.message : String(error),
      });
    }
  }

  if (options.transport !== undefined) {
    const transport = options.transport;
    const peer = { post: (msg: unknown) => transport.postMessage(msg) };
    peers.add(peer);
    cleanups.push(
      transport.onMessage((msg) => {
        if (!isBridgeRequest(msg, channel)) return;
        void handle(msg, (reply) => transport.postMessage(reply));
      }),
    );
  } else {
    const hostWin =
      options.hostWindow ?? (typeof globalThis.window !== "undefined" ? globalThis.window : undefined);
    if (hostWin !== undefined) {
      const onMessage = (event: MessageEvent): void => {
        if (!isBridgeRequest(event.data, channel)) return;
        const allowed = options.allowedOrigins;
        if (allowed !== undefined && allowed.length > 0) {
          const ok = allowed.includes(event.origin) || (allowSrcdoc && event.origin === "null");
          if (!ok) return;
        } else if (event.origin !== hostWin.location.origin && !(allowSrcdoc && event.origin === "null")) {
          return;
        }
        const source = event.source as { postMessage?: (msg: unknown, targetOrigin: string) => void } | null;
        if (source === null || typeof source.postMessage !== "function") return;
        const targetOrigin = event.origin === "null" ? "*" : event.origin;
        const post = (msg: unknown): void => {
          try {
            source.postMessage?.(msg, targetOrigin);
          } catch {
            // Peer frame was navigated or closed.
          }
        };
        peers.add({ post });
        void handle(event.data, post);
      };
      hostWin.addEventListener("message", onMessage);
      cleanups.push(() => hostWin.removeEventListener("message", onMessage));
    }

    if ((options.broadcast ?? true) && typeof BroadcastChannel !== "undefined") {
      try {
        const bc = new BroadcastChannel(channel);
        const peer = { post: (msg: unknown) => bc.postMessage(msg) };
        peers.add(peer);
        const onBc = (event: MessageEvent): void => {
          if (!isBridgeRequest(event.data, channel)) return;
          void handle(event.data, (reply) => bc.postMessage(reply));
        };
        bc.addEventListener("message", onBc);
        cleanups.push(() => {
          bc.removeEventListener("message", onBc);
          bc.close();
        });
      } catch {
        // Ignore BroadcastChannel restriction in opaque origins.
      }
    }
  }

  cleanups.push(
    devWallet.onChange(() => {
      const note: BridgeNotification = { channel, kind: "event", event: "accounts" };
      for (const peer of peers) peer.post(note);
    }),
  );

  return () => {
    peers.clear();
    for (const cleanup of cleanups) cleanup();
  };
}

/**
 * Standard `@pact-toolbox/wallet` adapter for a dApp talking to a host
 * Playground or Dev Wallet over `postMessage` / `BroadcastChannel`. Every
 * returned signature is still verified locally in Rust via `quicksignResponse`.
 */
export function playgroundWallet(options: PlaygroundWalletOptions = {}): Wallet {
  const channel = options.channel ?? PLAYGROUND_WALLET_CHANNEL;
  const detectTimeoutMs = options.detectTimeoutMs ?? 350;
  const requestTimeoutMs = options.requestTimeoutMs ?? 120_000;
  const events = new WalletEvents();
  let connectedNetwork: string | undefined;
  let seq = 0;
  const pending = new Map<
    string,
    { resolve: (value: unknown) => void; reject: (err: Error) => void; timer: ReturnType<typeof setTimeout> }
  >();
  let transport: BridgeTransport | undefined;
  let detachListener: (() => void) | undefined;

  function ensureTransport(): BridgeTransport | null {
    if (transport !== undefined) return transport;
    if (options.transport !== undefined) {
      transport = options.transport;
    } else if (typeof globalThis.window !== "undefined") {
      const win = globalThis.window;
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
        try {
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
        } catch {
          return null;
        }
      } else {
        return null;
      }
    } else {
      return null;
    }

    detachListener = transport.onMessage((msg) => {
      if (isBridgeReply(msg, channel)) {
        const entry = pending.get(msg.id);
        if (entry === undefined) return;
        pending.delete(msg.id);
        clearTimeout(entry.timer);
        if (msg.error !== undefined) entry.reject(new Error(msg.error));
        else entry.resolve(msg.result);
      } else if (isBridgeEvent(msg, channel)) {
        if (connectedNetwork !== undefined) {
          events.emit(msg.event);
        }
      }
    });
    return transport;
  }

  function call<T>(method: BridgeMethod, params: unknown, timeoutMs = requestTimeoutMs): Promise<T> {
    const activeTransport = ensureTransport();
    if (activeTransport === null) {
      return Promise.reject(new Error("Playground dev wallet bridge is not available"));
    }
    const id = `pw-${String(++seq)}-${Math.random().toString(36).slice(2, 8)}`;
    return new Promise<T>((resolve, reject) => {
      const timer = setTimeout(() => {
        pending.delete(id);
        reject(new Error(`Playground wallet request '${method}' timed out`));
      }, timeoutMs);
      pending.set(id, {
        resolve: resolve as (value: unknown) => void,
        reject,
        timer,
      });
      const req: BridgeRequest = { channel, kind: "request", id, method, params };
      activeTransport.postMessage(req);
    });
  }

  return {
    id: options.id ?? "playground",
    name: options.name ?? "Playground Dev Wallet",
    kind: "embedded",
    async detect(): Promise<boolean> {
      try {
        const res = await call<{ ok?: boolean }>("ping", undefined, detectTimeoutMs);
        return res?.ok === true;
      } catch {
        return false;
      }
    },
    async connect(networkId: string): Promise<readonly Account[]> {
      connectedNetwork = networkId;
      return call<readonly Account[]>("connect", networkId);
    },
    disconnect(): Promise<void> {
      connectedNetwork = undefined;
      detachListener?.();
      detachListener = undefined;
      transport = undefined;
      for (const [, entry] of pending) {
        clearTimeout(entry.timer);
        entry.reject(new Error("Disconnected"));
      }
      pending.clear();
      events.emit("disconnect");
      return Promise.resolve();
    },
    accounts(): Promise<readonly Account[]> {
      if (connectedNetwork === undefined) return Promise.resolve([]);
      return call<readonly Account[]>("accounts", connectedNetwork);
    },
    network(): Promise<NetworkInfo> {
      return call<NetworkInfo>("network", connectedNetwork ?? "development");
    },
    async sign(commands: readonly UnsignedCommand[]): Promise<readonly UnsignedCommand[]> {
      if (commands.length === 0) return [];
      const rt = await resolveRuntime(options.runtime);
      const req = rt.quicksignRequest(commands, "kip15");
      let response: string;
      try {
        response = await call<string>("sign", JSON.stringify(req));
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
