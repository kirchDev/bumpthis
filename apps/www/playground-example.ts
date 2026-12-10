import { defaultCalverPattern } from '../../dist/playground/share.js';

export const playgroundExample = {
  version: 2 as const,
  baseTag: 'v0.3.2',
  breakingAsMinor: true,
  featureAsPatch: false,
  versionScheme: 'semver' as const,
  calverPattern: defaultCalverPattern,
  prerelease: '',
  date: '',
  targetId: '',
  versionTags: '',
  candidateChanged: true,
  targets: ['npm', 'oci'] as const,
  commits: [
    { message: 'feat(cli): export release notes', id: 'abc1234' },
    { message: 'fix: preserve line breaks' }
  ]
};
