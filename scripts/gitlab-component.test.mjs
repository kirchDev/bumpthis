import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdirSync,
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

test('only stable component version tags select the Catalog release job', () => {
  const job = parse(readFileSync('catalog/.gitlab-ci.yml', 'utf8'))[
    'publish-component'
  ];
  assert.equal(job.release.tag_name, '$CI_COMMIT_TAG');
  const [rule] = job.rules;
  assert.equal(job.rules.length, 1);
  const [, pattern] = rule.if.match(/^\$CI_COMMIT_TAG =~ \/(.+)\/$/);
  for (const [tag, publish] of [
    ['', false],
    ['v1.2.3', false],
    ['1.2.3-rc.1', false],
    ['1.02.3', false],
    ['0.1.0', true],
    ['1.2.3', true]
  ]) {
    assert.equal(new RegExp(pattern).test(tag), publish);
  }
});

test('a Catalog export reproduces the selected commit in a fresh directory', (t) => {
  const tmp = mkdtempSync(join(tmpdir(), 'bumpthis-catalog-'));
  t.after(() => rmSync(tmp, { recursive: true, force: true }));
  const git = (...args) =>
    execFileSync(
      'git',
      [
        '-c',
        'user.name=Tester',
        '-c',
        'user.email=test@example.invalid',
        '-c',
        'commit.gpgsign=false',
        ...args
      ],
      { cwd: tmp, encoding: 'utf8' }
    ).trim();
  git('init', '-q', '--template=');
  const files = [
    ['templates/bumpthis.yml', 'templates/bumpthis.yml'],
    ['catalog/README.md', 'README.md'],
    ['catalog/.gitlab-ci.yml', '.gitlab-ci.yml'],
    ['examples/gitlab/.gitlab-ci.yml', 'examples/gitlab/.gitlab-ci.yml'],
    ['LICENSE', 'LICENSE']
  ];
  for (const [source] of files) {
    mkdirSync(dirname(join(tmp, source)), { recursive: true });
    writeFileSync(join(tmp, source), readFileSync(source));
  }
  git('add', '.');
  git('commit', '-qm', 'initial component');
  const first = git('rev-parse', 'HEAD');
  const source = 'templates/bumpthis.yml';
  const original = readFileSync(source, 'utf8');
  const updated = original + '# updated template\n';
  writeFileSync(join(tmp, source), updated);
  git('commit', '-qam', 'update component');
  const second = git('rev-parse', 'HEAD');
  writeFileSync(join(tmp, source), 'unreviewed edit');
  const assemble = (pin, output) =>
    spawnSync(
      'python3',
      [join(process.cwd(), 'scripts/export_gitlab_component.py'), pin, output],
      { cwd: tmp, encoding: 'utf8' }
    );
  for (const [pin, expected] of [
    [first, original],
    [second, updated]
  ]) {
    const output = join(tmp, pin);
    const run = assemble(pin, output);
    assert.equal(run.status, 0, run.stderr);
    for (const [input, target] of files) {
      assert.equal(
        readFileSync(join(output, target), 'utf8'),
        input === source ? expected : readFileSync(input, 'utf8')
      );
    }
    assert.equal(
      readFileSync(join(output, 'SOURCE_COMMIT'), 'utf8').trim(),
      pin
    );
    assert.notEqual(assemble(second, output).status, 0);
    assert.equal(readFileSync(join(output, source), 'utf8'), expected);
  }
  for (const pin of [
    'HEAD',
    first.slice(0, 7),
    git('rev-parse', 'HEAD^{tree}')
  ]) {
    const output = join(tmp, 'invalid');
    assert.notEqual(assemble(pin, output).status, 0);
    assert.equal(existsSync(output), false);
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
