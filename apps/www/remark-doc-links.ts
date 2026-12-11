import { posix } from 'node:path';

interface MarkdownNode {
  type: string;
  url?: string;
  children?: MarkdownNode[];
}

// Keep links to Markdown files useful on GitHub and resolve them within the
// current docs version on the site.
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
        }
      }
      node.children?.forEach(visit);
    }

    visit(tree);
  };
}
