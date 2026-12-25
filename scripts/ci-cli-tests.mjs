import { execFileSync } from 'node:child_process';
import { resolve } from 'node:path';

// Linux uses one job for ordinary CLI targets and two for release_pr.
// Windows dedicates six runners to ordinary targets and divides release_pr
// across the rest. The workflow supplies the matrix size.
const [index, count] = process.argv.slice(2).map(Number);
const linuxRelease = process.argv[4] === 'release';
const cliCount = linuxRelease ? 0 : count === 1 ? 1 : 6;
if (
  !Number.isInteger(count) ||
  !Number.isInteger(index) ||
  index < 0 ||
  index >= count ||
  (linuxRelease ? count !== 2 : count !== 1 && count < cliCount + 2)
) {
  throw new Error('Invalid CLI test matrix');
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
if (!linuxRelease && count > 1) {
  test.push(
    '--release',
    '--target',
    process.env.TARGET ?? 'x86_64-pc-windows-msvc'
  );
}
if (index >= cliCount) {
  const shard = index - cliCount;
  const total = count - cliCount;
  // Select exact names from libtest, including new cases without maintaining a list.
  test.push('--test', 'release_pr');
  const listing = read(...test, '--', '--list');
  const tests = listing
    .split(/\r?\n/)
    .filter((line) => line.endsWith(': test'))
    .map((line) => line.slice(0, -6))
    .sort();
  const expected = listing.match(/^(\d+) tests?, \d+ benchmarks?$/m);
  if (
    tests.length !== Number(expected?.[1]) ||
    new Set(tests).size !== tests.length
  ) {
    throw new Error('Could not enumerate every release test exactly once');
  }
  const rehearsal =
    'lifecycle::rehearses_the_first_workspace_release_from_the_repository_configuration';
  // On Windows the rehearsal and promotion each get their own runner.
  // On Linux start with the rehearsal so the cache writer runs its offline builds.
  const isolated = linuxRelease
    ? []
    : [
        rehearsal,
        ...tests.filter((name) =>
          name.startsWith('lifecycle::promotes_only_a_published')
        )
      ].slice(0, total - 1);
  const slow =
    /::(bitbucket_tags_the_verified_merge|draft_waits_for_verified|npm_uses_the_workspace|registry_upload_requires|release_pr_places_the_new|release_previews_and_writes|signs_and_checks_existing|bitbucket_promotes_the_tagged|trusted_crates_io_requests)/;
  const first = (name) => (linuxRelease ? name === rehearsal : slow.test(name));
  tests.sort((a, b) => Number(first(b)) - Number(first(a)));
  const groups = Array.from({ length: total }, () => []);
  let next = 0;
  for (const name of tests) {
    const own = isolated.indexOf(name);
    const group =
      own >= 0 ? own : isolated.length + (next++ % (total - isolated.length));
    groups[group].push(name);
  }
  const assigned = groups.flat();
  const unique = new Set(assigned);
  if (
    groups.some((group) => !group.length) ||
    assigned.length !== tests.length ||
    unique.size !== tests.length ||
    tests.some((name) => !unique.has(name))
  ) {
    throw new Error('Invalid release test partition');
  }
  const names = groups[shard];
  if (!linuxRelease && shard === 0) {
    const host = execFileSync('rustc', ['--print', 'host-tuple'], {
      encoding: 'utf8'
    }).trim();
    run('fetch', '--locked', '--target', host);
    // Share dependency builds but leave the rehearsal's binaries in its own workspace.
    process.env.CARGO_BUILD_BUILD_DIR = resolve('target');
  }
  run(...test, '--', '--exact', ...names);
} else {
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
  if (index === 0) test.push('--bins', '--examples');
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
  const loads = Array(cliCount).fill(0);
  for (const name of targets.sort((a, b) => weight(b) - weight(a))) {
    const runner = loads.indexOf(Math.min(...loads));
    loads[runner] += weight(name);
    if (runner === index) test.push('--test', name);
  }
  if (!test.includes('--test')) throw new Error('Empty CLI shard');
  run(...test);
}
