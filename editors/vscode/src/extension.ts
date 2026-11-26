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

import { PactTests } from './tests';

let client: LanguageClient | undefined;
let output: vscode.LogOutputChannel;

export async function activate(context: vscode.ExtensionContext): Promise<void> {
  output = vscode.window.createOutputChannel('Pact Language Server', { log: true });
  context.subscriptions.push(
    output,
    new PactTests(serverPath),
    vscode.commands.registerCommand('pact.restartServer', restart),
    vscode.commands.registerCommand('pact.showReferences', showReferences),
    vscode.workspace.onDidChangeConfiguration((event) => {
      if (event.affectsConfiguration('pact.server.path')) {
        void restart();
      }
    }),
  );
  await start();
}

export async function deactivate(): Promise<void> {
  await stop();
}

function serverPath(): string {
  const configured = vscode.workspace.getConfiguration('pact').get<string>('server.path', 'pact').trim();
  return configured === '' ? 'pact' : configured;
}

async function start(): Promise<void> {
  const command = serverPath();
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
        return next(command, args);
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
      `Could not start the Pact language server (\`${command} lsp\`). Put \`pact\` on PATH or set pact.server.path.`,
      'Open Settings',
    );
    if (choice === 'Open Settings') {
      await vscode.commands.executeCommand('workbench.action.openSettings', 'pact.server.path');
    }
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
