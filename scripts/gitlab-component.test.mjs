import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { parse, parseAllDocuments } from 'yaml';

const example = parse(
  readFileSync(
    new URL('../examples/gitlab/.gitlab-ci.yml', import.meta.url),
    'utf8'
  )
);
const template = new URL('../templates/bumpthis.yml', import.meta.url);

function component(inputs) {
  const [header, jobs] = parseAllDocuments(readFileSync(template, 'utf8'));
  assert.deepEqual([...header.errors, ...jobs.errors], []);
  const spec = header.toJS().spec.inputs;
  const job = jobs.toJS().bumpthis;
  const expand = (value) =>
    value.replace(
      /\$\[\[ inputs\.([\w-]+) \]\]/g,
      (_, key) => inputs[key] ?? spec[key].default
    );
  return {
    ...job,
    image: { ...job.image, name: expand(job.image.name) },
    variables: Object.fromEntries(
      Object.entries(job.variables).map(([key, value]) => [
        key,
        expand(value.value ?? value)
      ])
    )
  };
}

test('the component selects the pinned image and lets the runner start its shell', () => {
  for (const [image, expected] of [
    [undefined, 'ghcr.io/kirchdev/bumpthis:1.2.3'],
    [
      'registry.example:5000/ci/bumpthis',
      'registry.example:5000/ci/bumpthis:1.2.3'
    ]
  ]) {
    const job = component({ image, version: '1.2.3' });
    assert.equal(job.image.name, expected);
    assert.deepEqual(job.image.entrypoint, ['']);
    assert.equal(job.variables.GIT_DEPTH, '0');
    assert.equal(job.variables.BUMPTHIS_COMMAND, 'next');
  }
});

test('the job passes the prediction from the consumer checkout to a downstream job', (t) => {
  const consumer = example['show-prediction'];
  const [include] = example.include;
  assert.match(include.component, /\/bumpthis@\d+\.\d+\.\d+$/);
  assert.deepEqual(consumer.needs, [{ job: 'bumpthis', artifacts: true }]);
  const checkout = mkdtempSync(join(tmpdir(), 'bumpthis-consumer-'));
  t.after(() => rmSync(checkout, { recursive: true, force: true }));
  const build = execFileSync(
    'cargo',
    ['build', '--locked', '-p', 'bumpthis', '--message-format=json'],
    { encoding: 'utf8' }
  );
  const cli = build
    .trim()
    .split('\n')
    .map((line) => JSON.parse(line))
    .find(
      (msg) => msg.target?.name === 'bumpthis' && msg.executable
    ).executable;
  const env = {
    PATH: dirname(cli) + ':' + process.env.PATH,
    HOME: checkout,
    CI_PROJECT_DIR: checkout,
    GIT_CONFIG_NOSYSTEM: '1'
  };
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
      { cwd: checkout, env }
    );
  git('init', '-q', '--template=');
  git('commit', '--allow-empty', '-qm', 'chore: base');
  git('tag', 'v2.1.0');

  function runJob(command) {
    const job = component({ ...include.inputs, command });
    const run = spawnSync('sh', ['-ec', job.script.join('\n')], {
      cwd: checkout,
      env: { ...env, ...job.variables },
      encoding: 'utf8'
    });
    return { ...run, report: join(checkout, job.artifacts.reports.dotenv) };
  }

  for (const [message, command, expected] of [
    [
      'docs: example',
      'next',
      'BUMPTHIS_PENDING=false\nBUMPTHIS_NEXT_VERSION=\nBUMPTHIS_BUMP=none\n'
    ],
    [
      'fix: typo',
      'next',
      'BUMPTHIS_PENDING=true\nBUMPTHIS_NEXT_VERSION=2.1.1\nBUMPTHIS_BUMP=patch\n'
    ],
    [
      'feat: search',
      'next --json',
      'BUMPTHIS_PENDING=true\nBUMPTHIS_NEXT_VERSION=2.2.0\nBUMPTHIS_BUMP=minor\n'
    ],
    [
      'feat!: replace api',
      'next',
      'BUMPTHIS_PENDING=true\nBUMPTHIS_NEXT_VERSION=3.0.0\nBUMPTHIS_BUMP=major\n'
    ]
  ]) {
    git('commit', '--allow-empty', '-qm', message);
    const run = runJob(command);
    assert.equal(run.status, 0, run.stderr);
    const dotenv = readFileSync(run.report, 'utf8');
    assert.equal(dotenv, expected);
    const variables = Object.fromEntries(
      dotenv
        .trimEnd()
        .split('\n')
        .map((line) => line.split('='))
    );
    const downstream = execFileSync(
      'sh',
      ['-eu', '-c', consumer.script.join('\n')],
      {
        cwd: checkout,
        env: { ...env, ...variables },
        encoding: 'utf8'
      }
    );
    assert.equal(
      downstream.trim(),
      variables.BUMPTHIS_PENDING === 'true'
        ? `Next version: ${variables.BUMPTHIS_NEXT_VERSION} (${variables.BUMPTHIS_BUMP})`
        : 'No release pending.'
    );
  }

  for (const [command, status] of [
    ['lint "feat: search for files"', 0],
    ['lint "bad title"', 1],
    ['next --component missing', 2]
  ]) {
    const report = component({ version: '1.2.3' }).artifacts.reports.dotenv;
    writeFileSync(join(checkout, report), 'BUMPTHIS_PENDING=true\n');
    const run = runJob(command);
    assert.equal(run.status, status, run.stderr);
    assert.equal(existsSync(run.report), false);
  }
});
