import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { Ajv } from 'ajv';

const schema = JSON.parse(
  readFileSync(new URL('../schema/output-v1.json', import.meta.url), 'utf8')
);
const ajv = new Ajv();
const validate = ajv.compile(schema);

test('CLI output validates against schema version 1', (t) => {
  const repo = mkdtempSync(join(tmpdir(), 'bumpthis-schema-'));
  t.after(() => rmSync(repo, { recursive: true, force: true }));
  const standalone = mkdtempSync(join(tmpdir(), 'bumpthis-standalone-'));
  t.after(() => rmSync(standalone, { recursive: true, force: true }));
  const git = (...args: string[]) =>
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
        env: {
          PATH: process.env.PATH,
          GIT_CONFIG_GLOBAL: join(repo, 'empty.gitconfig'),
          GIT_CONFIG_NOSYSTEM: '1'
        }
      }
    );
  git('init', '-q', '--template=');
  writeFileSync(join(repo, 'bumpthis.toml'), "[components.api]\npath='api'\n");
  git('add', '.');
  git('commit', '-qm', 'chore: configure component');
  git('tag', 'api-v2.1.0');

  function run(
    args: readonly string[],
    status: number,
    command: string,
    ok: boolean,
    input?: string
  ) {
    const out = spawnSync(
      'cargo',
      ['run', '--quiet', '--locked', '-p', 'bumpthis', '--', ...args],
      { encoding: 'utf8', input }
    );
    assert.equal(out.status, status, out.stderr);
    const doc = JSON.parse(out.stdout);
    assert.equal(doc.command, command);
    assert.equal(doc.ok, ok);
    assert.equal(validate(doc), true, ajv.errorsText(validate.errors));
    return doc.data;
  }

  for (const [args, status, command, ok] of [
    [['--json'], 0, 'bumpthis', true],
    [['--json', '--version'], 0, 'bumpthis', true],
    [['help', 'next', '--json'], 0, 'bumpthis', true],
    [['next', '--path', repo, '--json'], 0, 'next', true],
    [['changelog', '--path', repo, '--json'], 0, 'changelog', true],
    [['components', '--path', repo, '--json'], 0, 'components', true],
    [['explain', '--path', repo, '--json'], 0, 'explain', true],
    [['doctor', '--path', repo, '--json'], 0, 'doctor', true],
    [['--json', 'lint', '--path', repo, 'fix: search'], 0, 'lint', true],
    [['lint', '--json', 'bad message'], 1, 'lint', true],
    [['doctor', '--path', join(repo, 'missing'), '--json'], 2, 'doctor', false],
    [
      ['--json', 'next', '--path', repo, '--component', 'missing'],
      2,
      'next',
      false
    ],
    [['--unknown', '--json'], 2, 'bumpthis', false]
  ] as const) {
    const data = run(args, status, command, ok);
    if (command === 'next' && ok) {
      assert.equal(data.currentVersion, '2.1.0');
      assert.equal(data.pending, false);
      assert.equal(data.nextVersion, null);
      assert.equal(data.bump, 'none');
    }
  }

  for (const [message, paths, expected] of [
    [
      'feat: add search',
      ['api/new'],
      [
        {
          name: 'api',
          beforeNextVersion: null,
          afterNextVersion: '2.2.0',
          bump: 'minor'
        }
      ]
    ],
    ['fix: guide', ['docs/guide'], []]
  ] as const) {
    const data = run(
      ['impact', '--json', '--path', repo],
      0,
      'impact',
      true,
      JSON.stringify({ message, paths })
    );
    assert.deepEqual(data.components, expected);
  }
  run(
    ['impact', '--json', '--path', repo],
    2,
    'impact',
    false,
    JSON.stringify({ message: 'bad title', paths: ['api/new'] })
  );
  assert.equal(git('status', '--porcelain').toString(), '');

  const standaloneLint = run(
    ['lint', '--path', standalone, '--json', 'feat!: replace API'],
    0,
    'lint',
    true
  );
  assert.equal(standaloneLint.preOneBump, 'minor');
  assert.equal(standaloneLint.stableBump, 'major');

  mkdirSync(join(repo, 'api'));
  writeFileSync(join(repo, 'api', 'file'), 'feature');
  git('add', 'api');
  git('commit', '-qm', 'feat: add endpoint');
  for (const command of ['next', 'explain', 'changelog']) {
    const data = run([command, '--path', repo, '--json'], 0, command, true);
    assert.equal(data.nextVersion, '2.2.0');
    if (command === 'explain') {
      assert.equal(data.commits.length, 1);
      assert.equal(data.decidingCommit, data.commits[0].id);
    }
  }
  writeFileSync(join(repo, 'api', 'file'), 'update');
  git('add', 'api');
  git('commit', '-qm', 'fet: update endpoint');
  for (const command of ['lint', 'doctor']) {
    const args = [command, '--path', repo, '--json'];
    if (command === 'lint') args.push('fet: update endpoint');
    const data = run(args, command === 'doctor' ? 1 : 0, command, true);
    assert.equal(data.findings.length, 1);
    assert.equal(data.findings[0].code, 'lint.unknown_type');
  }
  writeFileSync(join(repo, 'package.json'), '{"name":"api","version":"1.0.0"}');
  git('add', 'package.json');
  git('commit', '-qm', 'chore: add package manifest');
  const staged = run(
    ['update-versions', '--path', repo, 'package.json=2.0.0', '--json'],
    0,
    'update-versions',
    true
  );
  assert.deepEqual(staged.files, ['package.json']);

  run(['init', '--path', repo, '--json'], 2, 'init', false);
  const created = run(
    ['init', '--path', repo, '--overwrite', '--json'],
    0,
    'init',
    true
  );
  assert.equal(created.path, join(repo, 'bumpthis.toml'));
  assert.equal(readFileSync(created.path, 'utf8'), created.contents);
});

test('schema distinguishes completion, failure and prediction states', () => {
  const data = {
    currentVersion: '1.0.0',
    nextVersion: '1.1.0',
    pending: true,
    bump: 'minor'
  };
  const doc = { schemaVersion: 1, command: 'next', ok: true, data };
  assert.ok(validate({ ...doc, extra: true, data: { ...data, extra: true } }));
  for (const invalid of [
    { ...doc, schemaVersion: 2 },
    { ...doc, error: {} },
    { ...doc, ok: false },
    { ...doc, data: { ...data, bump: 'other' } },
    { ...doc, data: { ...data, pending: false } },
    { ...doc, data: { ...data, nextVersion: null } },
    { ...doc, data: { pending: false, nextVersion: null, bump: 'none' } },
    { schemaVersion: 1, command: 'next', ok: false, error: { code: 'example' } }
  ]) {
    assert.equal(validate(invalid), false, JSON.stringify(invalid));
  }
});
