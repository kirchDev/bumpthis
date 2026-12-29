import { execFileSync } from 'node:child_process';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const cliCount = 4;
// The Windows workflow restores the offline builds only on runner 6.
const rehearsalShard = 6;
const promotionShard = rehearsalShard + 1;

// Place the longest jobs first, breaking ties by name and then runner index.
function balance(names, count, weight, score = (load) => load) {
  const groups = Array.from({ length: count }, () => []);
  const loads = Array(count).fill(0);
  for (const name of names.sort().sort((a, b) => weight(b) - weight(a))) {
    const scores = loads.map((load, i) => score(load, [...groups[i], name]));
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

// Typical seconds from Windows runs 52598050405, 52602225751, 52609588039 and
// 52620400428. Two coarse classes are enough. Unlisted and new cases use the default.
const slowCases = {
  75: [
    'a_failed_step_keeps',
    'an_unconfirmed_publishing_account',
    'bitbucket_promotes_the_tagged',
    'bitbucket_tags_the_verified_merge',
    'closing_can_be_turned_off',
    'crates_io_compares_the_release',
    'discord_requires_a_confirmed',
    'draft_waits_for_verified',
    'each_forge_fast_forwards',
    'gitlab_checks_permissions',
    'gitlab_registry_jobs_and_replays',
    'npm_pack_selects',
    'npm_requires_one_matching_pack',
    'npm_uses_the_effective',
    'npm_uses_the_workspace',
    'npm_validates_every_stable_range',
    'opting_out_and_incomplete_releases'
  ],
  55: [
    'a_reopened_issue_waits',
    'a_stable_release_closes',
    'accepted_summary_is_frozen',
    'actions_signing_rejects',
    'an_unresolved_commit_holds_back',
    'bitbucket_direct_recovers',
    'comment_commands_reconcile',
    'direct_draft_retries',
    'dry_runs_list_the_before_publication',
    'gitea_29_',
    'gitlab_release_uses_persisted',
    'latest_label_stays',
    'npm_preflight_rejects_private',
    'npm_redirects_only',
    'only_the_publisher_creating',
    'publishes_all_linked_tags',
    'pypi_preview',
    'recovers_partial_publication',
    'refreshes_one_pull',
    'registry_upload_requires',
    'signs_and_checks_existing',
    'the_final_job_requires',
    'trusted_npm_does_not_require'
  ]
};
const defaultWeight = 20;
// Keep in step with RUST_TEST_THREADS in build-cli-windows.yml.
const threads = 6;

function releaseWeight(name) {
  const match = Object.entries(slowCases).find(([, prefixes]) =>
    prefixes.some((prefix) => name.includes('::' + prefix))
  );
  return match ? Number(match[0]) : defaultWeight;
}

// libtest starts cases alphabetically, regardless of the --exact argument order.
// Replay that order to see when a group would finish.
function finishTime(group) {
  const busy = Array(threads).fill(0);
  for (const name of group.toSorted()) {
    busy[busy.indexOf(Math.min(...busy))] += releaseWeight(name);
  }
  return Math.max(...busy);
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
    // The load term also spreads cases that would not extend a group.
    (load, group) => finishTime(group) + load / threads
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
