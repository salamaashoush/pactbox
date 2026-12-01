import * as path from 'path';

export interface SpanPoint {
  line: number;
  col: number;
}

export interface ReportSpan {
  source: string;
  start: SpanPoint;
  end: SpanPoint;
}

export interface ReportDifference {
  path: string;
  expected: string;
  actual: string;
}

export interface ReportFailure {
  message: string;
  span: ReportSpan | null;
  expected: string | null;
  actual: string | null;
  differences: ReportDifference[];
  error: string | null;
}

export interface ReportTestCase {
  name: string | null;
  path: string | null;
  kind: string;
  line: number;
  end_line: number;
  span: ReportSpan;
  status: 'passed' | 'failed' | 'error' | 'skipped';
  duration_us: number;
  milligas: number | null;
  failure: ReportFailure | null;
}

export interface ReportSuite {
  name: string | null;
  kind: string;
  line: number;
  end_line: number;
  span: ReportSpan;
  status: 'passed' | 'failed' | 'error' | 'skipped';
  duration_us: number;
  milligas: number | null;
  error: ReportFailure | null;
  tests: ReportTestCase[];
}

export interface GasCallEntry {
  line: number;
  end_line: number;
  gas: number;
  milligas: number;
}

export interface FileGasReport {
  total: number;
  milligas: number;
  calls: GasCallEntry[];
}

export interface ReportFile {
  path: string;
  status: string;
  elapsed_ms?: number;
  suites: ReportSuite[];
  gas?: FileGasReport;
}

export interface RunUnit {
  path: string | null;
  kind: string;
  line: number;
  status: 'passed' | 'failed' | 'error';
  failures: string[];
  error: string | null;
  gas?: number;
}

export interface ParsedTestReport {
  files: ReportFile[];
  units: RunUnit[];
}

export interface ServerStatusPayload {
  version: string;
  files: number;
  openFiles: number;
  packages: number;
  indexing: boolean;
  cachedAnalyses: number;
  analysisRuns: number;
}

export interface LspGasForm {
  line: number;
  endLine: number;
  gas: number;
  milligas: number;
}

export interface LspGasReport {
  uri: string;
  ok: boolean;
  passed: number;
  failed: number;
  error: string | null;
  totalGas: number;
  totalMilligas: number;
  forms: LspGasForm[];
}

export function parseTestReport(stdout: string): ParsedTestReport | undefined {
  const trimmed = stdout.trim();
  if (!trimmed) {
    return undefined;
  }
  try {
    const raw = JSON.parse(trimmed) as Partial<ParsedTestReport>;
    return {
      files: Array.isArray(raw.files) ? raw.files : [],
      units: Array.isArray(raw.units) ? raw.units : [],
    };
  } catch {
    return undefined;
  }
}

export function formatGas(gas: number, milligas?: number): string {
  if (gas > 0) {
    return `${gas.toLocaleString('en-US')} gas`;
  }
  if (milligas && milligas > 0) {
    return `${(milligas / 1000).toFixed(2)} gas`;
  }
  return '0 gas';
}

export function formatDurationMs(us: number): string {
  const ms = us / 1000;
  if (ms < 1) {
    return `${Math.round(us)}us`;
  }
  if (ms < 1000) {
    return `${ms.toFixed(1)}ms`;
  }
  return `${(ms / 1000).toFixed(2)}s`;
}

/**
 * Formats a structured `pact test --format json` payload into clean,
 * readable terminal output for VS Code's Test Results panel (with CRLF line
 * endings and clickable `file:line` references).
 */
export function formatHumanOutput(report: ParsedTestReport): string {
  const lines: string[] = [];
  if (report.files.length > 0) {
    for (const file of report.files) {
      const short = path.basename(file.path);
      const gasSuffix = file.gas ? `  [${formatGas(file.gas.total, file.gas.milligas)}]` : '';
      const timeSuffix = file.elapsed_ms !== undefined ? ` (${file.elapsed_ms}ms)` : '';
      lines.push(`${short}${timeSuffix}${gasSuffix}`);
      for (const suite of file.suites) {
        const suiteName = suite.name ?? '(script)';
        const suiteGas = suite.milligas !== null ? `  ${formatGas(Math.round(suite.milligas / 1000), suite.milligas)}` : '';
        lines.push(`  ${suiteName}  ${formatDurationMs(suite.duration_us)}${suiteGas}`);
        if (suite.error) {
          lines.push(`    ERROR: ${suite.error.message}`);
        }
        for (const t of suite.tests) {
          const mark = t.status === 'passed' ? 'PASS' : t.status === 'skipped' ? 'SKIP' : 'FAIL';
          const name = t.name ?? t.path ?? t.kind;
          const gas = t.milligas !== null ? `  ${formatGas(Math.round(t.milligas / 1000), t.milligas)}` : '';
          lines.push(`    [${mark}] ${name} (${formatDurationMs(t.duration_us)}${gas})`);
          if (t.failure) {
            const loc = t.failure.span ? `${t.failure.span.source}:${t.failure.span.start.line}` : `${file.path}:${t.line}`;
            lines.push(`      at ${loc}`);
            lines.push(`      ${t.failure.message}`);
            if (t.failure.expected !== null && t.failure.actual !== null) {
              lines.push(`      expected: ${t.failure.expected}`);
              lines.push(`      actual:   ${t.failure.actual}`);
            }
          }
        }
      }
    }
  } else {
    for (const u of report.units) {
      const mark = u.status === 'passed' ? 'PASS' : u.status === 'failed' ? 'FAIL' : 'ERR ';
      const name = u.path ?? `${u.kind}:${u.line}`;
      lines.push(`[${mark}] ${name}`);
      for (const f of u.failures) {
        lines.push(`  ${f}`);
      }
      if (u.error) {
        lines.push(`  ${u.error}`);
      }
    }
  }
  return lines.join('\r\n') + (lines.length > 0 ? '\r\n' : '');
}

const DOT_DEFAULT_COMMANDS = new Set(['check', 'test', 'fmt']);

/**
 * Computes the CLI arguments for a VS Code `pact` task without corrupting
 * custom `run`, `verify`, `dev`, `deploy`, or `codegen` tasks.
 */
export function resolveTaskArgs(command: string, rawArgs?: string[]): string[] {
  const args = [...(rawArgs ?? [])];
  if (DOT_DEFAULT_COMMANDS.has(command)) {
    const hasPositional = args.some((a, idx) => {
      if (a.startsWith('-')) {
        return false;
      }
      const prev = idx > 0 ? args[idx - 1] : undefined;
      if (prev && /^--(format|filter|junit|gas-model|gas-limit|jobs|reporter)$/.test(prev)) {
        return false;
      }
      return true;
    });
    if (!hasPositional) {
      args.push('.');
    }
  }
  return [command, ...args];
}

export function formatServerStatusMarkdown(command: string, payload?: ServerStatusPayload, verifySummary?: string): string {
  const lines = [`\`${command} lsp\``];
  if (payload) {
    const state = payload.indexing ? 'indexing...' : 'ready';
    lines.push(
      `Status: **${state}** · ${payload.files} files (${payload.openFiles} open) · ${payload.packages} packages · ${payload.cachedAnalyses} cached analyses`,
    );
  }
  if (verifySummary) {
    lines.push(verifySummary);
  }
  return lines.join('\n\n');
}
