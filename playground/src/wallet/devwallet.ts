import type { DevAccount } from "../pact/protocol.ts";
import type { HeldKey, Review, WalletMethod, WalletMethods } from "./protocol.ts";
import { type StoredRecord, forgetRecord, storeRecord, storedRecords } from "./store.ts";

/**
 * A signer the playground can ask: quicksign in, quicksign out. Its answer
 * is never trusted as it is; the session verifies every signature in Rust
 * before anything is sent.
 */
export interface Wallet {
  readonly id: string;
  readonly name: string;
  sign(request: string): Promise<string>;
}

/** One command the wallet was asked to sign, and what came of it. */
export interface WalletLogEntry {
  time: number;
  network: string | null;
  chain: string;
  hash: string;
  outcome: "signed" | "declined" | "refused" | "no key";
  reason: string | null;
  /** Signed with no prompt: a development account on the local network. */
  silent: boolean;
}

/** Decides, per command, whether to sign what the wallet was asked. */
export type Approver = (reviews: readonly Review[]) => Promise<boolean[]>;

const SETTINGS = "pact-playground-wallet-settings";
/** The one network besides the local one this wallet can be turned on for. */
export const TESTNET = "testnet06";

interface Settings {
  testnet: boolean;
}

function settings(): Settings {
  try {
    return {
      testnet: false,
      ...(JSON.parse(localStorage.getItem(SETTINGS) ?? "{}") as Partial<Settings>),
    };
  } catch {
    return { testnet: false };
  }
}

interface WalletReply {
  id: number;
  result?: unknown;
  failed?: string;
}

function spawn(): Worker {
  return new Worker(new URL("../worker/wallet.worker.ts", import.meta.url), { type: "module" });
}

/**
 * The development wallet: the local network's development accounts, and
 * keys of its own sealed in IndexedDB and opened in a worker. Locking ends
 * the worker, and the opened keys with it.
 */
export class DevWallet implements Wallet {
  readonly id = "dev";
  readonly name = "Development wallet";
  #local: string;
  #worker: Worker;
  #next = 0;
  #waiting = new Map<
    number,
    { resolve: (value: unknown) => void; reject: (error: Error) => void }
  >();
  #dev: readonly DevAccount[] = [];
  #approver: Approver | undefined;
  #listeners = new Set<() => void>();
  #held: readonly HeldKey[] = [];
  #log: WalletLogEntry[] = [];
  #testnet = settings().testnet;

  constructor(local = "development") {
    this.#local = local;
    this.#worker = this.#start();
  }

  #start(): Worker {
    const worker = spawn();
    worker.onmessage = (event: MessageEvent<WalletReply>) => {
      const reply = event.data;
      const waiting = this.#waiting.get(reply.id);
      if (waiting === undefined) return;
      this.#waiting.delete(reply.id);
      if (reply.failed !== undefined) waiting.reject(new Error(reply.failed));
      else waiting.resolve(reply.result);
    };
    this.#worker = worker;
    void this.#call("start", this.#local);
    if (this.#testnet) void this.#call("allowNetwork", TESTNET, true);
    return worker;
  }

  #call<M extends WalletMethod>(
    method: M,
    ...params: WalletMethods[M][0]
  ): Promise<WalletMethods[M][1]> {
    const id = this.#next++;
    return new Promise((resolve, reject) => {
      this.#waiting.set(id, { resolve: resolve as (value: unknown) => void, reject });
      this.#worker.postMessage({ id, method, params });
    });
  }

  #changed(): void {
    for (const listener of this.#listeners) listener();
  }

  async #refresh(): Promise<void> {
    this.#held = await this.#call("held");
    this.#changed();
  }

  /** Calls `listener` whenever the keys, the log or the settings change. */
  onChange(listener: () => void): () => void {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  /** Who decides when a signature needs a person: the approval dialog. */
  onApproval(approver: Approver): void {
    this.#approver = approver;
  }

  get held(): readonly HeldKey[] {
    return this.#held;
  }

  get log(): readonly WalletLogEntry[] {
    return this.#log;
  }

  get testnet(): boolean {
    return this.#testnet;
  }

  /** Holds the local network's development accounts, which need no passphrase. */
  async holdDevAccounts(accounts: readonly DevAccount[]): Promise<void> {
    this.#dev = accounts;
    await this.#call("holdDevAccounts", JSON.stringify(accounts));
    await this.#refresh();
  }

  /** Forgets every opened key: the worker that held them ends. */
  async lock(): Promise<void> {
    this.#worker.terminate();
    for (const waiting of this.#waiting.values()) waiting.reject(new Error("the wallet locked"));
    this.#waiting.clear();
    this.#start();
    await this.holdDevAccounts(this.#dev);
  }

  records(): Promise<StoredRecord[]> {
    return storedRecords();
  }

  /** Opens the sealed key `name` with its passphrase. */
  async unlock(name: string, passphrase: string): Promise<void> {
    const stored = (await storedRecords()).find((r) => r.name === name);
    if (stored === undefined) throw new Error(`no key named ${name}`);
    const opened = await this.#call("unlock", stored.record, passphrase);
    if ("error" in opened) throw new Error(opened.error);
    await this.#refresh();
  }

  /** A new key sealed under `passphrase`, kept, and opened. */
  async create(name: string, passphrase: string): Promise<void> {
    if ((await storedRecords()).some((r) => r.name === name)) {
      throw new Error(`a key named ${name} exists`);
    }
    const record = await this.#call("seal", name, "", passphrase);
    await this.import(record);
    await this.unlock(name, passphrase);
  }

  /** Keeps a keystore record (`pact`'s key file), sealed as it came. */
  async import(record: string): Promise<StoredRecord> {
    const info = await this.#call("keyRecord", record);
    if ("error" in info) throw new Error(info.error);
    const stored = { name: info.name, public: info.public, record };
    await storeRecord(stored);
    this.#changed();
    return stored;
  }

  async forget(name: string): Promise<void> {
    await forgetRecord(name);
    await this.lock();
  }

  /** Signing for testnet: off until turned on here. Mainnet has no switch. */
  async setTestnet(on: boolean): Promise<void> {
    const refused = await this.#call("allowNetwork", TESTNET, on);
    if (refused !== null) throw new Error(refused.error);
    this.#testnet = on;
    localStorage.setItem(SETTINGS, JSON.stringify({ ...settings(), testnet: on }));
    this.#changed();
  }

  /**
   * Quicksign: what the wallet's gate allows and a person approves (a
   * development account on the local network signs without asking).
   */
  async sign(request: string): Promise<string> {
    const reviews = await this.#call("review", request);
    if ("error" in reviews) throw new Error(reviews.error);
    const asks = reviews.some((r) => r.verdict === "ask");
    const approver = this.#approver;
    const approved =
      asks && approver !== undefined
        ? await approver(reviews)
        : reviews.map((r) => r.verdict === "silent");
    const response = await this.#call("sign", request, approved);
    this.#record(reviews, approved, response);
    return response;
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
        reason: refused ?? (approved[i] === true ? null : (outcome?.msg ?? null)),
        silent: review.verdict === "silent",
      });
    });
    this.#changed();
  }
}
