// The errors the runtime throws, one class per tag the Rust side gives
// (`kda-pact-bindings`' `ErrorTag`), each keeping the node's or wallet's own
// text.

export class PactToolboxError extends Error {
  /** The HTTP status, URL and body of a node's answer, where there was one. */
  declare readonly status?: number;
  declare readonly url?: string;
  declare readonly body?: string;
  /** The key of a signature that does not verify. */
  declare readonly publicKey?: string;

  constructor(message: string, fields: Readonly<Record<string, unknown>> = {}, options?: ErrorOptions) {
    super(message, options);
    this.name = new.target.name;
    Object.assign(this, fields);
  }
}

/** The node refused the command before running it. */
export class CommandRefused extends PactToolboxError {}
/** A node answered with another status. */
export class HttpError extends PactToolboxError {}
/** Still refused for rate after every attempt. */
export class Throttled extends PactToolboxError {}
/** The request could not be sent or answered. */
export class NetworkError extends PactToolboxError {}
/** No result before the deadline. */
export class Timeout extends PactToolboxError {}
/** A signature that does not verify, naming its key. */
export class SignatureError extends PactToolboxError {}
/** A wallet's refusal or failure, with its text. */
export class WalletError extends PactToolboxError {}
/** An argument that is not what the call takes. */
export class ValueError extends PactToolboxError {}
/** The command ran and failed; thrown only by helpers that return a value, with its `result`. */
export class PactFailure extends PactToolboxError {
  declare readonly result?: unknown;
}

const classes = {
  CommandRefused,
  HttpError,
  Throttled,
  NetworkError,
  Timeout,
  SignatureError,
  WalletError,
  ValueError,
  PactFailure,
} as const;

/** The native error `e` as its class; anything else unchanged. */
export function translate(e: unknown): unknown {
  if (!(e instanceof Error) || !("tag" in e)) return e;
  const { tag, message, stack: _stack, ...fields } = e as Error & { tag: keyof typeof classes };
  const Class = classes[tag] ?? PactToolboxError;
  return new Class(message, fields, { cause: e });
}

/** Calls into the native module, its errors as their classes. */
export function guarded<T>(f: () => T): T {
  try {
    return f();
  } catch (e) {
    throw translate(e);
  }
}
