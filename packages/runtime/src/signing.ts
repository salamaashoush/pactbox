import { native } from "#native";

import { guarded } from "./errors.js";
import type {
  DecodedPayload,
  KeyPair,
  SecretKey,
  SigningScheme,
  QuicksignDialect,
  QuicksignOutcome,
  QuicksignRequest,
  SignatureEntry,
  UnsignedCommand,
} from "./native.js";
import { type Command, carrySource } from "./transaction.js";

/** Places each signature once it verifies against its signer; one that does not is a `SignatureError` naming the key. */
export function addSignatures<R>(command: Command<R>, sigs: readonly SignatureEntry[]): Command<R> {
  return carrySource(command, guarded(() => native.addSignatures(command, sigs)));
}

/**
 * Signs with a key for every signer of its public key, each signature checked against its signer: for scripts, tests
 * and the keypair signer. The key is its hex secret, whose length tells the scheme, or `{ secretKey, scheme }`.
 * `@pact-toolbox/wasm` verifies SLH-DSA signatures but refuses to make them.
 */
export function signWithKey<R>(command: Command<R>, key: SecretKey): Command<R> {
  return carrySource(command, guarded(() => native.signWithKey(command, key)));
}

/** Every signer has signed. */
export function isSigned(command: UnsignedCommand): boolean {
  return guarded(() => native.isSigned(command));
}

/** The request a quicksign wallet is sent, for every missing signature. */
export function quicksignRequest(commands: readonly UnsignedCommand[], dialect: QuicksignDialect = "kip15"): QuicksignRequest {
  return guarded(() => native.quicksignRequest(commands, dialect));
}

/** A wallet's answer, each signature verified and the text checked against what was asked. */
export function quicksignResponse(commands: readonly UnsignedCommand[], response: string | object): readonly QuicksignOutcome[] {
  const text = typeof response === "string" ? response : JSON.stringify(response);
  return guarded(() => native.quicksignResponse(commands, text));
}

/** The signature data `pact request --unsigned` writes, as YAML, for signing offline. */
export function sigData(command: UnsignedCommand): string {
  return guarded(() => native.sigData(command));
}

/** A command from signature data YAML, each signature in it verified. */
export function readSigData(yaml: string): UnsignedCommand {
  return guarded(() => native.readSigData(yaml));
}

/** One command from copies of its signature data signed apart. */
export function combineSigs(yamls: readonly string[]): UnsignedCommand {
  return guarded(() => native.combineSigs(yamls));
}

/** What a command's payload says, for showing what a signature allows. */
export function decodePayload(cmd: string): DecodedPayload {
  return guarded(() => native.decodePayload(cmd));
}

/** A fresh key of `scheme`, Ed25519 unless given. */
export function keygen(scheme?: SigningScheme): KeyPair {
  return guarded(() => native.keygen(scheme));
}

/** The public key in hex of a secret key. */
export function publicKey(secret: SecretKey): string {
  return guarded(() => native.publicKey(secret));
}

/** A secret key's pair: its public key, scheme, key as a keyset holds it, and `k:` or `q:` account. */
export function keyPair(secret: SecretKey): KeyPair {
  return guarded(() => native.keyPair(secret));
}

/** Pact's hash of a text: unpadded base64url Blake2b-256. */
export function hash(text: string): string {
  return guarded(() => native.hash(text));
}
