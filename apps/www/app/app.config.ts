const repo = 'kirchDev/bumpthis';
const tag = process.env.DOCS_RELEASE_TAG!;
const version = process.env.DOCS_CLI_VERSION!;
const imageTag = version.replace('+', '_');
const released = process.env.DOCS_SOURCE === 'releases';

export default defineAppConfig({
  duxt: {
    title: 'bumpthis',
    locales: ['en-GB'],
    version,
    feedback: false,
    sources: [
      {
        repo,
        path: 'docs',
        content: released,
        refs: [
          { tag, default: true },
          ...(released ? [{ branch: 'main', status: 'upcoming' as const }] : [])
        ],
        generated: [
          {
            type: 'changelog',
            path: 'crates/cli/CHANGELOG.md',
            label: 'Releases',
            navigation: 'navigation'
          }
        ]
      },
      ...(!released
        ? [
            {
              path: 'docs',
              version: 'main',
              default: true,
              status: 'upcoming' as const,
              origin: { repo, ref: 'dev', path: 'docs' }
            }
          ]
        : [])
    ],
    sourceOptions: { showRepo: false },
    navigation: [
      { label: 'Docs', icon: 'lucide:book-open-text' },
      { label: 'Releases', to: '/releases', icon: 'lucide:tag' }
    ],
    sections: [
      {
        label: 'Getting started',
        to: '/getting-started',
        icon: 'lucide:rocket'
      },
      { label: 'Concepts', to: '/concepts', icon: 'lucide:compass' },
      { label: 'Guides', to: '/guides', icon: 'lucide:book-open' },
      { label: 'Reference', to: '/reference', icon: 'lucide:list' },
      {
        label: 'Contributing',
        to: '/contributing',
        icon: 'lucide:git-pull-request'
      }
    ],
    links: [
      {
        icon: 'simple-icons:github',
        to: `https://github.com/${repo}`,
        label: 'GitHub'
      }
    ],
    feed: { path: '/releases', title: 'bumpthis releases' },
    decisionLog: { section: 'contributing' },
    landing: {
      headline: 'Know what you’re releasing',
      description:
        'bumpthis reads Conventional Commits to predict the next version, explain the bump and publish your release.',
      command: {
        choices: [
          { label: 'npm', command: 'npm install -g bumpthis' },
          { label: 'Cargo', command: 'cargo install --locked bumpthis' },
          {
            label: 'Container image',
            icon: 'simple-icons:docker',
            command: `docker run --rm -v "$PWD:/repo:ro" ghcr.io/kirchdev/bumpthis:${imageTag} next`
          },
          {
            label: 'GitHub Action',
            icon: 'simple-icons:githubactions',
            command: `- uses: ${repo}@${tag}`
          }
        ]
      },
      actions: [
        {
          label: 'Get started',
          to: '/getting-started',
          icon: 'lucide:arrow-right'
        },
        {
          label: 'View releases',
          to: '/releases',
          icon: 'lucide:tag',
          variant: 'outline'
        }
      ],
      features: [
        {
          title: 'Explain the next version',
          description: 'See which commits change the version and why.',
          icon: 'lucide:git-commit-horizontal'
        },
        {
          title: 'Manage releases in CI',
          description:
            'Prepare a release pull request, then tag and publish its merge.',
          icon: 'lucide:git-pull-request'
        },
        {
          title: 'Release a monorepo',
          description:
            'Version components independently or share a version across a family.',
          icon: 'lucide:boxes'
        },
        {
          title: 'Connect an agent',
          description:
            'Use the MCP server to inspect release predictions and notes.',
          icon: 'lucide:plug'
        }
      ]
    }
  }
});
