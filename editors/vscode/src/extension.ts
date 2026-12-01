import * as vscode from 'vscode';
import {
  Executable,
  LanguageClient,
  Location,
  LanguageClientOptions,
  ServerOptions,
  Position,
  TransportKind,
} from 'vscode-languageclient/node';

import { findPact, INSTALL_COMMAND } from './binary';
import { Repl } from './repl';
import {
  formatGas,
  formatServerStatusMarkdown,
  LspGasReport,
  resolveTaskArgs,
  ServerStatusPayload,
} from './report';
import { pact, PactTests } from './tests';
import { Verification, VerifyResult } from './verification';

let client: LanguageClient | undefined;
let output: vscode.LogOutputChannel;
let status: vscode.StatusBarItem;
let verification: Verification;
let tests: PactTests;
/** The `pact` found by `findPact` for the configured name. */
let resolved: string | undefined;
let version = '';
let lastStatus: ServerStatusPayload | undefined;

class VirtualDocProvider implements vscode.TextDocumentContentProvider {
  private readonly contents = new Map<string, string>();
  private readonly emitter = new vscode.EventEmitter<vscode.Uri>();
  readonly onDidChange = this.emitter.event;

  set(uri: vscode.Uri, text: string): void {
    this.contents.set(uri.toString(), text);
    this.emitter.fire(uri);
  }

  provideTextDocumentContent(uri: vscode.Uri): string {
    return this.contents.get(uri.toString()) ?? '';
  }

  dispose(): void {
    this.emitter.dispose();
  }
}

let syntaxDocs: VirtualDocProvider;
let chainDocs: VirtualDocProvider;

export async function activate(context: vscode.ExtensionContext): Promise<void> {
  output = vscode.window.createOutputChannel('Pact Language Server', { log: true });
  status = vscode.window.createStatusBarItem('pact.status', vscode.StatusBarAlignment.Left, 0);
  status.name = 'Pact';
  status.command = 'pact.showCommands';
  verification = new Verification();
  tests = new PactTests(server);
  syntaxDocs = new VirtualDocProvider();
  chainDocs = new VirtualDocProvider();
  const repl = new Repl(server);
  context.subscriptions.push(
    output,
    status,
    repl,
    tests,
    syntaxDocs,
    chainDocs,
    vscode.workspace.registerTextDocumentContentProvider('pact-syntax', syntaxDocs),
    vscode.workspace.registerTextDocumentContentProvider('pact-chain', chainDocs),
    vscode.window.registerTreeDataProvider('pact.verification', verification),
    vscode.tasks.registerTaskProvider('pact', { provideTasks, resolveTask }),
    vscode.commands.registerCommand('pact.restartServer', restart),
    vscode.commands.registerCommand('pact.reloadWorkspace', reloadWorkspace),
    vscode.commands.registerCommand('pact.serverStatus', showServerStatus),
    vscode.commands.registerCommand('pact.viewSyntaxTree', viewSyntaxTree),
    vscode.commands.registerCommand('pact.gasReport', showGasReport),
    vscode.commands.registerCommand('pact.clearGasReport', () => tests.clearGasReports()),
    vscode.commands.registerCommand('pact.openDeployedModule', openDeployedModule),
    vscode.commands.registerCommand('pact.showReferences', showReferences),
    vscode.commands.registerCommand('pact.showOutput', () => output.show()),
    vscode.commands.registerCommand('pact.showCommands', showCommands),
    vscode.commands.registerCommand('pact.runFile', () => runScript(false)),
    vscode.commands.registerCommand('pact.runAtCursor', () => runScript(true)),
    vscode.commands.registerCommand('pact.verifyModule', verifyModule),
    vscode.commands.registerCommand('pact.checkWorkspace', checkWorkspace),
    vscode.commands.registerCommand('pact.openRepl', () => repl.open()),
    vscode.commands.registerCommand('pact.sendToRepl', () => repl.send()),
    vscode.commands.registerCommand('pact.loadInRepl', () => repl.load()),
    vscode.commands.registerCommand('pact.dev', () => runTerminalWorkflow('Pact Devnet', ['dev'])),
    vscode.commands.registerCommand('pact.deploy', () => runTerminalWorkflow('Pact Deploy', ['deploy'])),
    vscode.commands.registerCommand('pact.codegen', () => runTaskCommand('codegen')),
    vscode.commands.registerCommand('pact.newProject', newProject),
    vscode.workspace.onDidChangeConfiguration((event) => {
      if (event.affectsConfiguration('pact.server.path')) {
        void restart();
      }
    }),
  );
  status.show();
  await start();
}

export async function deactivate(): Promise<void> {
  await stop();
}

function configured(): string {
  const value = vscode.workspace.getConfiguration('pact').get<string>('server.path', 'pact').trim();
  return value === '' ? 'pact' : value;
}

function server(): string {
  return resolved ?? configured();
}

function showStatus(): void {
  const latest = verification.latest();
  const base = version === '' ? 'Pact' : version;
  if (!client) {
    status.text = '$(warning) Pact';
    status.tooltip = 'The Pact language server is not running';
    return;
  }
  if (lastStatus?.indexing) {
    status.text = `$(sync~spin) ${base}`;
  } else if (!latest) {
    status.text = `$(check) ${base}`;
  } else if (latest.result.failed) {
    status.text = `$(error) ${base}: ${latest.result.module} falsified`;
  } else {
    status.text = `$(verified) ${base}: ${latest.result.module} verified`;
  }
  status.tooltip = new vscode.MarkdownString(
    formatServerStatusMarkdown(server(), lastStatus, latest?.result.summary),
  );
}

async function refreshServerStatus(): Promise<ServerStatusPayload | undefined> {
  if (!client) {
    lastStatus = undefined;
    showStatus();
    return undefined;
  }
  try {
    lastStatus = await client.sendRequest<ServerStatusPayload>('pact/serverStatus', {});
  } catch {
    lastStatus = undefined;
  }
  showStatus();
  return lastStatus;
}

async function start(): Promise<void> {
  resolved = await findPact(configured());
  if (!resolved) {
    showStatus();
    await missing();
    return;
  }
  const command = resolved;
  const versionRun = await pact(command, ['--version'], process.cwd());
  // `pact 0.1.0 (Pact 5.4.1)`: the language level is what users compare.
  version = /\((Pact [^)]+)\)/.exec(versionRun.stdout)?.[1] ?? versionRun.stdout.trim();
  const executable: Executable = { command, args: ['lsp'], transport: TransportKind.stdio };
  const serverOptions: ServerOptions = { run: executable, debug: executable };
  const clientOptions: LanguageClientOptions = {
    documentSelector: [
      { scheme: 'file', language: 'pact' },
      { scheme: 'untitled', language: 'pact' },
      { scheme: 'pact-chain', language: 'pact' },
    ],
    // The server also pulls the `pact` section with workspace/configuration;
    // this pushes it again on every change so toggles apply without a restart.
    synchronize: { configurationSection: 'pact' },
    outputChannel: output,
    middleware: {
      executeCommand: async (command, args, next) => {
        const result: unknown = await next(command, args);
        if (command === 'pact.verify' && result && typeof args[0] === 'string') {
          verification.record(vscode.Uri.parse(args[0]), result as VerifyResult);
          showStatus();
        }
        return result;
      },
    },
  };
  const next = new LanguageClient('pact', 'Pact Language Server', serverOptions, clientOptions);
  try {
    await next.start();
    client = next;
    await refreshServerStatus();
  } catch (error) {
    const reason = error instanceof Error ? error.message : String(error);
    output.error(`Could not start \`${command} lsp\`: ${reason}`);
    const choice = await vscode.window.showErrorMessage(
      `Could not start the Pact language server (\`${command} lsp\`). Check pact.server.path.`,
      'Open Settings',
      'Show Output',
    );
    if (choice === 'Open Settings') {
      await vscode.commands.executeCommand('workbench.action.openSettings', 'pact.server.path');
    } else if (choice === 'Show Output') {
      output.show();
    }
  }
  showStatus();
}

async function missing(): Promise<void> {
  const choice = await vscode.window.showErrorMessage(
    `\`${configured()}\` was not found on PATH or in Cargo's bin directory. The Pact extension needs it for the language server, tests and the REPL.`,
    'Install with Cargo',
    'Open Settings',
  );
  if (choice === 'Install with Cargo') {
    const terminal = vscode.window.createTerminal({ name: 'Install pact' });
    terminal.show();
    terminal.sendText(INSTALL_COMMAND);
    const done = vscode.window.onDidCloseTerminal((t) => {
      if (t === terminal) {
        done.dispose();
        void restart();
      }
    });
    void vscode.window.showInformationMessage('Close the "Install pact" terminal when cargo has finished to start the server.');
  } else if (choice === 'Open Settings') {
    await vscode.commands.executeCommand('workbench.action.openSettings', 'pact.server.path');
  }
}

function activePact(): vscode.TextEditor | undefined {
  if (!client) {
    void missing();
    return undefined;
  }
  const editor = vscode.window.activeTextEditor;
  if (!editor || editor.document.languageId !== 'pact') {
    void vscode.window.showInformationMessage('Open a Pact file first.');
    return undefined;
  }
  return editor;
}

/** The whole script, or the transaction or expectation at the cursor. */
async function runScript(atCursor: boolean): Promise<void> {
  const editor = activePact();
  if (!editor) {
    return;
  }
  const args: unknown[] = [editor.document.uri.toString()];
  if (atCursor) {
    args.push(editor.selection.active.line);
  }
  await vscode.commands.executeCommand('pact.run', ...args);
}

/** Verifies the module around the cursor, or one picked from the file's modules. */
async function verifyModule(): Promise<void> {
  const editor = activePact();
  if (!editor) {
    return;
  }
  const symbols =
    (await vscode.commands.executeCommand<vscode.DocumentSymbol[]>(
      'vscode.executeDocumentSymbolProvider',
      editor.document.uri,
    )) ?? [];
  const modules = symbols.filter((s) => s.kind === vscode.SymbolKind.Module);
  let module = modules.find((m) => m.range.contains(editor.selection.active))?.name;
  if (!module && modules.length > 0) {
    module = modules.length === 1 ? modules[0].name : await vscode.window.showQuickPick(modules.map((m) => m.name));
  }
  if (!module) {
    void vscode.window.showInformationMessage('This file declares no module to verify.');
    return;
  }
  await vscode.window.withProgress(
    { location: vscode.ProgressLocation.Window, title: `Verifying ${module}` },
    () => Promise.resolve(vscode.commands.executeCommand('pact.verify', editor.document.uri.toString(), module)),
  );
  await vscode.commands.executeCommand('pact.verification.focus');
}

async function reloadWorkspace(): Promise<void> {
  if (!client) {
    await restart();
    return;
  }
  await vscode.window.withProgress(
    { location: vscode.ProgressLocation.Window, title: 'Reloading Pact workspace' },
    async () => {
      await client?.sendRequest('pact/reloadWorkspace', {});
      await refreshServerStatus();
    },
  );
  void vscode.window.showInformationMessage('Pact workspace reloaded.');
}

async function showServerStatus(): Promise<void> {
  const info = await refreshServerStatus();
  if (!info) {
    void vscode.window.showWarningMessage('The Pact language server is not running.');
    return;
  }
  void vscode.window.showInformationMessage(
    `Pact LSP ${info.version}: ${info.files} files (${info.openFiles} open), ${info.packages} packages, ${info.cachedAnalyses} cached analyses (${info.analysisRuns} runs).`,
  );
}

async function viewSyntaxTree(): Promise<void> {
  const editor = activePact();
  if (!editor || !client) {
    return;
  }
  const tree = await client.sendRequest<string | null>('pact/syntaxTree', {
    textDocument: { uri: editor.document.uri.toString() },
  });
  if (!tree) {
    void vscode.window.showInformationMessage('No syntax tree available for this document.');
    return;
  }
  const uri = vscode.Uri.parse(`pact-syntax:${editor.document.fileName}.cst`);
  syntaxDocs.set(uri, tree);
  const doc = await vscode.workspace.openTextDocument(uri);
  await vscode.window.showTextDocument(doc, { viewColumn: vscode.ViewColumn.Beside, preview: true });
}

async function showGasReport(): Promise<void> {
  const editor = activePact();
  if (!editor || !client) {
    return;
  }
  const report = await vscode.window.withProgress(
    { location: vscode.ProgressLocation.Window, title: 'Profiling Pact gas' },
    () =>
      client!.sendRequest<LspGasReport>('pact/gasReport', {
        textDocument: { uri: editor.document.uri.toString() },
      }),
  );
  tests.setGasReport(
    editor.document.uri,
    report.forms.map((f) => ({
      line: f.line + 1,
      end_line: f.endLine + 1,
      gas: f.gas,
      milligas: f.milligas,
    })),
  );
  const summary = report.error
    ? `Gas report error: ${report.error}`
    : `Gas report: ${formatGas(report.totalGas, report.totalMilligas)} across ${report.forms.length} forms (${report.passed} passed, ${report.failed} failed).`;
  if (report.ok) {
    void vscode.window.showInformationMessage(summary, 'Clear').then((c) => {
      if (c === 'Clear') {
        tests.clearGasReports();
      }
    });
  } else {
    void vscode.window.showWarningMessage(summary);
  }
}

async function openDeployedModule(): Promise<void> {
  if (!client) {
    void missing();
    return;
  }
  const moduleName = await vscode.window.showInputBox({
    prompt: 'Deployed module name (e.g. coin or free.my-token)',
    placeHolder: 'coin',
  });
  if (!moduleName?.trim()) {
    return;
  }
  const trimmed = moduleName.trim();
  const dot = trimmed.indexOf('.');
  const namespace = dot >= 0 ? trimmed.slice(0, dot) : undefined;
  const cwd = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath ?? process.cwd();
  const res = await pact(server(), ['query', 'describe-module', trimmed], cwd);
  const code = res.stdout.trim();
  if (!code || res.code !== 0) {
    void vscode.window.showErrorMessage(res.stderr.trim() || `Could not fetch module ${trimmed}.`);
    return;
  }
  const uri = vscode.Uri.parse(`pact-chain:/${trimmed}.pact`);
  chainDocs.set(uri, code);
  await client.sendNotification('pact/openModule', {
    textDocument: { uri: uri.toString(), languageId: 'pact', version: 1, text: code },
    ...(namespace ? { namespace } : {}),
  });
  const doc = await vscode.workspace.openTextDocument(uri);
  await vscode.window.showTextDocument(doc, { preview: true });
}

function runTerminalWorkflow(title: string, args: string[]): void {
  const cwd = vscode.workspace.workspaceFolders?.[0]?.uri.fsPath;
  const terminal = vscode.window.createTerminal({ name: title, cwd });
  terminal.show();
  terminal.sendText(`${server()} ${args.join(' ')}`);
}

async function runTaskCommand(command: string): Promise<void> {
  const tasks = await vscode.tasks.fetchTasks({ type: 'pact' });
  const matching = tasks.filter((t) => t.definition.command === command);
  if (matching.length === 0) {
    void vscode.window.showInformationMessage('Open a Pact workspace folder first.');
    return;
  }
  for (const task of matching) {
    await vscode.tasks.executeTask(task);
  }
}

async function newProject(): Promise<void> {
  const name = await vscode.window.showInputBox({
    prompt: 'New Pact project name',
    placeHolder: 'my-pact-app',
  });
  if (!name?.trim()) {
    return;
  }
  runTerminalWorkflow('Pact New Project', ['new', name.trim()]);
}

interface PactTaskDefinition extends vscode.TaskDefinition {
  command: string;
  args?: string[];
}

function problemMatchersFor(command: string): string[] {
  switch (command) {
    case 'check':
      return ['$pact'];
    case 'test':
      return ['$pact-test'];
    case 'verify':
      return ['$pact-verify'];
    case 'run':
      return ['$pact-run'];
    default:
      return [];
  }
}

/** `pact check`, `pact test`, `pact fmt`, `pact codegen`, etc. for each workspace folder. */
function provideTasks(): vscode.Task[] {
  const tasks: vscode.Task[] = [];
  for (const folder of vscode.workspace.workspaceFolders ?? []) {
    tasks.push(
      resolveTask(new vscode.Task({ type: 'pact', command: 'check' }, folder, 'check', 'pact')),
      resolveTask(new vscode.Task({ type: 'pact', command: 'test' }, folder, 'test', 'pact')),
      resolveTask(new vscode.Task({ type: 'pact', command: 'test', args: ['--gas-report'] }, folder, 'test --gas-report', 'pact')),
      resolveTask(new vscode.Task({ type: 'pact', command: 'test', args: ['--coverage'] }, folder, 'test --coverage', 'pact')),
      resolveTask(new vscode.Task({ type: 'pact', command: 'fmt', args: ['--check'] }, folder, 'fmt --check', 'pact')),
      resolveTask(new vscode.Task({ type: 'pact', command: 'codegen' }, folder, 'codegen', 'pact')),
    );
  }
  return tasks;
}

function resolveTask(task: vscode.Task): vscode.Task {
  const definition = task.definition as PactTaskDefinition;
  const folder = typeof task.scope === 'object' ? task.scope : undefined;
  const args = resolveTaskArgs(definition.command, definition.args);
  const resolvedTask = new vscode.Task(
    definition,
    task.scope ?? vscode.TaskScope.Workspace,
    task.name,
    'pact',
    new vscode.ProcessExecution(server(), args, { cwd: folder?.uri.fsPath }),
    problemMatchersFor(definition.command),
  );
  if (definition.command === 'test') {
    resolvedTask.group = vscode.TaskGroup.Test;
  }
  return resolvedTask;
}

/** `pact check` over every workspace folder, its findings in Problems. */
async function checkWorkspace(): Promise<void> {
  await runTaskCommand('check');
}

async function showCommands(): Promise<void> {
  const picks: (vscode.QuickPickItem & { command: string })[] = [
    { label: '$(play) Run File', command: 'pact.runFile' },
    { label: '$(debug-alt-small) Run Transaction or Test at Cursor', command: 'pact.runAtCursor' },
    { label: '$(flame) Show Gas Report', command: 'pact.gasReport' },
    { label: '$(verified) Verify Module', command: 'pact.verifyModule' },
    { label: '$(checklist) Check Workspace', command: 'pact.checkWorkspace' },
    { label: '$(terminal) Open REPL', command: 'pact.openRepl' },
    { label: '$(server-environment) Start Devnet (pact dev)', command: 'pact.dev' },
    { label: '$(cloud-upload) Deploy Project (pact deploy)', command: 'pact.deploy' },
    { label: '$(code) Generate TypeScript Bindings (pact codegen)', command: 'pact.codegen' },
    { label: '$(list-tree) View Syntax Tree', command: 'pact.viewSyntaxTree' },
    { label: '$(info) Server Status', command: 'pact.serverStatus' },
    { label: '$(sync) Reload Workspace', command: 'pact.reloadWorkspace' },
    { label: '$(debug-restart) Restart Language Server', command: 'pact.restartServer' },
    { label: '$(output) Show Language Server Output', command: 'pact.showOutput' },
  ];
  const pick = await vscode.window.showQuickPick(picks, { placeHolder: version === '' ? 'Pact' : version });
  if (pick) {
    await vscode.commands.executeCommand(pick.command);
  }
}

async function showReferences(uri: string, position: Position, locations: Location[]): Promise<void> {
  if (!client) {
    return;
  }
  const convert = client.protocol2CodeConverter;
  await vscode.commands.executeCommand(
    'editor.action.showReferences',
    convert.asUri(uri),
    convert.asPosition(position),
    locations.map((location) => convert.asLocation(location)),
  );
}

async function stop(): Promise<void> {
  const running = client;
  client = undefined;
  lastStatus = undefined;
  if (running) {
    await running.stop();
  }
}

async function restart(): Promise<void> {
  await stop();
  await start();
}
