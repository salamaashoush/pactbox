import { native } from "#native";

import { guarded } from "./errors.js";
import type { BoundModRef as NativeBoundModRef, ModRef as NativeModRef } from "./native.js";
import type { Network } from "./network.js";

export type {
  CapabilityGuard,
  DefPactGuard,
  Guard,
  KeySet,
  KeySetRef,
  ModuleGuard,
  ModuleName,
  PactValue,
  UserGuard,
} from "./native.js";

declare const decimalBrand: unique symbol;
declare const timeBrand: unique symbol;
declare const implemented: unique symbol;

/** Pact's decimal text, `"1.5"` or `"100.0"`, as `decimal(x)` makes it. */
export type PactDecimal = string & { readonly [decimalBrand]: true };

/** Pact's time text, with microseconds when present, as `time(x)` makes it. */
export type PactTime = string & { readonly [timeBrand]: true };

/**
 * A concrete module reference implementing at least the interfaces `I`: one
 * that implements more is accepted where fewer are asked for.
 */
export interface ModRef<I extends string = string> extends NativeModRef {
  readonly [implemented]?: { readonly [K in I]: true };
}

/**
 * A module reference in a bound namespace, resolved against a network's
 * bindings when a command is built or by `resolveRef`.
 */
export interface BoundModRef<I extends string = string> extends NativeBoundModRef {
  readonly [implemented]?: { readonly [K in I]: true };
}

/** Resolves a concrete or bound module reference against `net`'s namespace bindings. */
export function resolveRef<I extends string>(ref: ModRef<I> | BoundModRef<I>, net: Network): ModRef<I> {
  return guarded(() => native.resolveRef(ref, net.bindings)) as ModRef<I>;
}

/**
 * A decimal from its text or a whole bigint. The text is checked when the
 * command is built, where an error names the argument.
 */
export function decimal(value: string | bigint): PactDecimal {
  return String(value) as PactDecimal;
}

/** A time from a `Date` (to the millisecond) or Pact's own text. */
export function time(value: Date | string): PactTime {
  if (typeof value === "string") return value as PactTime;
  const iso = value.toISOString();
  return (iso.endsWith(".000Z") ? `${iso.slice(0, -5)}Z` : `${iso.slice(0, -1)}000Z`) as PactTime;
}
