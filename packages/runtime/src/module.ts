import { native } from "#native";

import { guarded } from "./errors.js";
import type { PactEvent, PactValue } from "./native.js";
import { type Capability, Transaction, cont } from "./transaction.js";
import type { BoundModRef, ModRef } from "./values.js";

/** A defpact as generated code types it: how it starts, and whether each step has a rollback. */
export interface Pact<Start extends (...args: never[]) => unknown, Steps extends readonly boolean[]> {
  readonly start: Start;
  readonly steps: Steps;
}

/** The events of one capability, each event's parameters typed. */
export interface EventMatcher<Params extends readonly unknown[]> {
  match(events: readonly PactEvent[], bindings?: Readonly<Record<string, string>>): readonly Params[];
}

type Callable = (...args: never[]) => unknown;

/** What generated code declares a module to offer. */
export interface ModuleSpec {
  readonly bound?: true;
  readonly implements: string;
  readonly functions: Record<string, Callable>;
  readonly pacts: Record<string, Pact<Callable, readonly boolean[]>>;
  readonly capabilities: Record<string, (...args: never[]) => Capability>;
  readonly events: Record<string, (...args: never[]) => void>;
  readonly constants: Record<string, unknown>;
}

export interface InterfaceSpec extends Omit<ModuleSpec, "implements" | "bound"> {
  readonly name: string;
}

/** Allows lazy `BoundModRef`s wherever a call or capability argument takes a `ModRef`. */
type RefInput<T> =
  T extends ModRef<infer I> ? ModRef<I> | BoundModRef<I>
  : T extends readonly (infer U)[] ? readonly RefInput<U>[]
  : T extends object ? { readonly [K in keyof T]: RefInput<T[K]> }
  : T;

type RefArgs<A extends readonly unknown[]> = { readonly [K in keyof A]: RefInput<A[K]> };

type Calls<F extends Record<string, Callable>> = {
  readonly [K in keyof F]: (...args: RefArgs<Parameters<F[K]>>) => Transaction<ReturnType<F[K]>>;
};

export interface PactContOptions {
  readonly proof?: string | null;
  readonly data?: Readonly<Record<string, PactValue>>;
}

export interface PactCaller<Start extends Callable> {
  (...args: RefArgs<Parameters<Start>>): Transaction<ReturnType<Start>>;
  /** Continues a running defpact at `step` (`rollback: false`). */
  continue(pactId: string, step: number, options?: PactContOptions): Transaction<unknown>;
  /** Rolls back a running defpact at `step` (`rollback: true`). */
  rollback(pactId: string, step: number, options?: PactContOptions): Transaction<unknown>;
}

export type Members<S extends Omit<ModuleSpec, "implements" | "bound">> = Calls<S["functions"]> & {
  readonly pact: {
    readonly [K in keyof S["pacts"]]: PactCaller<S["pacts"][K]["start"]>;
  };
  readonly cap: {
    readonly [K in keyof S["capabilities"]]: (
      ...args: RefArgs<Parameters<S["capabilities"][K]>>
    ) => ReturnType<S["capabilities"][K]>;
  };
  readonly event: { readonly [K in keyof S["events"]]: EventMatcher<Parameters<S["events"][K]>> };
  readonly constants: S["constants"];
};

export type PactModule<S extends ModuleSpec> = Members<S> & {
  readonly ref: S extends { readonly bound: true } ? BoundModRef<S["implements"]> : ModRef<S["implements"]>;
};

export interface PactInterface<S extends InterfaceSpec> {
  /** The interface's members, called on a module that implements it. */
  at(ref: ModRef<S["name"]> | BoundModRef<S["name"]>): Members<S>;
}

const JS_META_KEYS = new Set([
  "then",
  "catch",
  "finally",
  "toJSON",
  "valueOf",
  "toString",
  "constructor",
  "prototype",
  "__proto__",
  "inspect",
]);

function buildCont(pactId: string, step: number, rollback: boolean, options?: PactContOptions): Transaction<unknown> {
  let tx = cont({
    pactId,
    step,
    rollback,
    ...(typeof options?.proof === "string" ? { proof: options.proof } : {}),
  });
  if (options?.data !== undefined) {
    for (const [key, value] of Object.entries(options.data)) {
      tx = tx.data(key, value);
    }
  }
  return tx;
}

/** Property access on a generated module, turned into calls the client builds in Rust. */
function members(descriptor: string, at?: ModRef | BoundModRef): object {
  const named = (make: (member: string) => unknown) =>
    new Proxy(
      {},
      {
        get: (_, member) =>
          typeof member === "string" && !JS_META_KEYS.has(member) ? make(member) : undefined,
      },
    );
  const own: Record<string, unknown> = {
    pact: named((member) => {
      const start = (...args: unknown[]) =>
        Transaction.call({ descriptor, member, kind: "pact", args, ...(at && { at }) });
      return Object.assign(start, {
        continue: (pactId: string, step: number, options?: PactContOptions) => buildCont(pactId, step, false, options),
        rollback: (pactId: string, step: number, options?: PactContOptions) => buildCont(pactId, step, true, options),
      });
    }),
    cap: named(
      (member) =>
        (...args: unknown[]): Capability =>
          ({ name: member, descriptor, member, args, ...(at && { at }) }) as Capability,
    ),
    event: named((member) => ({
      match: (events: readonly PactEvent[], bindings?: Readonly<Record<string, string>>) => {
        const opts =
          at !== undefined || bindings !== undefined
            ? { ...(at !== undefined && { at }), ...(bindings !== undefined && { bindings }) }
            : undefined;
        return guarded(() => native.matchEvents(events, descriptor, member, opts));
      },
    })),
  };
  let constants: unknown;
  Object.defineProperty(own, "constants", {
    get: () => (constants ??= guarded(() => native.constants(descriptor))),
  });
  return new Proxy(own, {
    get: (target, member) => {
      if (typeof member !== "string" || JS_META_KEYS.has(member)) return undefined;
      if (member in target) return target[member];
      return (...args: unknown[]) =>
        Transaction.call({ descriptor, member, kind: "function", args, ...(at && { at }) });
    },
  });
}

/** A generated module: its type argument types it, its descriptor describes it to Rust. */
export function defineModule<S extends ModuleSpec>(descriptor: string): PactModule<S> {
  const module = members(descriptor) as Record<string, unknown>;
  let ref: unknown;
  return new Proxy(module, {
    get: (target, member) => {
      if (typeof member !== "string" || JS_META_KEYS.has(member)) return undefined;
      return member === "ref" ? (ref ??= guarded(() => native.moduleRef(descriptor))) : target[member];
    },
  }) as unknown as PactModule<S>;
}

/** A generated interface, whose members are called on a module that implements it. */
export function defineInterface<S extends InterfaceSpec>(descriptor: string): PactInterface<S> {
  return { at: (ref) => members(descriptor, ref) as unknown as Members<S> };
}
