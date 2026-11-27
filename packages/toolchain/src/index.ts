import { native } from "#native";

import { guarded } from "./errors.js";
import type {
  CallRequest,
  CallResult,
  CodegenOptions,
  CodegenResult,
  DeployHalt,
  DeployReport,
  DeploySetup,
  DevAccount,
  DevNetwork,
  Diagnostic,
  Formatted,
  HeldKey,
  KeyPair,
  KeyRecordInfo,
  ModuleDescription,
  ModuleList,
  OutlineModule,
  PublicNetwork,
  Review,
  RunResult,
  ScaffoldFile,
  SubmitAnswer,
  Surface,
  TableRows,
  TestUnit,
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
  HeldKey,
  KeyPair,
  KeyRecordInfo,
  ModuleDescription,
  ModuleList,
  OutlineModule,
  OutputLine,
  Position,
  PublicNetwork,
  RawInspected,
  Review,
  RunResult,
  ScaffoldFile,
  Shown,
  SourceSpan,
  StepProgress,
  SubmitAnswer,
  Surface,
  SurfaceDef,
  TableRows,
  TestResult,
  TestUnit,
} from "./native.js";

/** A workspace of in-memory files with a REPL, checker, in-process network, deploy engine and codegen. */
export class Playground {
  readonly #inner: InstanceType<typeof native.Playground>;

  constructor() {
    this.#inner = guarded(() => new native.Playground());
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

  deployAnswer(response: string): DeployHalt {
    return guarded(() => this.#inner.deployAnswer(response));
  }

  deploySetup(): DeploySetup {
    return guarded(() => this.#inner.deploySetup());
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

  local(request: string, preflight = false): Record<string, unknown> {
    return guarded(() => this.#inner.local(request, preflight));
  }

  submit(request: string, response: string): SubmitAnswer {
    return guarded(() => this.#inner.submit(request, response));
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

  constructor() {
    this.#inner = guarded(() => new native.LanguageServer());
  }

  handle(message: string | Record<string, unknown>): readonly unknown[] {
    return guarded(() => this.#inner.handle(message));
  }

  idle(): readonly unknown[] {
    return guarded(() => this.#inner.idle());
  }
}

/** A development wallet holding local dev accounts and opened keystore records, gated in Rust. */
export class DevWallet {
  readonly #inner: InstanceType<typeof native.DevWallet>;

  constructor(local = "development") {
    this.#inner = guarded(() => new native.DevWallet(local));
  }

  allowNetwork(network: string, on: boolean): void {
    guarded(() => this.#inner.allowNetwork(network, on));
  }

  holdDevAccounts(accounts: readonly DevAccount[]): readonly HeldKey[] {
    return guarded(() => this.#inner.holdDevAccounts(accounts));
  }

  unlock(record: string, passphrase: string): KeyRecordInfo {
    return guarded(() => this.#inner.unlock(record, passphrase));
  }

  held(): readonly HeldKey[] {
    return guarded(() => this.#inner.held());
  }

  review(request: string): readonly Review[] {
    return guarded(() => this.#inner.review(request));
  }

  sign(request: string, approved: readonly boolean[]): string {
    return guarded(() => this.#inner.sign(request, approved));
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

export function keygen(): KeyPair {
  return guarded(() => native.keygen());
}

export function sealKey(name: string, secret: string, passphrase: string): string {
  return guarded(() => native.sealKey(name, secret, passphrase));
}

export function keyRecord(record: string): KeyRecordInfo {
  return guarded(() => native.keyRecord(record));
}

export function takePanic(): string | null {
  return guarded(() => native.takePanic());
}

export function version(): string {
  return guarded(() => native.version());
}
