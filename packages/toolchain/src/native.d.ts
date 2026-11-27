// The native module of @pact-toolbox/toolchain and @pact-toolbox/toolchain-wasm.
// Generated from kda-pact-bindings; regenerate rather than edit.

/** Zero-based line and column in a source file. */
export interface Position {
  readonly line: number;
  readonly col: number;
}

export interface SourceSpan {
  readonly source: string;
  readonly start: Position;
  readonly end: Position;
}

export interface OutputLine {
  readonly channel: "print" | "trace";
  readonly text: string;
  readonly span: SourceSpan;
}

export interface TestResult {
  readonly name: string;
  readonly passed: boolean;
  readonly message: string | null;
  readonly span: SourceSpan;
}

export interface RunResult {
  readonly ok: boolean;
  readonly output: readonly OutputLine[];
  readonly error: string | null;
  readonly errorSpan: SourceSpan | null;
  readonly tests: readonly TestResult[];
}

export interface Diagnostic {
  readonly severity: "error" | "warning";
  readonly kind: "syntax" | "shadowing" | "lowering" | "not-checked" | "type";
  readonly message: string;
  readonly span: SourceSpan;
}

export type Formatted = { readonly text: string } | { readonly error: string; readonly line: number; readonly col: number };

export interface TestUnit {
  readonly path: string | null;
  readonly kind: string;
  readonly span: SourceSpan;
}

export interface KeyPair {
  readonly publicKey: string;
  readonly secretKey: string;
}

export interface KeyRecordInfo {
  readonly name: string;
  readonly public: string;
}

export interface ScaffoldFile {
  readonly path: string;
  readonly contents: string;
}

/** A public network, as `kda-chainweb-version` defines it. */
export interface PublicNetwork {
  readonly id: string;
  readonly count: number;
  readonly signable: boolean;
}

/** What a step did on a chain, as `pact deploy --json` reports it. */
export interface DeployOutcome {
  readonly step: string;
  readonly chain: number;
  readonly status: "skipped" | "done" | "planned" | "deferred" | "refused" | "failed" | "waiting" | "sending" | "sent";
  readonly action: string;
  readonly detail: string;
  readonly gas: number | null;
  readonly "request-key": string | null;
}

export interface DeployReport {
  readonly namespace: string | null;
  readonly ok: boolean;
  readonly outcomes: readonly DeployOutcome[];
}

export interface StepProgress {
  readonly step: string;
  readonly chain: number;
  readonly status: "sending" | "sent" | "done" | "failed" | "refused" | "waiting";
  readonly "request-key"?: string;
  readonly detail?: string;
}

export type DeployHalt = { readonly progress: readonly StepProgress[]; readonly sign: { readonly step: string; readonly chains: readonly number[]; readonly keys: readonly string[]; readonly request: string } } | { readonly progress: readonly StepProgress[]; readonly done: DeployReport };

export interface DeploySetup {
  readonly networks: readonly { readonly name: string; readonly kind: "local" | "remote"; readonly detail: string; readonly usable: boolean; readonly reason: string | null }[];
  readonly signers: Readonly<Record<string, readonly { readonly name: string; readonly source: string; readonly public: string | null; readonly error: string | null }[]>>;
}

export interface DevAccount {
  readonly name: string;
  readonly account: string;
  readonly public: string;
  readonly secret: string;
}

export interface DevNetwork {
  readonly accounts: readonly DevAccount[];
  readonly chains: readonly number[];
  readonly project: string | null;
}

/** A value as the engine describes it for an inspector. */
export type RawInspected = { readonly kind: "string" | "decimal" | "time" | "integer"; readonly value: string } | { readonly kind: "boolean"; readonly value: boolean } | { readonly kind: "null" } | { readonly kind: "list"; readonly items: readonly RawInspected[] } | { readonly kind: "object"; readonly entries: readonly { readonly key: string; readonly value: RawInspected }[]; readonly tag?: string } | { readonly kind: "other"; readonly text: string; readonly type?: string };

export interface Shown {
  readonly value: string | null;
  readonly inspected: RawInspected | null;
  readonly error: string | null;
  readonly events: readonly { readonly name: string; readonly params: readonly string[]; readonly inspected: readonly RawInspected[] }[];
  readonly gas: number;
}

export interface SubmitAnswer {
  readonly result: Record<string, unknown>;
  readonly shown: Shown;
}

export interface CallRequest {
  readonly chain: number;
  readonly module: string;
  readonly function: string;
  readonly args: readonly unknown[];
  readonly mode?: "read" | "simulate" | "build";
  readonly sender?: string;
  readonly gasLimit?: number;
  readonly gasPrice?: number;
  readonly ttl?: number;
  readonly signers?: readonly { readonly public: string; readonly caps: readonly { readonly name: string; readonly args: readonly unknown[] }[] }[];
}

export type CallResult = { readonly code: string; readonly call: string; readonly data: Record<string, unknown>; readonly request: string } | { readonly code: string; readonly call: string; readonly data: Record<string, unknown>; readonly result: Record<string, unknown>; readonly shown: Shown };

export interface ModuleList {
  readonly modules: readonly string[];
}

export interface ModuleDescription {
  readonly name: string;
  readonly hash: string;
  readonly code: string;
}

export interface OutlineModule {
  readonly name: string;
  readonly interface: boolean;
  readonly governance: string | null;
  readonly implements: readonly string[];
  readonly defs: readonly { readonly name: string; readonly kind: string; readonly head: string; readonly line: number }[];
}

export interface SurfaceDef {
  readonly name: string;
  readonly kind: "defun" | "defcap" | "defconst" | "defschema" | "deftable" | "defpact";
  readonly head: string;
  readonly params: readonly { readonly name: string; readonly type: string | null; readonly inferred: string | null; readonly schema: Record<string, unknown> }[];
  readonly type: string | null;
  readonly inferred: string | null;
  readonly docs: string | null;
  readonly meta: string | null;
  readonly requires: readonly string[];
  readonly acquires: readonly string[];
  readonly writes: boolean;
  readonly line: number;
}

export interface Surface {
  readonly name: string;
  readonly interface: boolean;
  readonly hash: string;
  readonly docs: string | null;
  readonly governance: { readonly keyset: string } | { readonly capability: string } | null;
  readonly implements: readonly string[];
  readonly uses: readonly string[];
  readonly checked: boolean;
  readonly defs: readonly SurfaceDef[];
}

export interface TableRows {
  readonly total: number;
  readonly rows: readonly { readonly key: string; readonly fields: Readonly<Record<string, string>> }[];
}

export interface CodegenOptions {
  readonly declaredOnly?: boolean;
  readonly runtime?: "wasm" | "node";
}

export interface CodegenIssue {
  readonly message: string;
  readonly file?: string;
  readonly line?: number;
  readonly col?: number;
}

export interface CodegenResult {
  readonly files: Readonly<Record<string, string>>;
  readonly errors: readonly CodegenIssue[];
}

export interface HeldKey {
  readonly name: string;
  readonly public: string;
  readonly dev: boolean;
}

export interface Review {
  readonly network: string | null;
  readonly chain: string;
  readonly sender: string;
  readonly gasLimit: number;
  readonly gasPrice: string;
  readonly maxFee: string;
  readonly code: string;
  readonly data: RawInspected;
  readonly hash: string;
  readonly signers: readonly { readonly public: string; readonly held: string | null; readonly caps: readonly { readonly name: string; readonly args: readonly string[] }[]; readonly unrestricted: boolean }[];
  readonly verdict: "silent" | "ask" | { readonly refused: string };
}

/** Formats Pact source (`repl` for `.repl` scripts) to `width` columns. */
export declare function format(text: string, repl: boolean, width: number): Formatted;

/** The selectable `expect`s and transactions of a `.repl` script. */
export declare function listTests(path: string, text: string): readonly TestUnit[];

/** The modules and interfaces `text` defines, as the language server reads them. */
export declare function outline(text: string): readonly OutlineModule[];

/** The files `pact new NAME` writes. */
export declare function scaffold(name: string): readonly ScaffoldFile[];

/** The public networks a tool can browse and sign for. */
export declare function networks(): readonly PublicNetwork[];

/** Exact decimal sum of Pact decimal strings, or `null` if any is invalid. */
export declare function sumDecimals(values: readonly string[]): string | null;

/** Whether `code` is unfinished input the REPL prompt would wait on. */
export declare function isIncomplete(code: string): boolean;

/** The markdown documentation page for a native function, if any. */
export declare function builtinDoc(name: string): string | null;

/** Every native documentation page as `[name, category]` pairs. */
export declare function builtinPages(): readonly (readonly [string, string])[];

/** A fresh Ed25519 keypair in hex. */
export declare function keygen(): KeyPair;

/** Seals a key (`secret` hex, or empty for a new random key) in the keystore record format. */
export declare function sealKey(name: string, secret: string, passphrase: string): string;

/** Reads a keystore record's name and public key without its passphrase. */
export declare function keyRecord(record: string): KeyRecordInfo;

/** The message of the panic that aborted the last wasm call, once. */
export declare function takePanic(): string | null;

/** The toolchain version. */
export declare function version(): string;

/**
 * A workspace of in-memory files with a REPL, static checker,
 * in-process Chainweb network, deploy engine and TypeScript code generator.
 */
export declare class Playground {
  constructor();
  setFile(path: string, text: string): void;
  removeFile(path: string): void;
  files(): readonly string[];
  deploy(network: string): DeployReport;
  deployBegin(network: string): DeployHalt;
  deployAnswer(response: string): DeployHalt;
  deploySetup(): DeploySetup;
  devAccounts(): DevNetwork;
  plan(network: string): DeployReport;
  resetNetwork(): void;
  local(request: string, preflight: boolean): Record<string, unknown>;
  submit(request: string, response: string): SubmitAnswer;
  call(request: CallRequest): CallResult;
  fund(chain: number, account: string, publicKey: string, amount: string): SubmitAnswer;
  poll(chain: number, keys: readonly string[]): Record<string, unknown>;
  modules(chain: number): ModuleList;
  describe(chain: number, name: string): ModuleDescription | null;
  surface(chain: number, name: string): Surface;
  rows(chain: number, module: string, table: string, offset: number, limit: number): TableRows;
  reset(): void;
  runScript(path: string): RunResult;
  runUnit(path: string, line: number): RunResult;
  eval(code: string): RunResult;
  check(path: string, text: string): readonly Diagnostic[];
  codegen(options: CodegenOptions): CodegenResult;
}

/** The Pact language server, driven one JSON-RPC message at a time. */
export declare class LanguageServer {
  constructor();
  handle(message: string | Record<string, unknown>): readonly unknown[];
  idle(): readonly unknown[];
}

/**
 * A development wallet holding local dev accounts and opened keystore records,
 * enforcing its network gate in Rust.
 */
export declare class DevWallet {
  constructor(local: string);
  allowNetwork(network: string, on: boolean): void;
  holdDevAccounts(accounts: readonly DevAccount[]): readonly HeldKey[];
  unlock(record: string, passphrase: string): KeyRecordInfo;
  held(): readonly HeldKey[];
  review(request: string): readonly Review[];
  sign(request: string, approved: readonly boolean[]): string;
}
