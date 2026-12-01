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
 * The network `id`. A network Chainweb runs publicly (`mainnet01`,
 * `testnet06`) has a default host; any other needs its `url`.
 */
export function network(id: string, options: NetworkOptions = {}): Network {
  const url = options.url ?? guarded(() => native.serviceUrl(id));
  if (url === null) throw new ValueError(`network ${id} has no public host; give its url`);
  return {
    id,
    url,
    bindings: options.bindings ?? {},
    local: options.local ?? id === "development",
    ...(options.clock !== undefined && { clock: options.clock }),
  };
}
