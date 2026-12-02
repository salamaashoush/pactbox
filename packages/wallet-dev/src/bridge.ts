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
import { accountsForDevWallet, prioritizeAccount } from "./accounts.js";
import {
  BridgeClient,
  type BridgeNetworkState,
  type BridgeNotification,
  type BridgeReply,
  type BridgeRequest,
  type BridgeTransport,
  PLAYGROUND_WALLET_CHANNEL,
  isBridgeRequest,
} from "./client.js";

export { PLAYGROUND_WALLET_CHANNEL, type BridgeNetworkState, type BridgeTransport };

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

export interface DevWalletBridgeHandle {
  /** Detaches all message/BroadcastChannel listeners and subscriptions. */
  (): void;
  /** Attaches a dedicated peer transport (e.g. for a trusted preview iframe) without opening `allowSrcdoc`. */
  attachPeer(transport: BridgeTransport, peerOrigin?: string): () => void;
  /** Broadcasts a host network or chain change (`res_networkChange` / `network`) to connected dApps. */
  notifyNetworkChange(network: BridgeNetworkState): void;
  /** Promotes an already-authorized account to primary and broadcasts `res_accountChange` / `accounts`. */
  notifyAccountChange(activeAccount?: string): void;
}

export interface DevWalletBridgeOptions {
  /** Custom channel discriminator; defaults to `PLAYGROUND_WALLET_CHANNEL`. */
  readonly channel?: string;
  /** Host window receiving `postMessage` requests; defaults to `globalThis.window`. */
  readonly hostWindow?: Window;
  /** Optional explicit list of allowed origins. */
  readonly allowedOrigins?: readonly string[];
  /**
   * Allow `"null"`-origin `srcdoc` / sandboxed iframes over `window.postMessage`.
   * Defaults to `false` for security — use `handle.attachPeer(...)` for trusted previews.
   */
  readonly allowSrcdoc?: boolean;
  /** Also listen on a same-origin `BroadcastChannel` for sibling tabs; defaults to `true`. */
  readonly broadcast?: boolean;
  /** Optional explicit transport (used in tests or custom MessagePorts). */
  readonly transport?: BridgeTransport;
  /** Require interactive approval for signing requests even when `onSignRequest` is omitted. */
  readonly requireApproval?: boolean;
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

function extractQuicksignNetworkId(quicksignJson: string): string | undefined {
  try {
    const parsed = JSON.parse(quicksignJson) as {
      commandSigDatas?: { cmd?: unknown }[];
      cmdSigDatas?: { cmd?: unknown }[];
    };
    const list = parsed.commandSigDatas ?? parsed.cmdSigDatas;
    const firstCmd = list?.[0]?.cmd;
    if (typeof firstCmd === "string") {
      const cmdObj = JSON.parse(firstCmd) as { networkId?: unknown };
      if (typeof cmdObj.networkId === "string" && cmdObj.networkId.length > 0) {
        return cmdObj.networkId;
      }
    }
  } catch {
    // Let Rust report malformed JSON.
  }
  return undefined;
}

/**
 * Exposes a host `DevWallet` over `postMessage`, dedicated peer transports, and
 * optional same-origin `BroadcastChannel` so preview iframes and local dApps can
 * connect and request signatures through the host's approval modal.
 */
export function attachDevWalletBridge(
  devWallet: DevWallet,
  options: DevWalletBridgeOptions = {},
): DevWalletBridgeHandle {
  const channel = options.channel ?? PLAYGROUND_WALLET_CHANNEL;
  const allowSrcdoc = options.allowSrcdoc ?? false;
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
            rec.origin !== "null" &&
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
      const persistable = [...approvedSessions.entries()].filter(
        ([, sess]) => sess.origin !== "null",
      );
      sessionStorage.setItem(persistKey, JSON.stringify(persistable));
    } catch {
      // Ignore storage quota or private-mode errors.
    }
  }

  loadPersistedSessions();

  function emitConnections(): void {
    if (options.onConnectionsChange === undefined) return;
    const list: BridgeConnection[] = [];
    for (const session of approvedSessions.values()) {
      const live = accountsForDevWallet(devWallet, session.networkId);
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
      const appName =
        typeof rec.appName === "string" && rec.appName.length > 0 ? rec.appName : undefined;
      return appName !== undefined ? { networkId, appName } : { networkId };
    }
    return { networkId: devWallet.localNetwork };
  }

  async function allowedPublicKeysForSession(
    session: StoredSession,
  ): Promise<ReadonlySet<string>> {
    const allowedAccounts = new Set(session.accountOrder);
    const keys = new Set<string>();
    for (const acct of accountsForDevWallet(devWallet, session.networkId)) {
      if (allowedAccounts.has(acct.accountName)) {
        for (const pk of acct.publicKeys) keys.add(pk);
      }
    }
    // Also permit unlocking sealed records whose k:<pub> account was approved in this session.
    try {
      for (const rec of await devWallet.records()) {
        if (allowedAccounts.has(`k:${rec.public}`)) {
          keys.add(rec.public);
        }
      }
    } catch {
      // Ignore store read failures.
    }
    return keys;
  }

  async function handle(
    req: BridgeRequest,
    reply: (msg: BridgeReply) => void,
    peerOrigin: string,
    registerPeer?: () => void,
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
          if (!devWallet.isNetworkAllowed(networkId)) {
            const msg =
              networkId === "mainnet01"
                ? `${walletName} does not sign for mainnet01 — connect eckoWALLET or Chainweaver instead.`
                : networkId === TESTNET
                  ? `Signing for ${TESTNET} is disabled in ${walletName}. Enable testnet signing in the Wallet switcher first.`
                  : `Network ${networkId} is not enabled in ${walletName}.`;
            reply({ channel, kind: "reply", id: req.id, error: msg });
            return;
          }
          const available = prioritizeAccount(
            accountsForDevWallet(devWallet, networkId),
            activeAccountHint,
          );
          const sessionKey = `${peerOrigin}|${appName ?? ""}|${networkId}`;
          const existing = approvedSessions.get(sessionKey);
          if (existing !== undefined) {
            const byName = new Map(available.map((a) => [a.accountName, a]));
            const restored = prioritizeAccount(
              existing.accountOrder
                .map((name) => byName.get(name))
                .filter((a): a is Account => a !== undefined),
              activeAccountHint,
            );
            if (restored.length > 0) {
              registerPeer?.();
              reply({ channel, kind: "reply", id: req.id, result: restored });
              return;
            }
          }
          let granted: readonly Account[] = available;
          if (options.onConnectRequest !== undefined) {
            const picked = await options.onConnectRequest({
              origin: peerOrigin,
              ...(appName !== undefined ? { appName } : {}),
              networkId,
              accounts: available,
            });
            if (picked === null || picked.length === 0) {
              reply({
                channel,
                kind: "reply",
                id: req.id,
                error: "Connection request rejected by user",
              });
              return;
            }
            // Enforce that granted accounts are a subset of live available accounts.
            const liveByName = new Map(available.map((a) => [a.accountName, a]));
            const validated = picked
              .map((a) => liveByName.get(a.accountName))
              .filter((a): a is Account => a !== undefined);
            if (validated.length === 0) {
              reply({
                channel,
                kind: "reply",
                id: req.id,
                error: "Connection request rejected by user",
              });
              return;
            }
            granted = validated;
          }
          approvedSessions.set(sessionKey, {
            origin: peerOrigin,
            ...(appName !== undefined ? { appName } : {}),
            networkId,
            accountOrder: granted.map((a) => a.accountName),
          });
          registerPeer?.();
          savePersistedSessions();
          emitConnections();
          reply({ channel, kind: "reply", id: req.id, result: granted });
          return;
        }
        case "disconnect": {
          const { networkId, appName } = parseNetworkAndApp(req.params);
          const sessionKey = `${peerOrigin}|${appName ?? ""}|${networkId}`;
          let removed = approvedSessions.delete(sessionKey);
          if (!removed) {
            for (const [k, s] of [...approvedSessions.entries()]) {
              if (s.origin === peerOrigin && (appName === undefined || s.appName === appName)) {
                approvedSessions.delete(k);
                removed = true;
              }
            }
          }
          if (removed) {
            savePersistedSessions();
            emitConnections();
          }
          reply({ channel, kind: "reply", id: req.id, result: { ok: true } });
          return;
        }
        case "accounts": {
          const { networkId, appName } = parseNetworkAndApp(req.params);
          const live = prioritizeAccount(
            accountsForDevWallet(devWallet, networkId),
            activeAccountHint,
          );
          const sessionKey = `${peerOrigin}|${appName ?? ""}|${networkId}`;
          const session = approvedSessions.get(sessionKey);
          if (options.onConnectRequest !== undefined) {
            if (session === undefined) {
              // Unconnected or rejected peer: never leak live accounts.
              reply({ channel, kind: "reply", id: req.id, result: [] });
              return;
            }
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
          reply({ channel, kind: "reply", id: req.id, result: live });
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
          const cmdNetworkId =
            extractQuicksignNetworkId(quicksignJson) ?? currentNetwork.networkId;
          const sessionKey = `${peerOrigin}|${appName ?? ""}|${cmdNetworkId}`;
          const session =
            approvedSessions.get(sessionKey) ??
            approvedSessions.get(`${peerOrigin}|${appName ?? ""}|${currentNetwork.networkId}`);

          if (options.onConnectRequest !== undefined && session === undefined) {
            reply({
              channel,
              kind: "reply",
              id: req.id,
              error: "Not connected: call kda_connect and approve accounts before signing",
            });
            return;
          }

          const allowedPublicKeys =
            session !== undefined && options.onConnectRequest !== undefined
              ? await allowedPublicKeysForSession(session)
              : undefined;

          const requireApproval =
            options.requireApproval ??
            (options.onSignRequest !== undefined || options.transport === undefined);

          const onSignRequest = options.onSignRequest;
          const response = await devWallet.sign(quicksignJson, {
            requireApproval,
            ...(allowedPublicKeys !== undefined ? { allowedPublicKeys } : {}),
            ...(onSignRequest !== undefined
              ? {
                  approver: async (effectiveReviews, rawReviews) => {
                    const allowed = await onSignRequest({
                      origin: peerOrigin,
                      ...(appName !== undefined ? { appName } : {}),
                      quicksignJson,
                      reviews: rawReviews ?? effectiveReviews,
                    });
                    if (!allowed) {
                      throw new Error("Signing request rejected by user");
                    }
                    return effectiveReviews.map(() => true);
                  },
                }
              : {}),
          });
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

  function attachPeer(transport: BridgeTransport, peerOrigin = "preview"): () => void {
    const post = (msg: unknown): void => transport.postMessage(msg);
    peers.set(transport, post);
    const unsub = transport.onMessage((msg) => {
      if (!isBridgeRequest(msg, channel)) return;
      void handle(msg, post, peerOrigin);
    });
    const detachPeer = (): void => {
      peers.delete(transport);
      unsub();
    };
    cleanups.push(detachPeer);
    return detachPeer;
  }

  if (options.transport !== undefined) {
    attachPeer(options.transport, "local");
  } else {
    const hostWin =
      options.hostWindow ??
      (typeof globalThis.window !== "undefined" ? globalThis.window : undefined);
    if (hostWin !== undefined) {
      const onMessage = (event: MessageEvent): void => {
        if (!isBridgeRequest(event.data, channel)) return;
        const allowed = options.allowedOrigins;
        if (allowed !== undefined && allowed.length > 0) {
          const ok = allowed.includes(event.origin) || (allowSrcdoc && event.origin === "null");
          if (!ok) return;
        } else if (
          event.origin !== hostWin.location.origin &&
          !(allowSrcdoc && event.origin === "null")
        ) {
          return;
        }
        const source = event.source as {
          closed?: boolean;
          postMessage?: (msg: unknown, targetOrigin: string) => void;
        } | null;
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
        const peerOrigin = event.origin === "null" ? "null" : event.origin;
        void handle(event.data, post, peerOrigin, () => {
          peers.set(source, post);
        });
      };
      hostWin.addEventListener("message", onMessage);
      cleanups.push(() => hostWin.removeEventListener("message", onMessage));
    }

    if ((options.broadcast ?? true) && typeof BroadcastChannel !== "undefined") {
      try {
        const bc = new BroadcastChannel(channel);
        const onBc = (event: MessageEvent): void => {
          if (!isBridgeRequest(event.data, channel)) return;
          const origin = hostWin?.location?.origin ?? "same-origin";
          void handle(event.data, (reply) => bc.postMessage(reply), origin, () => {
            peers.set(bc, (msg: unknown) => bc.postMessage(msg));
          });
        };
        bc.addEventListener("message", onBc);
        cleanups.push(() => {
          bc.removeEventListener("message", onBc);
          peers.delete(bc);
          bc.close();
        });
      } catch {
        // Ignore BroadcastChannel restriction in opaque origins.
      }
    }
  }

  if (approvedSessions.size > 0) {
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
      // Intersect existing session accountOrder with live accounts on the new network
      // so withheld accounts are never silently granted and mainnet01 exposes [].
      const liveSet = new Set(
        accountsForDevWallet(devWallet, next.networkId).map((a) => a.accountName),
      );
      const remapped = new Map<string, StoredSession>();
      for (const [, sess] of approvedSessions) {
        const nextKey = `${sess.origin}|${sess.appName ?? ""}|${next.networkId}`;
        remapped.set(nextKey, {
          ...sess,
          networkId: next.networkId,
          accountOrder: sess.accountOrder.filter((name) => liveSet.has(name)),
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
      let changed = false;
      for (const [key, sess] of approvedSessions) {
        const live = accountsForDevWallet(devWallet, sess.networkId);
        const match = live.find((a) => a.label === nextAccount || a.accountName === nextAccount);
        // Only reorder if the account is ALREADY authorized in this session.
        if (match !== undefined && sess.accountOrder.includes(match.accountName)) {
          const rest = sess.accountOrder.filter((name) => name !== match.accountName);
          approvedSessions.set(key, {
            ...sess,
            accountOrder: [match.accountName, ...rest],
          });
          changed = true;
        }
      }
      if (changed) {
        savePersistedSessions();
        emitConnections();
      }
    }
    broadcastEvent({ channel, kind: "event", event: "accounts" });
  }

  const detach = (): void => {
    peers.clear();
    for (const cleanup of [...cleanups]) cleanup();
    cleanups.length = 0;
  };

  return Object.assign(detach, {
    attachPeer,
    notifyNetworkChange,
    notifyAccountChange,
  });
}

/**
 * Standard `@pact-toolbox/wallet` adapter for a dApp talking to a host
 * Playground or Dev Wallet over `postMessage` / `BroadcastChannel` / `BridgeTransport`.
 * Every returned signature is verified locally in Rust via `quicksignResponse`.
 */
export function playgroundWallet(options: PlaygroundWalletOptions = {}): Wallet {
  const detectTimeoutMs = options.detectTimeoutMs ?? 350;
  const events = new WalletEvents();
  const client = new BridgeClient({
    ...(options.channel !== undefined ? { channel: options.channel } : {}),
    ...(options.target !== undefined ? { target: options.target } : {}),
    ...(options.targetOrigin !== undefined ? { targetOrigin: options.targetOrigin } : {}),
    ...(options.broadcast !== undefined ? { broadcast: options.broadcast } : {}),
    ...(options.transport !== undefined ? { transport: options.transport } : {}),
    ...(options.requestTimeoutMs !== undefined ? { requestTimeoutMs: options.requestTimeoutMs } : {}),
  });
  let connectedNetwork: string | undefined;
  let unsubEvents: (() => void) | undefined;

  function ensureEventSubscription(): void {
    if (unsubEvents !== undefined) return;
    unsubEvents = client.subscribe((event, payload) => {
      if (event === "network" && payload?.network?.networkId) {
        connectedNetwork = payload.network.networkId;
      }
      if (connectedNetwork !== undefined || event === "network") {
        events.emit(event);
      }
    });
  }

  return {
    id: options.id ?? "playground",
    name: options.name ?? "Playground Dev Wallet",
    kind: "embedded",
    async detect(): Promise<boolean> {
      try {
        const res = await client.call<{ ok?: boolean }>("ping", undefined, detectTimeoutMs);
        return res?.ok === true;
      } catch {
        return false;
      }
    },
    async connect(networkId: string): Promise<readonly Account[]> {
      ensureEventSubscription();
      const accounts = await client.call<readonly Account[]>("connect", networkId);
      connectedNetwork = networkId;
      return accounts;
    },
    async disconnect(): Promise<void> {
      const prevNetwork = connectedNetwork;
      connectedNetwork = undefined;
      if (prevNetwork !== undefined) {
        try {
          await client.call("disconnect", { networkId: prevNetwork }, 1500);
        } catch {
          // Ignore disconnect errors if host bridge is gone.
        }
      }
      unsubEvents?.();
      unsubEvents = undefined;
      client.dispose("Disconnected");
      events.emit("disconnect");
    },
    accounts(): Promise<readonly Account[]> {
      if (connectedNetwork === undefined) return Promise.resolve([]);
      return client.call<readonly Account[]>("accounts", connectedNetwork);
    },
    network(): Promise<NetworkInfo> {
      return client.call<NetworkInfo>("network", connectedNetwork ?? "development");
    },
    async sign(commands: readonly UnsignedCommand[]): Promise<readonly UnsignedCommand[]> {
      if (commands.length === 0) return [];
      const rt = await resolveRuntime(options.runtime);
      const req = rt.quicksignRequest(commands, "kip15");
      let response: string;
      try {
        response = await client.call<string>("sign", JSON.stringify(req));
      } catch (error) {
        if (error instanceof Error && error.name === "WalletError") throw error;
        throw makeWalletError(error instanceof Error ? error.message : String(error), rt);
      }
      return applyQuicksignResponse(rt, commands, response);
    },
    on(event: WalletEvent, listener: () => void): () => void {
      ensureEventSubscription();
      return events.on(event, listener);
    },
  };
}
