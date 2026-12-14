export async function loadPlaygroundEngine() {
  const assets = '/playground-assets';
  const adapterUrl = `${assets}/predict.js`;
  try {
    const [response, { predict }] = await Promise.all([
      fetch(`${assets}/bumpthis.wasm`),
      import(/* @vite-ignore */ adapterUrl) as Promise<
        typeof import('../../../../dist/playground/predict.js')
      >
    ]);
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    const engine = await WebAssembly.compile(await response.arrayBuffer());
    return (input: Parameters<typeof predict>[1]) => predict(engine, input);
  } catch (error) {
    throw new Error(`Could not load the WebAssembly release engine. ${error}`);
  }
}
