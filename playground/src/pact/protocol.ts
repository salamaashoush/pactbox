/** What the session worker answers, as `kda-pact-wasm` returns it. */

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
}

export type Method = keyof Methods;
export type Params<M extends Method> = Methods[M][0];
export type Result<M extends Method> = Methods[M][1];

export type SessionRequest = {
  [M in Method]: { id: number; method: M; params: Params<M> };
}[Method];

export type SessionReply = { id: number; result: unknown } | { id: number; stopped: string };
