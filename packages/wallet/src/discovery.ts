import { WalletEvents } from "./events.js";
import {
  type Account,
  type KeySet,
  type NetworkInfo,
  type UnsignedCommand,
  type Wallet,
  type WalletEvent,
  type WalletKind,
  type WalletRuntime,
} from "./types.js";
import { applyQuicksignResponse, batchNetwork, makeWalletError, resolveRuntime } from "./verify.js";

/** Event dispatched by dApps to discover injected Kadena providers (EIP-6963 pattern). */
export const KADENA_REQUEST_PROVIDER_EVENT = "kadena:requestProvider";

/** Event dispatched by wallets to announce a Kadena provider (EIP-6963 pattern). */
export const KADENA_ANNOUNCE_PROVIDER_EVENT = "kadena:announceProvider";

/** Standard Kadena browser provider (compatible with `window.kadena` + KIP-15 + KIP-38). */
export interface KadenaProvider {
  readonly isKadena: true;
  readonly isPactDevWallet?: boolean;
  request<T = unknown>(args: {
    readonly method: string;
    readonly networkId?: string;
    readonly data?: unknown;
  }): Promise<T>;
  on?(event: string, listener: (...args: unknown[]) => void): void;
  off?(event: string, listener: (...args: unknown[]) => void): void;
}

/** Immutable wallet metadata announced alongside a `KadenaProvider`. */
export interface KadenaProviderInfo {
  readonly uuid: string;
  readonly id: string;
  readonly name: string;
  readonly icon?: string;
  readonly rdns: string;
  readonly kind: WalletKind;
}

export interface KadenaProviderDetail {
  readonly info: KadenaProviderInfo;
  readonly provider: KadenaProvider;
}

/**
 * Announces a `KadenaProvider` on `targetWindow` using the EIP-6963-style
 * `kadena:announceProvider` / `kadena:requestProvider` handshake, and optionally
 * sets `window.kadena` when no browser extension already occupies it.
 */
export function announceKadenaProvider(
  detail: KadenaProviderDetail,
  options: { readonly targetWindow?: Window; readonly installGlobal?: boolean } = {},
): () => void {
  const win = options.targetWindow ?? (typeof globalThis.window !== "undefined" ? globalThis.window : undefined);
  if (win === undefined) return () => {};

  const frozen: KadenaProviderDetail = Object.freeze({
    info: Object.freeze({ ...detail.info }),
    provider: detail.provider,
  });

  if (options.installGlobal ?? true) {
    const host = win as unknown as { kadena?: KadenaProvider };
    if (host.kadena === undefined) {
      try {
        Object.defineProperty(win, "kadena", {
          value: frozen.provider,
          configurable: true,
          writable: true,
        });
      } catch {
        host.kadena = frozen.provider;
      }
      win.dispatchEvent(new Event("kadena#initialized"));
    }
  }

  const announce = (): void => {
    win.dispatchEvent(new CustomEvent<KadenaProviderDetail>(KADENA_ANNOUNCE_PROVIDER_EVENT, { detail: frozen }));
  };

  win.addEventListener(KADENA_REQUEST_PROVIDER_EVENT, announce);
  announce();

  return () => {
    win.removeEventListener(KADENA_REQUEST_PROVIDER_EVENT, announce);
    if (options.installGlobal ?? true) {
      const host = win as unknown as { kadena?: KadenaProvider };
      if (host.kadena === frozen.provider) {
        delete host.kadena;
      }
    }
  };
}

interface ProviderConnectResult {
  readonly status?: string;
  readonly message?: string;
  readonly account?: {
    readonly account?: string;
    readonly publicKey?: string;
    readonly keyset?: KeySet;
  };
  readonly accounts?: readonly Account[];
}

interface ProviderNetworkResult {
  readonly id?: string;
  readonly name?: string;
  readonly networkId?: string;
  readonly url?: string;
  readonly urls?: readonly string[];
}

/**
 * Wraps any standard `KadenaProviderDetail` (announced via
 * `kadena:announceProvider`) as a `@pact-toolbox/wallet` `Wallet` adapter with
 * Rust KIP-15 signature verification.
 */
export function providerToWallet(
  detail: KadenaProviderDetail,
  options: { readonly runtime?: WalletRuntime } = {},
): Wallet {
  const { info, provider } = detail;
  const events = new WalletEvents();
  let connectedNetwork: string | undefined;
  let unbindEvents: (() => void) | undefined;

  function bindEvents(): void {
    if (unbindEvents !== undefined || typeof provider.on !== "function") return;
    const onAccount = (): void => events.emit("accounts");
    const onNetwork = (payload?: unknown): void => {
      if (payload !== null && typeof payload === "object") {
        const record = payload as { networkId?: unknown; networkInfo?: { networkId?: unknown } };
        const nextId =
          typeof record.networkId === "string" && record.networkId !== ""
            ? record.networkId
            : typeof record.networkInfo?.networkId === "string" && record.networkInfo.networkId !== ""
              ? record.networkInfo.networkId
              : undefined;
        if (nextId !== undefined) connectedNetwork = nextId;
      }
      events.emit("network");
    };
    const onDisconnect = (): void => {
      connectedNetwork = undefined;
      events.emit("disconnect");
    };
    provider.on("res_accountChange", onAccount);
    provider.on("res_networkChange", onNetwork);
    provider.on("res_disconnect", onDisconnect);
    unbindEvents = () => {
      provider.off?.("res_accountChange", onAccount);
      provider.off?.("res_networkChange", onNetwork);
      provider.off?.("res_disconnect", onDisconnect);
    };
  }

  function normalizeAccounts(res: ProviderConnectResult | readonly Account[] | undefined, networkId: string): readonly Account[] {
    if (Array.isArray(res)) return res as readonly Account[];
    if (res === undefined) return [];
    const obj = res as ProviderConnectResult;
    if (Array.isArray(obj.accounts)) return obj.accounts;
    const single = obj.account;
    if (single?.account && single.publicKey) {
      return [
        {
          accountName: single.account,
          networkId,
          contract: "coin",
          ...(single.keyset !== undefined ? { keyset: single.keyset } : {}),
          existsOnChains: [],
          publicKeys: [single.publicKey],
        },
      ];
    }
    return [];
  }

  return {
    id: info.id,
    name: info.name,
    ...(info.icon !== undefined ? { icon: info.icon } : {}),
    kind: info.kind,
    detect(): Promise<boolean> {
      return Promise.resolve(provider.isKadena === true);
    },
    async connect(networkId: string): Promise<readonly Account[]> {
      let res: ProviderConnectResult;
      try {
        res = await provider.request<ProviderConnectResult>({
          method: "kda_connect",
          networkId,
        });
      } catch (error) {
        connectedNetwork = undefined;
        throw error;
      }
      if (res?.status === "fail") {
        connectedNetwork = undefined;
        throw makeWalletError(res.message ?? `${info.name} connection rejected`, await resolveRuntime(options.runtime));
      }
      connectedNetwork = networkId;
      bindEvents();
      const list = normalizeAccounts(res, networkId);
      if (list.length > 0) return list;
      return this.accounts();
    },
    async disconnect(): Promise<void> {
      const net = connectedNetwork;
      connectedNetwork = undefined;
      unbindEvents?.();
      unbindEvents = undefined;
      try {
        await provider.request({
          method: "kda_disconnect",
          ...(net !== undefined ? { networkId: net } : {}),
        });
      } catch {
        // Ignore disconnect errors on already-closed providers.
      }
      events.emit("disconnect");
    },
    async accounts(): Promise<readonly Account[]> {
      if (connectedNetwork === undefined) return [];
      const res = await provider.request<ProviderConnectResult | readonly Account[]>({
        method: "kda_getAccounts",
        networkId: connectedNetwork,
      });
      return normalizeAccounts(res, connectedNetwork);
    },
    async network(): Promise<NetworkInfo> {
      const res = await provider.request<ProviderNetworkResult>({
        method: "kda_getNetwork",
        ...(connectedNetwork !== undefined ? { networkId: connectedNetwork } : {}),
      });
      const id = res?.networkId ?? res?.id ?? connectedNetwork;
      if (id === undefined) {
        throw makeWalletError(`${info.name} did not report its network`, await resolveRuntime(options.runtime));
      }
      return {
        networkName: res?.name ?? id,
        networkId: id,
        urls: res?.urls ?? (res?.url ? [res.url] : []),
      };
    },
    async sign(commands: readonly UnsignedCommand[]): Promise<readonly UnsignedCommand[]> {
      if (commands.length === 0) return [];
      const rt = await resolveRuntime(options.runtime);
      if (connectedNetwork === undefined) {
        throw makeWalletError(`${info.name} is not connected`, rt);
      }
      const networkId = batchNetwork(rt, commands, connectedNetwork, info.name);
      const req = rt.quicksignRequest(commands, "kip15");
      let raw: unknown;
      try {
        raw = await provider.request({
          method: "kda_requestQuickSign",
          networkId,
          data: { networkId, ...req },
        });
      } catch (error) {
        if (error instanceof Error && error.name === "WalletError") throw error;
        throw makeWalletError(error instanceof Error ? error.message : String(error), rt);
      }
      if (raw !== null && typeof raw === "object" && (raw as { status?: string }).status === "fail") {
        const msg =
          (raw as { message?: string; error?: string }).message ??
          (raw as { error?: string }).error ??
          `${info.name} refused to sign`;
        throw makeWalletError(msg, rt);
      }
      return applyQuicksignResponse(rt, commands, raw as string | object);
    },
    on(event: WalletEvent, listener: () => void): () => void {
      return events.on(event, listener);
    },
  };
}

/**
 * Listens for EIP-6963-style `kadena:announceProvider` events on `targetWindow`
 * and dispatches `kadena:requestProvider` so every injected/embedded wallet
 * announces itself cleanly without overwriting `window.kadena`.
 */
export function discoverKadenaProviders(
  onDiscovered: (detail: KadenaProviderDetail) => void,
  targetWindow?: Window,
): () => void {
  const win = targetWindow ?? (typeof globalThis.window !== "undefined" ? globalThis.window : undefined);
  if (win === undefined) return () => {};

  const seen = new Set<string>();
  const handler = (event: Event): void => {
    const detail = (event as CustomEvent<KadenaProviderDetail>).detail;
    if (
      !detail ||
      typeof detail.info?.uuid !== "string" ||
      detail.info.uuid === "" ||
      typeof detail.info.id !== "string" ||
      detail.info.id === "" ||
      typeof detail.info.name !== "string" ||
      detail.info.name === "" ||
      typeof detail.info.rdns !== "string" ||
      detail.provider?.isKadena !== true ||
      typeof detail.provider.request !== "function"
    ) {
      return;
    }
    if (seen.has(detail.info.uuid)) return;
    seen.add(detail.info.uuid);
    onDiscovered(detail);
  };

  win.addEventListener(KADENA_ANNOUNCE_PROVIDER_EVENT, handler);
  win.dispatchEvent(new Event(KADENA_REQUEST_PROVIDER_EVENT));

  return () => {
    win.removeEventListener(KADENA_ANNOUNCE_PROVIDER_EVENT, handler);
  };
}
