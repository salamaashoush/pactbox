import { native } from "#native";

import { ToolchainError, guarded } from "./errors.js";
import type {
  CallRequest,
  CallResult,
  ChainStateRestore,
  CodegenOptions,
  CodegenResult,
  DeployHalt,
  DeployReport,
  DeploySetup,
  DevNetwork,
  Diagnostic,
  Formatted,
  KeyPair,
  ModuleDescription,
  ModuleList,
  NativeTestHost,
  OutlineModule,
  ProjectMeta,
  PublicNetwork,
  RemoteCallBuilt,
  RemoteDeployAnswer,
  RemoteDeployHalt,
  RemoteDeployRequest,
  RunResult,
  ScaffoldFile,
  ScaffoldOptions,
  Shown,
  SignAnswer,
  SigningScheme,
  StarterTemplate,
  SubmitAnswer,
  Surface,
  TableRows,
  TestAnswer,
  TestLease,
  TestUnit,
  UnsignedCommand,
} from "./native.js";

export {
  PactToolboxError,
  SignatureError,
  ToolchainError,
  ValueError,
  WalletError,
} from "./errors.js";

export type {
  CallRequest,
  CallResult,
  ChainStateRestore,
  CodegenIssue,
  CodegenOptions,
  CodegenResult,
  DeployHalt,
  DeployOutcome,
  DeployReport,
  DeploySetup,
  DevAccount,
  DevNetwork,
  Diagnostic,
  Formatted,
  KeyPair,
  SignatureScheme,
  SigningScheme,
  ModuleDescription,
  ModuleList,
  OutlineModule,
  OutputLine,
  Position,
  ProjectMeta,
  PublicNetwork,
  RawInspected,
  RemoteCallBuilt,
  RemoteDeployAnswer,
  RemoteDeployHalt,
  RemoteDeployRequest,
  RemoteDeployNeed,
  RunResult,
  ScaffoldFile,
  ScaffoldOptions,
  Shown,
  SignAnswer,
  SignatureEntry,
  SourceSpan,
  StarterTemplate,
  StarterTemplateId,
  StepProgress,
  SubmitAnswer,
  Surface,
  SurfaceDef,
  TableRows,
  TestAccount,
  TestAnswer,
  TestLease,
  TestResult,
  TestUnit,
  UnsignedCommand,
} from "./native.js";

/** A workspace of in-memory files with a REPL, checker, in-process network, deploy engine and codegen. */
export class Playground {
  readonly #inner: InstanceType<typeof native.Playground>;
  #freed = false;

  constructor() {
    this.#inner = guarded(() => new native.Playground());
  }

  free(): void {
    if (this.#freed) return;
    this.#freed = true;
    (this.#inner as { free?: () => void }).free?.();
  }

  [Symbol.dispose](): void {
    this.free();
  }

  setFile(path: string, text: string): void {
    guarded(() => this.#inner.setFile(path, text));
  }

  removeFile(path: string): void {
    guarded(() => this.#inner.removeFile(path));
  }

  files(): readonly string[] {
    return guarded(() => this.#inner.files());
  }

  deploy(network = ""): DeployReport {
    return guarded(() => this.#inner.deploy(network));
  }

  deployBegin(network = ""): DeployHalt {
    return guarded(() => this.#inner.deployBegin(network));
  }

  deployAnswer(answer: SignAnswer): DeployHalt {
    return guarded(() => this.#inner.deployAnswer(answer));
  }

  deploySetup(): DeploySetup {
    return guarded(() => this.#inner.deploySetup());
  }

  /**
   * Turns Chainweb's post-quantum fork (SLH-DSA keys and signatures, `q:` accounts) on or off for the in-process
   * network from its genesis; a change starts the network and its test leases afresh.
   */
  setPostQuantum(on: boolean): void {
    guarded(() => this.#inner.setPostQuantum(on));
  }

  /** Whether the in-process network has the post-quantum fork, by `setPostQuantum` or the files' `pact.toml`. */
  postQuantum(): boolean {
    return guarded(() => this.#inner.postQuantum());
  }

  setSignerKeys(keys: Readonly<Record<string, string>>): void {
    guarded(() => this.#inner.setSignerKeys(keys));
  }

  remoteDeployBegin(request: Omit<RemoteDeployRequest, "nowMs"> & { readonly nowMs?: number }): RemoteDeployHalt {
    return guarded(() => this.#inner.remoteDeployBegin({ ...request, nowMs: request.nowMs ?? Date.now() }));
  }

  remoteDeployAnswer(answer: RemoteDeployAnswer, nowMs = Date.now()): RemoteDeployHalt {
    return guarded(() => this.#inner.remoteDeployAnswer(answer, nowMs));
  }

  surfaceFromSource(
    name: string,
    hash: string,
    code: string,
    deps: Readonly<Record<string, string>> | null = null,
  ): Surface {
    return guarded(() => this.#inner.surfaceFromSource(name, hash, code, deps));
  }

  buildRemoteCall(
    request: CallRequest,
    code: string,
    networkId: string,
    nowMs = Date.now(),
    deps: Readonly<Record<string, string>> | null = null,
  ): RemoteCallBuilt {
    return guarded(() => this.#inner.buildRemoteCall(request, code, networkId, nowMs, deps));
  }

  shownResult(resultJson: string): Shown {
    return guarded(() => this.#inner.shownResult(resultJson));
  }

  verifySigned(command: UnsignedCommand, signed: UnsignedCommand): UnsignedCommand {
    return guarded(() => this.#inner.verifySigned(command, signed));
  }

  devAccounts(): DevNetwork {
    return guarded(() => this.#inner.devAccounts());
  }

  plan(network = ""): DeployReport {
    return guarded(() => this.#inner.plan(network));
  }

  resetNetwork(): void {
    guarded(() => this.#inner.resetNetwork());
  }

  exportChainState(): string | null {
    return guarded(() => this.#inner.exportChainState());
  }

  importChainState(stateJson: string): ChainStateRestore {
    return guarded(() => this.#inner.importChainState(stateJson));
  }

  local(request: string, preflight = false): Record<string, unknown> {
    return guarded(() => this.#inner.local(request, preflight));
  }

  localRaw(chain: number, body: string, preflight = false, skipSignatures = true): Record<string, unknown> {
    return guarded(() => this.#inner.localRaw(chain, body, preflight, skipSignatures));
  }

  sendRaw(chain: number, body: string): Record<string, unknown> {
    return guarded(() => this.#inner.sendRaw(chain, body));
  }

  spvRaw(chain: number, body: string): string {
    return guarded(() => this.#inner.spvRaw(chain, body));
  }

  projectMeta(): ProjectMeta | null {
    return guarded(() => this.#inner.projectMeta());
  }

  submit(command: UnsignedCommand, signed: UnsignedCommand): SubmitAnswer {
    return guarded(() => this.#inner.submit(command, signed));
  }

  call(request: CallRequest): CallResult {
    return guarded(() => this.#inner.call(request));
  }

  fund(chain: number, account: string, publicKey: string, amount: string): SubmitAnswer {
    return guarded(() => this.#inner.fund(chain, account, publicKey, amount));
  }

  poll(chain: number, keys: readonly string[]): Record<string, unknown> {
    return guarded(() => this.#inner.poll(chain, keys));
  }

  /** Leases a preview test worker a fork of the project, deployed apart from the in-process network. */
  testLease(worker: string, nowMs: number): TestLease {
    return guarded(() => this.#inner.testLease(worker, nowMs));
  }

  /** A request a test makes to its worker's network: Chainweb's Pact API, `/make-blocks` and `/dev/*`. */
  testRequest(worker: string, method: string, path: string, body: string | null, nowMs: number): TestAnswer {
    return guarded(() => this.#inner.testRequest(worker, method, path, body, nowMs));
  }

  modules(chain: number): ModuleList {
    return guarded(() => this.#inner.modules(chain));
  }

  describe(chain: number, name: string): ModuleDescription | null {
    return guarded(() => this.#inner.describe(chain, name));
  }

  surface(chain: number, name: string): Surface {
    return guarded(() => this.#inner.surface(chain, name));
  }

  rows(chain: number, module: string, table: string, offset: number, limit: number): TableRows {
    return guarded(() => this.#inner.rows(chain, module, table, offset, limit));
  }

  reset(): void {
    guarded(() => this.#inner.reset());
  }

  runScript(path: string): RunResult {
    return guarded(() => this.#inner.runScript(path));
  }

  runUnit(path: string, line: number): RunResult {
    return guarded(() => this.#inner.runUnit(path, line));
  }

  eval(code: string): RunResult {
    return guarded(() => this.#inner.eval(code));
  }

  check(path: string, text: string): readonly Diagnostic[] {
    return guarded(() => this.#inner.check(path, text));
  }

  codegen(options: CodegenOptions = {}): CodegenResult {
    return guarded(() => this.#inner.codegen(options));
  }
}

/** The Pact language server, driven one JSON-RPC message at a time. */
export class LanguageServer {
  readonly #inner: InstanceType<typeof native.LanguageServer>;
  #freed = false;

  constructor() {
    this.#inner = guarded(() => new native.LanguageServer());
  }

  free(): void {
    if (this.#freed) return;
    this.#freed = true;
    (this.#inner as { free?: () => void }).free?.();
  }

  [Symbol.dispose](): void {
    this.free();
  }

  handle(message: string | Record<string, unknown>): readonly unknown[] {
    return guarded(() => this.#inner.handle(message));
  }

  idle(): readonly unknown[] {
    return guarded(() => this.#inner.idle());
  }
}

export function format(text: string, repl = false, width = 80): Formatted {
  return guarded(() => native.format(text, repl, width));
}

export function listTests(path: string, text: string): readonly TestUnit[] {
  return guarded(() => native.listTests(path, text));
}

export function outline(text: string): readonly OutlineModule[] {
  return guarded(() => native.outline(text));
}

export function scaffold(name: string): readonly ScaffoldFile[] {
  return guarded(() => native.scaffold(name));
}

export function scaffoldWith(name: string, options: ScaffoldOptions = {}): readonly ScaffoldFile[] {
  return guarded(() => native.scaffoldWith(name, options));
}

export function templates(): readonly StarterTemplate[] {
  return guarded(() => native.templates());
}

export function networks(): readonly PublicNetwork[] {
  return guarded(() => native.networks());
}

export function sumDecimals(values: readonly string[]): string | null {
  return guarded(() => native.sumDecimals(values));
}

export function isIncomplete(code: string): boolean {
  return guarded(() => native.isIncomplete(code));
}

export function builtinDoc(name: string): string | null {
  return guarded(() => native.builtinDoc(name));
}

export function builtinPages(): readonly (readonly [string, string])[] {
  return guarded(() => native.builtinPages());
}

/** A fresh key of `scheme`, Ed25519 unless given. */
export function keygen(scheme?: SigningScheme): KeyPair {
  return guarded(() => native.keygen(scheme));
}

export function takePanic(): string | null {
  return guarded(() => native.takePanic());
}

export function version(): string {
  return guarded(() => native.version());
}

/** A development account exposed by a test host to workers. */
export interface HostAccount {
  readonly name: string;
  readonly account: string;
  /** The public key in hex, as a command's signer names it. */
  readonly public: string;
  readonly secret: string;
  readonly scheme: SigningScheme;
  /** The key as a keyset holds it: hex for Ed25519, `q` and hex for SLH-DSA. */
  readonly keysetKey: string;
}

/** What a test host's networks let a test do besides sending commands. */
export interface HostCapabilities {
  readonly snapshot: boolean;
  readonly time: boolean;
  readonly mine: boolean;
}

/** Serializable handle passed from test global setup to workers. */
export interface HostHandle {
  readonly control: string;
  readonly networkId: string;
  readonly chains: readonly number[];
  readonly homeNamespace?: string | null;
  readonly namespace: string | null;
  readonly bindings?: Readonly<Record<string, string>>;
  readonly accounts: readonly HostAccount[];
  readonly capabilities: HostCapabilities;
}

export interface StartHostOptions {
  /** Directory inside (or at) the Pact project containing `pact.toml`. */
  readonly root: string;
  /** The `pact.toml` network the tests run on; `[test] network`, else the first local network. */
  readonly network?: string;
  /** A running devnet serving that local network, which the tests deploy to and share; `[test] node` otherwise. */
  readonly node?: string;
  /** Chain graph a local network is forked with (`"1"`, `"2"`, `"3"`, `"10"`, `"20"`, `"pair"`, etc.). */
  readonly chains?: string;
}

export interface RedeployResult {
  readonly revision: number;
  readonly namespace: string | null;
  readonly changedFiles: readonly string[];
}

/** Running multi-worker test network host (Node only). */
export interface NetworkHost {
  readonly handle: HostHandle;
  redeploy(): Promise<RedeployResult>;
  close(): Promise<void>;
}

/**
 * Loads `pact.toml` at or above `options.root`, deploys the project to the
 * target network, writes changed codegen files, and starts a loopback host
 * that leases each test worker a network of its own on `POST /lease`: a
 * fork of a local network, the one devnet `node` serves, or a namespace of
 * its own on a remote network.
 */
export async function startHost(options: StartHostOptions): Promise<NetworkHost> {
  const ctor = native.TestHost;
  if (ctor === undefined) {
    throw new ToolchainError("startHost requires @pact-toolbox/toolchain on Node (not available in wasm)");
  }
  const inner: NativeTestHost = guarded(() =>
    ctor.start(options.root, options.network ?? null, options.node ?? null, options.chains ?? null),
  );
  let currentHandle = guarded(() => inner.handle()) as HostHandle;
  return {
    get handle() {
      return currentHandle;
    },
    async redeploy() {
      const result = guarded(() => inner.redeploy()) as RedeployResult;
      currentHandle = guarded(() => inner.handle()) as HostHandle;
      return result;
    },
    async close() {
      guarded(() => inner.close());
    },
  };
}

/** Which network a test run targets, as `startHost` takes it. */
export interface TestTarget {
  readonly network?: string;
  readonly node?: string;
}

/** Where `pact test --network` and `--node` put the target for the runner's plugin. */
export const TEST_TARGET_ENV = "PACT_TOOLBOX_TEST_TARGET";

/**
 * The network a test run at `root` targets: `pact test --network`/`--node`
 * (through {@link TEST_TARGET_ENV}) over the plugin's own `asked`, over
 * `[test]` in `pact.toml`. A runner's plugin reads it as its config loads,
 * since a devnet target runs files one at a time. Node only.
 */
export function testTarget(root: string, asked: TestTarget, env: Readonly<Record<string, string | undefined>>): TestTarget {
  const raw = env[TEST_TARGET_ENV];
  const fromCli = raw === undefined || raw === "" ? {} : (JSON.parse(raw) as TestTarget);
  const fromToml = projectInfo(root).test;
  const network = fromCli.network ?? asked.network ?? fromToml.network ?? undefined;
  const node = fromCli.node ?? asked.node ?? fromToml.node ?? undefined;
  return { ...(network !== undefined && { network }), ...(node !== undefined && { node }) };
}

/** Chainweb's block time: every chain seals a block every 30 seconds. */
const BLOCK_MS = 30_000;

/** How long tests and hooks may take on a target whose transactions wait for blocks. */
export interface TestTimeouts {
  readonly testTimeout: number;
  readonly hookTimeout: number;
}

/**
 * The timeouts a run on `target` needs when its transactions wait for
 * blocks: a remote network, or a node the tests attach to. A test sends a
 * few transactions, a block each at worst; a worker's first lease funds its
 * accounts and deploys the project a step a block. Undefined for a local
 * fork, which seals a block as a transaction arrives. Node only.
 */
export function testTimeouts(root: string, target: TestTarget): TestTimeouts | undefined {
  if (target.node === undefined) {
    const info = projectInfo(root);
    const name = target.network ?? info.test.network ?? Object.values(info.networks).find((n) => n.local)?.name;
    if (name === undefined || info.networks[name]?.local !== false) return undefined;
  }
  return { testTimeout: 4 * BLOCK_MS, hookTimeout: 20 * BLOCK_MS };
}

/**
 * Runs the `pact` CLI with `args` (e.g. `["pact", "test"]`) and returns its
 * exit code. Node only (absent on `@pact-toolbox/toolchain-wasm`).
 */
export function runCli(args: readonly string[]): number {
  const fn = native.runCli;
  if (fn === undefined) {
    throw new ToolchainError("runCli requires @pact-toolbox/toolchain on Node (not available in wasm)");
  }
  return guarded(() => fn(args));
}

export interface ProjectNetworkInfo {
  readonly name: string;
  readonly local: boolean;
  readonly networkId: string;
  readonly url: string;
  readonly chains: readonly number[];
  readonly namespace: string | null;
  readonly bindings: Readonly<Record<string, string>>;
}

export interface ProjectInfo {
  readonly root: string;
  readonly name: string;
  readonly homeNamespace: string | null;
  readonly codegenOut: string;
  readonly codegenRuntime: "wasm" | "node";
  readonly contracts: readonly string[];
  readonly networks: Readonly<Record<string, ProjectNetworkInfo>>;
  /** `[test]`: the network JS tests target and the devnet they attach to. */
  readonly test: { readonly network: string | null; readonly node: string | null };
  readonly devSecrets: readonly string[];
}

/**
 * Loads `pact.toml` at or above `root` and returns resolved network metadata,
 * codegen config, contract globs, and development secret keys. Node only.
 */
export function projectInfo(root: string): ProjectInfo {
  const fn = native.projectInfo;
  if (fn === undefined) {
    throw new ToolchainError("projectInfo requires @pact-toolbox/toolchain on Node (not available in wasm)");
  }
  return guarded(() => fn(root)) as ProjectInfo;
}
