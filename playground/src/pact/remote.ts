/**
 * Real Chainweb network driver for the browser playground (`testnet06`, `mainnet01`,
 * and custom node URLs). All node calls, rate-limit pacing, polling, and account flows
 * come from `@pact-toolbox/wasm`'s `createClient` and `accounts`, while Pact analysis,
 * call encoding, signature verification, and sans-I/O deploy planning run in the
 * session worker (`kda-pact-toolchain-wasm`), with deploy journals persisted in IndexedDB.
 */

import type { Wallet } from "@pact-toolbox/wallet";
import {
  type Client,
  type Network,
  type PactValue,
  type Result,
  type Signer,
  Timeout,
  accounts,
  createClient,
  decimal,
  exec,
  network,
  signWithKey,
} from "@pact-toolbox/wasm";

import { appendJournal, clearJournal, journalKey, loadJournal } from "./journal.ts";
import type {
  CallAnswer,
  CallRequest,
  ChainResult,
  DeployReport,
  ModuleList,
  ModuleSource,
  RemoteDeployAnswer,
  RemoteDeployNeed,
  StepProgress,
  Surface,
} from "./protocol.ts";
import type { Session } from "./session.ts";
import { signWith } from "./signing.ts";
import type { TransactionData } from "./transactions.ts";

export interface RemoteTarget {
  readonly id: string;
  readonly url?: string;
  readonly chains: readonly number[];
}

export interface IndexerInfo {
  readonly graphqlUrl: string;
  readonly explorerUrl: string;
  readonly blockHeight?: number;
  readonly transactionCount?: number;
}

export function explorerUrlFor(target: {
  readonly kind: string;
  readonly url?: string;
  readonly indexer?: IndexerInfo;
}): string | undefined {
  if (target.indexer?.explorerUrl) return target.indexer.explorerUrl;
  if (target.kind === "custom" && target.url) {
    return `${target.url.trim().replace(/\/+$/, "")}/explorer`;
  }
  if (target.kind === "mainnet") return "https://explorer.chainweb.com/mainnet";
  if (target.kind === "testnet") return "https://explorer.chainweb.com/testnet";
  return undefined;
}

export function explorerTxUrl(baseUrl: string | undefined, requestKey: string): string | undefined {
  if (!baseUrl || !requestKey) return undefined;
  return `${baseUrl.replace(/\/+$/, "")}/txdetail/${encodeURIComponent(requestKey)}`;
}

export interface DiscoveredNode {
  readonly id: string;
  readonly url: string;
  readonly chains: readonly number[];
  readonly indexer?: IndexerInfo;
}

/** Probes `<url>/graphql` and `<url>/stats` to detect a running Chainweb indexer. */
export async function probeIndexer(rawUrl: string): Promise<IndexerInfo | undefined> {
  const url = rawUrl.trim().replace(/\/+$/, "");
  const graphqlUrl = `${url}/graphql`;
  try {
    const gqlRes = await fetch(graphqlUrl, {
      method: "POST",
      headers: { "content-type": "application/json", accept: "application/json" },
      body: JSON.stringify({ query: "{ lastBlockHeight }" }),
    });
    if (!gqlRes.ok) return undefined;
    const gql = (await gqlRes.json()) as { data?: { lastBlockHeight?: unknown } };
    const height =
      typeof gql.data?.lastBlockHeight === "number" ? gql.data.lastBlockHeight : undefined;
    let transactionCount: number | undefined;
    try {
      const statsRes = await fetch(`${url}/stats`, { headers: { accept: "application/json" } });
      if (statsRes.ok) {
        const stats = (await statsRes.json()) as { transactionCount?: unknown };
        if (typeof stats.transactionCount === "number") transactionCount = stats.transactionCount;
      }
    } catch {
      // REST stats endpoint is optional.
    }
    return {
      graphqlUrl,
      explorerUrl: `${url}/explorer`,
      ...(height !== undefined ? { blockHeight: height } : {}),
      ...(transactionCount !== undefined ? { transactionCount } : {}),
    };
  } catch {
    return undefined;
  }
}

interface IndexedTxNode {
  hash?: string;
  cmd?: {
    meta?: { chainId?: number | string; sender?: string; creationTime?: string };
    payload?: { code?: string; data?: string };
  };
  result?: {
    goodResult?: string | null;
    badResult?: string | null;
    gas?: number | string;
    block?: { height?: number; creationTime?: string };
    events?: { edges?: { node?: { qualifiedName?: string; parameters?: string } }[] };
  };
}

function unquoteJsonString(raw: string | null | undefined): string {
  if (!raw) return "";
  try {
    const parsed = JSON.parse(raw) as unknown;
    return typeof parsed === "string" ? parsed : raw;
  } catch {
    return raw;
  }
}

/** Fetches recent transactions from a Chainweb GraphQL indexer (`<url>/graphql`). */
export async function fetchIndexedTransactions(
  graphqlUrl: string,
  limit = 50,
): Promise<TransactionData[]> {
  const query = `{
    transactions(first: ${String(limit)}) {
      edges {
        node {
          hash
          cmd {
            meta { chainId sender creationTime }
            payload { ... on ExecutionPayload { code data } }
          }
          result {
            ... on TransactionResult {
              goodResult
              badResult
              gas
              block { height creationTime }
              events { edges { node { qualifiedName parameters } } }
            }
          }
        }
      }
    }
  }`;
  const res = await fetch(graphqlUrl, {
    method: "POST",
    headers: { "content-type": "application/json", accept: "application/json" },
    body: JSON.stringify({ query }),
  });
  if (!res.ok) return [];
  const body = (await res.json()) as {
    data?: { transactions?: { edges?: { node?: IndexedTxNode }[] } };
  };
  const edges = body.data?.transactions?.edges ?? [];
  const out: TransactionData[] = [];
  for (const edge of edges) {
    const node = edge.node;
    if (!node?.hash) continue;
    const chain = Number(node.cmd?.meta?.chainId ?? 0);
    const code = unquoteJsonString(node.cmd?.payload?.code) || "(indexed transaction)";
    let data: Record<string, unknown> | null = null;
    if (node.cmd?.payload?.data) {
      try {
        const parsed = JSON.parse(node.cmd.payload.data) as unknown;
        if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
          data = parsed as Record<string, unknown>;
        }
      } catch {
        // Ignore unparseable data.
      }
    }
    const ok = node.result?.badResult == null;
    const rawGas = node.result?.gas;
    const gas =
      typeof rawGas === "number"
        ? rawGas
        : typeof rawGas === "string" && rawGas.length > 0 && Number.isFinite(Number(rawGas))
          ? Number(rawGas)
          : null;
    const blockHeight =
      typeof node.result?.block?.height === "number" ? node.result.block.height : null;
    const timeStr = node.result?.block?.creationTime ?? node.cmd?.meta?.creationTime;
    const parsedTime = timeStr ? Date.parse(timeStr) : Number.NaN;
    const time = Number.isFinite(parsedTime) ? parsedTime : Date.now();
    const events = (node.result?.events?.edges ?? [])
      .map((e) => e.node)
      .filter((n): n is { qualifiedName?: string; parameters?: string } => n !== undefined)
      .map((ev) => {
        let params: string[] = [];
        if (ev.parameters) {
          try {
            const arr = JSON.parse(ev.parameters) as unknown;
            if (Array.isArray(arr)) {
              params = arr.map((p) => (typeof p === "string" ? p : JSON.stringify(p)));
            }
          } catch {
            params = [ev.parameters];
          }
        }
        return { name: ev.qualifiedName ?? "event", params };
      });
    out.push({
      id: `idx:${node.hash}`,
      time,
      chain: Number.isFinite(chain) ? chain : 0,
      kind: "send",
      request: null,
      code,
      sent: null,
      data,
      requestKey: node.hash,
      ok,
      gas,
      blockHeight,
      value: ok ? (node.result?.goodResult ? unquoteJsonString(node.result.goodResult) : null) : null,
      inspected: null,
      error: ok ? null : unquoteJsonString(node.result?.badResult),
      events,
    });
  }
  // Oldest first, as the run log keeps its entries.
  return out.reverse();
}

/** Discovers a custom Chainweb node's network ID, chain list, and optional indexer. */
export async function discoverNode(rawUrl: string): Promise<DiscoveredNode> {
  const url = rawUrl.trim().replace(/\/+$/, "");
  const [res, indexer] = await Promise.all([
    fetch(`${url}/info`, { headers: { accept: "application/json" } }),
    probeIndexer(url),
  ]);
  if (!res.ok) {
    throw new Error(`GET ${url}/info failed with HTTP ${String(res.status)}`);
  }
  const info = (await res.json()) as {
    nodeApiVersion?: string;
    nodeVersion?: string;
    nodeChains?: string[];
  };
  const id = info.nodeVersion ?? "development";
  const chains = (info.nodeChains ?? ["0"])
    .map((c) => Number.parseInt(c, 10))
    .filter((n) => Number.isFinite(n))
    .sort((a, b) => a - b);
  return {
    id,
    url,
    chains: chains.length > 0 ? chains : [0],
    ...(indexer !== undefined ? { indexer } : {}),
  };
}

/** Resolves a `RemoteTarget` into a `@pact-toolbox/wasm` `Network`. */
export function toRuntimeNetwork(target: RemoteTarget): Network {
  return network(target.id, target.url !== undefined ? { url: target.url } : {});
}

/** Fetches the genesis header hash of a chain for journal keying (falls back to empty string). */
async function fetchGenesisHash(net: Network, chain: number): Promise<string> {
  try {
    const base = net.url.replace(/\/+$/, "");
    const res = await fetch(
      `${base}/chainweb/0.0/${net.id}/chain/${String(chain)}/header?minheight=0&maxheight=0`,
      { headers: { accept: "application/json;blockheader-encoding=object" } },
    );
    if (!res.ok) return "";
    const body = (await res.json()) as { items?: { hash?: string }[] };
    return body.items?.[0]?.hash ?? "";
  } catch {
    return "";
  }
}

/** Simple per-session cache of fetched remote module descriptions `(networkId:chain:name)`. */
const describeCache = new Map<string, { name: string; hash: string; code: string }>();

/** One client per node, so every call to it shares the node's pacing. */
const clients = new Map<string, Client>();

function targetKey(target: RemoteTarget): string {
  return `${target.id}@${target.url ?? "public"}`;
}

function cacheKey(target: RemoteTarget, chain: number, name: string): string {
  return `${targetKey(target)}:${String(chain)}:${name}`;
}

function clientFor(target: RemoteTarget): Client {
  const key = targetKey(target);
  let client = clients.get(key);
  if (client === undefined) {
    client = createClient(toRuntimeNetwork(target));
    clients.set(key, client);
  }
  return client;
}

export function clearRemoteCache(): void {
  describeCache.clear();
  for (const client of clients.values()) client.close?.();
  clients.clear();
}

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** Reads an arbitrary Pact expression via `/local`. */
export async function remoteRead(
  target: RemoteTarget,
  chain: number,
  code: string,
  data?: Readonly<Record<string, PactValue>>,
): Promise<ChainResult> {
  try {
    let tx = exec(code);
    if (data !== undefined) {
      for (const [key, value] of Object.entries(data)) {
        tx = tx.data(key, value);
      }
    }
    const cmd = tx
      .meta({ chainId: String(chain), gasLimit: 150_000, gasPrice: "0.00000001", ttl: 600 })
      .build(toRuntimeNetwork(target));
    const res = await clientFor(target).local(cmd, { preflight: false, signatureVerification: false });
    return res as unknown as ChainResult;
  } catch (error) {
    return { error: error instanceof Error ? error.message : String(error) };
  }
}

/** Lists modules on `chain` of a remote Chainweb network. */
export async function remoteModules(target: RemoteTarget, chain: number): Promise<ModuleList> {
  const res = await remoteRead(target, chain, "(list-modules)");
  if (typeof res.error === "string") return { error: res.error };
  const inner = (res as Record<string, unknown>).result as
    | { status?: string; data?: unknown; error?: { message?: string } }
    | undefined;
  if (inner?.status === "success" && Array.isArray(inner.data)) {
    return { modules: inner.data.filter((x): x is string => typeof x === "string") };
  }
  return { error: inner?.error?.message ?? "failed to list remote modules" };
}

/** Fetches `(describe-module name)` on `chain` of a remote network (with caching). */
export async function remoteDescribe(
  target: RemoteTarget,
  chain: number,
  name: string,
): Promise<ModuleSource> {
  const key = cacheKey(target, chain, name);
  const cached = describeCache.get(key);
  if (cached !== undefined) return cached;
  const escaped = JSON.stringify(name);
  const res = await remoteRead(target, chain, `(describe-module ${escaped})`);
  if (typeof res.error === "string") return { error: res.error };
  const inner = (res as Record<string, unknown>).result as
    | { status?: string; data?: { code?: string; hash?: string; name?: string }; error?: { message?: string } }
    | undefined;
  if (inner?.status === "success" && inner.data && typeof inner.data.code === "string") {
    const entry = {
      name: inner.data.name ?? name,
      hash: inner.data.hash ?? "",
      code: inner.data.code,
    };
    describeCache.set(key, entry);
    return entry;
  }
  const msg = inner?.error?.message ?? "";
  if (/cannot resolve|not found|no such/i.test(msg)) return { absent: true };
  return { error: msg || `chain ${String(chain)} has no module ${name}` };
}

/** Extracts `(use ...)` and `(implements ...)` module names from Pact source. */
function referencedModules(code: string): string[] {
  const out = new Set<string>();
  const re = /\(\s*(?:use|implements)\s+([a-zA-Z0-9_%+#$@&*^?!~/-]+(?:\.[a-zA-Z0-9_%+#$@&*^?!~/-]+)?)/g;
  let match: RegExpExecArray | null;
  while ((match = re.exec(code)) !== null) {
    const mod = match[1];
    if (mod !== undefined && mod !== "coin" && mod !== "ns" && mod !== "fungible-v2" && mod !== "fungible-xchain-v1") {
      out.add(mod);
    }
  }
  return [...out];
}

/** Fetches direct dependency module sources (best-effort) so type checking succeeds cleanly. */
async function fetchDeps(
  target: RemoteTarget,
  chain: number,
  code: string,
): Promise<Record<string, string>> {
  const deps: Record<string, string> = {};
  const queue = referencedModules(code);
  const seen = new Set<string>(queue);
  let budget = 16;
  while (queue.length > 0 && budget > 0) {
    const mod = queue.shift();
    if (mod === undefined) break;
    budget -= 1;
    const found = await remoteDescribe(target, chain, mod);
    if ("code" in found) {
      deps[mod] = found.code;
      for (const next of referencedModules(found.code)) {
        if (!seen.has(next)) {
          seen.add(next);
          queue.push(next);
        }
      }
    }
  }
  return deps;
}

/** Fetches and analyzes a remote module's surface (defs, inferred types, schemas, governance). */
export async function remoteSurface(
  session: Session,
  target: RemoteTarget,
  chain: number,
  name: string,
): Promise<Surface> {
  const found = await remoteDescribe(target, chain, name);
  if ("error" in found) return found;
  if ("absent" in found) return { error: `chain ${String(chain)} has no module ${name}` };
  const deps = await fetchDeps(target, chain, found.code);
  return session.call("surfaceFromSource", [found.name, found.hash, found.code, deps]);
}

/** A sent command's result, polled by the network's schedule for up to 90 seconds. */
async function sendAndPoll(target: RemoteTarget, command: Parameters<Client["send"]>[0]): Promise<Result> {
  const client = clientFor(target);
  const [sent] = await client.send(command);
  if (sent === undefined) throw new Error("the node accepted no command");
  try {
    const results = await client.poll([sent], { deadline: Date.now() + 90_000 });
    const result = results[sent.requestKey];
    if (result === undefined) throw new Error(`no result for request key ${sent.requestKey}`);
    return result;
  } catch (error) {
    if (error instanceof Timeout) {
      throw new Error(
        `Timed out waiting for request key ${sent.requestKey} on ${target.id} chain ${sent.chainId ?? "0"}`,
      );
    }
    throw error;
  }
}

/**
 * Executes a module call (`read`, `simulate`, or `send`) against a remote Chainweb network.
 * `send` asks `wallet` to sign the command, verifies the signatures in Rust, sends it and
 * polls until confirmed.
 */
export async function remoteCall(
  session: Session,
  wallet: Wallet,
  target: RemoteTarget,
  request: CallRequest,
): Promise<CallAnswer> {
  const found = await remoteDescribe(target, request.chain, request.module);
  if ("error" in found) return found;
  if ("absent" in found) {
    return { error: `chain ${String(request.chain)} has no module ${request.module}` };
  }
  const deps = await fetchDeps(target, request.chain, found.code);
  const built = await session.call("buildRemoteCall", [
    request,
    found.code,
    target.id,
    Date.now(),
    deps,
  ]);
  if ("error" in built) return built;

  try {
    let result: Result;
    if (request.mode === "send") {
      const answer = await signWith(wallet, [built.command]);
      if (!answer.ok) return { error: answer.error };
      const verified = await session.call("verifySigned", [built.command, answer.commands[0] ?? built.command]);
      if ("error" in verified) return verified;
      result = await sendAndPoll(target, verified);
    } else {
      result = await clientFor(target).local(built.command, {
        preflight: request.mode === "simulate",
        signatureVerification: false,
      });
    }
    const shown = await session.call("shownResult", [result.json]);
    if (!("events" in shown)) return shown;
    return { code: built.code, call: built.call, data: built.data, shown };
  } catch (error) {
    return { error: message(error) };
  }
}

export interface FundOutcome {
  readonly reqKey: string | null;
  readonly gas: number | null;
}

/**
 * Signs a command with the keys of `held` that it names. The runtime holds
 * no key, so funding on a development network signs for its operator with
 * the development accounts the toolchain's network publishes.
 */
export function signWithHeld(held: readonly { readonly public: string; readonly secret: string }[]): Signer {
  const secrets = new Map(held.map((a) => [a.public, a.secret]));
  return (command) => {
    let signed = command;
    for (const entry of command.sigs) {
      const secret = secrets.get(entry.pubKey);
      if (secret !== undefined && entry.sig === null) signed = signWithKey(signed, secret);
    }
    return signed;
  };
}

/**
 * Funds any account on a custom `development` devnet or `testnet06` through
 * `@pact-toolbox/wasm`'s Rust `accounts(...)` faucet flow. Creates the account
 * if absent using `keys`/`pred` (or the `k:` account's own key). `sign` signs
 * for a development network's operator; testnet06's faucet needs none.
 */
export async function remoteFund(
  target: RemoteTarget,
  account: string,
  keys: readonly string[],
  chain: number,
  amount: string,
  pred: "keys-all" | "keys-any" | "keys-2" = "keys-all",
  sign?: Signer,
): Promise<FundOutcome> {
  const net = toRuntimeNetwork(target);
  const acc = accounts(net, sign === undefined ? {} : { sign });
  const effectiveKeys =
    keys.length > 0
      ? [...keys]
      : account.startsWith("k:") && account.length === 66
        ? [account.slice(2)]
        : [];
  const res = await acc.fund(account, {
    chain: String(chain),
    amount: decimal(amount),
    ...(effectiveKeys.length > 0 ? { guard: { keys: effectiveKeys, pred } } : {}),
  });
  if (res.result.status !== "success") {
    throw new Error(res.result.error.message);
  }
  return {
    reqKey: typeof res.requestKey === "string" ? res.requestKey : null,
    gas: typeof res.gas === "number" ? res.gas : null,
  };
}

/** Clears the saved IndexedDB remote deploy journal for `target` and `projectName`. */
export async function clearRemoteJournal(target: RemoteTarget, projectName: string): Promise<void> {
  const net = toRuntimeNetwork(target);
  const firstChain = target.chains[0] ?? 0;
  const genesis = await fetchGenesisHash(net, firstChain);
  await clearJournal(journalKey(target.id, genesis, projectName));
}

/** The node's answer to one request a remote deploy needs. */
async function perform(target: RemoteTarget, wallet: Wallet, need: RemoteDeployNeed): Promise<RemoteDeployAnswer> {
  const client = clientFor(target);
  if (need.kind === "sign") return { kind: "sign", ...(await signWith(wallet, need.commands)) };
  try {
    if (need.kind === "local") {
      const result = await client.local(need.command, {
        preflight: need.preflight,
        signatureVerification: false,
      });
      return { kind: "local", ok: true, result: result.json };
    }
    if (need.kind === "send") {
      const sent = await client.send(need.command);
      return { kind: "send", ok: true, keys: sent.map((d) => d.requestKey) };
    }
    if (need.waitMs > 0) await new Promise((r) => setTimeout(r, need.waitMs));
    const chainId = String(need.chain);
    const found = await client.status(need.keys.map((requestKey) => ({ requestKey, chainId, networkId: target.id })));
    return { kind: "poll", ok: true, results: Object.values(found).map((r) => r.json) };
  } catch (error) {
    return { kind: need.kind, ok: false, error: message(error) };
  }
}

/**
 * Runs a full or dry-run remote deploy using the sans-I/O Rust `Engine` in the session worker,
 * persisting every emitted journal record to IndexedDB *before* performing `/send`, and signing
 * batches through `wallet`.
 */
export async function remoteDeploy(
  session: Session,
  wallet: Wallet,
  networkName: string,
  target: RemoteTarget,
  projectName: string,
  dryRun: boolean,
  onProgress: (progress: StepProgress) => void,
): Promise<DeployReport> {
  const net = toRuntimeNetwork(target);
  const firstChain = target.chains[0] ?? 0;
  const genesis = await fetchGenesisHash(net, firstChain);
  const jKey = journalKey(target.id, genesis, projectName);
  const existingJournal = await loadJournal(jKey);

  let halt = await session.call("remoteDeployBegin", [
    {
      network: networkName,
      chains: target.chains,
      journal: existingJournal,
      genesis,
      dryRun,
      nowMs: Date.now(),
    },
  ]);

  for (;;) {
    if ("error" in halt) return halt;
    if (!dryRun && halt.records.length > 0) {
      await appendJournal(jKey, halt.records);
    }
    for (const step of halt.progress) onProgress(step);
    if ("done" in halt) return halt.done;
    halt = await session.call("remoteDeployAnswer", [await perform(target, wallet, halt.need), Date.now()]);
  }
}
