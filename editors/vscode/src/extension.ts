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
import { pact, PactTests } from './tests';
import { Verification, VerifyResult } from './verification';

let client: LanguageClient | undefined;
let output: vscode.LogOutputChannel;
let status: vscode.StatusBarItem;
let verification: Verification;
/** The `pact` found by `findPact` for the configured name. */
let resolved: string | undefined;
let version = '';

export async function activate(context: vscode.ExtensionContext): Promise<void> {
  output = vscode.window.createOutputChannel('Pact Language Server', { log: true });
  status = vscode.window.createStatusBarItem('pact.status', vscode.StatusBarAlignment.Left, 0);
  status.name = 'Pact';
  status.command = 'pact.showCommands';
  verification = new Verification();
  const repl = new Repl(server);
  context.subscriptions.push(
    output,
    status,
    repl,
    new PactTests(server),
    vscode.window.registerTreeDataProvider('pact.verification', verification),
    vscode.tasks.registerTaskProvider('pact', { provideTasks, resolveTask }),
    vscode.commands.registerCommand('pact.restartServer', restart),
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
  if (!latest) {
    status.text = `$(check) ${base}`;
  } else if (latest.result.failed) {
    status.text = `$(error) ${base}: ${latest.result.module} falsified`;
  } else {
    status.text = `$(verified) ${base}: ${latest.result.module} verified`;
  }
  status.tooltip = new vscode.MarkdownString(
    [`\`${server()} lsp\``, latest ? latest.result.summary : undefined].filter((l) => l !== undefined).join('\n\n'),
  );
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
    ],
    // The server also pulls the `pact` section with workspace/configuration;
    // this pushes it again on every change so toggles apply without a restart.
    synchronize: { configurationSection: 'pact' },
    outputChannel: output,
    middleware: {
      executeCommand: async (command, args, next) => {
        const document = vscode.window.activeTextEditor?.document;
        if ((command === 'pact.run' || command === 'pact.verify') && document?.isDirty) {
          await document.save();
        }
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

interface PactTaskDefinition extends vscode.TaskDefinition {
  command: string;
  args?: string[];
}

/** `pact check`, `pact test` and `pact fmt --check` for each workspace folder. */
function provideTasks(): vscode.Task[] {
  const tasks: vscode.Task[] = [];
  for (const folder of vscode.workspace.workspaceFolders ?? []) {
    tasks.push(
      resolveTask(new vscode.Task({ type: 'pact', command: 'check' }, folder, 'check', 'pact')),
      resolveTask(new vscode.Task({ type: 'pact', command: 'test' }, folder, 'test', 'pact')),
      resolveTask(new vscode.Task({ type: 'pact', command: 'test', args: ['--coverage'] }, folder, 'test --coverage', 'pact')),
      resolveTask(new vscode.Task({ type: 'pact', command: 'fmt', args: ['--check'] }, folder, 'fmt --check', 'pact')),
    );
  }
  return tasks;
}

function resolveTask(task: vscode.Task): vscode.Task {
  const definition = task.definition as PactTaskDefinition;
  const folder = typeof task.scope === 'object' ? task.scope : undefined;
  const args = [definition.command, ...(definition.args ?? []), '.'];
  const resolved = new vscode.Task(
    definition,
    task.scope ?? vscode.TaskScope.Workspace,
    task.name,
    'pact',
    new vscode.ProcessExecution(server(), args, { cwd: folder?.uri.fsPath }),
    definition.command === 'check' ? ['$pact'] : [],
  );
  if (definition.command === 'test') {
    resolved.group = vscode.TaskGroup.Test;
  }
  return resolved;
}

/** `pact check` over every workspace folder, its findings in Problems. */
async function checkWorkspace(): Promise<void> {
  const tasks = await vscode.tasks.fetchTasks({ type: 'pact' });
  const check = tasks.filter((t) => t.definition.command === 'check');
  if (check.length === 0) {
    void vscode.window.showInformationMessage('Open a folder to check it.');
  }
  for (const task of check) {
    await vscode.tasks.executeTask(task);
  }
}

async function showCommands(): Promise<void> {
  const picks: (vscode.QuickPickItem & { command: string })[] = [
    { label: '$(play) Run File', command: 'pact.runFile' },
    { label: '$(debug-alt-small) Run Transaction or Test at Cursor', command: 'pact.runAtCursor' },
    { label: '$(verified) Verify Module', command: 'pact.verifyModule' },
    { label: '$(checklist) Check Workspace', command: 'pact.checkWorkspace' },
    { label: '$(terminal) Open REPL', command: 'pact.openRepl' },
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
  if (running) {
    await running.stop();
  }
}

async function restart(): Promise<void> {
  await stop();
  await start();
}
