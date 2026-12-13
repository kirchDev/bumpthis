import { resolveLatestRefs } from '@kirchdev/duxt/sources-git';
import { resolveSources, versionTagName } from '@kirchdev/duxt/sources-resolve';
import { readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { defineNuxtConfig } from 'nuxt/config';
import { predict } from '../../dist/playground/predict.js';
import { releaseSource } from './app/release-source';
import { playgroundExample } from './playground-example';
import prerenderAnchors from './prerender-anchors';
import remarkDocLinks from './remark-doc-links';

const releaseSources = resolveLatestRefs([releaseSource]);
const editions = resolveSources(releaseSources);
const tag = editions.find((edition) => edition.isDefault)?.ref;
if (!tag) throw new Error('Could not resolve the default CLI release');
const version = versionTagName(tag).replace(/^v/, '');

// Cloudflare serves only the generated assets. Export the release aliases
// there as 301s, including the former version labels without a leading v.
const aliases = releaseSources[0]?.releaseAliases ?? {};
const releaseRedirects = editions.flatMap(({ ref, prefix }) => {
  if (!ref) return [];
  return (aliases[ref] ?? []).flatMap((releaseTag) => {
    const release = versionTagName(releaseTag);
    const paths = new Set([release, release.replace(/^v/, '')]);
    return [...paths].map((path) => ({ from: `/${path}`, to: prefix }));
  });
});
const releaseAliasRules = [
  ...releaseRedirects.map(({ from, to }) => `${from} ${to || '/'} 301`),
  ...releaseRedirects.map(({ from, to }) => `${from}/* ${to}/:splat 301`)
];

const source = process.env.DOCS_SOURCE === 'releases' ? 'releases' : 'checkout';
// The old Guides indexes use this icon, which is absent from the checkout.
const icons = new Set(source === 'releases' ? ['lucide:map'] : []);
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
  hooks: {
    'nitro:init'(nitro) {
      if (!nitro.options.static) return;
      nitro.hooks.hook('prerender:done', () => {
        // Export Duxt's redirect only in editions that contain the rename.
        const redirects = Object.entries(nitro.options.routeRules).flatMap(
          ([path, { redirect }]) =>
            path.endsWith('/contributing/cut-a-release') &&
            redirect?.statusCode === 301
              ? [`${path} ${redirect.to} 301`]
              : []
        );
        if (source === 'releases') redirects.push(...releaseAliasRules);
        if (!redirects.length) return;
        writeFileSync(
          join(nitro.options.output.publicDir, '_redirects'),
          `${redirects.join('\n')}\n`
        );
      });
    }
  },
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
