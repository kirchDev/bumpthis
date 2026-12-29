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

// Typecheck starts its test build after Clippy, so it gets the shorter cases.
// Keep the slowest branch cases on Checks.
const slowBranches =
  /^lifecycle::integration_branches::(each_forge|opting_out|the_final_job_requires)/;
const groups = Object.groupBy(tests, (name) => {
  if (slowBranches.test(name)) return 'release';
  return /^lifecycle::([c-ls]|managed_)/.test(name) ? 'typecheck' : 'release';
});
const selected = groups[process.argv[2]];
if (Object.keys(groups).length !== 2 || !selected) {
  throw new Error('Expected two nonempty release test groups');
}
console.log(selected.join('\n'));
