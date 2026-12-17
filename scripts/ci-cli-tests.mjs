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
  // The workspace rehearsal includes two offline builds and gets a runner of its own.
  const rehearsal =
    'lifecycle::rehearses_the_first_workspace_release_from_the_repository_configuration';
  // Start long publishing cases first and assign them to separate runners.
  const slow =
    /::(bitbucket_tags_the_verified_merge|draft_waits_for_verified|npm_uses_the_workspace|promotes_only_a_published|registry_upload_requires|release_pr_places_the_new|release_previews_and_writes|signs_and_checks_existing|bitbucket_promotes_the_tagged|trusted_crates_io_requests)/;
  tests.sort((a, b) => Number(slow.test(b)) - Number(slow.test(a)));
  const names =
    shard === 0
      ? tests.filter((name) => name === rehearsal)
      : tests
          .filter((name) => name !== rehearsal)
          .filter((_, i) => i % (total - 1) === shard - 1);
  if (!names.length) throw new Error('Empty release shard');
  if (shard === 0) {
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
  // Approximate seconds from the Windows test log. New suites share the remaining capacity.
  const weights = {
    update_versions: 67,
    foreign: 51,
    tui: 37,
    pull_requests: 29,
    linked: 26,
    next: 24,
    components: 17,
    mcp: 17,
    doctor: 16,
    changesets: 15,
    discovery: 15
  };
  const weight = (name) => weights[name] ?? 5;
  const loads = Array(total).fill(0);
  for (const name of targets.sort((a, b) => weight(b) - weight(a))) {
    const runner = loads.indexOf(Math.min(...loads));
    loads[runner] += weight(name);
    if (runner === shard) test.push('--test', name);
  }
  run(...test);
} else {
  throw new Error('Unknown group');
}
