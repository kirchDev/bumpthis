import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { join, relative } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

test('every Partly rating in the docs has a hover note', () => {
  const docs = fileURLToPath(new URL('../docs/', import.meta.url));
  const missingNotes: string[] = [];
  let partlyCount = 0;

  for (const entry of readdirSync(docs, {
    recursive: true,
    withFileTypes: true
  })) {
    if (!entry.isFile() || !entry.name.endsWith('.md')) continue;
    const path = join(entry.parentPath, entry.name);
    const lines = readFileSync(path, 'utf8').split(/\r?\n/);

    for (const [index, line] of lines.entries()) {
      const tableRow = line.trimStart();
      if (!tableRow.startsWith('|')) continue;
      const cells = tableRow.slice(1).split(/(?<!\\)\|/);

      for (const [column, cell] of cells.entries()) {
        const rating = cell.trim();
        if (!/^:partly(?=\s|\[|$)/.test(rating)) continue;
        partlyCount++;
        if (!rating.match(/^:partly\[(.*)\]$/)?.[1].trim()) {
          missingNotes.push(
            `${relative(docs, path)}:${index + 1} (column ${column + 1})`
          );
        }
      }
    }
  }

  assert.ok(partlyCount > 0, 'Expected to find Partly ratings in the docs');
  assert.deepEqual(missingNotes, []);
});
