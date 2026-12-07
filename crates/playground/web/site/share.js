const maxFragment = 8000;

export function shareInput(input) {
  const text = JSON.stringify(input);
  const fragment = '#' + encodeURIComponent(text);
  return fragment.length <= maxFragment ? { fragment } : { text };
}

export function readInput(text) {
  const input = JSON.parse(text);
  if (input?.version !== 1)
    throw new Error('Unsupported playground input version.');
  if (
    typeof input.baseTag !== 'string' ||
    typeof input.breakingAsMinor !== 'boolean' ||
    typeof input.featureAsPatch !== 'boolean' ||
    !Array.isArray(input.commits) ||
    !input.commits.every(
      (entry) =>
        typeof entry?.message === 'string' &&
        (entry.id === undefined || typeof entry.id === 'string')
    )
  ) {
    throw new Error(
      'Invalid playground input. Check the base tag, rules and commit list.'
    );
  }
  return input;
}

export function readFragment(fragment) {
  if (fragment.length > maxFragment)
    throw new Error(
      'This link exceeds 8,000 characters of fragment data. Import the original input instead.'
    );
  return readInput(decodeURIComponent(fragment.slice(1)));
}
