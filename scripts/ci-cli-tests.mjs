import { execFileSync } from 'node:child_process';
import { resolve } from 'node:path';

const [group, index, count] = process.argv.slice(2);
const shard = Number(index);
const total = Number(count);
if (
  !Number.isInteger(total) ||
  !Number.isInteger(shard) ||
  shard < 0 ||
  shard >= total
) {
  throw new Error('Expected a zero-based shard number and a shard count');
}

function read(...args) {
  return execFileSync('cargo', args, {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'inherit']
  });
}

function run(...args) {
  execFileSync('cargo', args, { stdio: 'inherit' });
}

const test = ['test', '--locked', '-p', 'bumpthis', '--no-fail-fast'];
if (group === 'release') {
  // Select exact names from libtest, including new cases without maintaining a list.
  test.push('--test', 'release_pr');
  const tests = read(...test, '--', '--list')
    .split(/\r?\n/)
    .filter((line) => line.endsWith(': test'))
    .map((line) => line.slice(0, -6))
    .sort();
  const names = tests.filter((_, i) => i % total === shard);
  if (!names.length) throw new Error('Empty release shard');
  if (
    names.some((name) => name.includes('rehearses_the_first_workspace_release'))
  ) {
    run('fetch', '--locked', '--target', process.env.TARGET);
    // Share dependency builds but leave the rehearsal's binaries in its own workspace.
    process.env.CARGO_BUILD_BUILD_DIR = resolve('target');
  }
  run(...test, '--', '--exact', ...names);
} else if (group === 'cli') {
  const workspace = JSON.parse(
    read('metadata', '--locked', '--format-version', '1', '--no-deps')
  );
  const cli = workspace.packages.find((pkg) => pkg.name === 'bumpthis');
  const targets = cli.targets
    .filter(
      (target) => target.kind.includes('test') && target.name !== 'release_pr'
    )
    .map((target) => target.name)
    .sort();
  if (shard === 0) test.push('--bins', '--examples');
  for (const [i, name] of targets.entries()) {
    if (i % total === shard) test.push('--test', name);
  }
  run(...test);
} else {
  throw new Error('Unknown group');
}
