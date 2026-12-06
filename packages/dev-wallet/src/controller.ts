import { type WalletBackend, inlineBackend, workerBackend } from "./backend.js";
import type { DevAccount, HeldKey, Review, SigningScheme } from "./native.js";
import type { Approver, SignApproval, UnlockRequester, WalletLogEntry } from "./protocol.js";
import { type RecordStore, type StoredRecord, indexedDbStore, memoryStore } from "./store.js";

/** The one public network besides the local one this wallet can be turned on for. */
export const TESTNET = "testnet06";

export interface DevWalletSignOptions {
  /** Force interactive approval even for local development accounts. */
  readonly requireApproval?: boolean;
  /** Optional per-call approval callback overriding the wallet-wide `onApproval` handler. */
  readonly approver?: Approver;
  /**
   * Optional allowlist of public keys this signing request may use (e.g. from a
   * bridge session's user-approved account scope). Held keys outside this set
   * are never signed with.
   */
  readonly allowedPublicKeys?: ReadonlySet<string>;
}

export interface SettingsStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

export interface DevWalletOptions {
  /** Local network id; defaults to `"development"`. */
  readonly local?: string;
  /** Persistent store for sealed keystore records; defaults to IndexedDB in browsers, in-memory otherwise. */
  readonly store?: RecordStore;
  /** Key-value store for settings (testnet opt-in) and persisted log; defaults to `localStorage` when available. */
  readonly settingsStorage?: SettingsStorage | null;
  /** Storage key for settings; defaults to `"pact-toolbox-dev-wallet-settings"`. */
  readonly settingsKey?: string;
  /** Storage key for persisted signing log; defaults to `"pact-toolbox-dev-wallet-log"`. */
  readonly logKey?: string;
  /** Rust wallet transport; defaults to a dedicated Web Worker when `Worker` exists, inline otherwise. */
  readonly backend?: WalletBackend;
  /** Custom worker factory when using the default worker transport. */
  readonly spawnWorker?: () => Worker;
}

interface Settings {
  readonly testnet: boolean;
}

const DEFAULT_SETTINGS_KEY = "pact-toolbox-dev-wallet-settings";
const DEFAULT_LOG_KEY = "pact-toolbox-dev-wallet-log";
const MAX_PERSISTED_LOG = 100;

function defaultSettingsStorage(): SettingsStorage | null {
  try {
    return typeof globalThis !== "undefined" && "localStorage" in globalThis && globalThis.localStorage !== null
      ? globalThis.localStorage
      : null;
  } catch {
    return null;
  }
}

function defaultRecordStore(): RecordStore {
  return typeof indexedDB !== "undefined" ? indexedDbStore() : memoryStore();
}

function defaultBackend(spawnWorker?: () => Worker): WalletBackend {
  if (spawnWorker !== undefined) return workerBackend(spawnWorker);
  return typeof Worker !== "undefined" ? workerBackend() : inlineBackend();
}

function readSettings(storage: SettingsStorage | null, key: string): Settings {
  try {
    const raw = storage?.getItem(key);
    if (raw === null || raw === undefined) return { testnet: false };
    return { testnet: false, ...(JSON.parse(raw) as Partial<Settings>) };
  } catch {
    return { testnet: false };
  }
}

function readLog(storage: SettingsStorage | null, key: string): WalletLogEntry[] {
  try {
    const raw = storage?.getItem(key);
    if (raw === null || raw === undefined) return [];
    const parsed = JSON.parse(raw) as unknown;
    return Array.isArray(parsed) ? (parsed as WalletLogEntry[]).slice(-MAX_PERSISTED_LOG) : [];
  } catch {
    return [];
  }
}

/**
 * The standalone development wallet: holds the local network's published
 * development accounts plus sealed keystore records (`pact` keystore v1 format)
 * stored in IndexedDB and opened in a dedicated worker. The network gate runs
 * in Rust: mainnet is always refused, testnet requires explicit opt-in, and
 * development accounts sign on the local network only.
 */
export class DevWallet {
  readonly id = "dev";
  readonly name = "Development wallet";
  readonly localNetwork: string;
  readonly #store: RecordStore;
  readonly #settingsStorage: SettingsStorage | null;
  readonly #settingsKey: string;
  readonly #logKey: string;
  readonly #backend: WalletBackend;
  #dev: readonly DevAccount[] = [];
  #approver: Approver | undefined;
  #unlockRequester: UnlockRequester | undefined;
  readonly #listeners = new Set<() => void>();
  #held: readonly HeldKey[] = [];
  readonly #log: WalletLogEntry[];
  #testnet: boolean;
  readonly #allowedNetworks = new Set<string>();
  #ready: Promise<void>;

  constructor(options: DevWalletOptions | string = {}) {
    const opts: DevWalletOptions = typeof options === "string" ? { local: options } : options;
    const local = opts.local ?? "development";
    if (local === "mainnet01" || local.length === 0) {
      throw new Error("the development wallet never signs for mainnet01");
    }
    this.localNetwork = local;
    this.#store = opts.store ?? defaultRecordStore();
    this.#settingsStorage = opts.settingsStorage === undefined ? defaultSettingsStorage() : opts.settingsStorage;
    this.#settingsKey = opts.settingsKey ?? DEFAULT_SETTINGS_KEY;
    this.#logKey = opts.logKey ?? DEFAULT_LOG_KEY;
    this.#backend = opts.backend ?? defaultBackend(opts.spawnWorker);
    this.#testnet = readSettings(this.#settingsStorage, this.#settingsKey).testnet;
    if (this.#testnet) this.#allowedNetworks.add(TESTNET);
    this.#log = readLog(this.#settingsStorage, this.#logKey);
    this.#ready = this.#init();
    this.#ready.catch(() => {
      // Observed by every awaited wallet operation; avoid unhandled rejection on construction.
    });
  }

  async #init(): Promise<void> {
    await this.#backend.call("start", this.localNetwork);
    for (const net of this.#allowedNetworks) {
      const refused = await this.#backend.call("allowNetwork", net, true);
      if (refused !== null && "error" in refused) {
        throw new Error(refused.error);
      }
    }
    if (this.#dev.length > 0) {
      const held = await this.#backend.call("holdDevAccounts", this.#dev);
      if ("error" in held) throw new Error(held.error);
      this.#held = held;
    } else {
      this.#held = [];
    }
  }

  #changed(): void {
    for (const listener of [...this.#listeners]) listener();
  }

  async #refresh(): Promise<void> {
    await this.#ready;
    this.#held = await this.#backend.call("held");
    this.#changed();
  }

  /** Calls `listener` whenever the keys, the log, or the settings change. */
  onChange(listener: () => void): () => void {
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
    };
  }

  /** Sets the callback deciding whether to approve commands that require user review. */
  onApproval(approver: Approver): void {
    this.#approver = approver;
  }

  /** Sets the callback invoked when a signing request references sealed keys that need unlocking. */
  onUnlockRequest(requester: UnlockRequester): void {
    this.#unlockRequester = requester;
  }

  /** Clears the signing history log. */
  clearLog(): void {
    if (this.#log.length === 0) return;
    this.#log.length = 0;
    this.#persistLog();
    this.#changed();
  }

  get held(): readonly HeldKey[] {
    return this.#held;
  }

  /** The local network's development accounts currently held by this wallet. */
  get devAccounts(): readonly DevAccount[] {
    return this.#dev;
  }

  get log(): readonly WalletLogEntry[] {
    return [...this.#log];
  }

  get testnet(): boolean {
    return this.#testnet;
  }

  /** Non-local networks currently enabled for signing (never includes `mainnet01`). */
  get allowedNetworks(): ReadonlySet<string> {
    return this.#allowedNetworks;
  }

  /** Whether this wallet is allowed to sign commands for `networkId`. */
  isNetworkAllowed(networkId: string): boolean {
    if (networkId === "mainnet01") return false;
    return networkId === this.localNetwork || this.#allowedNetworks.has(networkId);
  }

  /** Holds the local network's published development accounts (no passphrase). */
  async holdDevAccounts(accounts: readonly DevAccount[]): Promise<void> {
    this.#dev = accounts;
    await this.#ready;
    const res = await this.#backend.call("holdDevAccounts", accounts);
    if ("error" in res) throw new Error(res.error);
    await this.#refresh();
  }

  /** Forgets every opened key: terminates and restarts the worker, freeing Argon2id memory. */
  async lock(): Promise<void> {
    this.#held = [];
    this.#changed();
    this.#backend.reset();
    this.#ready = this.#init();
    this.#ready.catch(() => {});
    await this.#ready;
    await this.#refresh();
  }

  /** Permanently shuts down the worker/backend. */
  destroy(): void {
    this.#backend.destroy();
  }

  /** The stored keys, each with its scheme and its key as a keyset holds it, read from the record's clear fields. */
  async records(): Promise<StoredRecord[]> {
    const stored = await this.#store.list();
    if (stored.every((r) => r.scheme !== undefined)) return stored;
    await this.#ready;
    return Promise.all(
      stored.map(async (r) => {
        if (r.scheme !== undefined) return r;
        const info = await this.#backend.call("keyRecord", r.record);
        return "error" in info ? r : { ...r, scheme: info.scheme, keysetKey: info.keysetKey, account: info.account };
      }),
    );
  }

  /** Opens the sealed key `name` with its passphrase inside the worker. */
  async unlock(name: string, passphrase: string): Promise<void> {
    await this.#ready;
    const stored = (await this.#store.list()).find((r) => r.name === name);
    if (stored === undefined) throw new Error(`no key named ${name}`);
    const opened = await this.#backend.call("unlock", stored.record, passphrase);
    if ("error" in opened) throw new Error(opened.error);
    await this.#refresh();
  }

  /**
   * Creates a key sealed under `passphrase`, stores it, and opens it: `secret` in hex (its length tells its scheme),
   * or a new random key of `scheme` (Ed25519 unless given). An SLH-DSA key signs only on a network with the
   * post-quantum fork.
   */
  async create(name: string, passphrase: string, secret = "", scheme?: SigningScheme): Promise<StoredRecord> {
    await this.#ready;
    if ((await this.#store.list()).some((r) => r.name === name)) {
      throw new Error(`a key named ${name} exists`);
    }
    const record = await this.#backend.call("seal", name, secret, passphrase, scheme);
    if (typeof record !== "string") throw new Error(record.error);
    const stored = await this.import(record);
    await this.unlock(name, passphrase);
    return stored;
  }

  /** Imports a keystore record (`pact` key file JSON), keeping it sealed. */
  async import(record: string): Promise<StoredRecord> {
    await this.#ready;
    const info = await this.#backend.call("keyRecord", record);
    if ("error" in info) throw new Error(info.error);
    if ((await this.#store.list()).some((r) => r.name === info.name)) {
      throw new Error(`a key named ${info.name} exists`);
    }
    const stored: StoredRecord = {
      name: info.name,
      public: info.public,
      scheme: info.scheme,
      keysetKey: info.keysetKey,
      account: info.account,
      record,
    };
    await this.#store.put(stored);
    this.#changed();
    return stored;
  }

  /** Returns the sealed keystore v1 JSON string for `name` for backup/export. */
  async exportRecord(name: string): Promise<string> {
    const stored = (await this.#store.list()).find((r) => r.name === name);
    if (stored === undefined) throw new Error(`no key named ${name}`);
    return stored.record;
  }

  /** Removes a stored key record and locks the wallet so the opened key is forgotten. */
  async forget(name: string): Promise<void> {
    await this.#store.delete(name);
    await this.lock();
  }

  /** Turns signing for a network on or off; Rust always refuses `mainnet01`. */
  async allowNetwork(network: string, on: boolean): Promise<void> {
    await this.#ready;
    const refused = await this.#backend.call("allowNetwork", network, on);
    if (refused !== null && "error" in refused) throw new Error(refused.error);
    if (on) {
      this.#allowedNetworks.add(network);
    } else {
      this.#allowedNetworks.delete(network);
    }
    if (network === TESTNET) {
      this.#testnet = on;
      try {
        this.#settingsStorage?.setItem(
          this.#settingsKey,
          JSON.stringify({ ...readSettings(this.#settingsStorage, this.#settingsKey), testnet: on }),
        );
      } catch {
        // Ignore storage write errors in restricted contexts.
      }
    }
    this.#changed();
  }

  /** Signing for testnet: off until turned on here. Mainnet has no switch. */
  setTestnet(on: boolean): Promise<void> {
    return this.allowNetwork(TESTNET, on);
  }

  /**
   * Decodes and reviews a KIP-15 quicksign JSON request string in Rust without
   * signing it, returning each command's parsed payload, capabilities, and verdict.
   */
  async review(request: string): Promise<readonly Review[]> {
    await this.#ready;
    const reviews = await this.#backend.call("review", request);
    if ("error" in reviews) throw new Error(reviews.error);
    return reviews;
  }

  /**
   * Answers a KIP-15 quicksign JSON request string. Local development accounts
   * sign without a prompt unless `requireApproval` is set; every other allowed
   * signature goes through the approval callback; refused commands are declined
   * by Rust regardless of approval.
   */
  async sign(request: string, options?: DevWalletSignOptions): Promise<string> {
    await this.#ready;
    const allowedKeys = options?.allowedPublicKeys;
    if (this.#unlockRequester !== undefined) {
      const asked = await this.#backend.call("review", request);
      if ("error" in asked) throw new Error(asked.error);
      const requested = new Set(asked.flatMap((r) => r.signers.map((signer) => signer.public)));
      if (requested.size > 0) {
        const openKeys = new Set(this.#held.map((k) => k.public));
        const stored = await this.#store.list();
        const sealedNeeded = stored
          .filter(
            (r) =>
              requested.has(r.public) &&
              !openKeys.has(r.public) &&
              (allowedKeys === undefined || allowedKeys.has(r.public)),
          )
          .map((r) => r.name);
        if (sealedNeeded.length > 0) {
          const unlocked = await this.#unlockRequester(sealedNeeded);
          if (!unlocked) {
            throw new Error("Signing cancelled: required keys remain locked");
          }
        }
      }
    }
    const reviews = await this.#backend.call("review", request);
    if ("error" in reviews) throw new Error(reviews.error);
    if (allowedKeys !== undefined) {
      for (const review of reviews) {
        const unauthorized = review.signers.filter(
          (s) => s.held !== null && !allowedKeys.has(s.public),
        );
        if (unauthorized.length > 0) {
          throw new Error(
            `Account '${unauthorized[0]!.held}' is not shared with this dApp session`,
          );
        }
      }
    }
    const forceAsk = options?.requireApproval === true;
    const effectiveReviews = forceAsk
      ? reviews.map((r) => (r.verdict === "silent" ? { ...r, verdict: "ask" as const } : r))
      : reviews;
    const asks = effectiveReviews.some((r) => r.verdict === "ask");
    const approver = options?.approver ?? this.#approver;
    const approvedFlags: readonly boolean[] =
      asks && approver !== undefined
        ? await approver(effectiveReviews, reviews)
        : effectiveReviews.map((r) => r.verdict === "silent");
    // Pin each approved command to the exact held public keys that were reviewed
    // so keys unlocked concurrently while an approval modal is open cannot be
    // signed silently (TOCTOU protection).
    const approvals: readonly SignApproval[] = reviews.map((review, i) => {
      if (!approvedFlags[i]) return false;
      const heldPubs = review.signers
        .filter((s) => s.held !== null && (allowedKeys === undefined || allowedKeys.has(s.public)))
        .map((s) => s.public);
      return heldPubs.length > 0 ? heldPubs : true;
    });
    const response = await this.#backend.call("sign", request, approvals);
    this.#record(reviews, approvedFlags, response);
    return response;
  }

  #persistLog(): void {
    try {
      this.#settingsStorage?.setItem(
        this.#logKey,
        JSON.stringify(this.#log.slice(-MAX_PERSISTED_LOG)),
      );
    } catch {
      // Ignore storage write errors in restricted contexts.
    }
  }

  #record(reviews: readonly Review[], approved: readonly boolean[], response: string): void {
    const answers = (
      JSON.parse(response) as { responses?: { outcome: { result: string; msg?: string } }[] }
    ).responses;
    reviews.forEach((review, i) => {
      const outcome = answers?.[i]?.outcome;
      const refused = typeof review.verdict === "object" ? review.verdict.refused : null;
      this.#log.push({
        time: Date.now(),
        network: review.network,
        chain: review.chain,
        hash: review.hash,
        outcome:
          outcome?.result === "success"
            ? "signed"
            : outcome?.result === "noSig"
              ? "no key"
              : refused !== null
                ? "refused"
                : "declined",
        reason: refused ?? (outcome?.result === "success" ? null : (outcome?.msg ?? null)),
        silent: review.verdict === "silent",
        sender: review.sender,
        code: review.code ? review.code.slice(0, 240) : null,
      });
    });
    const MAX_LOG = 500;
    if (this.#log.length > MAX_LOG) {
      this.#log.splice(0, this.#log.length - MAX_LOG);
    }
    this.#persistLog();
    this.#changed();
  }
}
