import { ELEMENT_NODE, parse, walkSync } from 'ultrahtml';

const origin = 'https://bumpthis.dev';

export default function prerenderAnchors() {
  const pages = new Map<string, { anchors: Set<string>; links: Set<string> }>();
  const pagePath = (path: string) => path.replace(/\/$/, '') || '/';

  return {
    'prerender:generate'(route: {
      route: string;
      fileName?: string;
      contents?: string;
    }) {
      if (!route.fileName?.endsWith('.html') || !route.contents) return;

      const anchors = new Set<string>();
      const links = new Set<string>();
      walkSync(parse(route.contents), (node) => {
        if (node.type !== ELEMENT_NODE) return;
        const { id, name, href } = node.attributes;
        if (id) anchors.add(id);
        if (node.name !== 'a') return;
        if (name) anchors.add(name);
        if (href?.includes('#')) links.add(href);
      });
      pages.set(pagePath(route.route), { anchors, links });
    },
    'prerender:done'() {
      const errors = [];
      for (const [path, { links }] of pages) {
        for (const href of links) {
          const target = URL.parse(href, origin + path);
          if (target?.origin !== origin) continue;

          const fragment = target.hash.slice(1).split(':~:', 1)[0]!;
          if (!fragment || fragment.toLowerCase() === 'top') continue;

          // Nuxt Link Checker handles a link to a page that does not exist.
          const destination = pagePath(target.pathname);
          const page = pages.get(destination);
          if (!page) continue;

          let id = fragment;
          try {
            id = decodeURIComponent(fragment);
          } catch {
            // A literal percent sign can be part of an HTML id.
          }
          // A playground share URL uses a compressed or legacy JSON fragment.
          if (
            destination === '/playground' &&
            (id.startsWith('v2.') || id.startsWith('{'))
          )
            continue;
          if (!page.anchors.has(id)) {
            errors.push(
              `${path} links to ${href}, but ${destination} has no matching anchor.`
            );
          }
        }
      }
      if (errors.length) throw new Error(errors.join('\n'));
    }
  };
}
