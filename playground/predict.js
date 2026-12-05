import { File, OpenFile, WASI } from './wasi/index.js';

// Only stdin, stdout and stderr are exposed, all backed by browser memory.
export function predict(module, input) {
  const stdin = new File(new TextEncoder().encode(JSON.stringify(input)));
  const stdout = new File([]);
  const stderr = new File([]);
  const wasi = new WASI(
    [],
    [],
    [stdin, stdout, stderr].map((file) => new OpenFile(file))
  );
  const instance = new WebAssembly.Instance(module, {
    wasi_snapshot_preview1: wasi.wasiImport
  });
  if (wasi.start(instance) !== 0)
    throw new Error(new TextDecoder().decode(stderr.data));
  const result = JSON.parse(new TextDecoder().decode(stdout.data));
  if (result.error) throw new Error(result.error);
  return result;
}
