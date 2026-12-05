import { native } from "#native";

import { ValueError, guarded } from "./errors.js";

/** Returns the current time in milliseconds since the POSIX epoch. */
export type Clock = () => number;

/** A network a command is built for and a client talks to. */
export interface Network {
  readonly id: string;
  /** The node's root, without `/chainweb/0.0/...`. */
  readonly url: string;
  /** Home namespaces bound to this network's namespaces, as `pact.toml` binds them. */
  readonly bindings: Readonly<Record<string, string>>;
  /** A local network, which seals a block as soon as a command arrives and is polled quickly. */
  readonly local: boolean;
  /** Optional clock override (ms since the POSIX epoch) for time-travelling test networks. */
  readonly clock?: Clock;
}

export interface NetworkOptions {
  readonly url?: string;
  readonly bindings?: Readonly<Record<string, string>>;
  readonly local?: boolean;
  readonly clock?: Clock;
}

/**
 * The default host of a network Chainweb runs publicly (`mainnet01`,
 * `testnet06`), the node's root; `null` for any other.
 */
export function serviceUrl(id: string): string | null {
  return guarded(() => native.serviceUrl(id));
}

/**
 * The network `id`. A network Chainweb runs publicly (`mainnet01`,
 * `testnet06`) has a default host; any other needs its `url`.
 */
export function network(id: string, options: NetworkOptions = {}): Network {
  const url = options.url ?? serviceUrl(id);
  if (url === null) throw new ValueError(`network ${id} has no public host; give its url`);
  return {
    id,
    url,
    bindings: options.bindings ?? {},
    local: options.local ?? id === "development",
    ...(options.clock !== undefined && { clock: options.clock }),
  };
}

/** Payload emitted by `pact dev` on `GET /dev/events` after each deploy. */
export interface DeployedEvent {
  readonly revision: number;
  readonly modules: readonly string[];
}

interface EventSourceLike {
  addEventListener(type: string, listener: (event: { readonly data: string }) => void): void;
  close(): void;
}

/**
 * Subscribes to `pact dev`'s `deployed` SSE stream so an app can refetch
 * on-chain state after a contract edit. No-op in production builds (non-local
 * networks) or environments without `EventSource`.
 */
export function onDeployed(net: Pick<Network, "url" | "local">, callback: (event: DeployedEvent) => void): () => void {
  if (!net.local) return () => {};
  const Ctor = (globalThis as { EventSource?: new (url: string) => EventSourceLike }).EventSource;
  if (Ctor === undefined) return () => {};
  const base = net.url.replace(/\/+$/, "");
  const source = new Ctor(`${base}/dev/events`);
  source.addEventListener("deployed", (ev) => {
    let parsed: DeployedEvent;
    try {
      parsed = JSON.parse(ev.data) as DeployedEvent;
    } catch {
      // ignore malformed keepalive payloads
      return;
    }
    callback(parsed);
  });
  return () => {
    source.close();
  };
}
