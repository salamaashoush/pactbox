import { type DevWallet, type Review, TESTNET } from "@pact-toolbox/dev-wallet";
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

type BridgeMethod = "ping" | "connect" | "disconnect" | "accounts" | "network" | "sign";

export interface BridgeConnectRequest {
  readonly origin: string;
  readonly appName?: string;
  readonly networkId: string;
  readonly accounts: readonly Account[];
}

export interface BridgeSignRequest {
  readonly origin: string;
  readonly appName?: string;
  readonly quicksignJson: string;
  readonly reviews: readonly Review[];
}

export interface BridgeConnection {
  readonly origin: string;
  readonly appName?: string;
  readonly networkId: string;
  readonly accounts: readonly Account[];
}

export interface BridgeNetworkState {
  readonly networkId: string;
  readonly networkName?: string;
  readonly urls?: readonly string[];
  readonly chainId?: number;
}

export interface DevWalletBridgeHandle {
  /** Detaches all message/BroadcastChannel listeners and subscriptions. */
  (): void;
  /** Broadcasts a host network or chain change (`res_networkChange` / `network`) to connected dApps. */
  notifyNetworkChange(network: BridgeNetworkState): void;
  /** Promotes the selected account to primary and broadcasts `res_accountChange` / `accounts`. */
  notifyAccountChange(activeAccount?: string): void;
}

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
  readonly network?: BridgeNetworkState;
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
  /** Initial active network reported by `network()` and `kda_getNetwork`. */
  readonly initialNetwork?: BridgeNetworkState;
  /** Initial active account label or address prioritized first for connected dApps. */
  readonly initialActiveAccount?: string;
  /** Display name returned to connected dApps. */
  readonly walletName?: string;
  /** Optional approval prompt shown when an external dApp requests `kda_connect`. */
  readonly onConnectRequest?: (req: BridgeConnectRequest) => Promise<readonly Account[] | null>;
  /** Optional approval prompt shown when an external dApp requests `kda_requestQuickSign`. */
  readonly onSignRequest?: (req: BridgeSignRequest) => Promise<boolean>;
  /** Called whenever a dApp connects or disconnects via the bridge. */
  readonly onConnectionsChange?: (connections: readonly BridgeConnection[]) => void;
  /** Optional storage key to persist approved dApp sessions across page reloads. */
  readonly persistKey?: string;
  /** Storage backing `persistKey`; defaults to `localStorage` when `persistKey` is set. */
  readonly storage?: Storage | null;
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
  const isAllowedRemote =
    !isLocal &&
    (typeof devWallet.isNetworkAllowed === "function"
      ? devWallet.isNetworkAllowed(networkId)
      : networkId === TESTNET && devWallet.testnet);
  if (!isLocal && !isAllowedRemote) {
    return [];
  }
  const devByPub = new Map(devWallet.devAccounts.map((a) => [a.public, a]));
  const keys = devWallet.held.filter((k) => (!k.dev && (isLocal || isAllowedRemote)) || (k.dev && isLocal && devByPub.has(k.public)));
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

function prioritizeAccount(
  accounts: readonly Account[],
  activeHint: string | undefined,
): readonly Account[] {
  if (!activeHint || accounts.length <= 1) return accounts;
  const idx = accounts.findIndex((a) => a.label === activeHint || a.accountName === activeHint);
  if (idx <= 0) return accounts;
  return [accounts[idx]!, ...accounts.slice(0, idx), ...accounts.slice(idx + 1)];
}

/**
 * Exposes a host `DevWallet` over `postMessage` (and optional same-origin
 * `BroadcastChannel`) so preview iframes and local dApps can connect and
 * request signatures through the host's approval modal.
 */
export function attachDevWalletBridge(
  devWallet: DevWallet,
  options: DevWalletBridgeOptions = {},
): DevWalletBridgeHandle {
  const channel = options.channel ?? PLAYGROUND_WALLET_CHANNEL;
  const allowSrcdoc = options.allowSrcdoc ?? true;
  const walletName = options.walletName ?? "Playground Dev Wallet";
  const peers = new Map<unknown, (msg: unknown) => void>();
  const cleanups: (() => void)[] = [];
  let currentNetwork: BridgeNetworkState = options.initialNetwork ?? {
    networkId: devWallet.localNetwork,
    networkName: options.networkName ?? devWallet.localNetwork,
    urls: options.urls ?? [],
  };
  let activeAccountHint: string | undefined = options.initialActiveAccount;
  interface StoredSession {
    readonly origin: string;
    readonly appName?: string;
    readonly networkId: string;
    readonly accountOrder: readonly string[];
  }

  const persistKey = options.persistKey;
  const sessionStorage: Storage | null =
    persistKey === undefined
      ? null
      : options.storage !== undefined
        ? options.storage
        : typeof globalThis.localStorage !== "undefined"
          ? globalThis.localStorage
          : null;

  const approvedSessions = new Map<string, StoredSession>();

  function loadPersistedSessions(): void {
    if (sessionStorage === null || persistKey === undefined) return;
    try {
      const raw = sessionStorage.getItem(persistKey);
      if (!raw) return;
      const parsed = JSON.parse(raw) as unknown;
      if (!Array.isArray(parsed)) return;
      for (const entry of parsed) {
        if (
          Array.isArray(entry) &&
          typeof entry[0] === "string" &&
          typeof entry[1] === "object" &&
          entry[1] !== null
        ) {
          const rec = entry[1] as Partial<StoredSession>;
          if (
            typeof rec.origin === "string" &&
            typeof rec.networkId === "string" &&
            Array.isArray(rec.accountOrder)
          ) {
            approvedSessions.set(entry[0], {
              origin: rec.origin,
              ...(typeof rec.appName === "string" ? { appName: rec.appName } : {}),
              networkId: rec.networkId,
              accountOrder: rec.accountOrder.filter((a): a is string => typeof a === "string"),
            });
          }
        }
      }
    } catch {
      // Ignore corrupt persisted sessions.
    }
  }

  function savePersistedSessions(): void {
    if (sessionStorage === null || persistKey === undefined) return;
    try {
      sessionStorage.setItem(persistKey, JSON.stringify([...approvedSessions.entries()]));
    } catch {
      // Ignore storage quota or private-mode errors.
    }
  }

  loadPersistedSessions();

  function emitConnections(): void {
    if (options.onConnectionsChange === undefined) return;
    const list: BridgeConnection[] = [];
    for (const session of approvedSessions.values()) {
      const live = accountsFor(devWallet, session.networkId);
      const byName = new Map(live.map((a) => [a.accountName, a]));
      const accounts = session.accountOrder
        .map((name) => byName.get(name))
        .filter((a): a is Account => a !== undefined);
      list.push({
        origin: session.origin,
        ...(session.appName !== undefined ? { appName: session.appName } : {}),
        networkId: session.networkId,
        accounts,
      });
    }
    options.onConnectionsChange(list);
  }

  function parseNetworkAndApp(params: unknown): { networkId: string; appName?: string } {
    if (typeof params === "string" && params.length > 0) {
      return { networkId: params };
    }
    if (typeof params === "object" && params !== null) {
      const rec = params as { networkId?: unknown; appName?: unknown };
      const networkId =
        typeof rec.networkId === "string" && rec.networkId.length > 0
          ? rec.networkId
          : devWallet.localNetwork;
      const appName = typeof rec.appName === "string" && rec.appName.length > 0 ? rec.appName : undefined;
      return appName !== undefined ? { networkId, appName } : { networkId };
    }
    return { networkId: devWallet.localNetwork };
  }

  async function handle(
    req: BridgeRequest,
    reply: (msg: BridgeReply) => void,
    peerOrigin: string,
  ): Promise<void> {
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
        case "connect": {
          const { networkId, appName } = parseNetworkAndApp(req.params);
          const isLocal = networkId === devWallet.localNetwork;
          const isAllowed =
            isLocal ||
            (typeof devWallet.isNetworkAllowed === "function"
              ? devWallet.isNetworkAllowed(networkId)
              : networkId === TESTNET && devWallet.testnet);
          if (!isAllowed) {
            const msg =
              networkId === "mainnet01"
                ? `${walletName} does not sign for mainnet01 — connect eckoWALLET or Chainweaver instead.`
                : networkId === TESTNET
                  ? `Signing for ${TESTNET} is disabled in ${walletName}. Enable testnet signing in the Wallet switcher first.`
                  : `Network ${networkId} is not enabled in ${walletName}.`;
            reply({ channel, kind: "reply", id: req.id, error: msg });
            return;
          }
          const all = prioritizeAccount(accountsFor(devWallet, networkId), activeAccountHint);
          const sessionKey = `${peerOrigin}|${appName ?? ""}|${networkId}`;
          const existing = approvedSessions.get(sessionKey);
          let approved: readonly Account[] = all;
          if (existing !== undefined) {
            const byName = new Map(all.map((a) => [a.accountName, a]));
            const restored = prioritizeAccount(
              existing.accountOrder
                .map((name) => byName.get(name))
                .filter((a): a is Account => a !== undefined),
              activeAccountHint,
            );
            if (restored.length > 0) {
              emitConnections();
              reply({
                channel,
                kind: "reply",
                id: req.id,
                result: restored,
              });
              return;
            }
          }
          if (options.onConnectRequest !== undefined) {
            const picked = await options.onConnectRequest({
              origin: peerOrigin,
              ...(appName !== undefined ? { appName } : {}),
              networkId,
              accounts: all,
            });
            if (picked === null || picked.length === 0) {
              reply({
                channel,
                kind: "reply",
                id: req.id,
                error: "Connection rejected by user",
              });
              return;
            }
            approved = picked;
          }
          approvedSessions.set(sessionKey, {
            origin: peerOrigin,
            ...(appName !== undefined ? { appName } : {}),
            networkId,
            accountOrder: approved.map((a) => a.accountName),
          });
          savePersistedSessions();
          emitConnections();
          reply({
            channel,
            kind: "reply",
            id: req.id,
            result: approved,
          });
          return;
        }
        case "disconnect": {
          const { networkId, appName } = parseNetworkAndApp(req.params);
          const sessionKey = `${peerOrigin}|${appName ?? ""}|${networkId}`;
          if (approvedSessions.delete(sessionKey)) {
            savePersistedSessions();
            emitConnections();
          } else {
            // Clear any matching origin sessions if appName/networkId omitted.
            let removed = false;
            for (const [k, v] of approvedSessions) {
              if (v.origin === peerOrigin && (appName === undefined || v.appName === appName)) {
                approvedSessions.delete(k);
                removed = true;
              }
            }
            if (removed) {
              savePersistedSessions();
              emitConnections();
            }
          }
          reply({ channel, kind: "reply", id: req.id, result: { ok: true } });
          return;
        }
        case "accounts": {
          const { networkId, appName } = parseNetworkAndApp(req.params);
          const live = prioritizeAccount(accountsFor(devWallet, networkId), activeAccountHint);
          const sessionKey = `${peerOrigin}|${appName ?? ""}|${networkId}`;
          const session = approvedSessions.get(sessionKey);
          if (session !== undefined && options.onConnectRequest !== undefined) {
            const byName = new Map(live.map((a) => [a.accountName, a]));
            const filtered = prioritizeAccount(
              session.accountOrder
                .map((name) => byName.get(name))
                .filter((a): a is Account => a !== undefined),
              activeAccountHint,
            );
            reply({ channel, kind: "reply", id: req.id, result: filtered });
            return;
          }
          reply({
            channel,
            kind: "reply",
            id: req.id,
            result: live,
          });
          return;
        }
        case "network": {
          const { networkId } = parseNetworkAndApp(req.params);
          const netId = currentNetwork.networkId || networkId;
          const info: NetworkInfo = {
            networkName: currentNetwork.networkName ?? options.networkName ?? netId,
            networkId: netId,
            urls: currentNetwork.urls ?? options.urls ?? [],
          };
          reply({ channel, kind: "reply", id: req.id, result: info });
          return;
        }
        case "sign": {
          let quicksignJson: string | undefined;
          let appName: string | undefined;
          if (typeof req.params === "string") {
            quicksignJson = req.params;
          } else if (typeof req.params === "object" && req.params !== null) {
            const rec = req.params as { quicksignJson?: unknown; appName?: unknown };
            if (typeof rec.quicksignJson === "string") quicksignJson = rec.quicksignJson;
            if (typeof rec.appName === "string" && rec.appName.length > 0) appName = rec.appName;
          }
          if (quicksignJson === undefined) {
            throw new Error("sign requires a KIP-15 quicksign JSON string");
          }
          if (options.onSignRequest !== undefined) {
            const reviews = await devWallet.review(quicksignJson);
            const allowed = await options.onSignRequest({
              origin: peerOrigin,
              ...(appName !== undefined ? { appName } : {}),
              quicksignJson,
              reviews,
            });
            if (!allowed) {
              reply({
                channel,
                kind: "reply",
                id: req.id,
                error: "Signing request rejected by user",
              });
              return;
            }
          }
          const response = await devWallet.sign(quicksignJson);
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
    peers.set(transport, (msg: unknown) => transport.postMessage(msg));
    cleanups.push(
      transport.onMessage((msg) => {
        if (!isBridgeRequest(msg, channel)) return;
        void handle(msg, (reply) => transport.postMessage(reply), "local");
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
        const source = event.source as { closed?: boolean; postMessage?: (msg: unknown, targetOrigin: string) => void } | null;
        if (source === null || typeof source.postMessage !== "function") return;
        const targetOrigin = event.origin === "null" ? "*" : event.origin;
        const post = (msg: unknown): void => {
          if (source.closed) {
            peers.delete(source);
            return;
          }
          try {
            source.postMessage?.(msg, targetOrigin);
          } catch {
            peers.delete(source);
          }
        };
        peers.set(source, post);
        void handle(event.data, post, event.origin === "null" ? "preview" : event.origin);
      };
      hostWin.addEventListener("message", onMessage);
      cleanups.push(() => hostWin.removeEventListener("message", onMessage));
    }

    if ((options.broadcast ?? true) && typeof BroadcastChannel !== "undefined") {
      try {
        const bc = new BroadcastChannel(channel);
        peers.set(bc, (msg: unknown) => bc.postMessage(msg));
        const onBc = (event: MessageEvent): void => {
          if (!isBridgeRequest(event.data, channel)) return;
          const origin = hostWin?.location?.origin ?? "same-origin";
          void handle(event.data, (reply) => bc.postMessage(reply), origin);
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

  if (approvedSessions.size > 0) {
    // Defer initial emit out of synchronous component-setup scopes (e.g. Barq/Solid).
    queueMicrotask(() => emitConnections());
  }

  function broadcastEvent(note: BridgeNotification): void {
    for (const post of [...peers.values()]) post(note);
  }

  cleanups.push(
    devWallet.onChange(() => {
      emitConnections();
      broadcastEvent({ channel, kind: "event", event: "accounts" });
    }),
  );

  function notifyNetworkChange(next: BridgeNetworkState): void {
    const prevId = currentNetwork.networkId;
    currentNetwork = next;
    if (prevId !== next.networkId) {
      // Update active sessions to follow the host's network switch so dApps stay synced.
      const remapped = new Map<string, StoredSession>();
      for (const [, sess] of approvedSessions) {
        const nextKey = `${sess.origin}|${sess.appName ?? ""}|${next.networkId}`;
        const live = prioritizeAccount(accountsFor(devWallet, next.networkId), activeAccountHint);
        remapped.set(nextKey, {
          ...sess,
          networkId: next.networkId,
          accountOrder: live.length > 0 ? live.map((a) => a.accountName) : sess.accountOrder,
        });
      }
      approvedSessions.clear();
      for (const [k, v] of remapped) approvedSessions.set(k, v);
      savePersistedSessions();
      emitConnections();
    }
    broadcastEvent({ channel, kind: "event", event: "network", network: next });
    if (prevId !== next.networkId) {
      broadcastEvent({ channel, kind: "event", event: "accounts" });
    }
  }

  function notifyAccountChange(nextAccount?: string): void {
    activeAccountHint = nextAccount;
    if (nextAccount !== undefined) {
      for (const [key, sess] of approvedSessions) {
        const live = accountsFor(devWallet, sess.networkId);
        const match = live.find((a) => a.label === nextAccount || a.accountName === nextAccount);
        if (match !== undefined) {
          const rest = sess.accountOrder.filter((name) => name !== match.accountName);
          approvedSessions.set(key, {
            ...sess,
            accountOrder: [match.accountName, ...rest],
          });
        }
      }
      savePersistedSessions();
      emitConnections();
    }
    broadcastEvent({ channel, kind: "event", event: "accounts" });
  }

  const detach = (): void => {
    peers.clear();
    for (const cleanup of cleanups) cleanup();
  };

  return Object.assign(detach, {
    notifyNetworkChange,
    notifyAccountChange,
  });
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
        if (msg.event === "network" && msg.network?.networkId) {
          connectedNetwork = msg.network.networkId;
        }
        if (connectedNetwork !== undefined || msg.event === "network") {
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
