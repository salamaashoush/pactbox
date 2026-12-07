/** Runner-agnostic assertion matchers over Pact command results. */

import { getActiveWorkerSession } from "./context.js";

export interface PactEventLike {
  readonly name: string;
  readonly module: string | { readonly name: string; readonly namespace: string | null };
  readonly params: readonly unknown[];
  readonly moduleHash?: string;
}

export interface CommandResultLike {
  readonly reqKey?: string;
  readonly result?:
    | { readonly status: "success"; readonly data: unknown }
    | { readonly status: "failure"; readonly error: { readonly message: string; readonly type?: string } };
  readonly events?: readonly PactEventLike[];
}

export interface EventMatcherLike {
  readonly name?: string;
  readonly qualifiedName?: string;
  readonly module?: string;
  /**
   * A generated matcher's `match(events, bindings)`, answering the params of
   * each matching event, or a predicate over one event. Typed loosely so a
   * generated matcher, whose events are the runtime's own type, fits.
   */
  readonly match?: (input: never, bindings?: never) => unknown;
}

export interface MatcherOutcome {
  readonly pass: boolean;
  readonly message: () => string;
}

export interface MatcherContext {
  readonly equals?: (a: unknown, b: unknown) => boolean;
  readonly bindings?: Readonly<Record<string, string>>;
}

function isResultLike(value: unknown): value is CommandResultLike {
  return (
    typeof value === "object" &&
    value !== null &&
    "result" in value &&
    typeof (value as CommandResultLike).result === "object" &&
    (value as CommandResultLike).result !== null
  );
}

function qualifiedEventName(ev: PactEventLike): string {
  if (typeof ev.module === "string") {
    return ev.module.length > 0 ? `${ev.module}.${ev.name}` : ev.name;
  }
  const mod = ev.module.namespace ? `${ev.module.namespace}.${ev.module.name}` : ev.module.name;
  return `${mod}.${ev.name}`;
}

function formatJson(value: unknown): string {
  const seen = new WeakSet<object>();
  try {
    return JSON.stringify(value, (_k, v: unknown) => {
      if (typeof v === "bigint") return `${v}n`;
      if (typeof v === "object" && v !== null) {
        if (seen.has(v)) return "[Circular]";
        seen.add(v);
      }
      return v;
    });
  } catch {
    return String(value);
  }
}

function isAsymmetricMatcher(value: unknown): value is { asymmetricMatch(other: unknown): boolean } {
  return (
    typeof value === "object" &&
    value !== null &&
    "asymmetricMatch" in value &&
    typeof (value as { asymmetricMatch?: unknown }).asymmetricMatch === "function"
  );
}

function deepEqual(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true;
  if (isAsymmetricMatcher(b)) return b.asymmetricMatch(a);
  if (isAsymmetricMatcher(a)) return a.asymmetricMatch(b);
  if (typeof a !== typeof b || a === null || b === null) return false;
  if (a instanceof Date || b instanceof Date) {
    return a instanceof Date && b instanceof Date && Object.is(a.getTime(), b.getTime());
  }
  if (a instanceof RegExp || b instanceof RegExp) {
    return a instanceof RegExp && b instanceof RegExp && a.source === b.source && a.flags === b.flags;
  }
  if (ArrayBuffer.isView(a) || ArrayBuffer.isView(b)) {
    if (!ArrayBuffer.isView(a) || !ArrayBuffer.isView(b) || a.constructor !== b.constructor) return false;
    const va = new Uint8Array(a.buffer, a.byteOffset, a.byteLength);
    const vb = new Uint8Array(b.buffer, b.byteOffset, b.byteLength);
    if (va.length !== vb.length) return false;
    for (let i = 0; i < va.length; i++) {
      if (va[i] !== vb[i]) return false;
    }
    return true;
  }
  if (Array.isArray(a) || Array.isArray(b)) {
    return Array.isArray(a) && Array.isArray(b) && a.length === b.length && a.every((item, i) => deepEqual(item, b[i]));
  }
  if (typeof a === "object" && typeof b === "object") {
    const recA = a as Record<string, unknown>;
    const recB = b as Record<string, unknown>;
    const ka = Object.keys(recA);
    const kb = Object.keys(recB);
    if (ka.length !== kb.length) return false;
    return ka.every((k) => Object.prototype.hasOwnProperty.call(recB, k) && deepEqual(recA[k], recB[k]));
  }
  return false;
}

/** Asserts that a Pact command result succeeded. */
export function matchToSucceed(received: unknown): MatcherOutcome {
  if (!isResultLike(received) || received.result === undefined) {
    return {
      pass: false,
      message: () => `expected a Pact CommandResult, got ${formatJson(received)}`,
    };
  }
  if (received.result.status === "success") {
    return {
      pass: true,
      message: () => `expected Pact command to fail, but it succeeded with ${formatJson(received.result?.status === "success" ? received.result.data : null)}`,
    };
  }
  const err = received.result.error;
  return {
    pass: false,
    message: () => `expected Pact command to succeed, but it failed: ${err.message}`,
  };
}

/** Asserts that a Pact command result failed, optionally matching its error message. */
export function matchToFail(received: unknown, expected?: string | RegExp): MatcherOutcome {
  if (!isResultLike(received) || received.result === undefined) {
    return {
      pass: false,
      message: () => `expected a Pact CommandResult, got ${formatJson(received)}`,
    };
  }
  if (received.result.status !== "failure") {
    return {
      pass: false,
      message: () => `expected Pact command to fail, but it succeeded with ${formatJson(received.result?.status === "success" ? received.result.data : null)}`,
    };
  }
  const msg = received.result.error.message;
  if (expected === undefined) {
    return {
      pass: true,
      message: () => `expected Pact command not to fail, but it failed with: ${msg}`,
    };
  }
  const matches =
    typeof expected === "string"
      ? msg.includes(expected)
      : new RegExp(expected.source, expected.flags.replace(/[gy]/g, "")).test(msg);
  return {
    pass: matches,
    message: () =>
      matches
        ? `expected Pact failure "${msg}" not to match ${String(expected)}`
        : `expected Pact failure to match ${String(expected)}, got "${msg}"`,
  };
}

/**
 * Asserts that a Pact command emitted `event` (a qualified name such as
 * `"coin.TRANSFER"`, an unqualified name `"TRANSFER"`, or a generated
 * `EventMatcher` such as `coin.event.TRANSFER`) with optional `params`.
 */
export function matchToEmit(
  received: unknown,
  event: string | EventMatcherLike,
  params?: readonly unknown[],
  equals: (a: unknown, b: unknown) => boolean = deepEqual,
  bindings?: Readonly<Record<string, string>>,
): MatcherOutcome {
  if (!isResultLike(received)) {
    return {
      pass: false,
      message: () => `expected a Pact CommandResult, got ${formatJson(received)}`,
    };
  }
  const events = received.events ?? [];
  const label =
    typeof event === "string"
      ? event
      : (event.qualifiedName ?? (event.module && event.name ? `${event.module}.${event.name}` : (event.name ?? "<event>")));

  let pass = false;
  if (typeof event !== "string" && typeof event.match === "function") {
    // Generated runtime EventMatchers take `events: readonly PactEvent[]` and optional `bindings`,
    // returning matched param tuples. Custom predicates take a single `PactEventLike` and return a boolean.
    const activeBindings = bindings ?? getActiveWorkerSession()?.network.bindings;
    const batchResult =
      activeBindings !== undefined
        ? (event.match as (input: unknown, bindings?: Readonly<Record<string, string>>) => unknown)(events, activeBindings)
        : (event.match as (input: unknown) => unknown)(events);
    if (Array.isArray(batchResult)) {
      pass =
        params === undefined
          ? batchResult.length > 0
          : batchResult.some((matchedParams) => equals(matchedParams, params));
    } else {
      const pred = event.match as (ev: PactEventLike) => boolean;
      pass = events.some((ev) => Boolean(pred(ev)) && (params === undefined || equals(ev.params, params)));
    }
  } else {
    const matchesName = (ev: PactEventLike): boolean => {
      if (typeof event === "string") {
        return event.includes(".") ? qualifiedEventName(ev) === event : ev.name === event;
      }
      if (event.qualifiedName !== undefined) {
        return qualifiedEventName(ev) === event.qualifiedName;
      }
      if (event.module !== undefined && event.name !== undefined) {
        return qualifiedEventName(ev) === `${event.module}.${event.name}`;
      }
      if (event.name !== undefined) {
        return ev.name === event.name;
      }
      return false;
    };
    pass = events.some((ev) => matchesName(ev) && (params === undefined || equals(ev.params, params)));
  }

  const emittedList =
    events.length === 0
      ? "  (no events emitted)"
      : events.map((e) => `  - ${qualifiedEventName(e)}(${e.params.map(formatJson).join(", ")})`).join("\n");

  return {
    pass,
    message: () =>
      pass
        ? `expected command not to emit ${label}${params ? `(${params.map(formatJson).join(", ")})` : ""}`
        : `expected command to emit ${label}${params ? `(${params.map(formatJson).join(", ")})` : ""}, but emitted:\n${emittedList}`,
  };
}

/** Vitest / Rstest compatible matcher map for `expect.extend(pactMatchers)`. */
export const pactMatchers = {
  toSucceed(received: unknown): MatcherOutcome {
    return matchToSucceed(received);
  },
  toFail(received: unknown, expected?: string | RegExp): MatcherOutcome {
    return matchToFail(received, expected);
  },
  toEmit(
    this: MatcherContext | void,
    received: unknown,
    event: string | EventMatcherLike,
    params?: readonly unknown[],
  ): MatcherOutcome {
    const eq = typeof this?.equals === "function" ? this.equals.bind(this) : deepEqual;
    const bindings = this?.bindings ?? getActiveWorkerSession()?.network.bindings;
    return matchToEmit(received, event, params, eq, bindings);
  },
};
