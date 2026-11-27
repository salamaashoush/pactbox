// The part of `@pact-toolbox/client` that generated code is written
// against, as declarations: the client package implements exactly these,
// and the codegen tests type-check generated modules against them.

declare const decimalBrand: unique symbol;
declare const timeBrand: unique symbol;
declare const implemented: unique symbol;

/** Pact's decimal text, `"1.5"` or `"100.0"`, as `decimal(x)` makes it. */
export type PactDecimal = string & { readonly [decimalBrand]: true };

/** Pact's time text with microseconds when present, as `time(x)` makes it. */
export type PactTime = string & { readonly [timeBrand]: true };

export interface KeySet {
  readonly keys: readonly string[];
  readonly pred: string;
}
export interface KeySetRef {
  readonly keysetref: { readonly ns: string | null; readonly ksn: string };
}
export interface UserGuard {
  readonly fun: string;
  readonly args: readonly PactValue[];
}
export interface CapabilityGuard {
  readonly cgName: string;
  readonly cgArgs: readonly PactValue[];
  readonly cgPactId: string | null;
}
export interface ModuleGuard {
  readonly moduleName: { readonly namespace: string | null; readonly name: string };
  readonly name: string;
}
export interface DefPactGuard {
  readonly pactId: string;
  readonly name: string;
}
export type Guard = KeySet | KeySetRef | UserGuard | CapabilityGuard | ModuleGuard | DefPactGuard;

/**
 * A module reference implementing at least the interfaces `I`: one
 * implementing more is accepted where fewer are asked for.
 */
export interface ModRef<I extends string> {
  readonly refName: string;
  readonly refSpec: readonly string[];
  readonly [implemented]: { readonly [K in I]: true };
}

/** A value whose type is not known statically: decimals and times in Pact's JSON forms. */
export type PactValue =
  | string
  | bigint
  | boolean
  | null
  | { readonly decimal: string }
  | { readonly time: string }
  | Guard
  | ModRef<string>
  | readonly PactValue[]
  | { readonly [field: string]: PactValue };

export interface Capability {
  readonly name: string;
  readonly args: readonly PactValue[];
}

/** A managed capability, with the parameter whose amount a signature allows. */
export interface ManagedCapability<Param extends string> extends Capability {
  readonly managed: Param;
}

/** A defpact: how it starts, and whether each step has a rollback. */
export interface Pact<Start extends (...args: never[]) => unknown, Steps extends readonly boolean[]> {
  readonly start: Start;
  readonly steps: Steps;
}

export interface TransactionBuilder<Result> {
  readonly result?: Result;
}

export interface PactEvent<Params extends readonly unknown[]> {
  match(events: readonly unknown[]): readonly Params[];
}

type Callable = (...args: never[]) => unknown;

export interface ModuleSpec {
  readonly implements: string;
  readonly functions: Record<string, Callable>;
  readonly pacts: Record<string, Pact<Callable, readonly boolean[]>>;
  readonly capabilities: Record<string, (...args: never[]) => Capability>;
  readonly events: Record<string, (...args: never[]) => void>;
  readonly constants: Record<string, unknown>;
}

export interface InterfaceSpec extends Omit<ModuleSpec, "implements"> {
  readonly name: string;
}

type Calls<F extends Record<string, Callable>> = {
  readonly [K in keyof F]: (...args: Parameters<F[K]>) => TransactionBuilder<ReturnType<F[K]>>;
};

type Members<S extends Omit<ModuleSpec, "implements">> = Calls<S["functions"]> & {
  readonly pact: {
    readonly [K in keyof S["pacts"]]: (
      ...args: Parameters<S["pacts"][K]["start"]>
    ) => TransactionBuilder<ReturnType<S["pacts"][K]["start"]>>;
  };
  readonly cap: S["capabilities"];
  readonly event: { readonly [K in keyof S["events"]]: PactEvent<Parameters<S["events"][K]>> };
  readonly constants: S["constants"];
};

export type PactModule<S extends ModuleSpec> = Members<S> & { readonly ref: ModRef<S["implements"]> };

export type PactInterface<S extends InterfaceSpec> = {
  at(ref: ModRef<S["name"]>): Members<S>;
};

export declare function defineModule<S extends ModuleSpec>(descriptor: string): PactModule<S>;
export declare function defineInterface<S extends InterfaceSpec>(descriptor: string): PactInterface<S>;
export declare function decimal(value: string | bigint): PactDecimal;
export declare function time(value: Date | string): PactTime;
