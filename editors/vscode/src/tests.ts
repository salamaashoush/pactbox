import { execFile } from 'child_process';
import { readFile } from 'fs/promises';
import * as path from 'path';
import * as vscode from 'vscode';

import { addLcov, FileCoverage } from './coverage';
import {
  formatGas,
  formatHumanOutput,
  GasCallEntry,
  ParsedTestReport,
  parseTestReport,
  ReportFailure,
  ReportTestCase,
  RunUnit,
} from './report';

/** One entry of `pact test --list --format json`. */
interface ListedUnit {
  file: string;
  path: string | null;
  kind: string;
  line: number;
  end_line: number;
}

export interface RunResult {
  stdout: string;
  stderr: string;
  code: number | null;
}

const MAX_PARALLEL_FILES = 4;

export function pact(server: string, args: string[], cwd: string, token?: vscode.CancellationToken): Promise<RunResult> {
  return new Promise((resolve) => {
    const child = execFile(server, args, { cwd, maxBuffer: 64 * 1024 * 1024 }, (error, stdout, stderr) => {
      const code = error && typeof error.code === 'number' ? error.code : error ? null : 0;
      resolve({ stdout, stderr, code });
    });
    token?.onCancellationRequested(() => child.kill());
  });
}

function label(unit: ListedUnit): string {
  const name = unit.path ?? `(unnamed ${unit.kind})`;
  const arrow = name.lastIndexOf(' -> ');
  return arrow >= 0 ? name.slice(arrow + 4) : name;
}

function failureToMessage(failure: ReportFailure, fallbackUri: vscode.Uri, fallbackRange?: vscode.Range): vscode.TestMessage {
  const message =
    failure.expected !== null && failure.actual !== null
      ? vscode.TestMessage.diff(failure.message, failure.expected, failure.actual)
      : new vscode.TestMessage(failure.message);
  if (failure.span) {
    const targetUri = failure.span.source ? vscode.Uri.file(failure.span.source) : fallbackUri;
    const startLine = Math.max(failure.span.start.line - 1, 0);
    const endLine = Math.max(failure.span.end.line - 1, startLine);
    message.location = new vscode.Location(
      targetUri,
      new vscode.Range(startLine, failure.span.start.col, endLine, failure.span.end.col),
    );
  } else if (fallbackRange) {
    message.location = new vscode.Location(fallbackUri, fallbackRange);
  }
  return message;
}

/**
 * The scripts' transactions and expectations in the Test Explorer, listed
 * and run through `pact test`:
 * - Batched per-file runs (with up to 4 files in parallel)
 * - Clean human-readable Test Results output
 * - Diff & file-location TestMessages on assertion failures
 * - Continuous Watch mode on save
 * - Coverage and Gas Report profiles with inline editor gas decorations
 */
export class PactTests implements vscode.Disposable {
  private readonly controller: vscode.TestController;
  private readonly disposables: vscode.Disposable[] = [];
  private readonly details = new WeakMap<vscode.FileCoverage, vscode.FileCoverageDetail[]>();
  private readonly refreshTimers = new Map<string, NodeJS.Timeout>();
  private readonly gasDecoration: vscode.TextEditorDecorationType;
  private readonly gasByUri = new Map<string, GasCallEntry[]>();
  private readonly continuousWatches = new Set<{
    request: vscode.TestRunRequest;
    token: vscode.CancellationToken;
    gas: boolean;
  }>();

  constructor(private readonly server: () => string) {
    this.controller = vscode.tests.createTestController('pact', 'Pact');
    this.gasDecoration = vscode.window.createTextEditorDecorationType({
      after: {
        margin: '0 0 0 1.5em',
        color: new vscode.ThemeColor('editorCodeLens.foreground'),
        fontStyle: 'italic',
      },
      isWholeLine: true,
    });

    this.controller.resolveHandler = async (item) => {
      if (item?.uri) {
        await this.refresh(item.uri);
      } else {
        await this.discover();
      }
    };
    this.controller.refreshHandler = () => this.discover();

    const runProfile = this.controller.createRunProfile(
      'Run',
      vscode.TestRunProfileKind.Run,
      (request, token) => this.handleRun(request, token, { coverage: false, gas: false }),
      true,
      undefined,
      true,
    );

    const gasProfile = this.controller.createRunProfile(
      'Run with Gas Report',
      vscode.TestRunProfileKind.Run,
      (request, token) => this.handleRun(request, token, { coverage: false, gas: true }),
      false,
      undefined,
      true,
    );

    const coverage = this.controller.createRunProfile(
      'Run with Coverage',
      vscode.TestRunProfileKind.Coverage,
      (request, token) => this.handleRun(request, token, { coverage: true, gas: false }),
      true,
    );
    coverage.loadDetailedCoverage = async (_run, file) => this.details.get(file) ?? [];

    const watcher = vscode.workspace.createFileSystemWatcher('**/*.repl');
    this.disposables.push(
      this.controller,
      this.gasDecoration,
      runProfile,
      gasProfile,
      coverage,
      watcher,
      watcher.onDidCreate((uri) => this.scheduleRefresh(uri)),
      watcher.onDidChange((uri) => this.scheduleRefresh(uri)),
      watcher.onDidDelete((uri) => {
        this.controller.items.delete(uri.toString());
        this.gasByUri.delete(uri.toString());
      }),
      vscode.workspace.onDidSaveTextDocument((doc) => {
        if (doc.uri.fsPath.endsWith('.repl')) {
          this.scheduleRefresh(doc.uri);
        }
        if (doc.uri.fsPath.endsWith('.pact') || doc.uri.fsPath.endsWith('.repl')) {
          this.triggerContinuousRuns();
        }
      }),
      vscode.window.onDidChangeActiveTextEditor((editor) => {
        if (editor) {
          this.applyGasDecorations(editor);
        }
      }),
    );
  }

  dispose(): void {
    for (const timer of this.refreshTimers.values()) {
      clearTimeout(timer);
    }
    this.refreshTimers.clear();
    this.continuousWatches.clear();
    for (const d of this.disposables) {
      d.dispose();
    }
  }

  /** Renders inline per-form gas annotations (e.g. from `pact/gasReport` or gas profile). */
  setGasReport(uri: vscode.Uri, calls: GasCallEntry[]): void {
    this.gasByUri.set(uri.toString(), calls);
    for (const editor of vscode.window.visibleTextEditors) {
      if (editor.document.uri.toString() === uri.toString()) {
        this.applyGasDecorations(editor);
      }
    }
  }

  clearGasReports(): void {
    this.gasByUri.clear();
    for (const editor of vscode.window.visibleTextEditors) {
      editor.setDecorations(this.gasDecoration, []);
    }
  }

  private applyGasDecorations(editor: vscode.TextEditor): void {
    const calls = this.gasByUri.get(editor.document.uri.toString());
    if (!calls || calls.length === 0) {
      editor.setDecorations(this.gasDecoration, []);
      return;
    }
    // Sum gas per end line so each top-level form displays one crisp annotation.
    const byLine = new Map<number, { gas: number; milligas: number }>();
    for (const c of calls) {
      const lineIdx = Math.max((c.line > 0 ? c.line - 1 : 0), 0);
      const prev = byLine.get(lineIdx) ?? { gas: 0, milligas: 0 };
      byLine.set(lineIdx, { gas: prev.gas + c.gas, milligas: prev.milligas + c.milligas });
    }
    const decorations: vscode.DecorationOptions[] = [];
    for (const [lineIdx, entry] of byLine) {
      if (lineIdx >= editor.document.lineCount) {
        continue;
      }
      const line = editor.document.lineAt(lineIdx);
      decorations.push({
        range: new vscode.Range(lineIdx, line.text.length, lineIdx, line.text.length),
        renderOptions: {
          after: {
            contentText: `  ${formatGas(entry.gas, entry.milligas)}`,
          },
        },
      });
    }
    editor.setDecorations(this.gasDecoration, decorations);
  }

  private scheduleRefresh(uri: vscode.Uri): void {
    const key = uri.toString();
    const existing = this.refreshTimers.get(key);
    if (existing) {
      clearTimeout(existing);
    }
    const timer = setTimeout(() => {
      this.refreshTimers.delete(key);
      void this.refresh(uri);
    }, 150);
    this.refreshTimers.set(key, timer);
  }

  private triggerContinuousRuns(): void {
    for (const watch of [...this.continuousWatches]) {
      if (watch.token.isCancellationRequested) {
        this.continuousWatches.delete(watch);
        continue;
      }
      void this.executeRun(watch.request, watch.token, { coverage: false, gas: watch.gas });
    }
  }

  private async handleRun(
    request: vscode.TestRunRequest,
    token: vscode.CancellationToken,
    opts: { coverage: boolean; gas: boolean },
  ): Promise<void> {
    if (request.continuous && !opts.coverage) {
      const entry = { request, token, gas: opts.gas };
      this.continuousWatches.add(entry);
      token.onCancellationRequested(() => this.continuousWatches.delete(entry));
      await this.executeRun(request, token, opts);
      return;
    }
    await this.executeRun(request, token, opts);
  }

  private async discover(): Promise<void> {
    const files = await vscode.workspace.findFiles('**/*.repl', '**/{node_modules,target,.git}/**');
    await Promise.all(files.map((uri) => this.refresh(uri)));
  }

  private cwd(uri: vscode.Uri): string {
    return vscode.workspace.getWorkspaceFolder(uri)?.uri.fsPath ?? path.dirname(uri.fsPath);
  }

  /** Lists the units of one script, transactions holding their tests. */
  private async refresh(uri: vscode.Uri): Promise<void> {
    const existing = this.controller.items.get(uri.toString());
    if (existing) {
      existing.busy = true;
    }
    try {
      const result = await pact(this.server(), ['test', '--list', '--format', 'json', uri.fsPath], this.cwd(uri));
      let units: ListedUnit[];
      try {
        units = JSON.parse(result.stdout) as ListedUnit[];
      } catch {
        return;
      }
      const file = this.controller.createTestItem(uri.toString(), path.basename(uri.fsPath), uri);
      let transaction: { item: vscode.TestItem; end: number } | undefined;
      for (const unit of units) {
        const item = this.controller.createTestItem(`${uri.toString()}#${unit.line}`, label(unit), uri);
        item.range = new vscode.Range(unit.line - 1, 0, unit.end_line - 1, 0);
        if (unit.kind === 'transaction') {
          file.children.add(item);
          transaction = { item, end: unit.end_line };
        } else if (transaction && unit.line <= transaction.end) {
          transaction.item.children.add(item);
        } else {
          file.children.add(item);
        }
      }
      this.controller.items.add(file);
    } finally {
      const current = this.controller.items.get(uri.toString());
      if (current) {
        current.busy = false;
      }
    }
  }

  /** Collects every leaf and transaction item requested, grouped by file URI. */
  private groupByFile(request: vscode.TestRunRequest): Map<string, { wholeFile: boolean; items: vscode.TestItem[] }> {
    const groups = new Map<string, { wholeFile: boolean; items: vscode.TestItem[] }>();
    const roots: vscode.TestItem[] = request.include ? [...request.include] : [];
    if (!request.include) {
      this.controller.items.forEach((item) => roots.push(item));
    }

    const collectAllUnits = (parent: vscode.TestItem, out: vscode.TestItem[]): void => {
      parent.children.forEach((child) => {
        if (request.exclude?.includes(child)) {
          return;
        }
        out.push(child);
        if (child.children.size > 0) {
          collectAllUnits(child, out);
        }
      });
    };

    for (const root of roots) {
      if (request.exclude?.includes(root) || !root.uri) {
        continue;
      }
      const key = root.uri.toString();
      if (!root.range) {
        // Whole file item selected.
        const all: vscode.TestItem[] = [];
        collectAllUnits(root, all);
        const hasExclusions = (request.exclude?.length ?? 0) > 0;
        groups.set(key, { wholeFile: !hasExclusions, items: all });
      } else {
        const prev = groups.get(key) ?? { wholeFile: false, items: [] };
        prev.items.push(root);
        if (root.children.size > 0) {
          collectAllUnits(root, prev.items);
        }
        groups.set(key, prev);
      }
    }
    return groups;
  }

  private async executeRun(
    request: vscode.TestRunRequest,
    token: vscode.CancellationToken,
    opts: { coverage: boolean; gas: boolean },
  ): Promise<void> {
    const run = this.controller.createTestRun(request);
    const groups = [...this.groupByFile(request).entries()];
    const coverageFiles = new Map<string, FileCoverage>();

    // Save dirty files upfront once.
    for (const [key] of groups) {
      const doc = vscode.workspace.textDocuments.find((d) => d.uri.toString() === key);
      if (doc?.isDirty) {
        await doc.save();
      }
    }

    // Run files in bounded parallel batches (serial for coverage because
    // `pact test --coverage` writes to `coverage/lcov.info` in workspace cwd).
    const concurrency = opts.coverage ? 1 : MAX_PARALLEL_FILES;
    let cursor = 0;
    const worker = async (): Promise<void> => {
      while (cursor < groups.length) {
        const [key, group] = groups[cursor++];
        if (token.isCancellationRequested) {
          group.items.forEach((i) => run.skipped(i));
          continue;
        }
        const uri = vscode.Uri.parse(key);
        if (group.wholeFile || opts.coverage) {
          await this.runFileWhole(run, uri, group.items, token, opts, coverageFiles);
        } else {
          // Run only top-level selected items (transactions bring their children).
          const topSelected = group.items.filter((i) => !i.parent || !group.items.includes(i.parent));
          for (const item of topSelected) {
            if (token.isCancellationRequested) {
              run.skipped(item);
              continue;
            }
            await this.runSingleUnit(run, item, token, opts.gas);
          }
        }
      }
    };

    const workers: Promise<void>[] = [];
    for (let i = 0; i < Math.min(concurrency, groups.length); i++) {
      workers.push(worker());
    }
    await Promise.all(workers);

    if (opts.coverage) {
      for (const [file, data] of coverageFiles) {
        const cov = toVscode(vscode.Uri.file(file), data);
        this.details.set(cov.coverage, cov.details);
        run.addCoverage(cov.coverage);
      }
    }
    run.end();
  }

  private async runFileWhole(
    run: vscode.TestRun,
    uri: vscode.Uri,
    items: vscode.TestItem[],
    token: vscode.CancellationToken,
    opts: { coverage: boolean; gas: boolean },
    coverageFiles: Map<string, FileCoverage>,
  ): Promise<void> {
    items.forEach((item) => run.started(item));
    const cwd = this.cwd(uri);
    const args = ['test', '--format', 'json'];
    if (opts.coverage) {
      args.push('--coverage');
    }
    if (opts.gas) {
      args.push('--gas-report');
    }
    args.push(uri.fsPath);

    const started = Date.now();
    const result = await pact(this.server(), args, cwd, token);
    const elapsed = Date.now() - started;
    const parsed = parseTestReport(result.stdout);
    if (!parsed) {
      const msg = new vscode.TestMessage(result.stderr.trim() || 'pact test produced no report');
      items.forEach((item) => run.errored(item, msg, elapsed));
      return;
    }

    run.appendOutput(formatHumanOutput(parsed));
    this.applyParsedReport(run, uri, items, parsed, elapsed);

    if (opts.gas) {
      const fileReport = parsed.files[0];
      if (fileReport?.gas) {
        this.setGasReport(uri, fileReport.gas.calls);
      }
    }

    if (opts.coverage) {
      const lcov = await readFile(path.join(cwd, 'coverage', 'lcov.info'), 'utf8').catch(() => undefined);
      if (lcov !== undefined) {
        addLcov(lcov, cwd, coverageFiles);
      }
    }
  }

  private async runSingleUnit(
    run: vscode.TestRun,
    item: vscode.TestItem,
    token: vscode.CancellationToken,
    gas: boolean,
  ): Promise<void> {
    const uri = item.uri!;
    const line = item.range!.start.line + 1;
    const items = [item];
    item.children.forEach((c) => items.push(c));
    items.forEach((i) => run.started(i));

    const args = ['test', `${uri.fsPath}:${line}`, '--format', 'json'];
    if (gas) {
      args.push('--gas-report');
    }
    const started = Date.now();
    const result = await pact(this.server(), args, this.cwd(uri), token);
    const elapsed = Date.now() - started;
    const parsed = parseTestReport(result.stdout);
    if (!parsed) {
      const msg = new vscode.TestMessage(result.stderr.trim() || 'pact test produced no report');
      items.forEach((i) => run.errored(i, msg, elapsed));
      return;
    }

    run.appendOutput(formatHumanOutput(parsed));
    this.applyParsedReport(run, uri, items, parsed, elapsed);

    if (gas && parsed.files[0]?.gas) {
      this.setGasReport(uri, parsed.files[0].gas.calls);
    }
  }

  private applyParsedReport(
    run: vscode.TestRun,
    uri: vscode.Uri,
    items: vscode.TestItem[],
    parsed: ParsedTestReport,
    fallbackElapsedMs: number,
  ): void {
    const fileReport = parsed.files[0];
    const testsByLine = new Map<number, ReportTestCase>();
    const suitesByLine = new Map<number, { status: string; durationMs: number; error: ReportFailure | null }>();
    if (fileReport) {
      for (const s of fileReport.suites) {
        suitesByLine.set(s.line, {
          status: s.status,
          durationMs: s.duration_us / 1000,
          error: s.error,
        });
        for (const t of s.tests) {
          testsByLine.set(t.line, t);
        }
      }
    }
    const unitsByLine = new Map<number, RunUnit>();
    for (const u of parsed.units) {
      unitsByLine.set(u.line, u);
    }

    for (const item of items) {
      const line = item.range!.start.line + 1;
      const tc = testsByLine.get(line);
      if (tc) {
        const dur = tc.duration_us / 1000;
        switch (tc.status) {
          case 'passed':
            run.passed(item, dur);
            break;
          case 'skipped':
            run.skipped(item);
            break;
          case 'failed':
            run.failed(
              item,
              tc.failure ? failureToMessage(tc.failure, uri, item.range) : new vscode.TestMessage('assertion failed'),
              dur,
            );
            break;
          case 'error':
            run.errored(
              item,
              tc.failure ? failureToMessage(tc.failure, uri, item.range) : new vscode.TestMessage('error'),
              dur,
            );
            break;
        }
        continue;
      }

      const suite = suitesByLine.get(line);
      if (suite) {
        if (suite.status === 'passed') {
          run.passed(item, suite.durationMs);
        } else if (suite.status === 'skipped') {
          run.skipped(item);
        } else if (suite.error) {
          run.errored(item, failureToMessage(suite.error, uri, item.range), suite.durationMs);
        } else {
          // Collect child failures for transaction summary.
          const msgs: vscode.TestMessage[] = [];
          for (const [tLine, child] of testsByLine) {
            if (tLine >= line && tLine <= item.range!.end.line + 1 && child.failure) {
              msgs.push(failureToMessage(child.failure, uri, item.range));
            }
          }
          run.failed(item, msgs.length > 0 ? msgs : [new vscode.TestMessage('transaction failed')], suite.durationMs);
        }
        continue;
      }

      const unit = unitsByLine.get(line);
      if (unit) {
        switch (unit.status) {
          case 'passed':
            run.passed(item, fallbackElapsedMs);
            break;
          case 'failed':
            run.failed(
              item,
              unit.failures.map((f) => {
                const m = new vscode.TestMessage(f);
                m.location = new vscode.Location(uri, item.range!);
                return m;
              }),
              fallbackElapsedMs,
            );
            break;
          case 'error': {
            const m = new vscode.TestMessage(unit.error ?? 'error');
            m.location = new vscode.Location(uri, item.range!);
            run.errored(item, m, fallbackElapsedMs);
            break;
          }
        }
      } else {
        run.skipped(item);
      }
    }
  }
}

function toVscode(uri: vscode.Uri, data: FileCoverage): { coverage: vscode.FileCoverage; details: vscode.FileCoverageDetail[] } {
  const at = (line: number) => new vscode.Position(Math.max(line - 1, 0), 0);
  const branches = new Map<number, vscode.BranchCoverage[]>();
  for (const b of data.branches.values()) {
    branches.set(b.line, [...(branches.get(b.line) ?? []), new vscode.BranchCoverage(b.taken, at(b.line))]);
  }
  const details: vscode.FileCoverageDetail[] = [];
  for (const [line, count] of data.lines) {
    details.push(new vscode.StatementCoverage(count, at(line), branches.get(line) ?? []));
  }
  for (const [name, f] of data.functions) {
    details.push(new vscode.DeclarationCoverage(name, f.count, at(f.line)));
  }
  return { coverage: vscode.FileCoverage.fromDetails(uri, details), details };
}
