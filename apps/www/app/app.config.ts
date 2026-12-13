import { releaseSource, repository as repo } from './release-source';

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
        ...(released
          ? releaseSource
          : { repo, path: 'docs', content: false, refs: [{ tag }] }),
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
      badge: {
        label: 'v{version}',
        icon: 'lucide:tag',
        to: '/releases'
      },
      headline: 'Know what you’re releasing',
      description:
        'bumpthis reads Conventional Commits to predict the next version, explain the bump, and publish your release.',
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
            command: `- uses: ${repo}@${tag}\n  with:\n    version: ${tag}`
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
        { value: '6', label: 'CI integrations', icon: 'lucide:workflow' },
        {
          value: '0',
          label: 'tokens for local predictions',
          icon: 'lucide:key-round'
        }
      ],
      demo: {
        height: '16rem',
        tabs: [
          {
            label: 'Terminal',
            icon: 'lucide:square-terminal',
            terminal: [
              { prompt: '~/search-app $' },
              { command: 'git describe --tags --abbrev=0' },
              { output: 'v1.3.2' },
              { command: 'bumpthis next' },
              { output: '1.4.0 (minor)' }
            ]
          },
          {
            label: 'First run',
            icon: 'lucide:book-open-text',
            to: '/getting-started/first-run'
          }
        ]
      },
      showcase: [
        {
          title: 'See why the version changes',
          description:
            'Check what each commit contributes. The explanation identifies the rule that applies to each commit and the commit that determines the bump.',
          action: {
            label: 'Make your first prediction',
            to: '/getting-started/first-run'
          },
          demo: {
            type: 'terminal',
            terminal: [
              { prompt: '~/search-app $' },
              { command: 'bumpthis explain' },
              {
                output: [
                  '836e10b  fix: keep saved filters  patch (type mapping)',
                  '860d7e2  feat: export search results  minor (type mapping)',
                  '836e10b  strategy: unknown (none)',
                  '860d7e2  strategy: unknown (none)',
                  'Deciding commit: 860d7e2  feat: export search results',
                  '1.4.0 (minor)'
                ].join('\n')
              }
            ]
          }
        },
        {
          title: 'Release the parts of a monorepo that changed',
          description:
            'Map each component to a directory. A version family gives components that release together the same version. Enable dependency bumps to release consumers when their dependencies change.',
          action: {
            label: 'Configure a monorepo',
            to: '/predict/release-a-monorepo'
          },
          demo: {
            type: 'code',
            files: [
              {
                name: 'bumpthis.toml',
                language: 'toml',
                code: [
                  'bump-dependents = true',
                  '',
                  '[version-families]',
                  'workspace = ["bumpthis", "bumpthis-core"]',
                  '',
                  '[components.bumpthis]',
                  'path = "crates/cli"',
                  '',
                  '[components.bumpthis-core]',
                  'path = "crates/core"'
                ].join('\n')
              }
            ]
          }
        },
        {
          title: 'Try a release prediction in your browser',
          description:
            'Change the base tag or edit the commits in the playground. The same prediction engine runs in the browser as WebAssembly and updates the version, release notes, and explanation as you edit.',
          action: { label: 'Open the playground', to: '/playground' },
          full: true,
          demo: {
            type: 'frame',
            to: '/playground',
            height: '38rem',
            chrome: false
          }
        }
      ],
      features: [
        {
          title: 'Manage releases in CI',
          description:
            'Prepare a release pull request, then tag and publish its merge.',
          icon: 'lucide:git-pull-request',
          to: '/prepare/manage-a-release-pull-request'
        },
        {
          title: 'Preview release notes',
          description:
            'Review the changelog for the next release before tagging it.',
          icon: 'lucide:file-text',
          to: '/prepare/customize-release-notes'
        },
        {
          title: 'Pass predictions to CI jobs',
          description:
            'Use the predicted version and bump in downstream build jobs.',
          icon: 'lucide:workflow',
          to: '/integrate/run-in-ci'
        },
        {
          title: 'Check Rust API changes',
          description:
            'Raise the planned bump when a public API change requires it.',
          icon: 'lucide:shield-check',
          to: '/predict/check-a-rust-api'
        }
      ],
      highlightsTitle: 'Release diagnostics and verification',
      highlights: [
        {
          title: 'Diagnose a missing bump',
          description:
            'Run bumpthis doctor to check why no release is pending.',
          icon: 'lucide:stethoscope'
        },
        {
          title: 'Connect an agent',
          description:
            'Use the MCP server to inspect release predictions and notes.',
          icon: 'lucide:plug'
        },
        {
          title: 'Sign and verify releases',
          description:
            'Sign Git tags and attach signed provenance for release artifacts.',
          icon: 'lucide:badge-check'
        }
      ]
    }
  }
});
