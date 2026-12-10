const maxFragment = 8000;
export const maxCommits = 500;
export const defaultCalverPattern = 'YYYY.M.MICRO';
const versionSchemes = [
  'semver',
  'calver',
  'pep440',
  'four-part',
  'sequential'
];
const versionTargets = [
  'npm',
  'crates-io',
  'pypi',
  'oci',
  'android',
  'apple',
  'maven',
  'nuget',
  'rubygems',
  'go',
  'helm',
  'debian',
  'vscode',
  'chrome'
];
const commitLimit = `A playground input can contain at most ${maxCommits} commits. Use a narrower range (<tag>..HEAD).`;
const objectId = '[0-9a-f]{40}(?:[0-9a-f]{24})?';

function checkCommitLimit(commits) {
  if (commits.length > maxCommits) throw new Error(commitLimit);
}

export function visibleVersionFields({ versionScheme, prerelease = '' }) {
  const channel = prerelease.trim();
  const calver = versionScheme === 'calver';
  const nightly = channel === 'nightly';
  const snapshot = channel === 'snapshot';
  return {
    calverPattern: calver,
    date: calver || nightly,
    targetId: nightly || snapshot,
    versionTags: calver || (channel !== '' && !snapshot),
    candidateChanged: channel !== '' && !nightly && !snapshot
  };
}

function activeVersionInput(input) {
  const active = { ...input };
  for (const [field, visible] of Object.entries(visibleVersionFields(input))) {
    if (!visible) delete active[field];
  }
  return active;
}

export async function shareInput(input) {
  checkCommitLimit(input.commits);
  const active = activeVersionInput({ ...input, version: 2 });
  if (active.versionScheme === 'calver')
    active.calverPattern ??= defaultCalverPattern;
  const text = JSON.stringify(active);
  const stream = new Blob([text])
    .stream()
    .pipeThrough(new CompressionStream('deflate-raw'));
  const bytes = new Uint8Array(await new Response(stream).arrayBuffer());
  let binary = '';
  for (const byte of bytes) binary += String.fromCharCode(byte);
  const fragment =
    '#v3.' +
    btoa(binary).replaceAll('+', '-').replaceAll('/', '_').replace(/=+$/, '');
  return fragment.length <= maxFragment ? { fragment } : { text };
}

export function readInput(text, expectedVersion) {
  const input = JSON.parse(text);
  const version = input?.version;
  if (
    (version !== 1 && version !== 2) ||
    (expectedVersion !== undefined && version !== expectedVersion)
  )
    throw new Error('Unsupported playground input version.');
  if (
    typeof input.baseTag !== 'string' ||
    typeof input.breakingAsMinor !== 'boolean' ||
    typeof input.featureAsPatch !== 'boolean' ||
    !Array.isArray(input.commits)
  ) {
    throw new Error(
      'Invalid playground input. Check the base tag, rules and commit list.'
    );
  }
  checkCommitLimit(input.commits);
  const schemes = version === 1 ? ['semver', 'calver'] : versionSchemes;
  if (
    (input.versionScheme !== undefined &&
      !schemes.includes(input.versionScheme)) ||
    (input.prerelease !== undefined && typeof input.prerelease !== 'string')
  )
    throw new Error('Invalid playground input. Check the version options.');
  const active = activeVersionInput(input);
  if (version === 1) {
    delete active.calverPattern;
    delete active.targets;
  }
  if (
    !['calverPattern', 'date', 'targetId', 'versionTags'].every(
      (key) => active[key] === undefined || typeof active[key] === 'string'
    ) ||
    (active.targets !== undefined &&
      (!Array.isArray(active.targets) ||
        active.targets.some((target) => !versionTargets.includes(target)))) ||
    (active.candidateChanged !== undefined &&
      typeof active.candidateChanged !== 'boolean') ||
    !input.commits.every(
      (entry) =>
        typeof entry?.message === 'string' &&
        (entry.id === undefined || typeof entry.id === 'string')
    )
  )
    throw new Error(
      'Invalid playground input. Check the version options and commit list.'
    );
  return active;
}

export async function readFragment(fragment) {
  if (fragment.length > maxFragment)
    throw new Error(
      'This link exceeds 8,000 characters of fragment data. Import the original input instead.'
    );
  const compressed = /^#v([23])\./.exec(fragment);
  if (compressed) {
    const encoded = fragment.slice(4);
    if (!/^[\w-]+$/.test(encoded))
      throw new Error('Invalid compressed playground link.');
    const binary = atob(encoded.replaceAll('-', '+').replaceAll('_', '/'));
    const bytes = Uint8Array.from(binary, (character) =>
      character.charCodeAt(0)
    );
    const stream = new Blob([bytes])
      .stream()
      .pipeThrough(new DecompressionStream('deflate-raw'));
    return readInput(
      await new Response(stream).text(),
      Number(compressed[1]) - 1
    );
  }
  if (/^#v\d+\./.test(fragment))
    throw new Error('Unsupported playground link version.');
  return readInput(decodeURIComponent(fragment.slice(1)), 1);
}

function readGitLog(text) {
  const log = text.replaceAll('\r\n', '\n').trimStart();
  const invalid =
    'Paste a Git log, a shared playground link or versioned JSON.';
  const commits = [];
  // Pagers can display NUL as ^@. A boundary precedes the next hash or ends the paste.
  const delimited = log.includes('\0')
    ? log
    : log.replace(
        new RegExp(`\\n\\^@[ \\t]*(?=\\n${objectId}\\n|\\s*$)`, 'gi'),
        '\n\0'
      );
  if (delimited.includes('\0')) {
    const records = delimited.split('\0');
    if (records.pop().trim()) throw new Error(invalid);
    checkCommitLimit(records);
    const header = new RegExp(`^(${objectId})\\n`, 'i');
    for (const record of records) {
      const entry = record.trimStart();
      const match = header.exec(entry);
      if (!match) throw new Error(invalid);
      commits.push({
        id: match[1],
        message: entry.slice(match[0].length).replace(/\n$/, '')
      });
    }
  } else {
    const header = new RegExp(`^commit (${objectId})(?: \\(.*\\))?$`, 'gim');
    const records = [...log.matchAll(header)];
    checkCommitLimit(records);
    if (records[0]?.index !== 0) throw new Error(invalid);
    for (const [index, record] of records.entries()) {
      const entry = log.slice(
        record.index + record[0].length,
        records[index + 1]?.index
      );
      const separator = entry.indexOf('\n\n');
      const message =
        separator === -1 ? '' : entry.slice(separator + 2).replace(/\n+$/, '');
      if (message.split('\n').some((line) => line && !line.startsWith('    ')))
        throw new Error(invalid);
      commits.push({ id: record[1], message: message.replace(/^ {4}/gm, '') });
    }
  }
  if (!commits.length) throw new Error(invalid);
  return commits.reverse();
}

export async function readImport(text, current) {
  const data = text.trimStart();
  if (data.startsWith('{') || data.startsWith('[')) return readInput(data);
  const url = URL.parse(data.trimEnd());
  if (url && ['https:', 'http:'].includes(url.protocol))
    return readFragment(url.hash);
  return { ...current, commits: readGitLog(data) };
}
