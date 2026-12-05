import type { SourceLocation } from "@barqjs/arc";
import type { MonacoInlineAnnotation, MonacoLanguageClient } from "@barqjs/arc-monaco";
import type { Problem } from "@barqjs/arc-workbench";
import { createEffect, createMemo, createSignal, untrack } from "@barqjs/core";

import type { OutlineModule } from "./protocol.ts";
import { type CompileTarget, ZK_DIAGNOSTIC_CODES } from "./target.ts";
import { uriOf } from "./workspace.ts";
import { type LazyZkClient, type ZkCompileResult, type ZkSourceInspection, inspectPactZkSource } from "./zk-client.ts";

interface LspRange {
  start: { line: number; character: number };
  end: { line: number; character: number };
}

/** One check of `pact.verify`, as the language server reports it. */
export interface VerifyCheck {
  function: string;
  kind: string;
  /** `verified`, `falsified`, `vacuous`, `invalid-property`, `unknown` or `unsupported`. */
  verdict: string;
  detail: string | null;
  message: string;
  counterexample: Readonly<Record<string, unknown>> | null;
  range: LspRange | null;
}

/** A module's verification, or why it did not run. */
export type Verification =
  | { module: string; path: string; failed: boolean; summary: string; checks: readonly VerifyCheck[] }
  | { module: string; path: string; error: string };

/** `pact/gasReport` of a script. */
export interface GasReport {
  path: string;
  ok: boolean;
  passed: number;
  failed: number;
  error: string | null;
  totalGas: number;
  totalMilligas: number;
  forms: readonly { line: number; endLine: number; gas: number; milligas: number }[];
}

export interface AnalysisOptions {
  client: MonacoLanguageClient;
  zk: LazyZkClient;
  /** Reactive. */
  target: () => CompileTarget;
  /** Reactive: the `.pact` file the analysis is about. */
  file: () => string | undefined;
  /** Reactive: its text. */
  source: () => string;
  /** Reactive: the script gas is measured on. */
  script: () => string | undefined;
  /** Reactive: every problem the workspace has. */
  problems: () => readonly Problem[];
  outline: (text: string) => Promise<readonly OutlineModule[]>;
  read: (path: string) => string | undefined;
}

/** Where a verified check is written, in the editor's one-based lines. */
export function checkLocation(path: string, check: VerifyCheck): SourceLocation | undefined {
  return check.range === null
    ? undefined
    : { uri: uriOf(path), line: check.range.start.line + 1, column: check.range.start.character + 1 };
}

/** Gas of each line the script spent it on, as notes at the end of the line. */
export function gasAnnotations(report: GasReport): MonacoInlineAnnotation[] {
  const byLine = new Map<number, { gas: number; milligas: number }>();
  for (const form of report.forms) {
    const line = form.line + 1;
    const before = byLine.get(line) ?? { gas: 0, milligas: 0 };
    byLine.set(line, { gas: before.gas + form.gas, milligas: before.milligas + form.milligas });
  }
  return [...byLine.entries()]
    .filter(([, spent]) => spent.gas > 0 || spent.milligas > 0)
    .map(([line, spent]) => {
      const label = gasText(spent.gas, spent.milligas);
      return {
        line,
        text: label,
        hover: `Gas: **${label}** (${spent.milligas.toLocaleString("en-US")} milligas)`,
      };
    });
}

export function gasText(gas: number, milligas: number): string {
  return gas > 0 ? `${gas.toLocaleString("en-US")} gas` : `${(milligas / 1000).toFixed(2)} gas`;
}

/**
 * The Analysis panel's state: the target's diagnostics, the circuits and
 * storage of the file in front, `pact.verify` of its modules, and the gas of
 * the last profiled script. Diagnostics follow the language server; the
 * rest is read again by `analyse`.
 */
export function pactAnalysis(options: AnalysisOptions) {
  const [verification, setVerification] = createSignal<readonly Verification[]>([]);
  const [gas, setGas] = createSignal<GasReport | undefined>();
  const [compiled, setCompiled] = createSignal<ZkCompileResult | undefined>();
  const [analysing, setAnalysing] = createSignal(false);
  const [analysedAt, setAnalysedAt] = createSignal<number | undefined>();
  const [failure, setFailure] = createSignal<string | undefined>();

  const diagnostics = createMemo<readonly Problem[]>(() =>
    options.problems().filter((problem) => problem.code !== undefined && ZK_DIAGNOSTIC_CODES.has(problem.code)),
  );

  const inspection = createMemo<ZkSourceInspection | undefined>(() => {
    const path = options.file();
    return path === undefined || options.target() === "kadena"
      ? undefined
      : inspectPactZkSource(path, options.source(), options.target());
  });

  /** What needs a reader's attention: target diagnostics and properties that do not hold. */
  const findings = createMemo(
    () =>
      diagnostics().length +
      verification().reduce(
        (sum, one) =>
          sum +
          ("checks" in one
            ? one.checks.filter((check) => check.verdict === "falsified" || check.verdict === "invalid-property").length
            : 0),
        0,
      ),
  );

  async function verify(path: string): Promise<Verification[]> {
    const text = options.read(path) ?? "";
    const modules = (await options.outline(text)).filter((one) => !one.interface);
    return Promise.all(
      modules.map(async (module): Promise<Verification> => {
        try {
          const ran = await options.client.request<{
            module: string;
            failed: boolean;
            summary: string;
            checks: VerifyCheck[];
          }>(
            "workspace/executeCommand",
            { command: "pact.verify", arguments: [uriOf(path), module.name] },
          );
          return { module: ran.module, path, failed: ran.failed, summary: ran.summary, checks: ran.checks };
        } catch (error) {
          return { module: module.name, path, error: error instanceof Error ? error.message : String(error) };
        }
      }),
    );
  }

  /** Measures the gas `path` spends, form by form. */
  async function measureGas(path: string): Promise<GasReport> {
    const report = await options.client.request<Omit<GasReport, "path">>("pact/gasReport", {
      textDocument: { uri: uriOf(path) },
    });
    const measured = { ...report, path };
    setGas(measured);
    return measured;
  }

  /** Reads the file in front again: verification, gas, and the target's compilation. */
  let running = false;
  let again = false;
  async function analyse(): Promise<void> {
    if (running) {
      again = true;
      return;
    }
    running = true;
    const path = untrack(options.file);
    const script = untrack(options.script);
    const target = untrack(options.target);
    setAnalysing(true);
    setFailure(undefined);
    try {
      const [verified] = await Promise.all([
        path === undefined ? Promise.resolve([]) : verify(path),
        script === undefined ? Promise.resolve(undefined) : measureGas(script),
        path === undefined || target === "kadena"
          ? Promise.resolve(setCompiled(undefined))
          : options.zk.compile(target, path, untrack(options.source)).then(setCompiled),
      ]);
      setVerification(verified);
      setAnalysedAt(Date.now());
    } catch (error) {
      setFailure(error instanceof Error ? error.message : String(error));
    } finally {
      running = false;
      setAnalysing(false);
    }
    if (again) {
      again = false;
      await analyse();
    }
  }

  createEffect(
    () => [options.file(), options.target()] as const,
    () => untrack(() => void analyse()),
  );

  function forget(): void {
    setVerification([]);
    setGas(undefined);
    setCompiled(undefined);
    setAnalysedAt(undefined);
    setFailure(undefined);
  }

  return {
    analyse,
    analysedAt,
    analysing,
    compiled,
    diagnostics,
    failure,
    findings,
    forget,
    gas,
    inspection,
    measureGas,
    verification,
  };
}

export type PactAnalysis = ReturnType<typeof pactAnalysis>;
