import { defineNuxtConfig } from 'nuxt/config';
import prerenderAnchors from './prerender-anchors';
import remarkDocLinks from './remark-doc-links';

const repo = 'kirchDev/bumpthis';
const latest = await fetch(
  `https://api.github.com/repos/${repo}/releases/latest`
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
const routes = ['/llms.txt', '/llms-full.txt', '/rss.xml'];
// The crawler does not open the version switcher.
if (source === 'releases') routes.push('/main');

// Duxt reads app.config at build time and Nuxt also bundles it for the client.
process.env.DOCS_RELEASE_TAG = tag;
process.env.DOCS_CLI_VERSION = version;

export default defineNuxtConfig({
  extends: ['@kirchdev/duxt'],
  compatibilityDate: '2026-09-02',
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
      'process.env.DOCS_SOURCE': JSON.stringify(source),
      'process.env.DOCS_RELEASE_TAG': JSON.stringify(tag),
      'process.env.DOCS_CLI_VERSION': JSON.stringify(version)
    }
  },
  linkChecker: { failOnError: true, report: { json: true } },
  nitro: {
    compatibilityDate: '2026-09-02',
    hooks: prerenderAnchors(),
    prerender: {
      concurrency: 4,
      failOnError: true,
      routes
    }
  }
});
