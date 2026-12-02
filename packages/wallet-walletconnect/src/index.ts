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

export interface WalletConnectMetadata {
  readonly name: string;
  readonly description: string;
  readonly url: string;
  readonly icons: readonly string[];
}

export interface WalletConnectNamespace {
  readonly accounts: readonly string[];
  readonly methods: readonly string[];
  readonly events: readonly string[];
  readonly chains?: readonly string[];
}

export interface WalletConnectSession {
  readonly topic: string;
  readonly expiry?: number;
  readonly namespaces: Readonly<Record<string, WalletConnectNamespace>>;
}

/** Subset of `@walletconnect/sign-client`'s `SignClient` used by this adapter. */
export interface SignClientLike {
  readonly session: {
    getAll(): readonly WalletConnectSession[];
    get(topic: string): WalletConnectSession;
  };
  connect(params: {
    readonly pairingTopic?: string;
    readonly requiredNamespaces: Readonly<
      Record<
        string,
        {
          readonly methods: readonly string[];
          readonly chains: readonly string[];
          readonly events: readonly string[];
        }
      >
    >;
    readonly optionalNamespaces?: Readonly<
      Record<
        string,
        {
          readonly methods: readonly string[];
          readonly chains: readonly string[];
          readonly events: readonly string[];
        }
      >
    >;
  }): Promise<{ readonly uri?: string; approval(): Promise<WalletConnectSession> }>;
  request<T = unknown>(params: {
    readonly topic: string;
    readonly chainId: string;
    readonly request: { readonly method: string; readonly params?: unknown };
  }): Promise<T>;
  disconnect(params: {
    readonly topic: string;
    readonly reason: { readonly code: number; readonly message: string };
  }): Promise<void>;
  on(event: string, listener: (...args: unknown[]) => void): void;
  off?(event: string, listener: (...args: unknown[]) => void): void;
}

export interface WalletConnectWalletOptions {
  readonly projectId: string;
  readonly relayUrl?: string;
  readonly metadata?: WalletConnectMetadata;
  readonly pairingTopic?: string;
  /** Called with the pairing URI so the caller can render a QR code or modal. */
  readonly onDisplayUri?: (uri: string) => void;
  /** Pre-initialised `SignClient`, or a factory for tests and custom setups. */
  readonly client?: SignClientLike | (() => Promise<SignClientLike>);
  readonly runtime?: WalletRuntime;
}

interface Kip38Account {
  readonly accountName: string;
  readonly label?: string;
  readonly networkId: string;
  readonly contract: string;
  readonly keyset: { readonly keys: readonly string[]; readonly pred: string };
  readonly existsOnChains: readonly string[];
}

interface V1AccountResponse {
  readonly accounts?: readonly {
    readonly account: string;
    readonly publicKey: string;
    readonly kadenaAccounts?: readonly {
      readonly name: string;
      readonly contract: string;
      readonly chains: readonly string[];
    }[];
  }[];
}

const DEFAULT_RELAY = "wss://relay.walletconnect.com";
const REQUIRED_METHODS = ["kadena_quicksign_v1"] as const;
const OPTIONAL_METHODS = [
  "kadena_getAccounts_v2",
  "kadena_getAccounts_v1",
  "kadena_getAccount_v1",
  "kadena_getNetwork_v1",
] as const;

const HEX_PUBKEY_RE = /^[0-9a-fA-F]{64}$/;
const PRINCIPAL_PREFIX_RE = /^(?:k|w|r|u|c|t):/;

function parseNamespaceAccounts(session: WalletConnectSession, networkId: string): readonly Account[] {
  const ns = session.namespaces["kadena"];
  if (ns === undefined) return [];
  const out: Account[] = [];
  for (const entry of ns.accounts) {
    // CAIP-10 format: `kadena:<networkId>:<accountOrPubKey>`
    const parts = entry.split(":");
    if (parts.length < 3 || parts[0] !== "kadena") continue;
    const net = parts[1] ?? networkId;
    if (net !== networkId) continue;
    const tail = parts.slice(2).join(":");
    if (tail.startsWith("k:") && HEX_PUBKEY_RE.test(tail.slice(2))) {
      const pubKey = tail.slice(2);
      out.push({
        accountName: tail,
        networkId: net,
        contract: "coin",
        keyset: { keys: [pubKey], pred: "keys-all" },
        existsOnChains: [],
        publicKeys: [pubKey],
      });
    } else if (HEX_PUBKEY_RE.test(tail)) {
      out.push({
        accountName: `k:${tail}`,
        networkId: net,
        contract: "coin",
        keyset: { keys: [tail], pred: "keys-all" },
        existsOnChains: [],
        publicKeys: [tail],
      });
    } else {
      out.push({
        accountName: tail,
        networkId: net,
        contract: "coin",
        keyset: { keys: [], pred: "keys-all" },
        existsOnChains: [],
        publicKeys: [],
      });
    }
  }
  return out;
}

function mapKip38(items: readonly Kip38Account[], networkId: string): readonly Account[] {
  return items
    .filter((a) => a.networkId === networkId)
    .map((a) => {
      const keys = Array.isArray(a.keyset?.keys) ? [...a.keyset.keys] : [];
      const pred = typeof a.keyset?.pred === "string" ? a.keyset.pred : "keys-all";
      const chains = Array.isArray(a.existsOnChains) ? [...a.existsOnChains] : [];
      return {
        accountName: a.accountName,
        ...(a.label !== undefined ? { label: a.label } : {}),
        networkId: a.networkId,
        contract: a.contract,
        keyset: { keys, pred },
        existsOnChains: chains,
        publicKeys: keys,
      };
    });
}

function mapV1(res: V1AccountResponse, networkId: string): readonly Account[] {
  const out: Account[] = [];
  for (const entry of res.accounts ?? []) {
    if (entry.kadenaAccounts !== undefined && entry.kadenaAccounts.length > 0) {
      for (const ka of entry.kadenaAccounts) {
        out.push({
          accountName: ka.name,
          networkId,
          contract: ka.contract,
          keyset: { keys: [entry.publicKey], pred: "keys-all" },
          existsOnChains: [...ka.chains],
          publicKeys: [entry.publicKey],
        });
      }
    } else {
      const accountName = PRINCIPAL_PREFIX_RE.test(entry.account) ? entry.account : `k:${entry.publicKey}`;
      out.push({
        accountName,
        networkId,
        contract: "coin",
        keyset: { keys: [entry.publicKey], pred: "keys-all" },
        existsOnChains: [],
        publicKeys: [entry.publicKey],
      });
    }
  }
  return out;
}

/**
 * WalletConnect v2 adapter for the `kadena` namespace using `kadena_quicksign_v1`
 * (`commandSigDatas`) and KIP-38 `kadena_getAccounts_v2` (falling back to
 * `kadena_getAccounts_v1` or session accounts). Every returned signature is
 * verified in Rust before leaving `sign`.
 */
export function walletConnectWallet(options: WalletConnectWalletOptions): Wallet {
  const events = new WalletEvents();
  let client: SignClientLike | undefined;
  let session: WalletConnectSession | undefined;
  let connectedNetwork: string | undefined;
  let listenersBound = false;

  const onSessionUpdate = (event: unknown) => {
    if (client === undefined || session === undefined) return;
    if (event !== null && typeof event === "object" && "topic" in event) {
      const topic = (event as { topic: string }).topic;
      if (topic === session.topic) {
        try {
          session = client.session.get(topic);
        } catch {
          return;
        }
        events.emit("accounts");
      }
    }
  };

  const onSessionDelete = (event: unknown) => {
    if (session === undefined) return;
    const topic = event !== null && typeof event === "object" && "topic" in event ? (event as { topic: string }).topic : undefined;
    if (topic === undefined || topic === session.topic) {
      session = undefined;
      connectedNetwork = undefined;
      events.emit("disconnect");
    }
  };

  const onSessionEvent = (event: unknown) => {
    if (session === undefined || event === null || typeof event !== "object") return;
    const rec = event as { topic?: string; params?: { event?: { name?: string }; chainId?: string } };
    if (rec.topic !== undefined && rec.topic !== session.topic) return;
    const evName = rec.params?.event?.name;
    if (evName === "chainChanged" || evName === "networkChanged") {
      if (typeof rec.params?.chainId === "string" && rec.params.chainId.startsWith("kadena:")) {
        connectedNetwork = rec.params.chainId.slice("kadena:".length);
      }
      events.emit("network");
    } else {
      events.emit("accounts");
    }
  };

  function bindListeners(activeClient: SignClientLike): void {
    if (listenersBound) return;
    activeClient.on("session_update", onSessionUpdate);
    activeClient.on("session_delete", onSessionDelete);
    activeClient.on("session_expire", onSessionDelete);
    activeClient.on("session_event", onSessionEvent);
    listenersBound = true;
  }

  function unbindListeners(activeClient: SignClientLike | undefined): void {
    if (!listenersBound || activeClient === undefined) return;
    activeClient.off?.("session_update", onSessionUpdate);
    activeClient.off?.("session_delete", onSessionDelete);
    activeClient.off?.("session_expire", onSessionDelete);
    activeClient.off?.("session_event", onSessionEvent);
    listenersBound = false;
  }

  async function ensureClient(runtime: WalletRuntime): Promise<SignClientLike> {
    if (client !== undefined) {
      bindListeners(client);
      return client;
    }
    try {
      if (options.client !== undefined) {
        client = typeof options.client === "function" ? await options.client() : options.client;
      } else {
        const mod = (await import("@walletconnect/sign-client" as string)) as {
          SignClient: { init(opts: Record<string, unknown>): Promise<SignClientLike> };
        };
        client = await mod.SignClient.init({
          projectId: options.projectId,
          relayUrl: options.relayUrl ?? DEFAULT_RELAY,
          ...(options.metadata !== undefined ? { metadata: options.metadata } : {}),
        });
      }
    } catch (error) {
      throw makeWalletError(
        `Failed to initialise WalletConnect: ${error instanceof Error ? error.message : String(error)}`,
        runtime,
      );
    }
    bindListeners(client);
    return client;
  }

  function hasMethod(active: WalletConnectSession, method: string): boolean {
    return active.namespaces["kadena"]?.methods.includes(method) ?? false;
  }

  async function fetchAccounts(
    activeClient: SignClientLike,
    activeSession: WalletConnectSession,
    networkId: string,
  ): Promise<readonly Account[]> {
    const chainId = `kadena:${networkId}`;
    if (hasMethod(activeSession, "kadena_getAccounts_v2")) {
      try {
        const v2 = await activeClient.request<readonly Kip38Account[]>({
          topic: activeSession.topic,
          chainId,
          request: { method: "kadena_getAccounts_v2" },
        });
        if (Array.isArray(v2)) return mapKip38(v2, networkId);
      } catch {
        // Fall back to v1 or namespace accounts when wallet refuses v2.
      }
    }
    if (hasMethod(activeSession, "kadena_getAccounts_v1")) {
      try {
        const nsAccounts = (activeSession.namespaces["kadena"]?.accounts ?? []).filter((a) =>
          a.startsWith(`${chainId}:`),
        );
        const v1 = await activeClient.request<V1AccountResponse>({
          topic: activeSession.topic,
          chainId,
          request: {
            method: "kadena_getAccounts_v1",
            params: { accounts: nsAccounts.map((account) => ({ account })) },
          },
        });
        const mapped = mapV1(v1, networkId);
        if (mapped.length > 0) return mapped;
      } catch {
        // Fall back to namespace accounts.
      }
    }
    return parseNamespaceAccounts(activeSession, networkId);
  }

  return {
    id: "walletconnect",
    name: "WalletConnect",
    kind: "remote",
    detect(): Promise<boolean> {
      return Promise.resolve(options.client !== undefined || options.projectId !== "");
    },
    async connect(networkId: string): Promise<readonly Account[]> {
      const rt = await resolveRuntime(options.runtime);
      const activeClient = await ensureClient(rt);
      const chainId = `kadena:${networkId}`;
      const nowSec = Math.floor(Date.now() / 1000);
      const existing = activeClient.session
        .getAll()
        .find(
          (s) =>
            (s.expiry === undefined || s.expiry > nowSec) &&
            s.namespaces["kadena"]?.accounts.some((a) => a.startsWith(`${chainId}:`)),
        );
      if (existing !== undefined) {
        session = existing;
        connectedNetwork = networkId;
        return fetchAccounts(activeClient, existing, networkId);
      }
      try {
        const { uri, approval } = await activeClient.connect({
          ...(options.pairingTopic !== undefined ? { pairingTopic: options.pairingTopic } : {}),
          requiredNamespaces: {
            kadena: {
              methods: [...REQUIRED_METHODS],
              chains: [chainId],
              events: [],
            },
          },
          optionalNamespaces: {
            kadena: {
              methods: [...OPTIONAL_METHODS],
              chains: [chainId],
              events: [],
            },
          },
        });
        if (uri !== undefined) options.onDisplayUri?.(uri);
        session = await approval();
        connectedNetwork = networkId;
        return fetchAccounts(activeClient, session, networkId);
      } catch (error) {
        throw makeWalletError(error instanceof Error ? error.message : String(error), rt);
      }
    },
    async disconnect(): Promise<void> {
      const current = session;
      const activeClient = client;
      session = undefined;
      connectedNetwork = undefined;
      unbindListeners(activeClient);
      if (current !== undefined && activeClient !== undefined) {
        try {
          await activeClient.disconnect({
            topic: current.topic,
            reason: { code: 6000, message: "User disconnected" },
          });
        } catch {
          // Session may already be closed remotely.
        }
      }
      events.emit("disconnect");
    },
    async accounts(): Promise<readonly Account[]> {
      if (client === undefined || session === undefined || connectedNetwork === undefined) return [];
      return fetchAccounts(client, session, connectedNetwork);
    },
    async network(): Promise<NetworkInfo> {
      const networkId = connectedNetwork ?? "";
      if (client !== undefined && session !== undefined && hasMethod(session, "kadena_getNetwork_v1")) {
        try {
          const info = await client.request<NetworkInfo>({
            topic: session.topic,
            chainId: `kadena:${networkId}`,
            request: { method: "kadena_getNetwork_v1" },
          });
          if (info !== null && typeof info === "object" && typeof info.networkId === "string") {
            return {
              networkName: info.networkName ?? info.networkId,
              networkId: info.networkId,
              urls: Array.isArray(info.urls) ? [...info.urls] : [],
            };
          }
        } catch {
          // Fall back to the connected network id.
        }
      }
      return { networkName: networkId, networkId, urls: [] };
    },
    async sign(commands: readonly UnsignedCommand[]): Promise<readonly UnsignedCommand[]> {
      if (commands.length === 0) return [];
      const rt = await resolveRuntime(options.runtime);
      if (client === undefined || session === undefined || connectedNetwork === undefined) {
        throw makeWalletError("WalletConnect is not connected", rt);
      }
      let networkId: string | undefined;
      for (const cmd of commands) {
        const cmdNet = rt.decodePayload(cmd.cmd).networkId ?? connectedNetwork;
        if (networkId === undefined) networkId = cmdNet;
        else if (cmdNet !== networkId) {
          throw makeWalletError(
            `WalletConnect cannot sign commands for different networks in one batch (${networkId} vs ${cmdNet})`,
            rt,
          );
        }
      }
      const targetChain = `kadena:${networkId}`;
      const ns = session.namespaces["kadena"];
      const authorized =
        ns !== undefined &&
        ((ns.chains?.includes(targetChain) ?? false) ||
          ns.accounts.some((a) => a.startsWith(`${targetChain}:`)));
      if (!authorized) {
        throw makeWalletError(
          `WalletConnect session is not authorized for network "${networkId}".`,
          rt,
        );
      }
      const params = rt.quicksignRequest(commands, "kip15");
      let response: unknown;
      try {
        response = await client.request({
          topic: session.topic,
          chainId: `kadena:${networkId}`,
          request: {
            method: "kadena_quicksign_v1",
            params,
          },
        });
      } catch (error) {
        throw makeWalletError(error instanceof Error ? error.message : String(error), rt);
      }
      return applyQuicksignResponse(rt, commands, response as string | object);
    },
    on(event: WalletEvent, listener: () => void): () => void {
      return events.on(event, listener);
    },
  };
}
