// The native module of @pactbox/toolchain and @pactbox/toolchain-wasm.
// Generated from pactbox-bindings; regenerate rather than edit.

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

/** A scheme a key signs with here: Ed25519, Ed448, or SLH-DSA (post-quantum, on a network that allows it) at one of its parameter sets. */
export type SigningScheme = "ED25519" | "ED448" | "SLH-DSA-SHA2-128s" | "SLH-DSA-SHA2-192s" | "SLH-DSA-SHA2-256s";

/** A command signer's scheme: a signing scheme, or WebAuthn. */
export type SignatureScheme = SigningScheme | "WebAuthn";

/** A key: its public key in hex as a signer names it, its secret in hex, its scheme, the key as a keyset holds it (`q` and hex for SLH-DSA; 64-hex Blake2b-256 digest for Ed448) and its principal account (`k:` or `q:`). */
export interface KeyPair {
  readonly publicKey: string;
  readonly secretKey: string;
  readonly scheme: SigningScheme;
  readonly keysetKey: string;
  readonly account: string;
}

/** A wallet's answer to a deploy's `sign`: the commands it signed, in the order asked, or why it did not. */
export type SignAnswer = { readonly ok: true; readonly commands: readonly UnsignedCommand[] } | { readonly ok: false; readonly error: string };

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
  readonly coverage: readonly FileCoverage[];
}

/** What a run reached of what there is. */
export interface CoverageMeasure {
  readonly hit: number;
  readonly total: number;
}

/** What a run reached of one file it loaded: each line with evaluated code, zero-based, and the lines, definitions and `if` arms it reached. */
export interface FileCoverage {
  readonly path: string;
  readonly lineStates: readonly { readonly line: number; readonly state: "covered" | "uncovered" | "partial" }[];
  readonly lines: CoverageMeasure;
  readonly functions: CoverageMeasure;
  readonly branches: CoverageMeasure;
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

export interface ScaffoldFile {
  readonly path: string;
  readonly contents: string;
}

/** A built-in starter template shared by `pact new` and the playground. */
export interface StarterTemplate {
  readonly id: StarterTemplateId;
  readonly title: string;
  readonly description: string;
  readonly defaultName: string;
  readonly tags: readonly string[];
  readonly hasDependencies: boolean;
}

export type StarterTemplateId = "todo" | "token" | "nft" | "escrow" | "crowdfund" | "multisig" | "amm";

/** Template options matching `pact new` / `create-pactbox-app`. */
export interface ScaffoldOptions {
  readonly kind?: "contracts" | "app";
  readonly template?: StarterTemplateId;
  readonly framework?: "react" | "vanilla" | "next";
  readonly bundler?: "vite" | "rsbuild";
  readonly testRunner?: "vitest" | "rstest" | "none";
}

/** A public network, as `pactbox-chainweb-version` defines it. */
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

export type DeployHalt = { readonly progress: readonly StepProgress[]; readonly sign: { readonly step: string; readonly chains: readonly number[]; readonly keys: readonly string[]; readonly commands: readonly UnsignedCommand[] } } | { readonly progress: readonly StepProgress[]; readonly done: DeployReport };

export interface DeploySetup {
  readonly networks: readonly { readonly name: string; readonly kind: "local" | "remote"; readonly detail: string; readonly networkId: string; readonly url: string | null; readonly chains: readonly number[]; readonly usable: boolean; readonly reason: string | null }[];
  readonly signers: Readonly<Record<string, readonly { readonly name: string; readonly source: string; readonly public: string | null; readonly error: string | null }[]>>;
}

/** What the sans-I/O remote deploy engine asks the browser driver to perform. */
export type RemoteDeployNeed = { readonly kind: "local"; readonly chain: number; readonly command: UnsignedCommand; readonly preflight: boolean } | { readonly kind: "send"; readonly chain: number; readonly command: UnsignedCommand } | { readonly kind: "poll"; readonly chain: number; readonly keys: readonly string[]; readonly waitMs: number } | { readonly kind: "sign"; readonly step: string; readonly chains: readonly number[]; readonly keys: readonly string[]; readonly commands: readonly UnsignedCommand[] };

/** Journal lines to persist, step progress, and either the next request or the final report. */
export type RemoteDeployHalt = { readonly records: readonly string[]; readonly progress: readonly StepProgress[]; readonly need: RemoteDeployNeed } | { readonly records: readonly string[]; readonly progress: readonly StepProgress[]; readonly done: DeployReport };

/** The browser driver's answer to a `RemoteDeployNeed`. */
export type RemoteDeployAnswer = { readonly kind: "local"; readonly ok: true; readonly result: string } | { readonly kind: "local"; readonly ok: false; readonly error: string } | { readonly kind: "send"; readonly ok: true; readonly keys: readonly string[] } | { readonly kind: "send"; readonly ok: false; readonly error: string } | { readonly kind: "poll"; readonly ok: true; readonly results: readonly string[] } | { readonly kind: "poll"; readonly ok: false; readonly error: string } | { readonly kind: "sign"; readonly ok: true; readonly commands: readonly UnsignedCommand[] } | { readonly kind: "sign"; readonly ok: false; readonly error: string };

/** A typed call built against remote module source for any Chainweb network. */
export interface RemoteCallBuilt {
  readonly code: string;
  readonly call: string;
  readonly data: Record<string, unknown>;
  readonly command: UnsignedCommand;
}

/** Parsed `pact.toml` metadata for the workspace's project. */
export interface ProjectMeta {
  readonly name: string | null;
  readonly namespace: string | null;
  readonly codegenOut: string;
  readonly codegenRuntime: "wasm" | "node";
  readonly chains: readonly number[];
  readonly hasDependencies: boolean;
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
  readonly requestKey: string;
  readonly blockHeight: number | null;
}

export interface SubmitAnswer {
  readonly result: Record<string, unknown>;
  readonly shown: Shown;
}

/** A development account a test network leases with its keys. */
export interface TestAccount {
  readonly name: string;
  readonly account: string;
  readonly public: string;
  readonly secret: string;
}

/** A test worker's lease of a network, as a test host's `/lease` answers it without the URL. */
export interface TestLease {
  readonly networkId: string;
  readonly chains: readonly number[];
  readonly homeNamespace: string | null;
  readonly namespace: string | null;
  readonly bindings: Readonly<Record<string, string>>;
  readonly accounts: readonly TestAccount[];
  readonly capabilities: { readonly snapshot: boolean; readonly time: boolean; readonly mine: boolean };
  readonly baseSnapshot: number;
  readonly generation: number;
}

/** A test network's answer to a request: an HTTP status and its JSON body. */
export interface TestAnswer {
  readonly status: number;
  readonly body: string;
}

/** A remote deploy (or dry-run plan) to start: the `pact.toml` network, the chains the target serves (replacing the network's own), the journal so far and the target's genesis hash, and the time the commands are stamped with. */
export interface RemoteDeployRequest {
  readonly network: string;
  readonly chains: readonly number[];
  readonly journal?: string;
  readonly genesis?: string;
  readonly dryRun?: boolean;
  readonly nowMs: number;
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

export type CallResult = { readonly code: string; readonly call: string; readonly data: Record<string, unknown>; readonly command: UnsignedCommand } | { readonly code: string; readonly call: string; readonly data: Record<string, unknown>; readonly result: Record<string, unknown>; readonly shown: Shown };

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
  readonly signature: string | null;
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

/** Summary returned by Playground.importChainState after replaying persisted rounds. */
export interface ChainStateRestore {
  readonly graph: string;
  readonly restoredBlocks: number;
  readonly restoredTransactions: number;
}

export interface CodegenResult {
  readonly files: Readonly<Record<string, string>>;
  readonly errors: readonly CodegenIssue[];
}

/** Formats Pact source (`repl` for `.repl` scripts) to `width` columns. */
export declare function format(text: string, repl: boolean, width: number): Formatted;

/** The selectable `expect`s and transactions of a `.repl` script. */
export declare function listTests(path: string, text: string): readonly TestUnit[];

/** The modules and interfaces `text` defines, as the language server reads them. */
export declare function outline(text: string): readonly OutlineModule[];

/** The files `pact new NAME` writes. */
export declare function scaffold(name: string): readonly ScaffoldFile[];

/** The files `pact new NAME` writes with explicit project kind, template, framework, bundler, and test runner. */
export declare function scaffoldWith(name: string, options: ScaffoldOptions | null): readonly ScaffoldFile[];

/** The built-in starter templates `pact new --template` and the playground offer. */
export declare function templates(): readonly StarterTemplate[];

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

/** A fresh key pair of `scheme`, Ed25519 unless given. */
export declare function keygen(scheme: SigningScheme | undefined): KeyPair;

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
  deployAnswer(answer: SignAnswer): DeployHalt;
  deploySetup(): DeploySetup;
  setSignerKeys(keys: Readonly<Record<string, string>>): void;
  setPostQuantum(on: boolean): void;
  postQuantum(): boolean;
  remoteDeployBegin(request: RemoteDeployRequest): RemoteDeployHalt;
  remoteDeployAnswer(answer: RemoteDeployAnswer, nowMs: number): RemoteDeployHalt;
  surfaceFromSource(name: string, hash: string, code: string, deps: Readonly<Record<string, string>> | null): Surface;
  buildRemoteCall(request: CallRequest, code: string, networkId: string, nowMs: number, deps: Readonly<Record<string, string>> | null): RemoteCallBuilt;
  shownResult(resultJson: string): Shown;
  verifySigned(command: UnsignedCommand, signed: UnsignedCommand): UnsignedCommand;
  devAccounts(): DevNetwork;
  plan(network: string): DeployReport;
  resetNetwork(): void;
  exportChainState(): string | null;
  importChainState(stateJson: string): ChainStateRestore;
  local(request: string, preflight: boolean): Record<string, unknown>;
  localRaw(chain: number, body: string, preflight: boolean, skipSignatures: boolean): Record<string, unknown>;
  sendRaw(chain: number, body: string): Record<string, unknown>;
  spvRaw(chain: number, body: string): string;
  projectMeta(): ProjectMeta | null;
  submit(command: UnsignedCommand, signed: UnsignedCommand): SubmitAnswer;
  call(request: CallRequest): CallResult;
  fund(chain: number, account: string, publicKey: string, amount: string): SubmitAnswer;
  poll(chain: number, keys: readonly string[]): Record<string, unknown>;
  testLease(worker: string, nowMs: number): TestLease;
  testRequest(worker: string, method: string, path: string, body: string | null, nowMs: number): TestAnswer;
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

/** Node-only multi-worker test network host (present on `@pactbox/toolchain`, absent on wasm). */
export interface NativeTestHost {
  handle(): unknown;
  redeploy(): unknown;
  close(): void;
}

export declare const TestHost:
  | {
      start(root: string, network?: string | null, node?: string | null, chains?: string | null): NativeTestHost;
    }
  | undefined;

/** Node-only `pact` CLI entry point (present on `@pactbox/toolchain`, absent on wasm). */
export declare const runCli: ((args: readonly string[]) => number) | undefined;

/** Node-only project metadata reader for bundler plugins. */
export declare const projectInfo: ((root: string) => unknown) | undefined;
