// Checkout gives every file a new mtime. Cargo then rebuilds even unchanged
// workspace crates from a restored target directory. Reuse an earlier source
// time only for a complete crate source tree with identical paths and bytes.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  existsSync,
  lstatSync,
  mkdirSync,
  readFileSync,
  utimesSync,
  writeFileSync
} from 'node:fs';

const directory = 'target/release';
const manifest = directory + '/ci-sources.json';
const previous = existsSync(manifest)
  ? JSON.parse(readFileSync(manifest, 'utf8'))
  : {};
const current = {};
const files = execFileSync('git', ['ls-files', '-z', 'crates/*/src/**'], {
  encoding: 'utf8'
})
  .split('\0')
  .filter(Boolean);
for (const [name, paths] of Object.entries(
  Object.groupBy(files, (path) => path.split('/')[1])
)) {
  const digest = createHash('sha256');
  let latest = 0;
  for (const path of paths) {
    const stat = lstatSync(path);
    if (!stat.isFile())
      throw new Error('Expected regular Rust source: ' + path);
    digest.update(JSON.stringify([path, stat.size])).update(readFileSync(path));
    latest = Math.max(latest, stat.mtimeMs);
  }
  const hash = digest.digest('hex');
  const cached = previous[name];
  if (cached?.hash === hash && cached.time > 0 && cached.time < latest) {
    const date = new Date(cached.time);
    for (const path of paths) utimesSync(path, date, date);
    latest = cached.time;
    console.log('Restored unchanged sources for ' + name);
  }
  current[name] = { hash, time: Math.floor(latest) };
}
mkdirSync(directory, { recursive: true });
writeFileSync(manifest, JSON.stringify(current));
