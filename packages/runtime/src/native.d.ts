// The native module of @pact-toolbox/node and @pact-toolbox/wasm.
// Generated from kda-pact-bindings; regenerate rather than edit.

/** A module's name as Pact's JSON writes it. */
export interface ModuleName {
  readonly namespace: string | null;
  readonly name: string;
}

/** A module reference: the module and the interfaces it implements. */
export interface ModRef {
  readonly refName: ModuleName;
  readonly refSpec: readonly ModuleName[];
}

/** A module reference in a bound namespace, resolved against a network's bindings when a command is built or by `resolveRef`. */
export interface BoundModRef {
  readonly boundRef: string;
}

export interface KeySet {
  readonly keys: readonly string[];
  readonly pred: string;
}

export interface KeySetRef {
  readonly keysetref: string | { readonly ns: string; readonly ksn: string };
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
  readonly moduleName: ModuleName;
  readonly name: string;
}

export interface DefPactGuard {
  readonly pactId: string;
  readonly name: string;
}

/** A guard in Pact's JSON field names. */
export type Guard = KeySet | KeySetRef | UserGuard | CapabilityGuard | ModuleGuard | DefPactGuard;

/** A value whose type is not known statically: integers are bigints, decimals and times take Pact's JSON forms. */
export type PactValue = string | bigint | boolean | null | { readonly decimal: string } | { readonly time: string } | Guard | ModRef | BoundModRef | readonly PactValue[] | { readonly [field: string]: PactValue };

/** A capability by its qualified name, its arguments untyped. */
export interface PlainCapability {
  readonly name: string;
  readonly args: readonly PactValue[];
}

/** A member of a generated module, by its generated name. */
export interface GeneratedMember {
  readonly descriptor: string;
  readonly member: string;
  readonly args: readonly unknown[];
  readonly at?: ModRef | BoundModRef;
}

export type CapabilitySpec = PlainCapability | GeneratedMember;

export interface GeneratedCall {
  readonly descriptor: string;
  readonly member: string;
  readonly kind?: "function" | "pact";
  readonly args: readonly unknown[];
  readonly at?: ModRef | BoundModRef;
}

export interface SignerSpec {
  readonly publicKey: string;
  readonly scheme?: "ED25519" | "WebAuthn";
  readonly address?: string;
  readonly caps?: readonly CapabilitySpec[];
}

export interface VerifierSpec {
  readonly name: string;
  readonly proof: PactValue;
  readonly caps?: readonly CapabilitySpec[];
}

/** Defaults: gas limit 2500, gas price 0.00000001, TTL 900 seconds (at most two days), creation time the host's clock. */
export interface MetaSpec {
  readonly chainId: string;
  readonly sender?: string;
  readonly gasLimit?: number;
  readonly gasPrice?: string;
  readonly ttl?: number;
  readonly creationTime?: number;
}

export interface ContSpec {
  readonly pactId: string;
  readonly step: number;
  readonly rollback?: boolean;
  readonly proof?: string;
}

/** What a command is: exactly one of `code`, `call` or `cont`. A nonce given is used verbatim; otherwise the creation time and 72 random bits. */
export interface TransactionSpec {
  readonly networkId: string;
  readonly bindings?: Readonly<Record<string, string>>;
  readonly code?: string;
  readonly call?: GeneratedCall;
  readonly cont?: ContSpec;
  readonly data?: Readonly<Record<string, PactValue>>;
  readonly signers?: readonly SignerSpec[];
  readonly verifiers?: readonly VerifierSpec[];
  readonly meta: MetaSpec;
  readonly nonce?: string;
}

export interface SignatureEntry {
  readonly pubKey: string;
  readonly sig: string | null;
}

/** A command, signed or not: its payload text, that text's hash, and one entry per signer. */
export interface UnsignedCommand {
  readonly cmd: string;
  readonly hash: string;
  readonly sigs: readonly SignatureEntry[];
}

/** `kip15` writes `commandSigDatas` (Ecko, WalletConnect); `chainweaver` writes `cmdSigDatas`. */
export type QuicksignDialect = "kip15" | "chainweaver";

export interface QuicksignSigData {
  readonly cmd: string;
  readonly sigs: readonly SignatureEntry[];
}

export interface QuicksignRequest {
  readonly commandSigDatas?: readonly QuicksignSigData[];
  readonly cmdSigDatas?: readonly QuicksignSigData[];
}

export type QuicksignOutcome = { readonly status: "signed"; readonly command: UnsignedCommand } | { readonly status: "failure"; readonly message: string } | { readonly status: "noSig" };

export interface DecodedCapability {
  readonly name: string;
  readonly args: readonly PactValue[];
}

export interface DecodedSigner {
  readonly publicKey: string;
  readonly scheme: "ED25519" | "WebAuthn";
  readonly address: string | null;
  readonly caps: readonly DecodedCapability[];
}

/** A payload's contents, for showing what a signature allows. */
export interface DecodedPayload {
  readonly networkId: string | null;
  readonly chainId: string;
  readonly sender: string;
  readonly gasLimit: number;
  readonly gasPrice: string;
  readonly ttl: bigint;
  readonly creationTime: bigint;
  readonly nonce: string;
  readonly exec?: { readonly code: string; readonly data: PactValue };
  readonly cont?: { readonly pactId: string; readonly step: number; readonly rollback: boolean; readonly proof: string | null; readonly data: PactValue };
  readonly signers: readonly DecodedSigner[];
  readonly verifiers: readonly { readonly name: string; readonly proof: PactValue; readonly caps: readonly DecodedCapability[] }[];
}

export interface MemberRef {
  readonly kind?: "function" | "pact";
  readonly member: string;
}

export interface PactEvent {
  readonly name: string;
  readonly module: string;
  readonly moduleHash: string;
  readonly params: readonly PactValue[];
}

export interface KeyPair {
  readonly publicKey: string;
  readonly secretKey: string;
}

export interface LocalOptions {
  readonly preflight?: boolean;
  readonly signatureVerification?: boolean;
  readonly rewindDepth?: number;
}

/** What the transport does next: wait, fetch and answer, or take the decoded result. */
export type CallStep = { readonly kind: "wait"; readonly ms: number } | { readonly kind: "fetch"; readonly method: "GET" | "POST" | "PUT"; readonly url: string; readonly headers: Readonly<Record<string, string>>; readonly body: string | null } | { readonly kind: "done"; readonly value: unknown };

/** A sent command: where to ask for its result. */
export interface RequestDescriptor {
  readonly requestKey: string;
  readonly chainId: string | null;
  readonly networkId: string;
}

export interface OnChainError {
  readonly type: string;
  readonly message: string;
  readonly info: string;
}

export interface Yield {
  readonly data: PactValue;
  readonly provenance: { readonly targetChainId: string; readonly moduleHash: string } | null;
  readonly source: string | null;
}

export interface Continuation {
  readonly pactId: string;
  readonly step: number;
  readonly stepCount: number;
  readonly stepHasRollback: boolean;
  readonly continuation: { readonly def: string; readonly args: readonly PactValue[] };
  readonly yield: Yield | null;
}

/** An account and the key that signs for it. */
export interface AccountRef {
  readonly account: string;
  readonly publicKey: string;
}

/** An account operation. Amounts are Pact decimals; a guard defaults to a k: account's own key; a payer or source defaults to what the network offers (its operator on development, the faucet on testnet06, the cross-chain gas station on mainnet01 and testnet06). */
export type AccountSpec = { readonly kind: "details"; readonly account: string; readonly chains: readonly string[]; readonly nowMs?: number } | { readonly kind: "create"; readonly account: string; readonly chain: string; readonly guard?: Guard; readonly payer?: AccountRef; readonly nowMs?: number } | { readonly kind: "transfer"; readonly from: string; readonly publicKey: string; readonly to: string; readonly toGuard?: Guard; readonly amount: string; readonly chain: string; readonly toChain?: string; readonly payer?: AccountRef; readonly nowMs?: number } | { readonly kind: "resume"; readonly state: CrossChainState; readonly payer?: AccountRef; readonly nowMs?: number } | { readonly kind: "fund"; readonly account: string; readonly chain: string; readonly amount: string; readonly guard?: Guard; readonly from?: AccountRef; readonly nowMs?: number };

/** What the driver does next: a call step, a signature for the host's signer, or the outcome. */
export type AccountStep = { readonly kind: "wait"; readonly ms: number } | { readonly kind: "fetch"; readonly method: "GET" | "POST" | "PUT"; readonly url: string; readonly headers: Readonly<Record<string, string>>; readonly body: string | null } | { readonly kind: "sign"; readonly command: UnsignedCommand } | { readonly kind: "done"; readonly value: unknown };

/** How far a cross-chain transfer got: what to keep to resume it. */
export interface CrossChainState {
  readonly source: string;
  readonly target: string;
  readonly start: string | null;
  readonly pactId: string | null;
  readonly proof: string | null;
  readonly finish: string | null;
}

/** An account on one chain: `coin.details`, or `null` where it does not exist. */
export interface ChainAccount {
  readonly chain: string;
  readonly details: { readonly account: string; readonly balance: string; readonly guard: Guard } | null;
}

/** A command's result; a failure is carried here, not thrown. `json` is the result as the node encodes it, for a host that hands it back to Rust. */
export interface CommandResult {
  readonly requestKey: string;
  readonly result: { readonly status: "success"; readonly data: PactValue } | { readonly status: "failure"; readonly error: OnChainError };
  readonly gas: number;
  readonly txId: number | null;
  readonly logs: string | null;
  readonly continuation: Continuation | null;
  readonly metaData: unknown;
  readonly events: readonly PactEvent[];
  readonly json: string;
}

/** Optional module reference and namespace bindings to disambiguate events by qualified module name. */
export interface MatchEventsOptions {
  readonly at?: ModRef | BoundModRef;
  readonly bindings?: Readonly<Record<string, string>>;
}

/**
 * The unsigned command a spec describes: `{cmd, hash, sigs}` with a
 * `null` signature per signer. `nowMs` is the host's clock, the
 * creation time unless the spec sets one.
 */
export declare function buildCommand(spec: TransactionSpec, nowMs: number): UnsignedCommand;

/** Places each signature once it verifies against its signer. */
export declare function addSignatures(command: UnsignedCommand, sigs: readonly SignatureEntry[]): UnsignedCommand;

/** Signs with a hex Ed25519 secret for every signer of its key. */
export declare function signWithKey(command: UnsignedCommand, secret: string): UnsignedCommand;

/** Every signer has signed. */
export declare function isSigned(command: UnsignedCommand): boolean;

/** A quicksign request for every missing signature. */
export declare function quicksignRequest(commands: readonly UnsignedCommand[], dialect: QuicksignDialect): QuicksignRequest;

/** A wallet's quicksign answer, checked against what was asked. */
export declare function quicksignResponse(commands: readonly UnsignedCommand[], response: string): readonly QuicksignOutcome[];

/** `pact request --unsigned`'s signature data, as YAML. */
export declare function sigData(command: UnsignedCommand): string;

/** A command from signature data YAML. */
export declare function readSigData(yaml: string): UnsignedCommand;

/** One command from copies of its signature data signed apart. */
export declare function combineSigs(yamls: readonly string[]): UnsignedCommand;

/** A payload's contents, for showing what a signature allows. */
export declare function decodePayload(cmd: string): DecodedPayload;

/**
 * A value read without its type, read again as the result of a
 * generated call.
 */
export declare function retype(value: PactValue, descriptor: string, member: MemberRef): unknown;

/** The parameters of each event a capability emitted. */
export declare function matchEvents(events: readonly PactEvent[], descriptor: string, capability: string, options: MatchEventsOptions | undefined): readonly (readonly unknown[])[];

/**
 * A generated module's literal constants, each as its type is
 * written in generated code.
 */
export declare function constants(descriptor: string): Readonly<Record<string, unknown>>;

/**
 * A reference to a generated module: concrete for fixed/root
 * namespaces, or a `BoundModRef` resolved against a network's
 * bindings when a command is built.
 */
export declare function moduleRef(descriptor: string): ModRef | BoundModRef;

/**
 * Resolves a module reference (concrete or bound) against a network's
 * namespace bindings.
 */
export declare function resolveRef(reference: ModRef | BoundModRef, bindings: Readonly<Record<string, string>>): ModRef;

/** A fresh Ed25519 keypair in hex. */
export declare function keygen(): KeyPair;

/** The public key of a hex Ed25519 secret. */
export declare function publicKey(secret: string): string;

/** Pact's hash of a text: unpadded base64url Blake2b-256. */
export declare function hash(text: string): string;

/** A decimal's text, checked as Pact reads it. */
export declare function decimal(text: string): string;

/** A time in Pact's text, from Pact's text or `Date#toISOString`. */
export declare function time(text: string): string;

/**
 * The wait in milliseconds before poll `attempt`, or `null` past the
 * deadline.
 */
export declare function pollWait(attempt: number, nowMs: number, deadlineMs: number | null, local: boolean): number | null;

/** A known network's public service API, if it has one. */
export declare function serviceUrl(networkId: string): string | null;

/** A node's service API for one network, pacing every call to it. */
export declare class NodeClient {
  constructor(url: string, networkId: string);
  local(chain: string, command: UnsignedCommand, options: LocalOptions): ClientCall;
  send(chain: string, commands: readonly UnsignedCommand[]): ClientCall;
  poll(chain: string, requestKeys: readonly string[]): ClientCall;
  listen(chain: string, requestKey: string): ClientCall;
  spv(chain: string, requestKey: string, targetChain: string): ClientCall;
  cut(maxHeight: number | null): ClientCall;
}

/**
 * A coin account operation on a node: what `spec.kind` names
 * (`details`, `create`, `transfer`, `resume` or `fund`), driven like
 * a call, with signatures asked of the host.
 */
export declare class AccountFlow {
  constructor(url: string, networkId: string, spec: AccountSpec);
  next(nowMs: number): AccountStep;
  answer(nowMs: number, unixS: number, status: number, headers: Readonly<Record<string, string>>, body: string): void;
  fail(message: string): void;
  signed(command: UnsignedCommand): void;
  state(): CrossChainState;
}

/** One request, as a state machine the host's transport drives. */
export declare class ClientCall {
  private constructor();
  next(nowMs: number): CallStep;
  answer(nowMs: number, unixS: number, status: number, headers: Readonly<Record<string, string>>, body: string): void;
  fail(message: string): void;
}
