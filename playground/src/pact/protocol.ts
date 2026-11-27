/** What the session worker answers, as `kda-pact-wasm` returns it. */

import type { JsonSchema, SchemaValue } from "@barqjs/arc";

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
}

export interface Diagnostic {
  severity: "error" | "warning";
  kind: "syntax" | "shadowing" | "lowering" | "not-checked" | "type";
  message: string;
  span: SourceSpan;
}

export type Formatted = { text: string } | { error: string; line: number; col: number };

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
  { namespace: string | null; ok: boolean; outcomes: DeployOutcome[] } | { error: string };

export interface DevAccount {
  name: string;
  account: string;
  public: string;
  secret: string;
}

/** The in-browser network: its accounts, its chains, and the project whose local network it is. */
export type DevNetwork =
  { accounts: DevAccount[]; chains: number[]; project: string | null } | { error: string };

export type Scaffold = { path: string; contents: string }[] | { error: string };

/** A command result as `/local` and `/poll` answer, or why there is none. */
export type ChainResult = Record<string, unknown> | { error: string };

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
  | { kind: "object"; entries: { key: string; value: RawInspected }[]; tag?: string }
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

/** A result and its events as Pact shows them. */
export interface Shown {
  value: string | null;
  inspected: RawInspected | null;
  error: string | null;
  events: { name: string; params: string[]; inspected: RawInspected[] }[];
  gas: number;
}

export type CallAnswer =
  | {
      code: string;
      /** The call with each value written in place, as Pact shows it. */
      call: string;
      data: Record<string, unknown>;
      result: Record<string, unknown>;
      shown: Shown;
    }
  | { error: string };

export type ModuleList = { modules: string[] } | { error: string };

export type ModuleSource =
  { name: string; hash: string; code: string } | { absent: true } | { error: string };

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
  docs: string | null;
  meta: string | null;
  requires: string[];
  /** The capabilities it acquires with `with-capability`: what a signer scopes to. */
  acquires: string[];
  line: number;
}

/** A page of a table's rows, each field as `show` renders its value. */
export type TableRows =
  { total: number; rows: { key: string; fields: Record<string, string> }[] } | { error: string };

/** A file's modules as the language server reads them. */
export interface OutlineModule {
  name: string;
  interface: boolean;
  governance: string | null;
  implements: string[];
  defs: { name: string; kind: SurfaceDef["kind"]; head: string; line: number }[];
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
  deploy: [[network: string], DeployReport];
  deploySetup: [[], DeploySetup];
  devAccounts: [[], DevNetwork];
  scaffold: [[name: string], Scaffold];
  plan: [[network: string], DeployReport];
  resetNetwork: [[], null];
  local: [[request: string, preflight: boolean], ChainResult];
  send: [[request: string], ChainResult];
  poll: [[chain: number, keys: string[]], Record<string, unknown>];
  modules: [[chain: number], ModuleList];
  describe: [[chain: number, name: string], ModuleSource];
  surface: [[chain: number, name: string], Surface];
  outline: [[text: string], OutlineModule[]];
  rows: [[chain: number, module: string, table: string, offset: number, limit: number], TableRows];
  call: [[request: CallRequest], CallAnswer];
}

export type Method = keyof Methods;
export type Params<M extends Method> = Methods[M][0];
export type Result<M extends Method> = Methods[M][1];

export type SessionRequest = {
  [M in Method]: { id: number; method: M; params: Params<M> };
}[Method];

export type SessionReply =
  | { id: number; result: unknown }
  | { id: number; stopped: string }
  | { id: number; progress: unknown };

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
        usable: boolean;
        reason: string | null;
      }[];
      signers: Record<
        string,
        { name: string; source: string; public: string | null; error: string | null }[]
      >;
    }
  | { error: string };
