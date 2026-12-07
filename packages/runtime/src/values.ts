import { native } from "#native";

import { ValueError, guarded } from "./errors.js";
import type {
  BoundModRef as NativeBoundModRef,
  KeySet,
  KeySetRef,
  ModRef as NativeModRef,
} from "./native.js";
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

/** A decimal from its text or a whole bigint, checked as Pact reads it. */
export function decimal(value: string | bigint): PactDecimal {
  if (typeof value !== "string" && typeof value !== "bigint") {
    throw new ValueError("decimal expects a string or bigint");
  }
  return guarded(() => native.decimal(String(value))) as PactDecimal;
}

/** A time from a `Date` (to the millisecond) or Pact's own ISO-8601 UTC text. */
export function time(value: Date | string): PactTime {
  if (value instanceof Date) {
    if (Number.isNaN(value.getTime())) throw new ValueError("time expects a valid Date or Pact time string");
    return guarded(() => native.time(value.toISOString())) as PactTime;
  }
  if (typeof value !== "string") throw new ValueError("time expects a valid Date or Pact time string");
  return guarded(() => native.time(value)) as PactTime;
}

/** Constructs a Pact keyset guard. */
export function keyset(keys: readonly string[], pred = "keys-all"): KeySet {
  return { keys: [...keys], pred };
}

/** Constructs a Pact keyset reference guard (optionally namespace-qualified). */
export function keysetRef(name: string, ns?: string): KeySetRef {
  return ns !== undefined && ns !== "" ? { keysetref: { ns, ksn: name } } : { keysetref: name };
}

export interface FormatDecimalOptions {
  readonly maxDecimals?: number;
  readonly minDecimals?: number;
  readonly compact?: boolean;
}

interface ParsedDecimal {
  readonly neg: boolean;
  readonly int: string;
  readonly frac: string;
}

function parseDecimalParts(value: string): ParsedDecimal {
  if (typeof value !== "string") throw new ValueError("expected a decimal string");
  const match = /^([+-]?)(\d+)(?:\.(\d+))?$/.exec(value.trim());
  if (!match) throw new ValueError(`invalid decimal: ${value}`);
  const intPart = (match[2] ?? "0").replace(/^0+(?=\d)/, "");
  const fracPart = (match[3] ?? "").replace(/0+$/, "");
  const isZero = intPart === "0" && fracPart === "";
  return { neg: !isZero && match[1] === "-", int: intPart, frac: fracPart };
}

function addCommas(digits: string): string {
  return digits.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
}

function roundDecimalParts(intDigits: string, fracDigits: string, maxDecimals: number): { int: string; frac: string } {
  if (fracDigits.length <= maxDecimals) {
    return { int: intDigits, frac: fracDigits };
  }
  const keep = fracDigits.slice(0, maxDecimals);
  const roundUp = (fracDigits.charCodeAt(maxDecimals) - 48) >= 5;
  if (!roundUp) {
    return { int: intDigits, frac: keep };
  }
  const incremented = (BigInt(intDigits + keep) + 1n).toString();
  if (maxDecimals === 0) {
    return { int: incremented, frac: "" };
  }
  const padded = incremented.padStart(maxDecimals + 1, "0");
  return {
    int: padded.slice(0, padded.length - maxDecimals),
    frac: padded.slice(padded.length - maxDecimals),
  };
}

const COMPACT_TIERS: readonly { readonly shift: number; readonly suffix: string }[] = [
  { shift: 0, suffix: "" },
  { shift: 3, suffix: "K" },
  { shift: 6, suffix: "M" },
  { shift: 9, suffix: "B" },
  { shift: 12, suffix: "T" },
];

/** Pure exact string-based decimal formatting (no floating-point math). */
export function formatDecimal(value: string, options: FormatDecimalOptions = {}): string {
  const parsed = parseDecimalParts(value);
  const compact = options.compact === true;
  const maxDecimals = options.maxDecimals !== undefined ? Math.max(0, Math.floor(options.maxDecimals)) : undefined;
  const rawMin = options.minDecimals !== undefined ? Math.max(0, Math.floor(options.minDecimals)) : 0;

  let intPart = parsed.int;
  let fracPart = parsed.frac;
  let suffix = "";

  if (compact) {
    let tierIndex = 0;
    for (let i = COMPACT_TIERS.length - 1; i > 0; i--) {
      if (intPart.length > COMPACT_TIERS[i]!.shift) {
        tierIndex = i;
        break;
      }
    }
    const effectiveMax = maxDecimals ?? 2;
    const applyTier = (idx: number): { int: string; frac: string; suffix: string } => {
      const tier = COMPACT_TIERS[idx]!;
      const shiftedInt = tier.shift === 0 ? intPart : intPart.slice(0, intPart.length - tier.shift);
      const shiftedFrac = tier.shift === 0 ? fracPart : intPart.slice(intPart.length - tier.shift) + fracPart;
      const rounded = roundDecimalParts(shiftedInt, shiftedFrac, effectiveMax);
      return { int: rounded.int, frac: rounded.frac, suffix: tier.suffix };
    };
    let scaled = applyTier(tierIndex);
    if (scaled.int.length > 3 && tierIndex + 1 < COMPACT_TIERS.length) {
      scaled = applyTier(tierIndex + 1);
    }
    intPart = scaled.int;
    fracPart = scaled.frac;
    suffix = scaled.suffix;
  } else if (maxDecimals !== undefined) {
    const rounded = roundDecimalParts(intPart, fracPart, maxDecimals);
    intPart = rounded.int;
    fracPart = rounded.frac;
  }

  const minDecimals = maxDecimals !== undefined ? Math.min(rawMin, maxDecimals) : rawMin;
  fracPart = fracPart.replace(/0+$/, "");
  if (fracPart.length < minDecimals) {
    fracPart = fracPart.padEnd(minDecimals, "0");
  }

  const isZero = intPart === "0" && /^0*$/.test(fracPart);
  const sign = parsed.neg && !isZero ? "-" : "";
  const formattedInt = addCommas(intPart);
  return `${sign}${formattedInt}${fracPart.length > 0 ? `.${fracPart}` : ""}${suffix}`;
}

/** Pure exact arbitrary-precision decimal comparison (no floating-point math). */
export function compareDecimal(a: string, b: string): -1 | 0 | 1 {
  const pa = parseDecimalParts(a);
  const pb = parseDecimalParts(b);
  if (pa.neg !== pb.neg) return pa.neg ? -1 : 1;
  const scale = Math.max(pa.frac.length, pb.frac.length);
  const ma = BigInt(pa.int + pa.frac.padEnd(scale, "0"));
  const mb = BigInt(pb.int + pb.frac.padEnd(scale, "0"));
  if (ma === mb) return 0;
  const cmp: -1 | 1 = ma < mb ? -1 : 1;
  return pa.neg ? ((-cmp) as -1 | 1) : cmp;
}

/** Parses a Pact ISO-8601 UTC time string into a JavaScript `Date`. */
export function parseTime(value: PactTime): Date {
  if (typeof value !== "string" || value.trim() === "") {
    throw new ValueError("parseTime expects a Pact time string");
  }
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) {
    throw new ValueError(`invalid Pact time: ${value}`);
  }
  return date;
}

/** Returns a `PactTime` offset by `seconds` from `now` (defaults to current wall time). */
export function timeFromNow(seconds: number, now?: Date): PactTime {
  if (typeof seconds !== "number" || !Number.isFinite(seconds)) {
    throw new ValueError("timeFromNow expects a finite number of seconds");
  }
  const base = now ?? new Date();
  if (Number.isNaN(base.getTime())) {
    throw new ValueError("timeFromNow expects a valid base Date");
  }
  return time(new Date(base.getTime() + Math.round(seconds * 1000)));
}

/** Shortens a long Kadena account name while preserving any `k:`/`q:`/`w:` principal prefix. */
export function shortenAccount(account: string, head = 6, tail = 4): string {
  const lead = Math.max(0, Math.floor(head));
  const end = Math.max(0, Math.floor(tail));
  const prefixLen = /^[a-z]:/.test(account) ? 2 : 0;
  const startLen = prefixLen + lead;
  if (account.length <= startLen + end + 3) {
    return account;
  }
  return `${account.slice(0, startLen)}…${end > 0 ? account.slice(-end) : ""}`;
}
