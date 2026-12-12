import { readdirSync, readFileSync } from 'node:fs';
import { defineNuxtConfig } from 'nuxt/config';
import { predict } from '../../dist/playground/predict.js';
import { playgroundExample } from './playground-example';
import prerenderAnchors from './prerender-anchors';
import remarkDocLinks from './remark-doc-links';

const repo = 'kirchDev/bumpthis';
// Anonymous API calls share a 60-an-hour limit per runner address; CI passes
// its read-only token so the lookup does not fail on a busy runner.
const latest = await fetch(
  `https://api.github.com/repos/${repo}/releases/latest`,
  process.env.GITHUB_TOKEN
    ? { headers: { authorization: `Bearer ${process.env.GITHUB_TOKEN}` } }
    : undefined
);
if (!latest.ok)
  throw new Error(`Could not read the latest CLI release (${latest.status})`);
const { tag_name: tag } = (await latest.json()) as { tag_name: string };

const manifest = await fetch(
  `https://raw.githubusercontent.com/${repo}/${encodeURIComponent(tag)}/crates/cli/Cargo.toml`
);
if (!manifest.ok)
  throw new Error(
    `Could not read the CLI manifest at ${tag} (${manifest.status})`
  );
const version = (await manifest.text()).match(/^version\s*=\s*"([^"]+)"/m)?.[1];
if (!version)
  throw new Error(`No package version in the CLI manifest at ${tag}`);

const source = process.env.DOCS_SOURCE === 'releases' ? 'releases' : 'checkout';
const icons = new Set<string>();
for (const folder of [
  '../../docs/',
  './app/',
  './node_modules/@kirchdev/duxt/app/'
]) {
  const base = new URL(folder, import.meta.url);
  for (const file of readdirSync(base, { recursive: true, encoding: 'utf8' })) {
    if (!/\.(md|ya?ml|ts|vue)$/.test(file)) continue;
    for (const [icon] of readFileSync(new URL(file, base), 'utf8').matchAll(
      /\b(?:lucide|simple-icons|vscode-icons):[a-z0-9-]+/g
    )) {
      icons.add(icon);
    }
  }
}

const playgroundEngine = await WebAssembly.compile(
  readFileSync(new URL('../../dist/playground/bumpthis.wasm', import.meta.url))
);
const playgroundPreview = predict(playgroundEngine, playgroundExample);

// Duxt reads app.config at build time and Nuxt also bundles it for the client.
process.env.DOCS_RELEASE_TAG = tag;
process.env.DOCS_CLI_VERSION = version;

export default defineNuxtConfig({
  extends: ['@kirchdev/duxt'],
  compatibilityDate: '2026-09-02',
  css: ['~/assets/css/site.css'],
  icon: { provider: 'none', clientBundle: { icons: [...icons] } },
  app: {
    head: {
      link: [{ rel: 'icon', type: 'image/svg+xml', href: '/favicon.svg' }]
    }
  },
  i18n: { baseUrl: 'https://bumpthis.dev' },
  content: {
    build: {
      markdown: {
        remarkPlugins: { 'docs-links': { instance: remarkDocLinks } }
      }
    }
  },
  vite: {
    define: {
      __PLAYGROUND_STARTING_PREVIEW__: JSON.stringify(playgroundPreview),
      'process.env.DOCS_SOURCE': JSON.stringify(source),
      'process.env.DOCS_RELEASE_TAG': JSON.stringify(tag),
      'process.env.DOCS_CLI_VERSION': JSON.stringify(version)
    }
  },
  linkChecker: { failOnError: true, report: { json: true } },
  routeRules: {
    '/playground': { prerender: true },
    // Duxt also requests a Markdown version. The playground is a Vue route.
    '/playground.md': { prerender: false }
  },
  nitro: {
    compatibilityDate: '2026-09-02',
    // Duxt's prerender bundle uses BigInt literals, which require ES2020.
    esbuild: { options: { target: 'es2020' } },
    publicAssets: [
      { dir: '../../dist/playground', baseURL: '/playground-assets' }
    ],
    hooks: prerenderAnchors(),
    prerender: {
      concurrency: 4,
      failOnError: true,
      routes: source === 'releases' ? ['/main'] : []
    }
  }
});
