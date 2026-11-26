import * as vscode from 'vscode';

/** An interactive `pact repl` in a terminal, fed from the editor. */
export class Repl implements vscode.Disposable {
  private terminal: vscode.Terminal | undefined;
  private readonly closed: vscode.Disposable;

  constructor(private readonly server: () => string) {
    this.closed = vscode.window.onDidCloseTerminal((t) => {
      if (t === this.terminal) {
        this.terminal = undefined;
      }
    });
  }

  dispose(): void {
    this.closed.dispose();
    this.terminal?.dispose();
  }

  open(): vscode.Terminal {
    if (!this.terminal) {
      const document = vscode.window.activeTextEditor?.document;
      const folder = document && vscode.workspace.getWorkspaceFolder(document.uri);
      this.terminal = vscode.window.createTerminal({
        name: 'Pact REPL',
        shellPath: this.server(),
        shellArgs: ['repl'],
        cwd: folder?.uri ?? vscode.workspace.workspaceFolders?.[0]?.uri,
        iconPath: new vscode.ThemeIcon('terminal'),
      });
    }
    this.terminal.show(true);
    return this.terminal;
  }

  /** Sends the selection, or else the top-level form at the cursor. */
  async send(): Promise<void> {
    const editor = vscode.window.activeTextEditor;
    if (!editor) {
      return;
    }
    const range = editor.selection.isEmpty ? await topLevelForm(editor) : editor.selection;
    if (!range) {
      void vscode.window.showInformationMessage('Put the cursor in a form or select code to send to the Pact REPL.');
      return;
    }
    this.open().sendText(editor.document.getText(range), true);
  }

  async load(): Promise<void> {
    const document = vscode.window.activeTextEditor?.document;
    if (!document || document.isUntitled) {
      return;
    }
    if (document.isDirty) {
      await document.save();
    }
    this.open().sendText(`(load ${JSON.stringify(document.uri.fsPath)})`, true);
  }
}

/**
 * The outermost range around the cursor short of the whole document, from
 * the language server's selection ranges.
 */
async function topLevelForm(editor: vscode.TextEditor): Promise<vscode.Range | undefined> {
  const ranges = await vscode.commands.executeCommand<vscode.SelectionRange[]>(
    'vscode.executeSelectionRangeProvider',
    editor.document.uri,
    [editor.selection.active],
  );
  const whole = editor.document.validateRange(new vscode.Range(0, 0, editor.document.lineCount, 0));
  let found: vscode.Range | undefined;
  for (let r: vscode.SelectionRange | undefined = ranges?.[0]; r; r = r.parent) {
    if (r.range.isEqual(whole) || r.range.contains(whole)) {
      break;
    }
    if (editor.document.getText(r.range).startsWith('(')) {
      found = r.range;
    }
  }
  return found;
}
