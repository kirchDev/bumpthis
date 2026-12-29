import { readFileSync } from 'node:fs';

// Read libtest's full inventory before passing exact names back to Cargo.
const lines = readFileSync(0, 'utf8').trimEnd().split(/\r?\n/);
const summary = lines.pop();
const tests = lines.filter(Boolean).map((line) => {
  if (!line.endsWith(': test')) throw new Error('Invalid release test listing');
  return line.slice(0, -6);
});
if (
  summary !== `${tests.length} tests, 0 benchmarks` ||
  new Set(tests).size !== tests.length ||
  tests.includes('')
) {
  throw new Error('Incomplete or duplicate release test listing');
}

// Test also runs the ordinary CLI suite, so give Typecheck more cases.
// Keep the offline workspace rehearsal on the runner that fetched its crates.
const groups = Object.groupBy(tests, (name) => {
  if (/^lifecycle::([a-cs]|promotes_only_a_published)/.test(name)) {
    return 'workspace';
  }
  if (/^lifecycle::([d-m]|npm_)/.test(name)) return 'typecheck';
  return 'release';
});
const selected = groups[process.argv[2]];
if (Object.keys(groups).length !== 3 || !selected) {
  throw new Error('Expected three nonempty release test groups');
}
console.log(selected.join('\n'));
