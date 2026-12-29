import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  chmodSync,
  copyFileSync,
  mkdirSync,
  readFileSync,
  writeFileSync
} from 'node:fs';
import { join, resolve } from 'node:path';

const [, , version, assets, destination] = process.argv;
if (!version || !assets || !destination) {
  throw new Error(
    'Usage: node npm/pack.mjs <version> <release-assets> <output>'
  );
}
const output = resolve(destination);
const sums = readFileSync(join(assets, 'SHA256SUMS'), 'utf8').split(/\r?\n/);
const platforms = {
  'linux-x64': 'x86_64-unknown-linux-musl',
  'linux-arm64': 'aarch64-unknown-linux-musl',
  'darwin-x64': 'x86_64-apple-darwin',
  'darwin-arm64': 'aarch64-apple-darwin',
  'win32-x64': 'x86_64-pc-windows-msvc'
};
const archives = Object.entries(platforms).map(([platform, target]) => {
  const file = `bumpthis-${target}.tar.gz`;
  const path = resolve(assets, file);
  const records = sums.filter((line) => line.endsWith(`  ${file}`));
  const hash = createHash('sha256').update(readFileSync(path)).digest('hex');
  if (records.length !== 1 || records[0] !== `${hash}  ${file}`) {
    throw new Error(`Checksum verification failed for ${file}`);
  }
  return [platform, path];
});

const root = new URL('../', import.meta.url);
const common = {
  version,
  description:
    'Predicts and explains the next release version from Conventional Commits.',
  license: 'MIT',
  repository: {
    type: 'git',
    url: 'git+https://github.com/kirchDev/bumpthis.git'
  },
  files: ['bin']
};
mkdirSync(output);
function pack(directory, manifest) {
  copyFileSync(new URL('LICENSE', root), join(directory, 'LICENSE'));
  writeFileSync(
    join(directory, 'package.json'),
    JSON.stringify({ ...common, ...manifest })
  );
  const metadata = execFileSync(
    'npm',
    [
      'pack',
      directory,
      '--ignore-scripts',
      '--workspaces=false',
      '--json',
      '--pack-destination',
      output
    ],
    {
      cwd: output,
      encoding: 'utf8',
      // Node can hang when npm exits while it compiles in the background
      // (nodejs/node#64274). The interpreter never does.
      env: {
        ...process.env,
        NODE_OPTIONS: `${process.env.NODE_OPTIONS ?? ''} --jitless`.trim()
      }
    }
  );
  // npm 11 returns an array, npm 12 keys the result by package name.
  const records = JSON.parse(metadata);
  const record = Array.isArray(records) ? records[0] : records?.[manifest.name];
  const basename = manifest.name.replace('@', '').replace('/', '-');
  const filename = `${basename}-${version}.tgz`;
  const integrity = createHash('sha512')
    .update(readFileSync(join(output, filename)))
    .digest('base64');
  if (
    !record ||
    Object.keys(records).length !== 1 ||
    record.name !== manifest.name ||
    record.version !== version ||
    record.filename !== filename ||
    record.integrity !== `sha512-${integrity}`
  ) {
    throw new Error(
      `Unexpected npm pack result for ${manifest.name}@${version}`
    );
  }
  writeFileSync(
    join(output, `${manifest.name.split('/').pop()}.json`),
    metadata
  );
}

const optionalDependencies = {};
for (const [platform, archive] of archives) {
  const [os, cpu] = platform.split('-');
  const name = `@kirchdev/bumpthis-${platform}`;
  const directory = join(output, platform);
  const bin = join(directory, 'bin');
  const binary = os === 'win32' ? 'bumpthis.exe' : 'bumpthis';
  mkdirSync(bin, { recursive: true });
  execFileSync('tar', ['-xzf', archive, '-C', bin, binary]);
  chmodSync(join(bin, binary), 0o755);
  pack(directory, { name, os: [os], cpu: [cpu], preferUnplugged: true });
  optionalDependencies[name] = version;
}

const launcher = join(output, 'launcher');
mkdirSync(join(launcher, 'bin'), { recursive: true });
copyFileSync(new URL('README.md', root), join(launcher, 'README.md'));
copyFileSync(
  new URL('bumpthis.mjs', import.meta.url),
  join(launcher, 'bin/bumpthis.mjs')
);
chmodSync(join(launcher, 'bin/bumpthis.mjs'), 0o755);
pack(launcher, {
  name: 'bumpthis',
  bin: { bumpthis: 'bin/bumpthis.mjs' },
  optionalDependencies
});
