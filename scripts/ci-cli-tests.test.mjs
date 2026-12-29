import assert from 'node:assert/strict';
import { test } from 'node:test';
import { cliShards, releaseShards } from './ci-cli-tests.mjs';

const rehearsal =
  'lifecycle::rehearses_the_first_workspace_release_from_the_repository_configuration';
const promotion =
  'lifecycle::promotes_only_a_published_candidate_and_tags_the_promotion_revision';

function listing(names) {
  return [
    ...names.map((name) => name + ': test'),
    '',
    names.length + ' tests, 0 benchmarks'
  ].join('\r\n');
}

test('Windows balances ordinary targets, Linux runs them all together', () => {
  const names = ['tui', 'new_suite', 'update_versions', 'foreign', 'next'];
  const workspace = {
    packages: [
      {
        name: 'bumpthis',
        targets: [
          { name: 'bumpthis', kind: ['bin'] },
          { name: 'release_pr', kind: ['test'] },
          ...names.map((name) => ({ name, kind: ['test'] }))
        ]
      }
    ]
  };
  assert.deepEqual(cliShards(workspace, 24), [
    ['update_versions'],
    ['foreign'],
    ['tui'],
    ['next', 'new_suite']
  ]);
  assert.deepEqual(cliShards(workspace, 1).flat().sort(), names.sort());
});

test('release cases run exactly once with rehearsal on 6 and promotion on 7', () => {
  const cases = [
    rehearsal,
    promotion,
    promotion + '_new',
    'lifecycle::an_unconfirmed_publishing_account_is_reported_for_every_item',
    'lifecycle::integration_branches::each_forge_fast_forwards_to_the_released_commit_using_its_original_settings',
    ...Array.from({ length: 32 }, (_, i) => 'new::case_' + i)
  ];
  const groups = releaseShards(listing(cases), 24);
  assert.equal(groups.length, 20);
  assert.equal(groups[0][0], cases[3]);
  assert.equal(groups[1][0], cases[4]);
  assert.deepEqual(groups[6 - 4], [rehearsal]);
  assert.deepEqual(groups[7 - 4], [promotion]);
  assert.ok(groups.every((group) => group.length > 0));
  assert.deepEqual(groups.flat().sort(), cases.toSorted());
  assert.deepEqual(releaseShards(listing(cases.reverse()), 24), groups);
});

test('a late alphabetical name can start on the first six threads', () => {
  const slow =
    'lifecycle::registry_upload_requires_a_valid_reply_even_when_bytes_arrived';
  const names = [
    rehearsal,
    promotion,
    slow,
    ...Array.from({ length: 18 }, (_, i) => 'early::case_' + i),
    ...Array.from({ length: 12 }, (_, i) => 'tail::case_' + i)
  ];
  const groups = releaseShards(listing(names), 8);
  const shard = groups.find((group) => group.includes(slow));
  assert.ok(shard.toSorted().indexOf(slow) < 6);

  const heavy = [
    'lifecycle::crates_io_compares_the_release_archive_before_retrying',
    'lifecycle::draft_waits_for_verified_artifacts_and_reuses_uploaded_evidence',
    'lifecycle::npm_pack_selects_the_tool_from_the_released_commit_or_the_setting'
  ];
  const mixed = releaseShards(listing([...names, ...heavy]), 10);
  for (const name of [slow, ...heavy]) {
    const group = mixed.find((cases) => cases.includes(name));
    assert.equal(group[0], name);
    assert.ok(group.toSorted().indexOf(name) < 6);
  }
  assert.deepEqual(groups.flat().sort(), names.toSorted());
});

test('early names leave room for a medium case in the second wave', () => {
  const medium =
    'lifecycle::trusted_npm_does_not_require_latest_or_a_stable_version';
  const names = [
    rehearsal,
    promotion,
    medium,
    ...Array.from({ length: 23 }, (_, i) => 'early::case_' + i)
  ];
  const groups = releaseShards(listing(names), 8);
  const shard = groups.find((group) => group.includes(medium));
  assert.ok(shard.toSorted().indexOf(medium) < 11);
  assert.deepEqual(groups.flat().sort(), names.toSorted());
});

test('slow cases start on the first six threads among many short ones', () => {
  const slow = [
    'lifecycle::npm_pack_selects_the_tool_from_the_released_commit_or_the_setting',
    'lifecycle::npm_requires_one_matching_pack_and_registry_record'
  ];
  const names = [
    rehearsal,
    promotion,
    ...slow,
    ...Array.from({ length: 45 }, (_, i) => 'early::case_' + i)
  ];
  const groups = releaseShards(listing(names), 10);
  for (const name of slow) {
    const group = groups.find((cases) => cases.includes(name));
    assert.ok(group.toSorted().indexOf(name) < 6);
  }
  assert.deepEqual(groups.flat().sort(), names.toSorted());
});

test('fail on incomplete discovery, lost isolation or empty shards', () => {
  const names = [rehearsal, promotion, 'a', 'b'];
  const valid = listing(names);
  assert.throws(() => releaseShards(valid.replace('4 tests', '5 tests'), 8));
  assert.throws(() => releaseShards(listing([...names, 'a']), 8));
  assert.throws(() => releaseShards(listing([...names, '']), 8));
  assert.throws(() => releaseShards(listing(names.slice(1)), 8));
  assert.throws(() => releaseShards(valid.replace(promotion, 'new'), 8));
  assert.throws(() => releaseShards(valid, 24), /Empty test shard/);
});
