export const repository = 'kirchDev/bumpthis';

export const releaseSource = {
  repo: repository,
  path: 'docs',
  tagComponent: 'bumpthis',
  releases: { select: 'line' },
  refs: [{ branch: 'main', status: 'upcoming' }]
} satisfies DuxtSourceInput;
