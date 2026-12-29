import { execFileSync } from 'node:child_process';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const cliCount = 4;
// The Windows workflow restores the offline builds only on runner 6.
const rehearsalShard = 6;
const promotionShard = rehearsalShard + 1;

// Place the longest jobs first, breaking ties by name and then runner index.
function balance(names, count, weight, penalty = () => 0) {
  const groups = Array.from({ length: count }, () => []);
  const loads = Array(count).fill(0);
  for (const name of names.sort().sort((a, b) => weight(b) - weight(a))) {
    const scores = loads.map((load, i) => load + penalty(groups[i], name));
    const runner = scores.indexOf(Math.min(...scores));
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

// Coarse weights from Windows runs 52598050405, 52602225751 and 52609588039.
// Spread expensive cases across runners before filling the shorter gaps.
const slowCases = [
  ['an_unconfirmed_publishing_account', 150],
  ['a_failed_step_keeps', 100],
  ['bitbucket_tags_the_verified_merge', 100],
  ['bitbucket_promotes_the_tagged', 80],
  ['crates_io_compares_the_release', 80],
  ['draft_waits_for_verified', 80],
  ['gitlab_checks_permissions', 80],
  ['opting_out_and_incomplete_releases', 80],
  ['npm_pack_selects', 80],
  ['npm_redirects_only', 80],
  ['npm_requires_one_matching_pack', 80],
  ['npm_uses_the_workspace', 80],
  ['npm_uses_the_effective', 80],
  ['registry_upload_requires', 80],
  ['closing_can_be_turned_off', 80],
  ['each_forge_fast_forwards', 80],
  ['npm_validates_every_stable_range', 60],
  ['an_unresolved_commit_holds_back', 60],
  ['discord_requires_a_confirmed', 60],
  ['gitea_29_checks_attachment_digests', 60],
  ['gitlab_registry_jobs_and_replays', 60],
  ['the_final_job_requires', 60],
  ['pypi_preview', 50],
  ['npm_', 50],
  ['trusted_', 40],
  ['signs_and_checks_existing', 40],
  ['unpublished::every_', 40],
  ['unpublished::a_component_moved', 40]
];
const defaultWeight = 25;
const earlySlots = 6;

function releaseWeight(name) {
  const match = slowCases.find(([prefix]) => name.includes('::' + prefix));
  return match?.[1] ?? defaultWeight;
}

// libtest starts cases alphabetically, regardless of the --exact argument order.
// Prefer the first six slots for long cases and the first eleven for medium
// cases. Bound the penalty so new cases still spread across runners.
function startPenalty(group, name) {
  const order = group.toSorted();
  const delays = (slots, weight) =>
    order
      .slice(slots - 1)
      .some((other) => name < other && releaseWeight(other) >= weight);
  const batch = earlySlots * defaultWeight;
  if (delays(earlySlots, 80)) return batch;
  return delays(2 * earlySlots - 1, 40) ? batch / 2 : 0;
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
  const groups = balance(
    [...remaining],
    count - cliCount - 2,
    releaseWeight,
    startPenalty
  );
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
  // Keep fixtures on the runner's work drive, next to the tested binaries.
  if (
    count > 1 &&
    process.platform === 'win32' &&
    process.env.GITHUB_ACTIONS === 'true' &&
    process.env.RUNNER_TEMP
  ) {
    process.env.TEMP = process.env.RUNNER_TEMP;
    process.env.TMP = process.env.RUNNER_TEMP;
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
