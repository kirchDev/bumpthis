#!/usr/bin/env node
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';

const own = JSON.parse(
  readFileSync(new URL('../package.json', import.meta.url))
);
const platform = `${process.platform}-${process.arch}`;
const name = `@kirchdev/bumpthis-${platform}`;

function fail(message) {
  console.error(message);
  process.exit(1);
}

if (!own.optionalDependencies[name]) {
  fail(
    `bumpthis has no npm binary for ${platform}. Try cargo install bumpthis.`
  );
}
let manifest;
try {
  manifest = createRequire(import.meta.url).resolve(`${name}/package.json`);
} catch {
  fail(
    `Missing ${name}. Reinstall bumpthis with optional dependencies enabled.`
  );
}
const found = JSON.parse(readFileSync(manifest));
if (found.name !== name || found.version !== own.version) {
  fail(
    `Expected ${name}@${own.version}, found ${found.name}@${found.version}. Reinstall bumpthis.`
  );
}

const binary = process.platform === 'win32' ? 'bumpthis.exe' : 'bumpthis';
const child = spawnSync(
  join(dirname(manifest), 'bin', binary),
  process.argv.slice(2),
  {
    stdio: 'inherit'
  }
);
if (child.error) fail(child.error.message);
if (child.signal) process.kill(process.pid, child.signal);
process.exit(child.status ?? 1);
