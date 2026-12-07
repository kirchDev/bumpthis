import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { mkdtempSync, rmSync, readFileSync } from 'node:fs';
import { test } from 'node:test';
import { predict } from '../../../dist/playground/predict.js';

const wasm = await WebAssembly.compile(
  readFileSync(
    new URL('../../../dist/playground/bumpthis.wasm', import.meta.url)
  )
);
const base = {
  baseTag: 'v0.3.2',
  breakingAsMinor: true,
  featureAsPatch: false,
  commits: []
};
for (const [message, options, nextVersion, rule] of [
  ['feat: add résumé export', {}, '0.4.0', 'type mapping'],
  [
    'feat: add export',
    { featureAsPatch: true },
    '0.3.3',
    'feature before 1.0.0'
  ],
  [
    'fix: change API\n\nBREAKING CHANGE: remove method',
    {},
    '0.4.0',
    'breaking change before 1.0.0'
  ],
  ['fix!: change API', { breakingAsMinor: false }, '1.0.0', 'breaking change'],
  ['docs: example', {}, null, 'unmapped type'],
  ['fix: first change', { baseTag: '' }, '0.1.0', 'type mapping']
]) {
  test(`Wasm forecasts ${message} as ${nextVersion}`, () => {
    const result = predict(wasm, {
      ...base,
      ...options,
      commits: [{ message }]
    });
    assert.equal(result.nextVersion, nextVersion);
    assert.equal(result.commits[0].rule, rule);
    assert.ok(result.markdown.includes(nextVersion ?? 'No release pending.'));
  });
}

test('Wasm agrees with CLI explanations and release notes across a revert chain', (t) => {
  const repo = mkdtempSync(join(tmpdir(), 'bumpthis-playground-'));
  t.after(() => rmSync(repo, { recursive: true, force: true }));
  const git = (...args) =>
    execFileSync(
      'git',
      [
        '-c',
        'user.name=Tester',
        '-c',
        'user.email=test@example.invalid',
        ...args
      ],
      {
        cwd: repo,
        encoding: 'utf8',
        env: {
          PATH: process.env.PATH,
          GIT_CONFIG_NOSYSTEM: '1',
          GIT_CONFIG_GLOBAL: join(repo, 'empty.gitconfig')
        }
      }
    ).trim();
  const cli = (command) =>
    JSON.parse(
      execFileSync(
        'cargo',
        [
          'run',
          '-q',
          '--locked',
          '-p',
          'bumpthis',
          '--',
          command,
          '--json',
          '--path',
          repo
        ],
        { encoding: 'utf8' }
      )
    ).data;
  git('init', '-q', '--template=');
  git('commit', '--allow-empty', '-qm', 'chore: base');
  git('tag', base.baseTag);
  const commits = [];
  for (const messageFor of [
    () => 'feat(ui): add export\n\nPreserves UTF-8.',
    () => 'revert: ' + commits[0].id.slice(0, 8),
    () =>
      'Revert "revert export"\n\nThis reverts commit ' + commits[1].id + '.',
    () => 'revert: missing target\n\nReverts: deadbeef',
    () => 'fix: handle whitespace (#31)',
    () => 'feat: add separator\n\nPull-Request: #31'
  ]) {
    const message = messageFor();
    git('commit', '--allow-empty', '-qm', message);
    commits.push({ id: git('rev-parse', 'HEAD'), message });
    const result = predict(wasm, { ...base, commits });
    const explain = cli('explain');
    assert.equal(result.nextVersion, explain.nextVersion);
    assert.deepEqual(
      result.commits,
      explain.commits.map(({ bump, rule }) => ({ bump, rule }))
    );
    assert.equal(result.markdown, cli('changelog').markdown);
  }
});

test('shared examples round-trip ordered messages, IDs, options and Unicode', async () => {
  const { shareInput, readFragment, readInput } =
    await import('./site/share.js');
  const input = {
    ...base,
    version: 1,
    commits: [
      { id: 'beef', message: 'feat: 100% 🎶 #2\n\nBody' },
      { message: 'revert: beef' }
    ]
  };
  const { fragment } = shareInput(input);
  assert.deepEqual(readFragment(fragment), input);
  for (const bad of [
    '#%ZZ',
    '#' + encodeURIComponent(JSON.stringify({ ...input, version: 2 })),
    '#%7B%7D',
    '#' + 'x'.repeat(8000)
  ]) {
    assert.throws(() => readFragment(bad));
  }
  assert.throws(() => readInput(JSON.stringify({ ...input, commits: [null] })));
  const large = { ...input, commits: [{ message: '文'.repeat(8000) }] };
  const copy = shareInput(large);
  assert.equal(copy.fragment, undefined);
  assert.deepEqual(readInput(copy.text), large);
});
