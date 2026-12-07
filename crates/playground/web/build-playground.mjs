import { copyFileSync, cpSync, mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const output = 'dist/playground';
const shim = 'node_modules/@bjorn3/browser_wasi_shim';
mkdirSync(output, { recursive: true });
cpSync('crates/playground/web/site', output, { recursive: true });
cpSync(join(shim, 'dist'), join(output, 'wasi'), { recursive: true });
copyFileSync(join(shim, 'LICENSE-MIT'), join(output, 'wasi/LICENSE-MIT'));
copyFileSync(
  join(
    process.env.CARGO_TARGET_DIR ?? 'target',
    'wasm32-wasip1/release/bumpthis-playground.wasm'
  ),
  join(output, 'bumpthis.wasm')
);
writeFileSync(join(output, '.nojekyll'), '');
