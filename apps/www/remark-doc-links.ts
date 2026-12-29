import { posix } from 'node:path';

interface MarkdownNode {
  type: string;
  url?: string;
  data?: { hName?: string };
  children?: MarkdownNode[];
}

const origin = 'https://bumpthis.dev';
const playground = `${origin}/playground`;

// Keep links useful on GitHub and resolve Markdown files within the current
// docs version on the site.
export default function remarkDocLinks() {
  return (tree: MarkdownNode, file: { path?: string }) => {
    const docsFile = file.path?.match(/\/docs\/(.+\.md)$/)?.[1];
    if (!docsFile) return;
    const directory = posix.dirname(`/${docsFile}`);

    function visit(node: MarkdownNode) {
      if (node.type === 'link' || node.type === 'definition') {
        const match = node.url?.match(
          /^(?!\/|[a-z][a-z\d+.-]*:)([^?#]+)\.md([?#].*)?$/i
        );
        if (match) {
          const target = posix.resolve(directory, match[1]!);
          const route = target
            .split('/')
            .map((part) => part.replace(/^\d+\./, ''))
            .join('/')
            .replace(/\/index$/, '');
          node.url = (route || '/') + (match[2] ?? '');
        } else if (node.type === 'link' && node.url) {
          const { url } = node;
          if (url === origin || url === `${origin}/`) {
            node.url = '~/';
          } else if (url === playground || url.startsWith(`${playground}#`)) {
            // The playground is a Vue route shared by all docs versions.
            // Use NuxtLink to reach it without Duxt's version prefix.
            node.url = url.slice(origin.length);
            node.data = { ...node.data, hName: 'nuxt-link' };
          }
        }
      }
      node.children?.forEach(visit);
    }

    visit(tree);
  };
}
