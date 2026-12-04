import { discoverKadenaProviders, providerToWallet } from "./discovery.js";
import {
  type Account,
  type DetectedWallet,
  type NetworkInfo,
  type StorageLike,
  type UnsignedCommand,
  type Wallet,
  type WalletRuntime,
  WalletError,
} from "./types.js";

export interface WalletRegistryOptions {
  /** Storage for persisting the last connected wallet id per origin; defaults to `globalThis.localStorage`. */
  readonly storage?: StorageLike | null;
  readonly storageKey?: string;
  /** Optional runtime passed to discovered injected/announced Kadena providers. */
  readonly runtime?: WalletRuntime;
  /** Automatically discover EIP-6963-style `kadena:announceProvider` wallets; defaults to `true`. */
  readonly discover?: boolean;
  /** Window to listen on for `kadena:announceProvider`; defaults to `globalThis.window`. */
  readonly targetWindow?: Window;
}

const DEFAULT_STORAGE_KEY = "pact-toolbox:wallet";

function defaultStorage(): StorageLike | null {
  try {
    return typeof globalThis !== "undefined" && "localStorage" in globalThis && globalThis.localStorage !== null
      ? globalThis.localStorage
      : null;
  } catch {
    return null;
  }
}

/**
 * Headless wallet registry: discovers available adapters, connects, remembers
 * the last connected wallet per origin, reconnects on reload, and forwards
 * wallet state changes to subscribers.
 */
export class WalletRegistry {
  readonly #wallets = new Map<string, Wallet>();
  readonly #storage: StorageLike | null;
  readonly #storageKey: string;
  readonly #listeners = new Set<() => void>();
  #active: Wallet | null = null;
  #accounts: readonly Account[] = [];
  #account: Account | null = null;
  #network: NetworkInfo | null = null;
  #unsubscribes: (() => void)[] = [];
  #accountsEpoch = 0;
  #networkEpoch = 0;
  #connectEpoch = 0;
  #connecting: Wallet | null = null;
  #stopDiscovery: (() => void) | undefined;

  constructor(wallets: readonly Wallet[] = [], options: WalletRegistryOptions = {}) {
    this.#storage = options.storage === undefined ? defaultStorage() : options.storage;
    this.#storageKey = options.storageKey ?? DEFAULT_STORAGE_KEY;
    for (const wallet of wallets) this.register(wallet);
    if (options.discover ?? true) {
      this.#stopDiscovery = discoverKadenaProviders((detail) => {
        if (this.#wallets.has(detail.info.id)) return;
        this.register(
          providerToWallet(detail, options.runtime !== undefined ? { runtime: options.runtime } : {}),
        );
      }, options.targetWindow);
    }
  }

  /** Stops listening for newly announced providers. */
  dispose(): void {
    this.#stopDiscovery?.();
    this.#stopDiscovery = undefined;
  }

  register(wallet: Wallet): void {
    this.#wallets.set(wallet.id, wallet);
    this.#notify();
  }

  unregister(walletId: string): void {
    const wasActive = this.#active?.id === walletId ? this.#active : null;
    if (wasActive !== null) {
      this.#clearActive(true);
      void wasActive.disconnect().catch(() => {});
    }
    this.#wallets.delete(walletId);
    this.#notify();
  }

  get wallets(): readonly Wallet[] {
    return [...this.#wallets.values()];
  }

  get(walletId: string): Wallet | undefined {
    return this.#wallets.get(walletId);
  }

  get active(): Wallet | null {
    return this.#active;
  }

  get accounts(): readonly Account[] {
    return this.#accounts;
  }

  get account(): Account | null {
    return this.#account;
  }

  get network(): NetworkInfo | null {
    return this.#network;
  }

  get lastWalletId(): string | null {
    try {
      return this.#storage?.getItem(this.#storageKey) ?? null;
    } catch {
      return null;
    }
  }

  onChange(listener: () => void): () => void {
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
    };
  }

  /** Probes every registered adapter in parallel. */
  async detect(): Promise<readonly DetectedWallet[]> {
    const entries = this.wallets;
    return Promise.all(
      entries.map(async (wallet) => {
        try {
          return { wallet, available: await wallet.detect() };
        } catch {
          return { wallet, available: false };
        }
      }),
    );
  }

  /** Connects `walletId` on `networkId`, persists the choice, and subscribes to events. */
  async connect(walletId: string, networkId: string): Promise<readonly Account[]> {
    const wallet = this.#wallets.get(walletId);
    if (wallet === undefined) {
      throw new WalletError(`unknown wallet: ${walletId}`);
    }
    const epoch = ++this.#connectEpoch;
    this.#connecting = wallet;
    if (this.#active !== null && this.#active.id !== wallet.id) {
      await this.disconnect();
      if (epoch !== this.#connectEpoch) {
        throw new WalletError("wallet connection was superseded");
      }
      this.#connecting = wallet;
    }
    const accounts = await wallet.connect(networkId);
    if (epoch !== this.#connectEpoch) {
      this.#abandon(wallet);
      throw new WalletError("wallet connection was superseded");
    }
    const network = await wallet.network().catch(() => ({
      networkName: networkId,
      networkId,
      urls: [],
    }));
    if (epoch !== this.#connectEpoch) {
      this.#abandon(wallet);
      throw new WalletError("wallet connection was superseded");
    }
    this.#connecting = null;
    this.#clearSubscriptions();
    this.#active = wallet;
    this.#accounts = accounts;
    this.#account = accounts[0] ?? null;
    this.#network = network;
    this.#persist(wallet.id);
    this.#subscribe(wallet);
    this.#notify();
    return accounts;
  }

  /** Reconnects the previously chosen wallet if it is registered and detected. */
  async reconnect(networkId: string): Promise<readonly Account[] | null> {
    const last = this.lastWalletId;
    if (last === null) return null;
    const wallet = this.#wallets.get(last);
    if (wallet === undefined) {
      // Do not clear persisted storage: EIP-6963 announced providers may register slightly after mount.
      return null;
    }
    const available = await wallet.detect().catch(() => false);
    if (!available) return null;
    try {
      return await this.connect(last, networkId);
    } catch {
      this.#persist(null);
      return null;
    }
  }

  /** Selects the active account from the currently connected wallet's accounts. */
  selectAccount(account: Account | null): void {
    if (account !== null) {
      if (this.#active === null) {
        throw new WalletError("cannot select an account when no wallet is connected");
      }
      const match = this.#accounts.find(
        (a) =>
          a.accountName === account.accountName &&
          a.networkId === account.networkId &&
          a.contract === account.contract,
      );
      if (match === undefined) {
        throw new WalletError(`account ${account.accountName} does not belong to the active wallet`);
      }
      this.#account = match;
    } else {
      this.#account = null;
    }
    this.#notify();
  }

  async sign(commands: readonly UnsignedCommand[]): Promise<readonly UnsignedCommand[]> {
    const current = this.#active;
    if (current === null) {
      throw new WalletError("No wallet connected");
    }
    return current.sign(commands);
  }

  async disconnect(): Promise<void> {
    this.#connectEpoch++;
    this.#connecting = null;
    const current = this.#active;
    this.#clearActive(true);
    if (current !== null) {
      try {
        await current.disconnect();
      } catch {
        // Disconnecting an already-gone provider still clears local state.
      }
    }
    this.#notify();
  }

  /**
   * Disconnects a wallet whose connection lost to a newer one, unless the
   * newer one is to the same wallet: one provider serves the page, so its
   * disconnect would end the connection that won (React's development mode
   * runs a mount effect twice, which reconnects twice).
   */
  #abandon(wallet: Wallet): void {
    if (this.#connecting === wallet || this.#active === wallet) return;
    void wallet.disconnect().catch(() => {});
  }

  #refreshAccounts(wallet: Wallet): void {
    const epoch = ++this.#accountsEpoch;
    void wallet
      .accounts()
      .then((next) => {
        if (this.#active !== wallet || epoch !== this.#accountsEpoch) return;
        this.#accounts = next;
        const kept =
          this.#account !== null
            ? next.find(
                (a) =>
                  a.accountName === this.#account?.accountName &&
                  a.networkId === this.#account.networkId &&
                  a.contract === this.#account.contract,
              )
            : undefined;
        this.#account = kept ?? next[0] ?? null;
        this.#notify();
      })
      .catch(() => {
        // Keep last known accounts if the provider transiently fails.
      });
  }

  #subscribe(wallet: Wallet): void {
    this.#unsubscribes.push(
      wallet.on("accounts", () => {
        this.#refreshAccounts(wallet);
      }),
      wallet.on("network", () => {
        const epoch = ++this.#networkEpoch;
        void wallet
          .network()
          .then((next) => {
            if (this.#active !== wallet || epoch !== this.#networkEpoch) return;
            this.#network = next;
            this.#notify();
            this.#refreshAccounts(wallet);
          })
          .catch(() => {
            // Keep last known network if the provider transiently fails.
          });
      }),
      wallet.on("disconnect", () => {
        if (this.#active !== wallet) return;
        this.#clearActive(true);
        this.#notify();
      }),
    );
  }

  #clearSubscriptions(): void {
    this.#accountsEpoch++;
    this.#networkEpoch++;
    for (const off of this.#unsubscribes) off();
    this.#unsubscribes = [];
  }

  #clearActive(clearStorage: boolean): void {
    this.#clearSubscriptions();
    this.#active = null;
    this.#accounts = [];
    this.#account = null;
    this.#network = null;
    if (clearStorage) this.#persist(null);
  }

  #persist(walletId: string | null): void {
    try {
      if (walletId === null) this.#storage?.removeItem(this.#storageKey);
      else this.#storage?.setItem(this.#storageKey, walletId);
    } catch {
      // Storage may be unavailable in private browsing or restricted iframes.
    }
  }

  #notify(): void {
    for (const listener of [...this.#listeners]) listener();
  }
}
