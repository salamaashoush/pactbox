import { execFile } from 'child_process';
import { mkdtemp, readFile, rm } from 'fs/promises';
import * as os from 'os';
import * as path from 'path';
import * as vscode from 'vscode';

import { addLcov, FileCoverage } from './coverage';

/** One entry of `pact test --list --format json`. */
interface ListedUnit {
  file: string;
  path: string | null;
  kind: string;
  line: number;
  end_line: number;
}

/** One unit of `pact test FILE[:LINE] --format json`. */
interface RunUnit {
  path: string | null;
  kind: string;
  line: number;
  status: 'passed' | 'failed' | 'error';
  failures: string[];
  error: string | null;
}

interface RunResult {
  stdout: string;
  stderr: string;
  code: number | null;
}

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

/**
 * The scripts' transactions and expectations in the Test Explorer, listed
 * and run through `pact test`: each unit runs alone with the forms before
 * it as setup (`pact test FILE:LINE`).
 */
export class PactTests implements vscode.Disposable {
  private readonly controller: vscode.TestController;
  private readonly disposables: vscode.Disposable[] = [];
  private readonly details = new WeakMap<vscode.FileCoverage, vscode.FileCoverageDetail[]>();

  constructor(private readonly server: () => string) {
    this.controller = vscode.tests.createTestController('pact', 'Pact');
    this.controller.resolveHandler = async (item) => {
      if (item) {
        await this.refresh(item.uri!);
      } else {
        await this.discover();
      }
    };
    this.controller.refreshHandler = () => this.discover();
    this.controller.createRunProfile('Run', vscode.TestRunProfileKind.Run, (request, token) => this.run(request, token), true);
    const coverage = this.controller.createRunProfile(
      'Run with Coverage',
      vscode.TestRunProfileKind.Coverage,
      (request, token) => this.runWithCoverage(request, token),
      true,
    );
    coverage.loadDetailedCoverage = async (_run, file) => this.details.get(file) ?? [];
    const watcher = vscode.workspace.createFileSystemWatcher('**/*.repl');
    this.disposables.push(
      this.controller,
      watcher,
      watcher.onDidCreate((uri) => this.refresh(uri)),
      watcher.onDidChange((uri) => this.refresh(uri)),
      watcher.onDidDelete((uri) => this.controller.items.delete(uri.toString())),
      vscode.workspace.onDidSaveTextDocument((doc) => {
        if (doc.uri.fsPath.endsWith('.repl')) {
          void this.refresh(doc.uri);
        }
      }),
    );
  }

  dispose(): void {
    for (const d of this.disposables) {
      d.dispose();
    }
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
  }

  /** The units a request selects, file items expanded, exclusions dropped. */
  private selected(request: vscode.TestRunRequest): vscode.TestItem[] {
    const queue: vscode.TestItem[] = [];
    if (request.include) {
      queue.push(...request.include);
    } else {
      this.controller.items.forEach((item) => queue.push(item));
    }
    const units: vscode.TestItem[] = [];
    while (queue.length > 0) {
      const item = queue.shift()!;
      if (request.exclude?.includes(item)) {
        continue;
      }
      if (item.range) {
        units.push(item);
      } else {
        item.children.forEach((child) => queue.push(child));
      }
    }
    return units;
  }

  private async run(request: vscode.TestRunRequest, token: vscode.CancellationToken): Promise<void> {
    const run = this.controller.createTestRun(request);
    for (const item of this.selected(request)) {
      if (token.isCancellationRequested) {
        run.skipped(item);
        continue;
      }
      await this.runUnit(run, item, token);
    }
    run.end();
  }

  /** Runs one unit, and for a transaction marks its tests from its result. */
  private async runUnit(run: vscode.TestRun, item: vscode.TestItem, token: vscode.CancellationToken): Promise<void> {
    const uri = item.uri!;
    const line = item.range!.start.line + 1;
    run.started(item);
    const document = vscode.workspace.textDocuments.find((d) => d.uri.toString() === uri.toString());
    if (document?.isDirty) {
      await document.save();
    }
    const started = Date.now();
    const result = await pact(this.server(), ['test', `${uri.fsPath}:${line}`, '--format', 'json'], this.cwd(uri), token);
    const elapsed = Date.now() - started;
    let unit: RunUnit | undefined;
    try {
      unit = (JSON.parse(result.stdout) as { units: RunUnit[] }).units[0];
    } catch {
      run.errored(item, new vscode.TestMessage(result.stderr.trim() || 'pact test produced no report'), elapsed);
      return;
    }
    run.appendOutput(result.stdout.replace(/\n/g, '\r\n'));
    switch (unit.status) {
      case 'passed':
        run.passed(item, elapsed);
        item.children.forEach((child) => run.passed(child));
        break;
      case 'failed':
        run.failed(
          item,
          unit.failures.map((f) => new vscode.TestMessage(f)),
          elapsed,
        );
        break;
      case 'error':
        run.errored(item, new vscode.TestMessage(unit.error ?? 'error'), elapsed);
        break;
    }
  }

  /**
   * Runs the scripts holding the selected units whole, since `pact test
   * --coverage` measures whole files, and shows the summed coverage. Each
   * run writes its report into a directory of its own.
   */
  private async runWithCoverage(request: vscode.TestRunRequest, token: vscode.CancellationToken): Promise<void> {
    const run = this.controller.createTestRun(request);
    const units = this.selected(request);
    const scripts = new Map<string, vscode.TestItem[]>();
    for (const item of units) {
      const key = item.uri!.toString();
      scripts.set(key, [...(scripts.get(key) ?? []), item]);
    }
    const files = new Map<string, FileCoverage>();
    for (const [key, items] of scripts) {
      if (token.isCancellationRequested) {
        items.forEach((item) => run.skipped(item));
        continue;
      }
      const uri = vscode.Uri.parse(key);
      const document = vscode.workspace.textDocuments.find((d) => d.uri.toString() === key);
      if (document?.isDirty) {
        await document.save();
      }
      items.forEach((item) => run.started(item));
      const out = await mkdtemp(path.join(os.tmpdir(), 'pact-coverage-'));
      try {
        const result = await pact(this.server(), ['test', '--coverage', '--format', 'json', uri.fsPath], out, token);
        this.report(run, items, result);
        const lcov = await readFile(path.join(out, 'coverage', 'lcov.info'), 'utf8').catch(() => undefined);
        if (lcov !== undefined) {
          addLcov(lcov, path.dirname(uri.fsPath), files);
        }
      } finally {
        await rm(out, { recursive: true, force: true });
      }
    }
    for (const [file, data] of files) {
      const coverage = toVscode(vscode.Uri.file(file), data);
      this.details.set(coverage.coverage, coverage.details);
      run.addCoverage(coverage.coverage);
    }
    run.end();
  }

  /** Marks each selected unit from a whole script's report, by line. */
  private report(run: vscode.TestRun, items: vscode.TestItem[], result: RunResult): void {
    let units: RunUnit[];
    try {
      units = (JSON.parse(result.stdout) as { units: RunUnit[] }).units;
    } catch {
      const message = new vscode.TestMessage(result.stderr.trim() || 'pact test produced no report');
      items.forEach((item) => run.errored(item, message));
      return;
    }
    run.appendOutput(result.stdout.replace(/\n/g, '\r\n'));
    for (const item of items) {
      const line = item.range!.start.line + 1;
      const unit = units.find((u) => u.line === line);
      if (!unit) {
        // A transaction is no unit of its own in a whole-file report; it
        // passes when every unit inside it does.
        const inside = units.filter((u) => u.line >= line && u.line <= item.range!.end.line + 1);
        if (inside.length > 0 && inside.every((u) => u.status === 'passed')) {
          run.passed(item);
        } else if (inside.length > 0) {
          run.failed(item, inside.flatMap((u) => u.failures.concat(u.error ?? [])).map((m) => new vscode.TestMessage(m)));
        } else {
          run.skipped(item);
        }
        continue;
      }
      switch (unit.status) {
        case 'passed':
          run.passed(item);
          break;
        case 'failed':
          run.failed(item, unit.failures.map((f) => new vscode.TestMessage(f)));
          break;
        case 'error':
          run.errored(item, new vscode.TestMessage(unit.error ?? 'error'));
          break;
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
