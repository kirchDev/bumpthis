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

// Typecheck builds after Clippy, and the workspace job also builds the CLI suite.
// Share the shorter cases between them. Keep the slowest branch cases on Checks.
const slowBranches =
  /^lifecycle::integration_branches::(each_forge|opting_out|the_final_job_requires)/;
const groups = Object.groupBy(tests, (name) => {
  if (slowBranches.test(name)) return 'release';
  if (/^lifecycle::([d-g]|integration_branches::)/.test(name)) {
    return 'typecheck';
  }
  if (/^lifecycle::([ch-ls]|managed_)/.test(name)) return 'workspace';
  return 'release';
});
const selected = groups[process.argv[2]];
if (Object.keys(groups).length !== 3 || !selected) {
  throw new Error('Expected three nonempty release test groups');
}
console.log(selected.join('\n'));
