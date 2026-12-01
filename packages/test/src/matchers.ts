/** Runner-agnostic assertion matchers over Pact command results. */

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
  readonly match?: (event: PactEventLike) => boolean;
}

export interface MatcherOutcome {
  readonly pass: boolean;
  readonly message: () => string;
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
  return JSON.stringify(value, (_k, v: unknown) => (typeof v === "bigint" ? `${v}n` : v));
}

function deepEqual(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true;
  if (typeof a !== typeof b || a === null || b === null) return false;
  if (Array.isArray(a) && Array.isArray(b)) {
    return a.length === b.length && a.every((item, i) => deepEqual(item, b[i]));
  }
  if (typeof a === "object" && typeof b === "object") {
    const ka = Object.keys(a as Record<string, unknown>);
    const kb = Object.keys(b as Record<string, unknown>);
    if (ka.length !== kb.length) return false;
    return ka.every((k) =>
      deepEqual((a as Record<string, unknown>)[k], (b as Record<string, unknown>)[k]),
    );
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
  const matches = typeof expected === "string" ? msg.includes(expected) : expected.test(msg);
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
 * `"coin.TRANSFER"` or a generated event descriptor) with optional `params`.
 */
export function matchToEmit(
  received: unknown,
  event: string | EventMatcherLike,
  params?: readonly unknown[],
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

  const matchesEvent = (ev: PactEventLike): boolean => {
    const nameMatches =
      typeof event === "string"
        ? qualifiedEventName(ev) === event || ev.name === event
        : event.match !== undefined
          ? event.match(ev)
          : qualifiedEventName(ev) === label || ev.name === event.name;
    if (!nameMatches) return false;
    if (params === undefined) return true;
    return deepEqual(ev.params, params);
  };

  const pass = events.some(matchesEvent);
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
  toEmit(received: unknown, event: string | EventMatcherLike, params?: readonly unknown[]): MatcherOutcome {
    return matchToEmit(received, event, params);
  },
};
