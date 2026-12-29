import { execFileSync } from 'node:child_process';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const cliCount = 4;
// The Windows workflow restores the offline builds only on runner 6.
const rehearsalShard = 6;
const promotionShard = rehearsalShard + 1;

// Place the longest jobs first, breaking ties by name and then runner index.
function balance(names, count, weight) {
  const groups = Array.from({ length: count }, () => []);
  const loads = Array(count).fill(0);
  for (const name of names.sort().sort((a, b) => weight(b) - weight(a))) {
    const runner = loads.indexOf(Math.min(...loads));
    loads[runner] += weight(name);
    groups[runner].push(name);
  }
  if (groups.some((group) => !group.length)) {
    throw new Error('Empty test shard');
  }
  return groups;
}

export function cliShards(workspace, count) {
  const cli = workspace.packages.find((pkg) => pkg.name === 'bumpthis');
  const targets = cli.targets
    .filter(
      (target) => target.kind.includes('test') && target.name !== 'release_pr'
    )
    .map((target) => target.name);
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
  return balance(targets, Math.min(count, cliCount), (name) =>
    Object.hasOwn(weights, name) ? weights[name] : 5
  );
}

// Rounded median seconds for the slowest cases with six Windows test threads
// (runs 52511436421, 52522475415 and 52590589394). Other cases center on 25s.
const slowCases = [
  ['an_unconfirmed_publishing_account', 130],
  ['a_failed_step_keeps', 120],
  ['bitbucket_tags_the_verified_merge', 120],
  ['closing_can_be_turned_off', 100],
  ['each_forge_fast_forwards', 100],
  ['gitlab_checks_permissions', 100],
  ['npm_pack_selects', 100],
  ['npm_uses_the_workspace', 100],
  ['draft_waits_for_verified', 90],
  ['npm_redirects_only', 90],
  ['registry_upload_requires', 90],
  ['the_final_job_requires', 90],
  ['bitbucket_promotes_the_tagged', 80]
];

function releaseWeight(name) {
  return slowCases.find(([prefix]) => name.includes('::' + prefix))?.[1] ?? 25;
}

export function releaseShards(listing, count) {
  // Select exact names from libtest, including new cases without maintaining a list.
  const tests = listing
    .split(/\r?\n/)
    .filter((line) => line.endsWith(': test'))
    .map((line) => line.slice(0, -6));
  const expected = listing.match(/^(\d+) tests?, \d+ benchmarks?$/m);
  const remaining = new Set(tests);
  if (
    tests.length !== Number(expected?.[1]) ||
    remaining.has('') ||
    remaining.size !== tests.length
  ) {
    throw new Error('Could not enumerate every release test exactly once');
  }
  const rehearsal =
    'lifecycle::rehearses_the_first_workspace_release_from_the_repository_configuration';
  const promotion =
    'lifecycle::promotes_only_a_published_candidate_and_tags_the_promotion_revision';
  if (!remaining.delete(rehearsal) || !remaining.delete(promotion)) {
    throw new Error('Missing isolated release test');
  }
  const groups = balance([...remaining], count - cliCount - 2, releaseWeight);
  groups.splice(rehearsalShard - cliCount, 0, [rehearsal], [promotion]);
  return groups;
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

function main(index, count) {
  // Linux runs all ordinary CLI targets here. ci-workspace.sh splits release_pr
  // across the release, workspace and typecheck jobs.
  if (
    !Number.isInteger(count) ||
    !Number.isInteger(index) ||
    index < 0 ||
    index >= count ||
    (count !== 1 && count <= promotionShard)
  ) {
    throw new Error('Invalid CLI test matrix');
  }
  const test = ['test', '--locked', '-p', 'bumpthis', '--no-fail-fast'];
  if (count > 1) {
    test.push(
      '--release',
      '--target',
      process.env.TARGET ?? 'x86_64-pc-windows-msvc'
    );
  }
  if (index >= cliCount) {
    test.push('--test', 'release_pr');
    const listing = read(...test, '--', '--list');
    const names = releaseShards(listing, count)[index - cliCount];
    if (index === rehearsalShard) {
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
    if (index === 0) test.push('--bins', '--examples');
    for (const name of cliShards(workspace, count)[index]) {
      test.push('--test', name);
    }
    run(...test);
  }
}

const entry = process.argv[1];
if (entry && pathToFileURL(entry).href === import.meta.url) {
  main(...process.argv.slice(2).map(Number));
}
