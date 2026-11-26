import { execFile } from 'child_process';
import * as path from 'path';
import * as vscode from 'vscode';

/** One entry of `pact test --list --format json`. */
interface ListedUnit {
  file: string;
  path: string | null;
  kind: string;
  line: number;
  end_line: number;
}

/** One unit of `pact test FILE:LINE --format json`. */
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

function pact(server: string, args: string[], cwd: string, token?: vscode.CancellationToken): Promise<RunResult> {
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

  private async run(request: vscode.TestRunRequest, token: vscode.CancellationToken): Promise<void> {
    const run = this.controller.createTestRun(request);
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
    for (const item of units) {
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
}
