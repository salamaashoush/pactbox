/** What the session worker answers, as `pactbox-toolchain-wasm` returns it. */

import type { JsonSchema, SchemaValue } from "@barqjs/arc";
import type { SigningScheme, UnsignedCommand } from "@pactbox/wasm";

export interface Position {
  line: number;
  col: number;
}

export interface SourceSpan {
  source: string;
  start: Position;
  end: Position;
}

export interface OutputLine {
  channel: "print" | "trace";
  text: string;
  span: SourceSpan;
}

export interface TestResult {
  name: string;
  passed: boolean;
  message: string | null;
  span: SourceSpan;
}

export interface RunResult {
  ok: boolean;
  output: OutputLine[];
  error: string | null;
  errorSpan: SourceSpan | null;
  tests: TestResult[];
  coverage: FileCoverage[];
}

export interface CoverageMeasure {
  hit: number;
  total: number;
}

/** What a run reached of one file it loaded, each line zero-based. */
export interface FileCoverage {
  path: string;
  lineStates: { line: number; state: "covered" | "uncovered" | "partial" }[];
  lines: CoverageMeasure;
  functions: CoverageMeasure;
  branches: CoverageMeasure;
}

export interface Diagnostic {
  severity: "error" | "warning";
  kind: "syntax" | "shadowing" | "lowering" | "not-checked" | "type";
  message: string;
  span: SourceSpan;
}

export type Formatted =
  { text: string } | { error: string; line: number; col: number };

export interface TestUnit {
  path: string | null;
  kind: string;
  span: SourceSpan;
}

export type Keypair = { public: string; secret: string } | { error: string };

export type Files = Record<string, string>;

/** What a step did on a chain, as `pact deploy --json` reports it. */
export interface DeployOutcome {
  step: string;
  chain: number;
  status:
    | "skipped"
    | "done"
    | "planned"
    | "deferred"
    | "refused"
    | "failed"
    | "waiting"
    | "sending"
    | "sent";
  action: string;
  detail: string;
  gas: number | null;
  "request-key": string | null;
}

export type DeployReport =
  | { namespace: string | null; ok: boolean; outcomes: DeployOutcome[] }
  | { error: string };

export interface DevAccount {
  name: string;
  account: string;
  /** The public key in hex, as a command's signer names it. */
  public: string;
  secret: string;
  scheme?: SigningScheme;
  /** The key as a keyset holds it: hex for Ed25519, `q` and hex for SLH-DSA. */
  keysetKey?: string;
}

/** The in-browser network: its accounts, its chains, and the project whose local network it is. */
export type DevNetwork =
  | { accounts: DevAccount[]; chains: number[]; project: string | null }
  | { error: string };

export type Scaffold = { path: string; contents: string }[] | { error: string };

export type StarterTemplateId = "todo" | "token" | "nft" | "escrow" | "crowdfund" | "multisig" | "amm";

export interface ScaffoldOptions {
  kind?: "contracts" | "app";
  template?: StarterTemplateId;
  framework?: "react" | "vanilla" | "next";
  bundler?: "vite" | "rsbuild";
  testRunner?: "vitest" | "rstest" | "none";
}

export interface ProjectMeta {
  name: string | null;
  namespace: string | null;
  codegenOut: string;
  codegenRuntime: "wasm" | "node";
  chains: number[];
  hasDependencies: boolean;
}

export type CodegenAnswer =
  | {
      files: Record<string, string>;
      errors: { message: string; file?: string; line?: number; col?: number }[];
    }
  | { error: string };

/** A command result as `/local` and `/poll` answer, or why there is none. */
export type ChainResult = Record<string, unknown> | { error: string };

/** A preview test worker's lease of a network of its own, as the test host's `/lease` answers, without its URL. */
export interface TestLease {
  networkId: string;
  chains: number[];
  homeNamespace: string | null;
  namespace: string | null;
  bindings: Record<string, string>;
  accounts: { name: string; account: string; public: string; secret: string }[];
  capabilities: { snapshot: boolean; time: boolean; mine: boolean };
  baseSnapshot: number;
  generation: number;
}

/**
 * An argument as typed in a form, a value built field by field (each leaf
 * the text typed), or a Pact expression written into the code.
 */
export type CallArg = string | { value: SchemaValue } | { pact: string };

/** A value as the engine describes it for an inspector: integers are their digits. */
export type RawInspected =
  | { kind: "string" | "decimal" | "time"; value: string }
  | { kind: "integer"; value: string }
  | { kind: "boolean"; value: boolean }
  | { kind: "null" }
  | { kind: "list"; items: RawInspected[] }
  | {
      kind: "object";
      entries: { key: string; value: RawInspected }[];
      tag?: string;
    }
  | { kind: "other"; text: string; type?: string };

export interface CallCap {
  name: string;
  args: string[];
}

export interface CallSigner {
  public: string;
  /** None scopes the signature to nothing: it signs for anything. */
  caps: CallCap[];
}

/** A call of a module's function, its arguments read by its types in the engine. */
export interface CallRequest {
  chain: number;
  module: string;
  function: string;
  args: CallArg[];
  mode: "read" | "simulate" | "send";
  sender?: string;
  gasLimit?: number;
  gasPrice?: number;
  ttl?: number;
  signers?: CallSigner[];
}

/** A result and its events as Pact shows them, and where it landed. */
export interface Shown {
  value: string | null;
  inspected: RawInspected | null;
  error: string | null;
  events: { name: string; params: string[]; inspected: RawInspected[] }[];
  gas: number;
  requestKey: string;
  blockHeight: number | null;
}

/** What `build` answers: the call's code, and the unsigned command a wallet signs. */
export type CallBuilt =
  | {
      code: string;
      call: string;
      data: Record<string, unknown>;
      command: UnsignedCommand;
    }
  | { error: string };

export type CallAnswer =
  | {
      code: string;
      /** The call with each value written in place, as Pact shows it. */
      call: string;
      data: Record<string, unknown>;
      shown: Shown;
    }
  | { error: string };

/** A wallet's answer to a sign request: the commands it signed, or why it did not. */
export type SignAnswer = { ok: true; commands: readonly UnsignedCommand[] } | { ok: false; error: string };

export type ModuleList = { modules: string[] } | { error: string };

export type ModuleSource =
  | { name: string; hash: string; code: string }
  | { absent: true }
  | { error: string };

export interface SurfaceDef {
  name: string;
  kind: "defun" | "defcap" | "defconst" | "defschema" | "deftable" | "defpact";
  head: string;
  params: {
    name: string;
    type: string | null;
    inferred: string | null;
    /** The declared or inferred type as a JSON Schema: `{}` where none is known. */
    schema: JsonSchema;
  }[];
  type: string | null;
  inferred: string | null;
  /** Its named parameters and result, as a member list shows it under its name. */
  signature: string | null;
  docs: string | null;
  meta: string | null;
  requires: string[];
  /** The capabilities it acquires with `with-capability`: what a signer scopes to. */
  acquires: string[];
  /** Whether the body writes a table itself; what it calls is not followed. */
  writes: boolean;
  line: number;
}

/** A page of a table's rows, each field as `show` renders its value. */
export type TableRows =
  | { total: number; rows: { key: string; fields: Record<string, string> }[] }
  | { error: string };

/** A file's modules as the language server reads them. */
export interface OutlineModule {
  name: string;
  interface: boolean;
  governance: string | null;
  implements: string[];
  defs: {
    name: string;
    kind: SurfaceDef["kind"];
    head: string;
    line: number;
  }[];
}

export type Surface =
  | {
      name: string;
      interface: boolean;
      hash: string;
      docs: string | null;
      governance: { keyset: string } | { capability: string } | null;
      implements: string[];
      uses: string[];
      checked: boolean;
      defs: SurfaceDef[];
    }
  | { error: string };

interface Methods {
  setFiles: [[files: Files], null];
  runScript: [[path: string], RunResult];
  runUnit: [[path: string, line: number], RunResult];
  eval: [[code: string], RunResult];
  reset: [[], null];
  check: [[path: string, text: string], Diagnostic[]];
  format: [[text: string, repl: boolean, width: number], Formatted];
  listTests: [[path: string, text: string], TestUnit[]];
  isIncomplete: [[code: string], boolean];
  keygen: [[], Keypair];
  builtinDoc: [[name: string], string | null];
  builtinPages: [[], [string, string][]];
  version: [[], string];
  deployBegin: [[network: string], DeployHalt];
  deployAnswer: [[answer: SignAnswer], DeployHalt];
  setSignerKeys: [[keys: Record<string, string>], null];
  remoteDeployBegin: [[request: RemoteDeployRequest], RemoteDeployHalt];
  remoteDeployAnswer: [[answer: RemoteDeployAnswer, nowMs: number], RemoteDeployHalt];
  surfaceFromSource: [
    [name: string, hash: string, code: string, deps: Record<string, string> | null],
    Surface,
  ];
  buildRemoteCall: [
    [
      request: CallRequest,
      code: string,
      networkId: string,
      nowMs: number,
      deps: Record<string, string> | null,
    ],
    RemoteCallBuilt,
  ];
  shownResult: [[resultJson: string], Shown | { error: string }];
  verifySigned: [[command: UnsignedCommand, signed: UnsignedCommand], UnsignedCommand | { error: string }];
  submit: [[command: UnsignedCommand, signed: UnsignedCommand], SubmitAnswer];
  networks: [[], PublicNetwork[]];
  fund: [
    [chain: number, account: string, key: string, amount: string],
    SubmitAnswer,
  ];
  sumDecimals: [[values: string[]], string | null];
  deploySetup: [[], DeploySetup];
  devAccounts: [[], DevNetwork];
  scaffold: [[name: string], Scaffold];
  scaffoldWith: [[name: string, options: ScaffoldOptions], Scaffold];
  codegen: [[options?: { declaredOnly?: boolean; runtime?: "wasm" | "node" }], CodegenAnswer];
  plan: [[network: string], DeployReport];
  resetNetwork: [[], null];
  setPostQuantum: [[on: boolean], null];
  exportChainState: [[], string | null | { error: string }];
  importChainState: [
    [stateJson: string],
    | { graph: string; restoredBlocks: number; restoredTransactions: number }
    | { error: string },
  ];
  local: [[request: string, preflight: boolean], ChainResult];
  localRaw: [
    [chain: number, body: string, preflight: boolean, skipSignatures: boolean],
    ChainResult,
  ];
  sendRaw: [[chain: number, body: string], ChainResult];
  spvRaw: [[chain: number, body: string], string | { error: string }];
  projectMeta: [[], ProjectMeta | null | { error: string }];
  poll: [[chain: number, keys: string[]], Record<string, unknown>];
  testLease: [[worker: string, nowMs: number], TestLease | { error: string }];
  testRequest: [
    [worker: string, method: string, path: string, body: string | null, nowMs: number],
    { status: number; body: string } | { error: string },
  ];
  modules: [[chain: number], ModuleList];
  describe: [[chain: number, name: string], ModuleSource];
  surface: [[chain: number, name: string], Surface];
  outline: [[text: string], OutlineModule[]];
  rows: [
    [
      chain: number,
      module: string,
      table: string,
      offset: number,
      limit: number,
    ],
    TableRows,
  ];
  call: [[request: CallRequest], CallAnswer];
  /** The call unsigned, as the command a wallet signs. */
  build: [[request: CallRequest], CallBuilt];
}

export type Method = keyof Methods;
export type Params<M extends Method> = Methods[M][0];
export type Result<M extends Method> = Methods[M][1];

/** What the session worker serves, the one contract between it and the page. */
export type SessionApi = { [M in Method]: (...args: Params<M>) => Result<M> };

/**
 * Where a deploy a wallet signs stops: each step's progress since the last
 * stop, then the commands it needs signed or its report.
 */
export type DeployHalt =
  | {
      progress: StepProgress[];
      sign: { step: string; chains: number[]; keys: string[]; commands: UnsignedCommand[] };
    }
  | { progress: StepProgress[]; done: DeployReport }
  | { error: string };

/** A public network, as `pactbox-chainweb-version` defines it. */
export interface PublicNetwork {
  id: string;
  /** Chains today. */
  count: number;
  /** Whether the development wallet may be turned on for it: never mainnet. */
  signable: boolean;
}

/** A signed call's result. */
export type SubmitAnswer = { shown: Shown } | { error: string };

/** A deploy step's progress on a chain, as it lands. */
export interface StepProgress {
  step: string;
  chain: number;
  status: "sending" | "sent" | "done" | "failed" | "refused" | "waiting";
  "request-key"?: string;
  detail?: string;
}

/** What a deploy needs settled first: where it goes and who signs. */
export type DeploySetup =
  | {
      networks: {
        name: string;
        kind: "local" | "remote";
        detail: string;
        networkId: string;
        url: string | null;
        chains: number[];
        usable: boolean;
        reason: string | null;
      }[];
      signers: Record<
        string,
        {
          name: string;
          source: string;
          public: string | null;
          error: string | null;
        }[]
      >;
    }
  | { error: string };

export type RemoteDeployNeed =
  | { kind: "local"; chain: number; command: UnsignedCommand; preflight: boolean }
  | { kind: "send"; chain: number; command: UnsignedCommand }
  | { kind: "poll"; chain: number; keys: string[]; waitMs: number }
  | { kind: "sign"; step: string; chains: number[]; keys: string[]; commands: UnsignedCommand[] };

export interface RemoteDeployRequest {
  network: string;
  chains: readonly number[];
  journal?: string;
  genesis?: string;
  dryRun?: boolean;
  nowMs: number;
}

export type RemoteDeployHalt =
  | { records: string[]; progress: StepProgress[]; need: RemoteDeployNeed }
  | { records: string[]; progress: StepProgress[]; done: DeployReport }
  | { error: string };

export type RemoteDeployAnswer =
  | { kind: "local"; ok: true; result: string }
  | { kind: "local"; ok: false; error: string }
  | { kind: "send"; ok: true; keys: string[] }
  | { kind: "send"; ok: false; error: string }
  | { kind: "poll"; ok: true; results: string[] }
  | { kind: "poll"; ok: false; error: string }
  | ({ kind: "sign" } & SignAnswer);

export type RemoteCallBuilt =
  | {
      code: string;
      call: string;
      data: Record<string, unknown>;
      command: UnsignedCommand;
    }
  | { error: string };
