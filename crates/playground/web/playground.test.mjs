import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { mkdtempSync, rmSync, readFileSync, writeFileSync } from 'node:fs';
import { randomBytes } from 'node:crypto';
import { deflateRawSync, inflateRawSync } from 'node:zlib';
import { test } from 'node:test';
import { predict } from '../../../dist/playground/predict.js';
import {
  readFragment,
  readImport,
  readInput,
  shareInput
} from './site/share.js';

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

test('Wasm agrees with CLI explanations and release notes across a revert chain', async (t) => {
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
  const cli = (command, ...options) =>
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
          repo,
          ...options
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
  for (const format of [
    [],
    ['--format=%H%n%B%x00'],
    ['--no-color', '--format=medium']
  ]) {
    const restored = await readImport(
      git('--no-pager', 'log', ...format, `${base.baseTag}..HEAD`),
      base
    );
    assert.deepEqual(restored.commits, commits);
  }

  const date = '2026-03-08';
  const head = git('rev-parse', 'HEAD');
  const previous = git('rev-parse', 'HEAD^');
  git('tag', 'v0.4.0-rc.2', previous);
  git('tag', 'v0.4.0-nightly.20260308.3', head);
  const versionTags = `v0.4.0-rc.2 ${previous}\nv0.4.0-nightly.20260308.3 ${head}`;
  for (const [prerelease, expected] of [
    ['rc', '0.4.0-rc.3'],
    ['beta', '0.4.0-beta.1'],
    ['alpha', '0.4.0-alpha.1'],
    ['nightly', '0.4.0-nightly.20260308.3'],
    ['snapshot', `0.4.0-snapshot.g${head}`]
  ]) {
    const result = predict(wasm, {
      ...base,
      commits,
      prerelease,
      date,
      versionTags
    });
    const expectedByCli = cli(
      'next',
      '--prerelease',
      prerelease,
      '--date',
      date
    );
    assert.equal(result.nextVersion, expected);
    assert.equal(result.nextVersion, expectedByCli.nextVersion);
    assert.ok(result.markdown.includes(expected));
  }
  assert.throws(
    () =>
      predict(wasm, {
        ...base,
        commits: [{ message: 'feat: export' }],
        prerelease: 'snapshot'
      }),
    /full Git object ID/
  );
  assert.equal(
    predict(wasm, {
      ...base,
      commits: [{ message: 'feat: export' }],
      prerelease: 'snapshot',
      targetId: head
    }).nextVersion,
    `0.4.0-snapshot.g${head}`
  );

  writeFileSync(join(repo, 'bumpthis.toml'), 'version-scheme = "calver"\n');
  git('tag', 'v2026.3.2', git('rev-list', '--max-parents=0', 'HEAD'));
  for (const [date, expected] of [
    ['2026-03-08', '2026.3.3'],
    ['2026-04-01', '2026.4.0']
  ]) {
    const result = predict(wasm, {
      ...base,
      baseTag: 'v2026.3.2',
      commits,
      versionScheme: 'calver',
      date
    });
    assert.equal(result.nextVersion, expected);
    assert.equal(result.nextVersion, cli('next', '--date', date).nextVersion);
  }

  const targets = [
    'npm',
    'crates-io',
    'pypi',
    'oci',
    'android',
    'apple',
    'maven',
    'nuget',
    'rubygems',
    'go',
    'helm',
    'debian',
    'vscode',
    'chrome'
  ];
  const targetConfig = targets
    .map((target) => `[version-targets.".".${target}]`)
    .join('\n');
  const projectFileChecks = {
    go: 'go.mod has no readable module directive.',
    debian: 'debian/changelog has no readable changelog version.'
  };
  const firstCommit = git('rev-list', '--max-parents=0', 'HEAD');
  for (const [versionScheme, baseline, expected, calverPattern, prerelease] of [
    ['semver', '1.3.0', '1.4.0-rc.1', undefined, 'rc'],
    ['calver', '26.03', '26.03-rc.1', 'YY.0M', 'rc'],
    ['calver', '2026.3.2.3', '2026.3.3.0', 'YYYY.M.MINOR.MICRO'],
    ['calver', '2026.09.2', '2026.10.0', 'YYYY.0W.MICRO'],
    ['pep440', '1.3.0.post1', '1.4.0a1', undefined, 'a'],
    ['four-part', '1.3.0.7', '1.4.0.8'],
    ['sequential', '42', '43']
  ]) {
    const tagPrefix = calverPattern ?? versionScheme;
    writeFileSync(
      join(repo, 'bumpthis.toml'),
      `version-scheme = "${versionScheme}"\ntag-template = 'test-${tagPrefix}-{version}'\n` +
        (calverPattern ? `calver-pattern = "${calverPattern}"\n` : '') +
        targetConfig
    );
    git('tag', `test-${tagPrefix}-${baseline}`, firstCommit);
    const compared = cli(
      'explain',
      '--date',
      date,
      ...(prerelease ? ['--prerelease', prerelease] : [])
    );
    const result = predict(wasm, {
      ...base,
      baseTag: `v${baseline}`,
      versionScheme,
      calverPattern,
      prerelease,
      date,
      targets,
      commits
    });
    assert.equal(result.nextVersion, expected);
    assert.equal(result.nextVersion, compared.nextVersion);
    const renderedTargets = compared.versionTargets.map((row) => {
      const fileCheck = projectFileChecks[row.target];
      if (!fileCheck || row.version === undefined) return row;
      const { blocker, ...rendered } = row;
      assert.ok(blocker?.message.endsWith(fileCheck));
      return rendered;
    });
    assert.deepEqual(result.versionTargets, renderedTargets);
    assert.equal(result.versionTargets.length, targets.length);
    assert.ok(
      result.versionTargets.every((target) => !('buildNumbers' in target))
    );
    if (calverPattern === 'YY.0M') {
      const npm = result.versionTargets.find(
        (target) => target.target === 'npm'
      );
      assert.match(npm.blocker.message, /require SemVer/);
      assert.ok(npm.blocker.suggestion);
      assert.equal('version' in npm, false);
    }
  }
  assert.throws(
    () =>
      predict(wasm, {
        ...base,
        commits,
        versionScheme: 'calver',
        calverPattern: 'invalid',
        date,
        targets
      }),
    /the pattern must start with YYYY or YY/
  );
});

test('pasted pager logs accept visible NUL separators and preserve commit text', async () => {
  const commits = [
    {
      id: 'a'.repeat(40),
      message: 'feat: add export\n\n^@\nKeep this literal.'
    },
    { id: 'b'.repeat(40), message: 'revert: aaaaaaaa' }
  ];
  const pasted = commits
    .toReversed()
    .map(({ id, message }) => `${id}\n${message}\n^@`)
    .join('\n');
  assert.deepEqual((await readImport(pasted, base)).commits, commits);
});

test('forecasts and shared links ignore fields hidden for the selected version form', async () => {
  const previous = 'a'.repeat(40);
  const head = 'b'.repeat(40);
  const candidate = {
    ...base,
    version: 1,
    versionScheme: 'semver',
    prerelease: 'rc',
    versionTags: `v0.4.0-rc.2 ${previous}`,
    candidateChanged: true,
    commits: [
      { id: previous, message: 'feat: add export' },
      { id: head, message: 'fix: preserve whitespace' }
    ]
  };
  const stale = { ...candidate, targetId: previous, date: '2026-03-08' };
  assert.equal(predict(wasm, stale).nextVersion, '0.4.0-rc.3');
  const { fragment } = await shareInput(stale);
  assert.deepEqual(
    JSON.parse(inflateRawSync(Buffer.from(fragment.slice(4), 'base64url'))),
    { ...candidate, version: 2 }
  );

  const snapshot = {
    ...stale,
    prerelease: 'snapshot',
    targetId: head,
    versionTags: 'invalid tag'
  };
  assert.equal(predict(wasm, snapshot).nextVersion, `0.4.0-snapshot.g${head}`);
  const sharedSnapshot = await shareInput(snapshot);
  const decoded = JSON.parse(
    inflateRawSync(Buffer.from(sharedSnapshot.fragment.slice(4), 'base64url'))
  );
  for (const hidden of ['date', 'versionTags', 'candidateChanged']) {
    assert.equal(Object.hasOwn(decoded, hidden), false);
  }
  assert.equal(decoded.targetId, head);
});

test('shared examples round-trip ordered messages, IDs, options and Unicode', async () => {
  const input = {
    ...base,
    version: 2,
    versionScheme: 'calver',
    calverPattern: 'YY.0M.MICRO',
    prerelease: 'nightly',
    date: '2026-03-08',
    targetId: 'a'.repeat(40),
    versionTags: 'v26.03.0',
    targets: [
      'pypi',
      'oci',
      'maven',
      'nuget',
      'rubygems',
      'go',
      'helm',
      'debian',
      'vscode',
      'chrome'
    ],
    commits: [
      { id: 'beef', message: 'feat: 100% 🎶 #2\n\nBody' },
      { message: 'revert: beef' }
    ]
  };
  const { fragment } = await shareInput(input);
  assert.match(fragment, /^#v3\.[\w-]+$/);
  assert.deepEqual(await readFragment(fragment), input);
  const legacy = { ...base, version: 1, commits: input.commits };
  assert.deepEqual(
    await readFragment('#' + encodeURIComponent(JSON.stringify(legacy))),
    legacy
  );
  const legacyCalver = {
    ...legacy,
    versionScheme: 'calver',
    date: '2026-03-08'
  };
  const oldFragment =
    '#v2.' + deflateRawSync(JSON.stringify(legacyCalver)).toString('base64url');
  const restored = await readFragment(oldFragment);
  assert.deepEqual(restored, legacyCalver);
  const oldPreview = predict(wasm, {
    ...restored,
    commits: [{ message: 'fix: export' }]
  });
  assert.equal(oldPreview.nextVersion, '2026.3.0');
  assert.deepEqual(oldPreview.versionTargets, []);
  assert.deepEqual(
    await readImport(`https://bumpthis.dev/playground${fragment}`, base),
    input
  );
  assert.deepEqual(await readImport(JSON.stringify(input), base), input);
  for (const bad of [
    '#%ZZ',
    '#' + encodeURIComponent(JSON.stringify(input)),
    '#%7B%7D',
    '#' + 'x'.repeat(8000)
  ]) {
    await assert.rejects(() => readFragment(bad));
  }
  assert.throws(() => readInput(JSON.stringify({ ...input, commits: [null] })));
  const compressible = { ...input, commits: [{ message: '文'.repeat(8000) }] };
  assert.deepEqual(
    await readFragment((await shareInput(compressible)).fragment),
    compressible
  );
  const large = {
    ...input,
    commits: [{ message: randomBytes(10_000).toString('hex') }]
  };
  const copy = await shareInput(large);
  assert.equal(copy.fragment, undefined);
  assert.deepEqual(readInput(copy.text), large);
});

test('links, pasted JSON and Git logs reject more than 500 commits', async () => {
  const commits = Array.from({ length: 501 }, (_, i) => ({
    id: i.toString(16).padStart(40, '0'),
    message: 'fix: preserve this commit'
  }));
  const input = { ...base, version: 1, commits };
  const encoded = await new Response(
    new Blob([JSON.stringify(input)])
      .stream()
      .pipeThrough(new CompressionStream('deflate-raw'))
  ).arrayBuffer();
  const link = `https://bumpthis.dev/playground#v2.${Buffer.from(encoded).toString('base64url')}`;
  const log = commits
    .map(({ id, message }) => `${id}\n${message}\n\0`)
    .join('\n');
  const defaultLog = commits
    .map(({ id, message }) => `commit ${id}\n\n    ${message}\n`)
    .join('\n');
  for (const text of [JSON.stringify(input), log, defaultLog, link]) {
    await assert.rejects(
      () => readImport(text, base),
      /500 commits.*<tag>\.\.HEAD/
    );
  }
  assert.equal(
    readInput(JSON.stringify({ ...input, commits: commits.slice(1) })).commits
      .length,
    500
  );
});
