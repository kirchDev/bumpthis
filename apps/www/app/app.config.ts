const repo = 'kirchDev/bumpthis';
const tag = process.env.DOCS_RELEASE_TAG!;
const version = process.env.DOCS_CLI_VERSION!;
const imageTag = version.replace('+', '_');
const released = process.env.DOCS_SOURCE === 'releases';

export default defineAppConfig({
  duxt: {
    title: 'bumpthis',
    logo: {
      src: '/wordmark.svg',
      srcDark: '/wordmark-dark.svg',
      alt: 'bumpthis'
    },
    ogImage: { accent: '#34d399', theme: 'dark' },
    locales: ['en-GB'],
    version,
    feedback: false,
    since: { hideOlder: false },
    sources: [
      {
        repo,
        path: 'docs',
        content: released,
        refs: [
          { tag, label: version, default: true },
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
      { label: 'Releases', to: '/releases', icon: 'lucide:tag' },
      { label: 'Playground', to: '/playground', icon: 'lucide:play' }
    ],
    sections: [
      {
        label: 'Getting started',
        to: '/getting-started',
        icon: 'lucide:rocket'
      },
      { label: 'Concepts', to: '/concepts', icon: 'lucide:compass' },
      { label: 'Predict', to: '/predict', icon: 'lucide:telescope' },
      {
        label: 'Prepare',
        to: '/prepare',
        icon: 'lucide:git-pull-request-arrow'
      },
      { label: 'Publish', to: '/publish', icon: 'lucide:package-check' },
      { label: 'Integrate', to: '/integrate', icon: 'lucide:plug' },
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
    sidebar: { pageIcons: false },
    decisionLog: { section: 'contributing' },
    landing: {
      headline: 'Know what you’re releasing',
      description:
        'bumpthis reads Conventional Commits to predict the next version, explain the bump and publish your release.',
      command: {
        sync: 'install',
        choices: [
          {
            label: 'Install script',
            icon: 'lucide:square-terminal',
            os: ['linux', 'macos'],
            command: `curl -fsSL https://raw.githubusercontent.com/${repo}/main/install.sh | sh`
          },
          {
            label: 'Homebrew',
            os: ['linux', 'macos'],
            command: 'brew install kirchdev/tap/bumpthis'
          },
          { label: 'npm', os: ['windows'], command: 'npm install -g bumpthis' },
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
          label: 'Compare tools',
          to: `${released ? '/main' : ''}/getting-started/comparison`,
          icon: 'lucide:scale',
          variant: 'outline'
        }
      ],
      stats: [
        { value: '5', label: 'install methods', icon: 'lucide:download' },
        { value: '6', label: 'CI platforms', icon: 'lucide:workflow' },
        {
          value: '0',
          label: 'tokens for local predictions',
          icon: 'lucide:key-round'
        }
      ],
      demo: {
        height: '22rem',
        tabs: [
          {
            label: 'Terminal',
            terminal: [
              { prompt: '~/search-app $' },
              { command: 'bumpthis next' },
              { output: '1.4.0 (minor)' },
              { command: 'bumpthis explain' },
              {
                output: [
                  '54ead8e  fix: keep saved filters  patch (type mapping)',
                  '7914f12  feat: export search results  minor (type mapping)',
                  '54ead8e  strategy: unknown (none)',
                  '7914f12  strategy: unknown (none)',
                  'Deciding commit: 7914f12  feat: export search results',
                  '1.4.0 (minor)'
                ].join('\n')
              }
            ]
          }
        ]
      },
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
          title: 'Predict releases offline',
          description:
            'Read commits and release tags from your local Git checkout.',
          icon: 'lucide:wifi-off'
        },
        {
          title: 'Preview release notes',
          description:
            'Review the changelog for the next release before tagging it.',
          icon: 'lucide:file-text'
        },
        {
          title: 'Find out why a release is quiet',
          description: 'Use doctor to see why no version bump is pending.',
          icon: 'lucide:stethoscope'
        },
        {
          title: 'Check Rust API changes',
          description:
            'Raise the planned bump when a public API change requires it.',
          icon: 'lucide:shield-check'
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
