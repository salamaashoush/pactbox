import * as assert from 'node:assert/strict';
import { test } from 'node:test';

import {
  formatDurationMs,
  formatGas,
  formatHumanOutput,
  formatServerStatusMarkdown,
  parseTestReport,
  resolveTaskArgs,
} from '../report';

const SAMPLE_JSON = JSON.stringify({
  files: [
    {
      path: '/work/tests/token.repl',
      status: 'failed',
      elapsed_ms: 12,
      gas: {
        total: 420,
        milligas: 420000,
        calls: [{ line: 2, end_line: 2, gas: 420, milligas: 420000 }],
      },
      suites: [
        {
          name: 'transfer flow',
          kind: 'transaction',
          line: 1,
          end_line: 4,
          span: { source: '/work/tests/token.repl', start: { line: 1, col: 0 }, end: { line: 4, col: 11 } },
          status: 'failed',
          duration_us: 1500,
          milligas: 420000,
          error: null,
          tests: [
            {
              name: 'adds numbers',
              path: 'transfer flow -> adds numbers',
              kind: 'expect',
              line: 2,
              end_line: 2,
              span: { source: '/work/tests/token.repl', start: { line: 2, col: 0 }, end: { line: 2, col: 30 } },
              status: 'passed',
              duration_us: 400,
              milligas: 120000,
              failure: null,
            },
            {
              name: 'checks balance',
              path: 'transfer flow -> checks balance',
              kind: 'expect',
              line: 3,
              end_line: 3,
              span: { source: '/work/tests/token.repl', start: { line: 3, col: 0 }, end: { line: 3, col: 35 } },
              status: 'failed',
              duration_us: 900,
              milligas: 300000,
              failure: {
                message: 'expected 100.0, got 95.0',
                span: { source: '/work/tests/token.repl', start: { line: 3, col: 0 }, end: { line: 3, col: 35 } },
                expected: '100.0',
                actual: '95.0',
                differences: [],
                error: null,
              },
            },
          ],
        },
      ],
    },
  ],
  units: [],
});

test('parseTestReport parses structured files, suites, tests, failures, and gas', () => {
  const parsed = parseTestReport(SAMPLE_JSON);
  assert.ok(parsed);
  assert.equal(parsed.files.length, 1);
  assert.equal(parsed.files[0].gas?.total, 420);
  const suite = parsed.files[0].suites[0];
  assert.equal(suite.tests.length, 2);
  assert.equal(suite.tests[1].failure?.expected, '100.0');
  assert.equal(suite.tests[1].failure?.actual, '95.0');
  assert.equal(parseTestReport('not json'), undefined);
});

test('formatHumanOutput produces readable lines with gas, timing, and expected/actual diffs', () => {
  const parsed = parseTestReport(SAMPLE_JSON)!;
  const out = formatHumanOutput(parsed);
  assert.ok(out.includes('token.repl (12ms)  [420 gas]'));
  assert.ok(out.includes('[PASS] adds numbers'));
  assert.ok(out.includes('[FAIL] checks balance'));
  assert.ok(out.includes('expected: 100.0'));
  assert.ok(out.includes('actual:   95.0'));
  assert.ok(out.includes('\r\n'));
});

test('resolveTaskArgs only appends dot to check/test/fmt when no positional path is passed', () => {
  assert.deepEqual(resolveTaskArgs('check'), ['check', '.']);
  assert.deepEqual(resolveTaskArgs('test', ['--coverage']), ['test', '--coverage', '.']);
  assert.deepEqual(resolveTaskArgs('test', ['--format', 'json']), ['test', '--format', 'json', '.']);
  assert.deepEqual(resolveTaskArgs('test', ['tests/coin.repl']), ['test', 'tests/coin.repl']);
  assert.deepEqual(resolveTaskArgs('fmt', ['--check']), ['fmt', '--check', '.']);
  assert.deepEqual(resolveTaskArgs('run', ['scripts/setup.repl']), ['run', 'scripts/setup.repl']);
  assert.deepEqual(resolveTaskArgs('verify', ['coin.pact', '--module', 'coin']), ['verify', 'coin.pact', '--module', 'coin']);
  assert.deepEqual(resolveTaskArgs('codegen'), ['codegen']);
  assert.deepEqual(resolveTaskArgs('dev'), ['dev']);
  assert.deepEqual(resolveTaskArgs('deploy'), ['deploy']);
});

test('formatGas, formatDurationMs, and formatServerStatusMarkdown format cleanly', () => {
  assert.equal(formatGas(1250, 1250000), '1,250 gas');
  assert.equal(formatGas(0, 500), '0.50 gas');
  assert.equal(formatDurationMs(450), '450us');
  assert.equal(formatDurationMs(12500), '12.5ms');
  assert.equal(formatDurationMs(1500000), '1.50s');

  const md = formatServerStatusMarkdown('pact', {
    version: '0.1.0',
    files: 42,
    openFiles: 3,
    packages: 2,
    indexing: false,
    cachedAnalyses: 10,
    analysisRuns: 15,
  });
  assert.ok(md.includes('**ready**'));
  assert.ok(md.includes('42 files (3 open)'));
  assert.ok(md.includes('2 packages'));
});
