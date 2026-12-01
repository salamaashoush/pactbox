// The errors the toolchain throws, one class per tag the Rust side gives
// (`kda-pact-bindings`' `ErrorTag`).

export class PactToolboxError extends Error {
  declare readonly publicKey?: string;

  constructor(message: string, fields: Readonly<Record<string, unknown>> = {}, options?: ErrorOptions) {
    super(message, options);
    this.name = new.target.name;
    Object.assign(this, fields);
  }
}

/** A toolchain operation (project, deploy, local network, codegen) failed. */
export class ToolchainError extends PactToolboxError {}
/** A signature that does not verify, naming its key. */
export class SignatureError extends PactToolboxError {}
/** A wallet's refusal or failure, with its text. */
export class WalletError extends PactToolboxError {}
/** An argument that is not what the call takes. */
export class ValueError extends PactToolboxError {}

const classes = {
  ToolchainError,
  SignatureError,
  WalletError,
  ValueError,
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
