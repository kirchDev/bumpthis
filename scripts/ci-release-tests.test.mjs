import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { join } from 'node:path';
import { test } from 'node:test';

const rehearsal =
  'lifecycle::rehearses_the_first_workspace_release_from_the_repository_configuration';
const names = [rehearsal, 'lifecycle::a_case', 'lifecycle::npm_pack', 'new'];

function select(group, tests, count = tests.length) {
  const input = tests.map((name) => name + ': test\n').join('');
  return execFileSync(
    process.execPath,
    [join(import.meta.dirname, 'ci-release-tests.mjs'), group],
    {
      input: input + `\n${count} tests, 0 benchmarks\n`,
      encoding: 'utf8',
      stdio: 'pipe'
    }
  )
    .trimEnd()
    .split('\n');
}

test('the three Linux groups cover every release test exactly once', () => {
  const groups = ['release', 'workspace', 'typecheck'].map((group) =>
    select(group, names)
  );
  assert.ok(groups[0].includes(rehearsal));
  assert.deepEqual(groups.flat().sort(), [...names].sort());
});

test('reject incomplete, duplicate or empty release groups', () => {
  assert.throws(() => select('release', names, names.length + 1));
  assert.throws(() => select('release', [...names, rehearsal]));
  assert.throws(() => select('release', [rehearsal, 'lifecycle::a_case']));
});
