import { native } from "#native";

import { SignatureError, Timeout, guarded } from "./errors.js";
import type {
  AccountStep,
  CallStep,
  ClientCall,
  CommandResult,
  LocalOptions,
  NodeClient,
  RequestDescriptor,
  UnsignedCommand,
} from "./native.js";
import type { Clock, Network } from "./network.js";
import { type Command, callSource } from "./transaction.js";

/** A result, its data typed by the generated call that made the command. */
export type Result<R = unknown> = Omit<CommandResult, "result"> & {
  readonly result:
    | { readonly status: "success"; readonly data: R }
    | Extract<CommandResult["result"], { readonly status: "failure" }>;
};

export interface CallOptions {
  readonly signal?: AbortSignal;
}

export interface PollOptions extends CallOptions {
  /** Give up with `Timeout` once a wait would end past this time (ms since the epoch). */
  readonly deadline?: number;
  /** Called after each round with the request keys still without a result. */
  readonly onPoll?: (pending: readonly string[]) => void;
}

export interface Client {
  /** Runs a command without keeping anything; with `preflight`, as the chain would, gas included. */
  local<R>(command: Command<R>, options?: LocalOptions & CallOptions): Promise<Result<R>>;
  /** Sends signed commands, on any chains; one descriptor per command. */
  send(commands: UnsignedCommand | readonly UnsignedCommand[], options?: CallOptions): Promise<readonly RequestDescriptor[]>;
  /** The results the node has now, by request key. */
  status(descriptors: readonly RequestDescriptor[], options?: CallOptions): Promise<Readonly<Record<string, Result>>>;
  /** Polls until every command has a result, waiting by the network's schedule. */
  poll(descriptors: readonly RequestDescriptor[], options?: PollOptions): Promise<Readonly<Record<string, Result>>>;
  /** Waits on one long request for one command's result. */
  listen(descriptor: RequestDescriptor, options?: CallOptions): Promise<Result>;
  /** The SPV proof of a cross-chain step, for its continuation on `targetChain`. */
  spv(descriptor: RequestDescriptor, targetChain: string, options?: CallOptions): Promise<string>;
  /** The node's current cut. */
  cut(options?: CallOptions & { readonly maxHeight?: number }): Promise<unknown>;
  /** Releases cached native/WASM node client handles held by this client. */
  close?(): void;
}

/** How a request goes out; `fetch` unless a test or a host gives another. */
export type Fetch = (url: string, init: RequestInit) => Promise<Response>;

function sleep(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) return reject(signal.reason);
    const timer = setTimeout(resolve, ms);
    signal?.addEventListener(
      "abort",
      () => {
        clearTimeout(timer);
        reject(signal.reason);
      },
      { once: true },
    );
  });
}

/** What a driven state machine does: a call, or an account flow that also asks for signatures. */
interface Machine {
  next(nowMs: number): CallStep | AccountStep;
  answer(nowMs: number, unixS: number, status: number, headers: Readonly<Record<string, string>>, body: string): void;
  fail(message: string): void;
  signed?(command: UnsignedCommand): void;
  free?(): void;
}

/** Gives a command its missing signatures, from keys the host holds. */
export type Signer = (command: UnsignedCommand) => UnsignedCommand | Promise<UnsignedCommand>;

/**
 * Drives a call or flow to its end: the decisions are the machine's, this
 * only waits, fetches and asks `sign`.
 */
export async function drive(
  machine: Machine,
  send: Fetch,
  signal?: AbortSignal,
  sign?: Signer,
  clock: Clock = Date.now,
): Promise<unknown> {
  try {
    for (;;) {
      const step = guarded(() => machine.next(clock()));
      if (step.kind === "done") return step.value;
      if (step.kind === "wait") {
        await sleep(step.ms, signal);
        continue;
      }
      if (step.kind === "sign") {
        if (sign === undefined) throw new SignatureError("this needs a signer for its command");
        const signed = await sign(step.command);
        guarded(() => machine.signed?.(signed));
        continue;
      }
      let response: Response;
      let body: string;
      try {
        response = await send(step.url, {
          method: step.method,
          headers: step.headers,
          body: step.body,
          ...(signal && { signal }),
        });
        body = await response.text();
      } catch (e) {
        if (signal?.aborted) throw e;
        guarded(() => machine.fail(String(e)));
        continue;
      }
      const headers: Record<string, string> = {};
      response.headers.forEach((value, name) => {
        headers[name] = value;
      });
      const now = clock();
      guarded(() => machine.answer(now, Math.floor(now / 1000), response.status, headers, body));
    }
  } finally {
    machine.free?.();
  }
}

function typed<R>(command: object, result: CommandResult): Result<R> {
  const source = callSource(command);
  if (source === undefined || result.result.status !== "success") return result as Result<R>;
  const data = guarded(() =>
    native.retype(result.result.status === "success" ? result.result.data : null, source.descriptor, {
      kind: source.kind,
      member: source.member,
    }),
  );
  return { ...result, result: { status: "success", data } } as Result<R>;
}

function chainOf(command: UnsignedCommand): string {
  return guarded(() => native.decodePayload(command.cmd)).chainId;
}

/**
 * A client of `network`'s nodes, or of the node a function picks for each
 * chain. Calls to one node share its pacing.
 */
export function createClient(
  network: Network | ((chainId: string, networkId: string) => string),
  options: { readonly networkId?: string; readonly fetch?: Fetch; readonly clock?: Clock } = {},
): Client {
  const send: Fetch = options.fetch ?? ((url, init) => fetch(url, init));
  // HTTP pacing and retry waits track wall time (`Date.now`) by default, not
  // `network.clock` (a time-travelled blockchain clock may jump backward).
  // An explicit `options.clock` is honoured for deterministic pacing tests.
  const clock: Clock = options.clock ?? Date.now;
  const networkId = typeof network === "function" ? options.networkId : network.id;
  if (networkId === undefined) throw new TypeError("a host function needs options.networkId");
  const local = typeof network !== "function" && network.local;
  const nodes = new Map<string, NodeClient>();
  const node = (chain: string): NodeClient => {
    const url = typeof network === "function" ? network(chain, networkId) : network.url;
    let n = nodes.get(url);
    if (n === undefined) {
      n = guarded(() => new native.NodeClient(url, networkId));
      nodes.set(url, n);
    }
    return n;
  };
  const run = (chain: string, make: (n: NodeClient) => ClientCall, signal?: AbortSignal) =>
    drive(guarded(() => make(node(chain))), send, signal, undefined, clock);

  const status: Client["status"] = async (descriptors, opts = {}) => {
    const byChain = new Map<string, string[]>();
    for (const d of descriptors) {
      const chain = d.chainId ?? "0";
      let list = byChain.get(chain);
      if (list === undefined) {
        list = [];
        byChain.set(chain, list);
      }
      list.push(d.requestKey);
    }
    const found: Record<string, Result> = {};
    const batches = await Promise.all(
      [...byChain.entries()].map(([chain, keys]) => run(chain, (n) => n.poll(chain, keys), opts.signal)),
    );
    for (const batch of batches) {
      Object.assign(found, batch);
    }
    return found;
  };

  const close = (): void => {
    for (const n of nodes.values()) {
      (n as { free?: () => void }).free?.();
    }
    nodes.clear();
  };

  return {
    async local(command, opts = {}) {
      const chain = chainOf(command);
      const { signal, ...flags } = opts;
      const result = (await run(chain, (n) => n.local(chain, command, flags), signal)) as CommandResult;
      return typed(command, result);
    },
    async send(commands, opts = {}) {
      const list = Array.isArray(commands) ? commands : [commands as UnsignedCommand];
      const byChain = new Map<string, { indices: number[]; cmds: UnsignedCommand[] }>();
      for (let i = 0; i < list.length; i++) {
        const c = list[i]!;
        const chain = chainOf(c);
        let group = byChain.get(chain);
        if (group === undefined) {
          group = { indices: [], cmds: [] };
          byChain.set(chain, group);
        }
        group.indices.push(i);
        group.cmds.push(c);
      }
      const sent = new Array<RequestDescriptor>(list.length);
      await Promise.all(
        [...byChain.entries()].map(async ([chain, group]) => {
          const descs = (await run(chain, (n) => n.send(chain, group.cmds), opts.signal)) as RequestDescriptor[];
          for (let j = 0; j < group.indices.length; j++) {
            sent[group.indices[j]!] = descs[j]!;
          }
        }),
      );
      return sent;
    },
    status,
    async poll(descriptors, opts = {}) {
      const found: Record<string, Result> = {};
      for (let attempt = 0; ; attempt++) {
        const wait = guarded(() => native.pollWait(attempt, clock(), opts.deadline ?? null, local));
        if (wait === null) throw new Timeout("no result before the deadline");
        if (wait > 0) await sleep(wait, opts.signal);
        const pending = descriptors.filter((d) => !(d.requestKey in found));
        Object.assign(found, await status(pending, opts));
        const still = descriptors.filter((d) => !(d.requestKey in found)).map((d) => d.requestKey);
        opts.onPoll?.(still);
        if (still.length === 0) return found;
      }
    },
    async listen(descriptor, opts = {}) {
      const chain = descriptor.chainId ?? "0";
      return (await run(chain, (n) => n.listen(chain, descriptor.requestKey), opts.signal)) as Result;
    },
    async spv(descriptor, targetChain, opts = {}) {
      const chain = descriptor.chainId ?? "0";
      return (await run(chain, (n) => n.spv(chain, descriptor.requestKey, targetChain), opts.signal)) as string;
    },
    async cut(opts = {}) {
      return run("0", (n) => n.cut(opts.maxHeight ?? null), opts.signal);
    },
    close,
  };
}

