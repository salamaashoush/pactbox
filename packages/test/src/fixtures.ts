/** Worker session, test fixtures (`network`, `client`, `accounts`, `time`, `snapshot`), and `defineFixture`. */

import { setActiveWorkerSession } from "./context.js";
import type { CommandResultLike } from "./matchers.js";
import {
  type Capabilities,
  type FetchLike,
  type HostAccount,
  type HostHandle,
  type Lease,
  type SigningScheme,
  advanceTime,
  leaseWorker,
  mineBlocks,
  releaseSnapshot,
  revertSnapshot,
  setTime,
  takeSnapshot,
} from "./protocol.js";

/** Minimal structural surface required from `@pactbox/node` or `@pactbox/wasm`. */
export interface NetworkLike {
  readonly id: string;
  readonly url: string;
  readonly bindings: Readonly<Record<string, string>>;
  readonly local: boolean;
  readonly clock?: () => number;
}

export interface UnsignedCommandLike {
  readonly hash: string;
  readonly sigs: readonly (unknown | null)[];
  readonly cmd: string;
}

/** Extracts the result type `R` carried by a runtime `Command<R>`, defaulting to `unknown`. */
export type CommandResultData<C> =
  Exclude<keyof C, keyof UnsignedCommandLike> extends never
    ? unknown
    : Required<C>[Exclude<keyof C, keyof UnsignedCommandLike>];

export type ResultLike<R = unknown> = Omit<CommandResultLike, "result"> & {
  readonly result:
    | { readonly status: "success"; readonly data: R }
    | { readonly status: "failure"; readonly error: { readonly message: string; readonly type?: string } };
};

export interface RequestDescriptorLike {
  readonly requestKey: string;
  readonly chainId?: string | null;
  readonly networkId?: string;
}

export interface ClientLike {
  local<C extends UnsignedCommandLike>(
    command: C,
    options?: Record<string, unknown>,
  ): Promise<ResultLike<CommandResultData<C>>>;
  local<R = unknown>(command: UnsignedCommandLike, options?: Record<string, unknown>): Promise<ResultLike<R>>;
  send(
    commands: UnsignedCommandLike | readonly UnsignedCommandLike[],
    options?: Record<string, unknown>,
  ): Promise<readonly RequestDescriptorLike[]>;
  status(
    descriptors: readonly RequestDescriptorLike[],
    options?: Record<string, unknown>,
  ): Promise<Readonly<Record<string, ResultLike>>>;
  poll(
    descriptors: readonly RequestDescriptorLike[],
    options?: Record<string, unknown>,
  ): Promise<Readonly<Record<string, ResultLike>>>;
  listen<R = unknown>(
    descriptor: RequestDescriptorLike,
    options?: Record<string, unknown>,
  ): Promise<ResultLike<R>>;
  spv(descriptor: RequestDescriptorLike, targetChain: string, options?: Record<string, unknown>): Promise<string>;
  waitForSpv?(
    descriptor: RequestDescriptorLike,
    targetChain: string,
    options?: Record<string, unknown>,
  ): Promise<string>;
  estimateGas?(command: UnsignedCommandLike, options?: Record<string, unknown>): Promise<number>;
  cut(options?: Record<string, unknown>): Promise<unknown>;
}

export interface CrossChainResultLike {
  readonly start: CommandResultLike;
  readonly finish: CommandResultLike;
}

export interface AccountsToolkitLike {
  details?(
    account: string,
    chains: readonly string[],
  ): Promise<
    readonly {
      readonly chain: string;
      readonly details: { readonly account: string; readonly balance: string; readonly guard: unknown } | null;
    }[]
  >;
  create?(
    account: string,
    options: { readonly chain: string; readonly guard?: unknown },
  ): Promise<CommandResultLike>;
  fund(
    account: string,
    options: {
      readonly chain: string;
      readonly amount?: string;
      readonly guard?: unknown;
      readonly from?: { readonly account: string; readonly publicKey: string };
    },
  ): Promise<CommandResultLike>;
  transfer?(spec: {
    readonly from: string;
    readonly publicKey: string;
    readonly to: string;
    readonly toGuard?: unknown;
    readonly amount: string;
    readonly chain: string;
    readonly toChain?: string;
    readonly payer?: { readonly account: string; readonly publicKey: string };
    readonly onState?: (state: unknown) => void;
  }): Promise<CommandResultLike | CrossChainResultLike>;
}

export interface TestRuntime {
  network(
    id: string,
    options?: {
      readonly url?: string;
      readonly bindings?: Readonly<Record<string, string>>;
      readonly local?: boolean;
      readonly clock?: () => number;
    },
  ): NetworkLike;
  createClient(
    network: NetworkLike,
    options?: { readonly fetch?: FetchLike; readonly clock?: () => number },
  ): ClientLike;
  accounts(
    network: NetworkLike,
    options?: {
      readonly fetch?: FetchLike;
      readonly clock?: () => number;
      readonly sign?: <C extends UnsignedCommandLike>(command: C) => C;
    },
  ): AccountsToolkitLike;
  signWithKey<C extends UnsignedCommandLike>(
    command: C,
    key: string | { readonly secretKey: string; readonly scheme?: SigningScheme },
  ): C;
  keygen(scheme?: SigningScheme): {
    readonly publicKey: string;
    readonly secretKey: string;
    readonly scheme: SigningScheme;
    readonly keysetKey: string;
    readonly account: string;
  };
}

let cachedRuntime: Promise<TestRuntime> | undefined;

/** Resolves `@pactbox/node` (preferred in Node) or `@pactbox/wasm` unless explicitly passed. */
export function resolveTestRuntime(runtime?: TestRuntime): Promise<TestRuntime> {
  if (runtime !== undefined) return Promise.resolve(runtime);
  cachedRuntime ??= (import("@pactbox/node" as string) as Promise<TestRuntime>)
    .catch(() => import("@pactbox/wasm" as string) as Promise<TestRuntime>)
    .catch((error: unknown) => {
      cachedRuntime = undefined;
      throw new Error(
        `No Pact runtime available for @pactbox/test: install @pactbox/node or @pactbox/wasm (${String(error)})`,
      );
    });
  return cachedRuntime;
}

/**
 * A funded test account with its keys and a `sign` helper. `keysetKey` is the key as a keyset and
 * `Transaction#signer` take it, which names an SLH-DSA key's scheme; `publicKey` is the hex a command's signer
 * names.
 */
export interface TestAccount {
  readonly name: string;
  readonly account: string;
  readonly publicKey: string;
  readonly secretKey: string;
  readonly scheme: SigningScheme;
  readonly keysetKey: string;
  sign<C extends UnsignedCommandLike>(command: C): C;
}

export interface CreateAccountOptions {
  readonly chain?: string;
  readonly fund?: string;
  /**
   * The new key's scheme: Ed25519 unless given. An SLH-DSA key makes a `q:` account, which only a network with
   * the post-quantum fork (`post-quantum = true` in `pact.toml`) takes.
   */
  readonly scheme?: SigningScheme;
}

export interface FundAccountOptions {
  readonly chain?: string;
  readonly amount?: string;
  readonly guard?: unknown;
}

export interface TestTransferSpec {
  readonly from: string | TestAccount;
  /** Signing key for `from`; inferred automatically when `from` is a `TestAccount` or known fixture account. */
  readonly publicKey?: string;
  readonly to: string | TestAccount;
  readonly toGuard?: unknown;
  readonly amount: string;
  /** Source chain ID (defaults to the lease's first chain, usually `"0"`). */
  readonly chain?: string;
  /** Target chain ID for cross-chain transfers. */
  readonly toChain?: string;
  readonly payer?: { readonly account: string; readonly publicKey: string };
  readonly onState?: (state: unknown) => void;
}

export type TestAccounts = Readonly<Record<string, TestAccount>> & {
  /** Generates a fresh keypair account, funds it on `chain` (default `"0"`), and returns its signer. */
  create(name: string, options?: CreateAccountOptions): Promise<TestAccount>;
  /** Returns an account's KDA balance string on `chain` (default first lease chain), or `null` if absent. */
  balance(account: string | TestAccount, chain?: string): Promise<string | null>;
  /** Funds `account` on `chain` (default first lease chain), creating it if needed. */
  fund(account: string | TestAccount, options?: FundAccountOptions): Promise<CommandResultLike>;
  /** Transfers KDA between accounts on the same chain or across chains (`toChain`). */
  transfer(spec: TestTransferSpec & { readonly toChain?: undefined }): Promise<CommandResultLike>;
  transfer(spec: TestTransferSpec & { readonly toChain: string }): Promise<CrossChainResultLike>;
};

export interface TimeControl {
  /** Current network clock time in milliseconds since the POSIX epoch. */
  now(): number;
  /** Advances network time by `seconds` and seals a round; returns new time in ms. */
  advance(seconds: number): Promise<number>;
  /** Sets network time (`Date` or ms since epoch) and seals a round; returns new time in ms. */
  set(time: number | Date): Promise<number>;
  /** Seals `rounds` blocks on every chain of the network via `/make-blocks`. */
  mine(rounds?: number): Promise<void>;
}

export interface FixtureDef<T> {
  readonly name: string;
  readonly fn: (ctx: TestFixtures) => Promise<T> | T;
}

/**
 * Declares a named, cacheable fixture for `snapshot.loadFixture(fixture)`.
 * Keyed by `name` so inline or recreated functions never silently miss cache.
 */
export function defineFixture<T>(name: string, fn: (ctx: TestFixtures) => Promise<T> | T): FixtureDef<T> {
  if (name.trim().length === 0) {
    throw new TypeError("defineFixture requires a non-empty fixture name");
  }
  return Object.freeze({ name, fn });
}

export interface SnapshotControl {
  take(): Promise<number>;
  revert(id: number): Promise<void>;
  release(id: number): Promise<boolean>;
  loadFixture<T>(fixture: FixtureDef<T>): Promise<T>;
}

export interface TestFixtures {
  readonly network: NetworkLike;
  readonly client: ClientLike;
  readonly accounts: TestAccounts;
  readonly time: TimeControl;
  readonly snapshot: SnapshotControl;
}

interface CachedFixture {
  readonly afterId: number;
  readonly value: unknown;
}

export interface WorkerSession {
  readonly workerId: string;
  readonly lease: Lease;
  readonly network: NetworkLike;
  readonly accounts: TestAccounts;
  readonly runtime: TestRuntime;
  readonly fetchFn: FetchLike;
  clockOffsetMs: number;
  readonly snapshotOffsets: Map<number, number>;
  readonly fixtures: Map<string, CachedFixture>;
  /** Takes a snapshot on the worker network and records the current clock offset. */
  takeSnapshot(): Promise<number>;
  /** Reverts the worker network to `id` and restores its recorded clock offset. */
  revertSnapshot(id: number): Promise<void>;
  /** Releases snapshot `id` and drops any cached fixture referencing it. */
  releaseSnapshot(id: number): Promise<boolean>;
  /**
   * Makes the lease's fresh accounts again, funded, in place in `accounts`:
   * a test's isolation on a network that cannot be reverted.
   */
  renewAccounts(): Promise<void>;
}

export interface WorkerSessionOptions {
  readonly runtime?: TestRuntime;
  readonly fetch?: FetchLike;
  /** Home namespace key used in `network.bindings` when `lease.namespace` is set (default `"home"`). */
  readonly homeNamespace?: string;
}

function makeAccount(entry: HostAccount, runtime: TestRuntime): TestAccount {
  return {
    name: entry.name,
    account: entry.account,
    publicKey: entry.public,
    secretKey: entry.secret,
    scheme: entry.scheme,
    keysetKey: entry.keysetKey,
    sign<C extends UnsignedCommandLike>(command: C): C {
      return runtime.signWithKey(command, { secretKey: entry.secret, scheme: entry.scheme });
    },
  };
}

/**
 * Leases the isolated worker network from `handle` and constructs the
 * worker-scoped session (network with synced clock, accounts, snapshot state).
 */
export async function createWorkerSession(
  handle: HostHandle,
  workerId: string,
  options: WorkerSessionOptions = {},
): Promise<WorkerSession> {
  const fetchFn = options.fetch ?? fetch;
  const runtime = await resolveTestRuntime(options.runtime);
  const lease = await leaseWorker(handle, workerId, fetchFn);

  const snapshotOffsets = new Map<number, number>(lease.baseSnapshot === null ? [] : [[lease.baseSnapshot, 0]]);
  const fixtures = new Map<string, CachedFixture>();

  let sessionRef: WorkerSession | undefined;
  const clock = (): number => Date.now() + (sessionRef?.clockOffsetMs ?? 0);

  const bindings: Record<string, string> = { ...(lease.bindings ?? {}) };
  if (lease.namespace !== null) {
    const homeKey = options.homeNamespace ?? lease.homeNamespace ?? (Object.keys(bindings).length === 0 ? "home" : undefined);
    if (homeKey !== undefined) {
      bindings[homeKey] = lease.namespace;
    }
  }

  const net = runtime.network(lease.networkId, {
    url: lease.url,
    bindings,
    clock,
  });

  const acctMap: Record<string, TestAccount> = {};
  for (const entry of lease.accounts) {
    acctMap[entry.name] = makeAccount(entry, runtime);
  }

  // The runtime holds no key: the lease's accounts, the network's operator
  // among them, sign for the funding the toolkit does.
  const held = new Map(lease.accounts.map((a) => [a.public, { secretKey: a.secret, scheme: a.scheme }]));
  const sign = <C extends UnsignedCommandLike>(command: C): C => {
    const signers = new Set((JSON.parse(command.cmd) as { signers: { pubKey: string }[] }).signers.map((s) => s.pubKey));
    let signed = command;
    for (const key of signers) {
      const secret = held.get(key);
      if (secret !== undefined) signed = runtime.signWithKey(signed, secret);
    }
    return signed;
  };
  const accountsToolkit = runtime.accounts(net, { fetch: fetchFn, clock, sign });
  const defaultChain = (): string => String(lease.chains[0] ?? 0);
  const findHeldAccount = (id: string): TestAccount | undefined => {
    const byName = acctMap[id];
    if (byName !== undefined) return byName;
    return Object.values(acctMap).find((a) => a.account === id);
  };
  const accountsObj = Object.assign(acctMap, {
    async create(name: string, opts: CreateAccountOptions = {}): Promise<TestAccount> {
      const pair = runtime.keygen(opts.scheme);
      const account = pair.account;
      const chain = opts.chain ?? defaultChain();
      const amount = opts.fund ?? "100.0";
      const guard = { keys: [pair.keysetKey], pred: "keys-all" };
      const isZero = Number(amount) === 0;
      const res =
        isZero && typeof accountsToolkit.create === "function"
          ? await accountsToolkit.create(account, { chain, guard })
          : await accountsToolkit.fund(account, { chain, amount, guard });
      if (res.result?.status !== "success") {
        const msg = res.result?.status === "failure" ? res.result.error.message : "unknown failure";
        throw new Error(`accounts.create(${name}) failed to fund ${account} on chain ${chain}: ${msg}`);
      }
      held.set(pair.publicKey, { secretKey: pair.secretKey, scheme: pair.scheme });
      return {
        name,
        account,
        publicKey: pair.publicKey,
        secretKey: pair.secretKey,
        scheme: pair.scheme,
        keysetKey: pair.keysetKey,
        sign<C extends UnsignedCommandLike>(command: C): C {
          return runtime.signWithKey(command, { secretKey: pair.secretKey, scheme: pair.scheme });
        },
      };
    },
    async balance(account: string | TestAccount, chain?: string): Promise<string | null> {
      if (typeof accountsToolkit.details !== "function") {
        throw new Error("Test runtime accounts toolkit does not implement details()");
      }
      const accountName = typeof account === "string" ? account : account.account;
      const [row] = await accountsToolkit.details(accountName, [chain ?? defaultChain()]);
      return row?.details?.balance ?? null;
    },
    async fund(account: string | TestAccount, opts: FundAccountOptions = {}): Promise<CommandResultLike> {
      const accountName = typeof account === "string" ? account : account.account;
      const chain = opts.chain ?? defaultChain();
      const amount = opts.amount ?? "100.0";
      const guard =
        opts.guard ??
        (typeof account !== "string" ? { keys: [account.keysetKey], pred: "keys-all" } : undefined);
      return accountsToolkit.fund(accountName, {
        chain,
        amount,
        ...(guard !== undefined ? { guard } : {}),
      });
    },
    async transfer(spec: TestTransferSpec): Promise<CommandResultLike | CrossChainResultLike> {
      if (typeof accountsToolkit.transfer !== "function") {
        throw new Error("Test runtime accounts toolkit does not implement transfer()");
      }
      const fromAcct = typeof spec.from === "string" ? findHeldAccount(spec.from) : spec.from;
      if (fromAcct !== undefined && !held.has(fromAcct.publicKey)) {
        held.set(fromAcct.publicKey, { secretKey: fromAcct.secretKey, scheme: fromAcct.scheme });
      }
      const fromName = typeof spec.from === "string" ? spec.from : spec.from.account;
      const publicKey =
        spec.publicKey ??
        (fromAcct === undefined
          ? undefined
          : fromAcct.scheme.startsWith("SLH-DSA")
            ? fromAcct.keysetKey
            : fromAcct.publicKey);
      if (publicKey === undefined) {
        throw new Error(`accounts.transfer() requires publicKey when transferring from unknown account "${fromName}"`);
      }
      const toName = typeof spec.to === "string" ? spec.to : spec.to.account;
      const toGuard =
        spec.toGuard ??
        (typeof spec.to !== "string" ? { keys: [spec.to.keysetKey], pred: "keys-all" } : undefined);
      return accountsToolkit.transfer({
        from: fromName,
        publicKey,
        to: toName,
        amount: spec.amount,
        chain: spec.chain ?? defaultChain(),
        ...(toGuard !== undefined ? { toGuard } : {}),
        ...(spec.toChain !== undefined ? { toChain: spec.toChain } : {}),
        ...(spec.payer !== undefined ? { payer: spec.payer } : {}),
        ...(spec.onState !== undefined ? { onState: spec.onState } : {}),
      });
    },
  }) as TestAccounts;

  const session: WorkerSession = {
    workerId,
    lease,
    network: net,
    accounts: accountsObj,
    runtime,
    fetchFn,
    clockOffsetMs: 0,
    snapshotOffsets,
    fixtures,
    async takeSnapshot() {
      const id = await takeSnapshot(lease.url, fetchFn);
      snapshotOffsets.set(id, session.clockOffsetMs);
      return id;
    },
    async revertSnapshot(id: number) {
      await revertSnapshot(lease.url, id, fetchFn);
      session.clockOffsetMs = snapshotOffsets.get(id) ?? 0;
    },
    async renewAccounts() {
      for (const name of lease.freshAccounts ?? []) {
        acctMap[name] = await accountsObj.create(name);
      }
    },
    async releaseSnapshot(id: number) {
      const released = await releaseSnapshot(lease.url, id, fetchFn);
      snapshotOffsets.delete(id);
      for (const [name, cached] of fixtures) {
        if (cached.afterId === id) fixtures.delete(name);
      }
      return released;
    },
  };
  sessionRef = session;
  setActiveWorkerSession(session);
  return session;
}

/** The fixtures a test can use only where the leased network allows them. */
export type GatedFixture = "time" | "snapshot";

const NEEDS: Readonly<Record<GatedFixture, readonly (keyof Capabilities)[]>> = {
  time: ["time", "mine"],
  snapshot: ["snapshot"],
};

/**
 * Why a test that uses `fixture` cannot run against the session's network,
 * or `undefined` when it can. The adapters skip such a test with this
 * reason rather than fail it, so one test file runs on every target.
 */
export function unavailableFixture(capabilities: Capabilities, networkId: string, fixture: GatedFixture): string | undefined {
  const missing = NEEDS[fixture].filter((need) => !capabilities[need]);
  if (missing.length === 0) return undefined;
  return `\`${fixture}\` needs ${missing.join(" and ")} control, which the ${networkId} network these tests target does not give (a remote network): the test is skipped`;
}

/** Creates the per-test fixture object over an active worker session. */
export function createTestFixtures(session: WorkerSession): TestFixtures {
  const clock = (): number => Date.now() + session.clockOffsetMs;
  const client = session.runtime.createClient(session.network, {
    fetch: session.fetchFn,
  });

  const time: TimeControl = {
    now: clock,
    async advance(seconds: number): Promise<number> {
      const micros = await advanceTime(session.lease.url, seconds, session.fetchFn);
      const ms = Math.floor(micros / 1000);
      session.clockOffsetMs = ms - Date.now();
      return ms;
    },
    async set(target: number | Date): Promise<number> {
      const targetMs = target instanceof Date ? target.getTime() : target;
      const micros = await setTime(session.lease.url, Math.trunc(targetMs * 1000), session.fetchFn);
      const ms = Math.floor(micros / 1000);
      session.clockOffsetMs = ms - Date.now();
      return ms;
    },
    async mine(rounds = 1): Promise<void> {
      await mineBlocks(session.lease.url, rounds, session.lease.chains, session.fetchFn);
    },
  };

  let fixturesRef: TestFixtures | undefined;
  const snapshot: SnapshotControl = {
    take: () => session.takeSnapshot(),
    revert: (id) => session.revertSnapshot(id),
    release: (id) => session.releaseSnapshot(id),
    async loadFixture<T>(fixture: FixtureDef<T>): Promise<T> {
      const cached = session.fixtures.get(fixture.name);
      if (cached !== undefined) {
        await session.revertSnapshot(cached.afterId);
        return cached.value as T;
      }
      const value = await fixture.fn(fixturesRef as TestFixtures);
      const afterId = await session.takeSnapshot();
      session.fixtures.set(fixture.name, { afterId, value });
      return value;
    },
  };

  fixturesRef = {
    network: session.network,
    client,
    accounts: session.accounts,
    time,
    snapshot,
  };
  return fixturesRef;
}
