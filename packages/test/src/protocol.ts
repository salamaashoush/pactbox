/** Wire protocol between test workers and `pactbox-server::Host` + `/dev/*` routes. */

/** A scheme a key signs with: Ed25519, Ed448, or SLH-DSA (post-quantum) at one of its parameter sets. */
export type SigningScheme = "ED25519" | "ED448" | "SLH-DSA-SHA2-128s" | "SLH-DSA-SHA2-192s" | "SLH-DSA-SHA2-256s";

export interface HostAccount {
  readonly name: string;
  readonly account: string;
  /** The public key in hex, as a command's signer names it. */
  readonly public: string;
  readonly secret: string;
  readonly scheme: SigningScheme;
  /** The key as a keyset holds it: hex for Ed25519, `q` and hex for SLH-DSA. */
  readonly keysetKey: string;
}

/**
 * What a leased network lets a test do besides sending commands: a local
 * network or a devnet does all of it, a remote network none.
 */
export interface Capabilities {
  readonly snapshot: boolean;
  readonly time: boolean;
  readonly mine: boolean;
}

export interface HostHandle {
  readonly control: string;
  readonly networkId: string;
  readonly chains: readonly number[];
  readonly homeNamespace?: string | null;
  readonly namespace: string | null;
  readonly bindings?: Readonly<Record<string, string>>;
  readonly accounts: readonly HostAccount[];
  readonly capabilities: Capabilities;
}

export interface Lease {
  readonly url: string;
  readonly networkId: string;
  readonly chains: readonly number[];
  readonly homeNamespace?: string | null;
  readonly namespace: string | null;
  readonly bindings?: Readonly<Record<string, string>>;
  readonly accounts: readonly HostAccount[];
  readonly capabilities: Capabilities;
  /**
   * Accounts a test makes afresh, by name, where the network cannot be
   * reverted between tests: each test then starts with accounts no earlier
   * test touched.
   */
  readonly freshAccounts?: readonly string[];
  /** The snapshot the network starts from; `null` where it takes none. */
  readonly baseSnapshot: number | null;
  readonly generation: number;
}

export type FetchLike = (url: string, init?: RequestInit) => Promise<Response>;

async function postJson<T>(url: string, body: unknown, fetchFn: FetchLike = fetch): Promise<T> {
  const response = await fetchFn(url, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  const text = await response.text();
  if (!response.ok) {
    let detail = text;
    try {
      const parsed = JSON.parse(text) as { error?: string };
      if (typeof parsed.error === "string") detail = parsed.error;
    } catch {
      // keep raw text
    }
    throw new Error(`POST ${url} failed (${response.status}): ${detail}`);
  }
  return (text.length === 0 ? {} : JSON.parse(text)) as T;
}

/** Leases (or reverts to base) the isolated network belonging to `workerId`. */
export function leaseWorker(handle: HostHandle, workerId: string, fetchFn: FetchLike = fetch): Promise<Lease> {
  return postJson<Lease>(`${handle.control}/lease`, { worker: workerId }, fetchFn);
}

/** Takes a non-consuming snapshot on a worker's network. */
export async function takeSnapshot(networkUrl: string, fetchFn: FetchLike = fetch): Promise<number> {
  const reply = await postJson<{ readonly id: number }>(`${networkUrl}/dev/snapshot`, {}, fetchFn);
  return reply.id;
}

/** Reverts (or fast-forwards along a kept branch) to snapshot `id`. */
export async function revertSnapshot(networkUrl: string, id: number, fetchFn: FetchLike = fetch): Promise<void> {
  await postJson<Record<string, never>>(`${networkUrl}/dev/revert`, { id }, fetchFn);
}

/** Releases snapshot `id` and any detached branches rooted at it. */
export async function releaseSnapshot(networkUrl: string, id: number, fetchFn: FetchLike = fetch): Promise<boolean> {
  const reply = await postJson<{ readonly released: boolean }>(`${networkUrl}/dev/release`, { id }, fetchFn);
  return reply.released;
}

/** Advances the worker network's clock by `seconds` and seals a round; returns new time in microseconds. */
export async function advanceTime(networkUrl: string, seconds: number, fetchFn: FetchLike = fetch): Promise<number> {
  if (!Number.isFinite(seconds) || seconds < 0) {
    throw new RangeError(`advanceTime expects a finite non-negative number of seconds, got ${String(seconds)}`);
  }
  const reply = await postJson<{ readonly time: number }>(
    `${networkUrl}/dev/time`,
    { advance: Math.trunc(seconds) },
    fetchFn,
  );
  return reply.time;
}

/** Sets the worker network's clock to `timeMicros` and seals a round; returns new time in microseconds. */
export async function setTime(networkUrl: string, timeMicros: number, fetchFn: FetchLike = fetch): Promise<number> {
  if (!Number.isFinite(timeMicros) || timeMicros < 0) {
    throw new RangeError(`setTime expects a finite non-negative microsecond timestamp, got ${String(timeMicros)}`);
  }
  const reply = await postJson<{ readonly time: number }>(
    `${networkUrl}/dev/time`,
    { set: Math.trunc(timeMicros) },
    fetchFn,
  );
  return reply.time;
}

/**
 * Seals `rounds` blocks on each of `chains` via `/make-blocks`, which asks
 * for blocks chain by chain: a network of the toolchain's seals every chain
 * together, a Chainweb node's on-demand miner only the chains named.
 */
export async function mineBlocks(
  networkUrl: string,
  rounds: number,
  chains: readonly (number | string)[],
  fetchFn: FetchLike = fetch,
): Promise<void> {
  if (!Number.isFinite(rounds) || Math.trunc(rounds) < 1) {
    throw new RangeError(`mineBlocks expects a positive integer number of rounds, got ${String(rounds)}`);
  }
  if (chains.length === 0) {
    throw new RangeError("mineBlocks needs at least one chain");
  }
  const count = Math.trunc(rounds);
  const response = await fetchFn(`${networkUrl}/make-blocks`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(Object.fromEntries(chains.map((chain) => [String(chain), count]))),
  });
  if (!response.ok) {
    throw new Error(`POST ${networkUrl}/make-blocks failed (${response.status}): ${await response.text()}`);
  }
}
