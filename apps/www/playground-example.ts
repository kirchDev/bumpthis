export const playgroundExample = {
  version: 1 as const,
  baseTag: 'v0.3.2',
  breakingAsMinor: true,
  featureAsPatch: false,
  versionScheme: 'semver' as const,
  prerelease: '',
  date: '',
  targetId: '',
  versionTags: '',
  candidateChanged: true,
  commits: [
    { message: 'feat(cli): export release notes', id: 'abc1234' },
    { message: 'fix: preserve line breaks' }
  ]
};
