import * as assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { test } from 'node:test';

const ROOT = path.resolve(__dirname, '../..');

test('package.json contributes commands, problemMatchers, snippets, and semantic scopes', () => {
  const pkg = JSON.parse(fs.readFileSync(path.join(ROOT, 'package.json'), 'utf8'));
  const commands = new Set<string>(pkg.contributes.commands.map((c: { command: string }) => c.command));
  for (const required of [
    'pact.gasReport',
    'pact.serverStatus',
    'pact.reloadWorkspace',
    'pact.viewSyntaxTree',
    'pact.openDeployedModule',
    'pact.dev',
    'pact.deploy',
    'pact.codegen',
    'pact.newProject',
  ]) {
    assert.ok(commands.has(required), `missing command ${required}`);
  }

  const matchers = new Set<string>(pkg.contributes.problemMatchers.map((m: { name: string }) => m.name));
  for (const required of ['pact', 'pact-test', 'pact-verify', 'pact-run']) {
    assert.ok(matchers.has(required), `missing problem matcher ${required}`);
  }
  assert.ok(pkg.contributes.snippets.length >= 1);
  assert.ok(pkg.contributes.walkthroughs.length >= 1);
});

test('TextMate grammar and snippets JSON parse and compile regexes', () => {
  const grammar = JSON.parse(fs.readFileSync(path.join(ROOT, 'syntaxes/pact.tmLanguage.json'), 'utf8'));
  assert.equal(grammar.scopeName, 'source.pact');
  assert.ok(grammar.repository['doc-annotation'], 'expected doc-annotation rule');

  // Verify every regex pattern in the repository is syntactically valid JS/Oniguruma-compatible or non-empty.
  const collectStrings = (node: unknown, keys: Set<string>, out: string[]): void => {
    if (Array.isArray(node)) {
      node.forEach((v) => collectStrings(v, keys, out));
    } else if (node && typeof node === 'object') {
      for (const [k, v] of Object.entries(node)) {
        if (keys.has(k) && typeof v === 'string') {
          out.push(v);
        } else {
          collectStrings(v, keys, out);
        }
      }
    }
  };
  const patterns: string[] = [];
  collectStrings(grammar.repository, new Set(['match', 'begin', 'end']), patterns);
  assert.ok(patterns.length > 15);
  for (const p of patterns) {
    assert.doesNotThrow(() => new RegExp(p), `invalid regex: ${p}`);
  }

  const snippets = JSON.parse(fs.readFileSync(path.join(ROOT, 'snippets/pact.json'), 'utf8'));
  for (const name of ['Module', 'Interface', 'Defun', 'Defcap', 'Defcap Event', 'Defcap Managed', 'Defpact', 'Model Property', 'REPL Transaction']) {
    assert.ok(snippets[name], `missing snippet ${name}`);
  }
});
