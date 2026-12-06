import { native } from "#native";

import { guarded } from "./errors.js";
import type {
  CapabilitySpec,
  ContSpec,
  GeneratedCall,
  MetaSpec,
  PactValue,
  SignerSpec,
  TransactionSpec,
  UnsignedCommand,
  VerifierSpec,
} from "./native.js";
import type { Network } from "./network.js";

declare const resultBrand: unique symbol;

/** A built command, carrying the type its result has when it came from generated code. */
export type Command<R = unknown> = UnsignedCommand & { readonly [resultBrand]?: R };

/** A generated module's member a command calls, for typing its result. */
export interface CallSource {
  readonly descriptor: string;
  readonly member: string;
  readonly kind: "function" | "pact";
}

const sources = new WeakMap<object, CallSource>();

/** The generated member `command` calls, if it came from generated code. */
export function callSource(command: object): CallSource | undefined {
  return sources.get(command);
}

/** `to`, a signed copy of `from`, keeping the generated member `from` calls. */
export function carrySource<R>(from: Command<R>, to: UnsignedCommand): Command<R> {
  const source = sources.get(from);
  if (source !== undefined) sources.set(to, source);
  return to as Command<R>;
}

/** A capability a signer is scoped to: by name, or from a generated module. */
export interface Capability {
  readonly name: string;
  readonly args: readonly unknown[];
}

declare const managedParam: unique symbol;

/** A managed capability, typed by the parameter whose amount a signature allows. */
export interface ManagedCapability<Param extends string> extends Capability {
  readonly [managedParam]?: Param;
}

/** A capability by its qualified name with untyped arguments: `capability("coin.GAS")`. */
export function capability(name: string, ...args: PactValue[]): Capability {
  return { name, args };
}

type Spec = Omit<TransactionSpec, "networkId" | "meta"> & { readonly meta: Partial<MetaSpec> };

/**
 * A command being described. Every method returns a new transaction;
 * `build` turns it into the command for a network.
 */
export class Transaction<R = unknown> {
  declare readonly result?: R;

  private constructor(
    private readonly spec: Spec,
    private readonly source?: CallSource,
  ) {}

  /** A transaction for hand-written code. */
  static exec(code: string): Transaction {
    return new Transaction({ code, meta: {} });
  }

  /** A transaction continuing a defpact. */
  static cont(cont: ContSpec): Transaction {
    return new Transaction({ cont, meta: {} });
  }

  /** A transaction calling a generated module's function or defpact. */
  static call<R>(call: GeneratedCall): Transaction<R> {
    return new Transaction<R>(
      { call, meta: {} },
      { descriptor: call.descriptor, member: call.member, kind: call.kind ?? "function" },
    );
  }

  private with(change: Partial<Spec>): Transaction<R> {
    return new Transaction<R>({ ...this.spec, ...change }, this.source);
  }

  /** Message data `key`, read with `read-msg`. */
  data(key: string, value: PactValue): Transaction<R> {
    return this.with({ data: { ...this.spec.data, [key]: value } });
  }

  /**
   * A signer, scoped to `caps`; without any, the signature authorises anything in the command. A key given as a
   * keyset holds it, `q` and hex, is an SLH-DSA signer.
   */
  signer(key: string | Omit<SignerSpec, "caps">, caps: readonly (Capability | CapabilitySpec)[] = []): Transaction<R> {
    const signer = typeof key === "string" ? { publicKey: key } : key;
    return this.with({ signers: [...(this.spec.signers ?? []), { ...signer, caps: caps as readonly CapabilitySpec[] }] });
  }

  verifier(verifier: VerifierSpec): Transaction<R> {
    return this.with({ verifiers: [...(this.spec.verifiers ?? []), verifier] });
  }

  /** Chain, sender, gas and TTL; merged with what is set already. */
  meta(meta: Partial<MetaSpec>): Transaction<R> {
    return this.with({ meta: { ...this.spec.meta, ...meta } });
  }

  /** A nonce used verbatim; by default, the creation time and 72 random bits. */
  nonce(nonce: string): Transaction<R> {
    return this.with({ nonce });
  }

  /** The command for `network`, unsigned, at the network's clock (or host time). */
  build(network: Network): Command<R> {
    const { meta, ...rest } = this.spec;
    const spec = { ...rest, networkId: network.id, bindings: network.bindings, meta } as TransactionSpec;
    const now = network.clock ? network.clock() : Date.now();
    const command = guarded(() => native.buildCommand(spec, now)) as Command<R>;
    if (this.source !== undefined) sources.set(command, this.source);
    return command;
  }
}

/** A transaction for hand-written code. */
export function exec(code: string): Transaction {
  return Transaction.exec(code);
}

/** A transaction continuing a defpact. */
export function cont(spec: ContSpec): Transaction {
  return Transaction.cont(spec);
}
