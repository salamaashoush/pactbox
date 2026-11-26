import * as vscode from 'vscode';

/** One check in the result of the server's `pact.verify` command. */
interface Check {
  function: string;
  kind: string;
  verdict: 'verified' | 'falsified' | 'vacuous' | 'invalid-property' | 'unknown' | 'unsupported';
  detail: string | null;
  message: string | null;
  range: { start: { line: number; character: number }; end: { line: number; character: number } } | null;
}

export interface VerifyResult {
  module: string;
  failed: boolean;
  summary: string;
  checks: Check[];
}

interface ModuleNode {
  uri: vscode.Uri;
  result: VerifyResult;
}

type Node = ModuleNode | { module: ModuleNode; check: Check };

const ICONS: Record<Check['verdict'], [string, string]> = {
  verified: ['pass', 'testing.iconPassed'],
  falsified: ['error', 'testing.iconFailed'],
  vacuous: ['warning', 'list.warningForeground'],
  'invalid-property': ['error', 'testing.iconFailed'],
  unknown: ['question', 'list.warningForeground'],
  unsupported: ['circle-slash', 'list.warningForeground'],
};

/** The latest verification of each module, one row per property or invariant. */
export class Verification implements vscode.TreeDataProvider<Node> {
  private readonly modules = new Map<string, ModuleNode>();
  private readonly changed = new vscode.EventEmitter<Node | undefined>();
  readonly onDidChangeTreeData = this.changed.event;

  record(uri: vscode.Uri, result: VerifyResult): void {
    const key = `${uri.toString()}#${result.module}`;
    this.modules.delete(key);
    this.modules.set(key, { uri, result });
    this.changed.fire(undefined);
  }

  /** The module verified last. */
  latest(): ModuleNode | undefined {
    return [...this.modules.values()].at(-1);
  }

  getChildren(node?: Node): Node[] {
    if (!node) {
      return [...this.modules.values()];
    }
    if ('result' in node) {
      return node.result.checks.map((check) => ({ module: node, check }));
    }
    return [];
  }

  getTreeItem(node: Node): vscode.TreeItem {
    if ('result' in node) {
      const item = new vscode.TreeItem(node.result.module, vscode.TreeItemCollapsibleState.Expanded);
      item.description = node.result.summary;
      item.iconPath = node.result.failed
        ? new vscode.ThemeIcon('error', new vscode.ThemeColor('testing.iconFailed'))
        : new vscode.ThemeIcon('verified', new vscode.ThemeColor('testing.iconPassed'));
      item.resourceUri = node.uri;
      return item;
    }
    const { check, module } = node;
    const item = new vscode.TreeItem(`${check.function}: ${check.kind}`);
    item.description = check.verdict;
    const [icon, color] = ICONS[check.verdict];
    item.iconPath = new vscode.ThemeIcon(icon, new vscode.ThemeColor(color));
    const tooltip = [check.message, check.detail].filter((t): t is string => !!t).join('\n\n');
    if (tooltip) {
      item.tooltip = new vscode.MarkdownString().appendCodeblock(tooltip, 'text');
    }
    if (check.range) {
      const { start, end } = check.range;
      item.command = {
        title: 'Go to Property',
        command: 'vscode.open',
        arguments: [
          module.uri,
          { selection: new vscode.Range(start.line, start.character, end.line, end.character) } satisfies vscode.TextDocumentShowOptions,
        ],
      };
    }
    return item;
  }
}
