import * as assert from 'node:assert/strict';
import * as path from 'node:path';
import { test } from 'node:test';

import { addLcov } from '../coverage';

const REPORT = `TN:
SF:/work/coin.pact
FN:3,coin.transfer
FNDA:2,coin.transfer
BRDA:4,0,0,1
BRDA:4,0,1,-
DA:3,2
DA:4,0
LF:2
LH:1
end_of_record
SF:util.pact
DA:1,1
end_of_record
`;

test('reads lines, functions and branches by absolute path', () => {
  const files = addLcov(REPORT, '/work');
  const coin = files.get('/work/coin.pact')!;
  assert.deepEqual([...coin.lines], [
    [3, 2],
    [4, 0],
  ]);
  assert.deepEqual(coin.functions.get('coin.transfer'), { line: 3, count: 2 });
  assert.deepEqual([...coin.branches.values()], [
    { line: 4, taken: 1 },
    { line: 4, taken: 0 },
  ]);
  assert.ok(files.has(path.resolve('/work', 'util.pact')));
});

test('sums the counts of several reports', () => {
  const files = addLcov(REPORT, '/work');
  addLcov(REPORT, '/work', files);
  const coin = files.get('/work/coin.pact')!;
  assert.equal(coin.lines.get(3), 4);
  assert.equal(coin.functions.get('coin.transfer')!.count, 4);
  assert.equal(coin.branches.get('4,0,0')!.taken, 2);
});
