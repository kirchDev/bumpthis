// Checkout gives every file a new mtime. Cargo then rebuilds even unchanged
// workspace crates from a restored target directory. Reuse an earlier source
// time only for a complete crate source tree with identical paths and bytes.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  closeSync,
  constants,
  fstatSync,
  futimesSync,
  lstatSync,
  mkdirSync,
  openSync,
  readFileSync,
  writeFileSync
} from 'node:fs';

const directory = 'target/release';
const manifest = directory + '/ci-sources.json';
let previous = {};
try {
  previous = JSON.parse(readFileSync(manifest, 'utf8'));
} catch (error) {
  if (error.code !== 'ENOENT') throw error;
}
const current = {};
const files = execFileSync(
  'git',
  [
    'ls-files',
    '-z',
    'crates/*/src/**',
    'crates/cli/tests/**',
    'crates/cli/schema/**',
    'crates/cli/examples/**',
    // These fixtures are compiled into release_pr via include_str!/include_bytes!.
    'examples/plugins/commit-rules.wat',
    'examples/version-file-plugin/edition.wasm'
  ],
  { encoding: 'utf8' }
)
  .split('\0')
  .filter(Boolean);
for (const [name, paths] of Object.entries(
  // A fixture edit must invalidate test binaries without rebuilding the CLI.
  Object.groupBy(files, (path) => {
    if (path.startsWith('examples/')) return 'cli/fixtures';
    const [, crate, tree] = path.split('/');
    return tree === 'src' ? crate : crate + '/' + tree;
  })
)) {
  const digest = createHash('sha256');
  // The files whose timestamps change must be the same ones we hashed.
  const handles = [];
  try {
    let latest = 0;
    for (const path of paths) {
      const fd = openSync(path, constants.O_RDWR | (constants.O_NOFOLLOW ?? 0));
      handles.push(fd);
      const stat = fstatSync(fd);
      // Windows lacks O_NOFOLLOW. Check the directory entry after opening.
      const entry = lstatSync(path);
      if (!entry.isFile() || entry.dev !== stat.dev || entry.ino !== stat.ino) {
        throw new Error('Expected regular Rust source: ' + path);
      }
      digest.update(JSON.stringify([path, stat.size])).update(readFileSync(fd));
      latest = Math.max(latest, stat.mtimeMs);
    }
    const hash = digest.digest('hex');
    const cached = previous[name];
    if (cached?.hash === hash && cached.time > 0 && cached.time < latest) {
      const date = new Date(cached.time);
      for (const fd of handles) futimesSync(fd, date, date);
      latest = cached.time;
      console.log('Restored unchanged sources for ' + name);
    }
    current[name] = { hash, time: Math.floor(latest) };
  } finally {
    for (const fd of handles) closeSync(fd);
  }
}
mkdirSync(directory, { recursive: true });
writeFileSync(manifest, JSON.stringify(current));
