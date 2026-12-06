import { type SignatureEntry, type UnsignedCommand, WalletError, type WalletRuntime } from "./types.js";

let cachedDefault: Promise<WalletRuntime> | undefined;

/**
 * Resolves the Rust runtime backing signature verification and quicksign
 * encoding: uses the caller-provided `@pact-toolbox/wasm` or
 * `@pact-toolbox/node` module when supplied, otherwise lazily imports
 * `@pact-toolbox/wasm`.
 */
export function resolveRuntime(runtime?: WalletRuntime): Promise<WalletRuntime> {
  if (runtime !== undefined) return Promise.resolve(runtime);
  cachedDefault ??= (import("@pact-toolbox/wasm" as string) as Promise<WalletRuntime>).catch((error: unknown) => {
    cachedDefault = undefined;
    throw new WalletError(
      `No Pact runtime available: pass a runtime (@pact-toolbox/wasm or @pact-toolbox/node) or install @pact-toolbox/wasm (${String(error)})`,
    );
  });
  return cachedDefault;
}

/** Creates a `WalletError`, using the runtime's class when present so `instanceof` matches. */
export function makeWalletError(message: string, runtime?: WalletRuntime): Error {
  return runtime?.WalletError !== undefined ? new runtime.WalletError(message) : new WalletError(message);
}

/** Creates a `SignatureError`, using the runtime's class when present. */
export function makeSignatureError(message: string, runtime?: WalletRuntime): Error {
  if (runtime?.SignatureError !== undefined) return new runtime.SignatureError(message);
  const err = new Error(message);
  err.name = "SignatureError";
  return err;
}

/**
 * Verifies a quicksign wallet's raw response in Rust via `runtime.quicksignResponse`
 * and applies every verified signature to `commands`.
 *
 * - Top-level wallet rejection, per-command failure, or protocol/length mismatch throws `WalletError`.
 * - Any forged signature or altered command text throws `SignatureError` / `WalletError`.
 * - Per-command `noSig` returns the original command unchanged, matching
 *   quicksign's partial-signing semantics when a wallet holds no key for a command.
 */
export function applyQuicksignResponse(
  runtime: WalletRuntime,
  commands: readonly UnsignedCommand[],
  response: string | object,
): readonly UnsignedCommand[] {
  if (commands.length === 0) return [];
  const outcomes = runtime.quicksignResponse(commands, response);
  if (outcomes.length !== commands.length) {
    throw makeWalletError(
      `quicksign returned ${outcomes.length} outcomes for ${commands.length} commands`,
      runtime,
    );
  }
  return outcomes.map((outcome, index) => {
    const asked = commands[index]!;
    if (outcome.status === "failure") {
      throw makeWalletError(
        outcome.message !== "" ? outcome.message : `wallet refused to sign command ${index}`,
        runtime,
      );
    }
    return outcome.status === "signed" ? outcome.command : asked;
  });
}

/**
 * Verifies signed commands returned by wallets that do not return a KIP-15
 * quicksign envelope (such as Magic): checks exact command text preservation
 * and verifies every returned signature in Rust via `runtime.addSignatures`.
 */
export function verifySignedCommands(
  runtime: WalletRuntime,
  asked: readonly UnsignedCommand[],
  returned: readonly { readonly cmd: string; readonly sigs: readonly SignatureEntry[] }[],
): readonly UnsignedCommand[] {
  if (returned.length !== asked.length) {
    throw makeWalletError(`wallet returned ${returned.length} commands for ${asked.length} asked`, runtime);
  }
  return asked.map((original, index) => {
    const answer = returned[index];
    if (answer === undefined) {
      throw makeWalletError(`wallet omitted command ${index}`, runtime);
    }
    if (answer.cmd !== original.cmd) {
      throw makeSignatureError(`wallet altered command ${index} text`, runtime);
    }
    const added = answer.sigs.filter((entry) => entry.sig !== null && entry.sig !== "");
    if (added.length === 0) return original;
    return runtime.addSignatures(original, added);
  });
}

/**
 * The one network a batch of commands is for, read from each payload in
 * Rust. A wallet connected to another network, or a batch spanning
 * networks, is refused before the wallet is asked.
 */
export function batchNetwork(
  runtime: WalletRuntime,
  commands: readonly UnsignedCommand[],
  connected: string,
  walletName: string,
): string {
  for (const command of commands) {
    const networkId = runtime.decodePayload(command.cmd).networkId ?? connected;
    if (networkId !== connected) {
      throw makeWalletError(
        `${walletName} is connected to "${connected}", not "${networkId}". Switch networks before signing.`,
        runtime,
      );
    }
  }
  return connected;
}
