import { predict } from './predict.js';
import { readFragment, readInput, shareInput } from './share.js';

const byId = (id) => document.getElementById(id);
const entries = byId('entries');
const dialog = byId('transfer');
const payload = byId('payload');
const example = {
  version: 1,
  baseTag: 'v0.3.2',
  breakingAsMinor: true,
  featureAsPatch: false,
  commits: [
    { message: 'feat(cli): export release notes', id: 'abc1234' },
    { message: 'fix: preserve line breaks' }
  ]
};
const empty = { ...example, baseTag: '', commits: [] };
let module;
let loadError;
let invalidFragment;
let serial = 0;

function addEntry({ message, id = '' }) {
  const entry = byId('entry').content.firstElementChild.cloneNode(true);
  const textarea = entry.querySelector('textarea');
  textarea.id = 'message-' + ++serial;
  textarea.value = message;
  entry.querySelector('.ordinal').htmlFor = textarea.id;
  entry.querySelector('.commit-id').value = id;
  entry.querySelector('.remove').onclick = () => {
    entry.remove();
    edited();
    byId('add').focus();
  };
  entries.append(entry);
  return textarea;
}

function restore(input) {
  byId('tag').value = input.baseTag;
  byId('breaking').checked = input.breakingAsMinor;
  byId('feature').checked = input.featureAsPatch;
  entries.replaceChildren();
  input.commits.forEach(addEntry);
}

function current() {
  const commits = Array.from(entries.children, (entry, i) => {
    entry.querySelector('.ordinal span').textContent = i + 1;
    const id = entry.querySelector('.commit-id').value;
    const message = entry.querySelector('.message').value;
    return id ? { id, message } : { message };
  });
  return {
    version: 1,
    baseTag: byId('tag').value,
    breakingAsMinor: byId('breaking').checked,
    featureAsPatch: byId('feature').checked,
    commits
  };
}

function render() {
  const input = current();
  byId('decisions').replaceChildren();
  byId('notes').textContent = '';
  byId('bump').textContent = '';
  const error = byId('error');
  error.hidden = true;
  try {
    if (invalidFragment || loadError) throw invalidFragment || loadError;
    if (!module) return;
    const result = predict(module, input);
    byId('next').textContent = result.nextVersion ?? 'No release pending';
    byId('bump').textContent = result.nextVersion ? result.bump + ' bump' : '';
    result.commits.forEach(({ bump, rule }, i) => {
      const row = document.createElement('li');
      const heading = document.createElement('strong');
      heading.textContent =
        input.commits[i].message.split('\n')[0] || '(empty message)';
      const reason = document.createElement('div');
      reason.textContent = bump + ' · ' + rule;
      row.append(heading, reason);
      byId('decisions').append(row);
    });
    byId('notes').textContent = result.markdown;
  } catch (e) {
    byId('next').textContent = '—';
    error.textContent = e.message;
    error.hidden = false;
  }
}

function edited() {
  invalidFragment = undefined;
  render();
}

function loadLink() {
  if (dialog.open) dialog.close();
  invalidFragment = undefined;
  try {
    restore(location.hash ? readFragment(location.hash) : example);
  } catch (e) {
    restore(empty);
    invalidFragment = e;
  }
  render();
}

function transfer(importing) {
  let label = 'Paste a versioned playground input';
  let text = '';
  if (!importing) {
    const shared = shareInput(current());
    if (shared.fragment) {
      const url = new URL(location.href);
      url.hash = shared.fragment;
      text = url.href;
      label = 'Link to this example';
    } else {
      label =
        'This example exceeds the 8,000-character fragment limit. Copy the input to import it elsewhere.';
      text = shared.text;
    }
  }
  byId('dialog-title').textContent = importing
    ? 'Import input'
    : 'Share example';
  byId('transfer-label').textContent = label;
  byId('transfer-status').textContent = '';
  payload.readOnly = !importing;
  payload.value = text;
  const action = byId('transfer-action');
  action.textContent = importing ? 'Load input' : 'Copy';
  action.onclick = async () => {
    try {
      if (importing) {
        const input = readInput(payload.value);
        restore(input);
        edited();
        dialog.close();
      } else {
        payload.select();
        await navigator.clipboard.writeText(text);
        byId('transfer-status').textContent = 'Copied.';
      }
    } catch (e) {
      byId('transfer-status').textContent = importing
        ? e.message
        : 'Select the text and copy it manually.';
    }
  };
  dialog.showModal();
  payload.focus();
  if (!importing) payload.select();
}

byId('add').onclick = () => {
  addEntry({ message: '' }).focus();
  edited();
};
document.querySelector('.panes').addEventListener('input', edited);
byId('share').onclick = () => transfer(false);
byId('import').onclick = () => transfer(true);
byId('close').onclick = () => dialog.close();
window.addEventListener('hashchange', loadLink);
loadLink();
try {
  const response = await fetch(new URL('./bumpthis.wasm', import.meta.url));
  if (!response.ok) throw new Error('HTTP ' + response.status);
  module = await WebAssembly.compile(await response.arrayBuffer());
} catch (e) {
  loadError = new Error(
    'Could not load the WebAssembly release engine. ' + e.message
  );
}
render();
