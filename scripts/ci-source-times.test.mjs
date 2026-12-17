import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import {
  mkdirSync,
  mkdtempSync,
  rmSync,
  statSync,
  utimesSync,
  writeFileSync
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';

test('only identical crate source trees reuse a cached timestamp', (t) => {
  const cwd = mkdtempSync(join(tmpdir(), 'ci-source-times-'));
  t.after(() => rmSync(cwd, { force: true, recursive: true }));
  const restore = () =>
    execFileSync(
      process.execPath,
      [join(import.meta.dirname, 'ci-source-times.mjs')],
      { cwd }
    );
  const a = join(cwd, 'crates/a/src/lib.rs');
  const b = join(cwd, 'crates/b/src/lib.rs');
  const added = join(cwd, 'crates/b/src/mod.rs');
  function source(path, text, time) {
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, text);
    utimesSync(path, time, time);
  }
  execFileSync('git', ['init', '-q'], { cwd });
  source(a, 'old', 1000000000);
  source(b, 'old', 1000000000);
  execFileSync('git', ['add', 'crates'], { cwd });
  restore();

  // A checkout changes both timestamps. Only a has a same-size edit.
  source(a, 'new', 1100000000);
  source(b, 'old', 1100000000);
  restore();
  assert.equal(statSync(a).mtimeMs, 1100000000000);
  assert.equal(statSync(b).mtimeMs, 1000000000000);

  source(b, 'old', 1200000000);
  source(added, 'old', 1200000000);
  execFileSync('git', ['add', 'crates'], { cwd });
  restore();
  assert.equal(statSync(b).mtimeMs, 1200000000000);
});
