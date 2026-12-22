/**
 * The cross-check between this yjs document and the native app's yrs copy
 * (packages/native/src/notebook/doc.rs). `from_yjs.bin` is written here and read
 * by the Rust tests; `from_yrs.bin` is written by the Rust tests and read here.
 * Regenerate both with UPDATE_FIXTURES=1 (this test, then `cargo test notebook`).
 */

import { expect, test } from 'bun:test';
import { existsSync, readFileSync, writeFileSync } from 'fs';
import { join } from 'path';
import * as Y from 'yjs';
import { applyOps, readBlocks } from './doc';

const DIR = join(import.meta.dir, '../../native/src/notebook/fixtures');

export function fixtureDoc(): Y.Doc {
  const doc = new Y.Doc();
  doc.clientID = 1;
  const res = applyOps(doc, [{
    op: 'replace',
    blocks: [
      { id: 'title', type: 'title', text: 'Semana 52' },
      { id: 'focus', type: 'callout', tone: 'violet', icon: '🎯', text: '**Foco:** cerrar OnSwitch ñ' },
      { id: 'cr', type: 'tickets', label: 'En code review', tone: 'violet', rows: [{ id: 'f90', ticket: 'FEAT-F90', title: 'OnSwitch: agua', next: 'Esperar a *Alex*', who: 'A', pr: '#612' }] },
      { id: 'qa', type: 'table', label: 'En QA', tone: 'amber', columns: [{ name: 'Ticket', kind: 'id' }, { name: 'Título' }], rows: [] },
      { id: 'todo', type: 'checklist', items: [{ id: 'i1', text: 'Contestar a [Alexis](https://x.y)', checked: false }, { id: 'i2', text: '~~Subir~~ mockup', checked: true }] },
      { id: 'h', type: 'heading', level: 3, text: 'Notas' },
      { id: 'd', type: 'divider' },
    ],
  }]);
  if ('error' in res) throw new Error(res.error);
  return doc;
}

test('writes the yjs fixture the Rust tests read', () => {
  const update = Y.encodeStateAsUpdate(fixtureDoc());
  const file = join(DIR, 'from_yjs.bin');
  if (process.env.UPDATE_FIXTURES) writeFileSync(file, update);
  const doc = new Y.Doc();
  Y.applyUpdate(doc, readFileSync(file));
  expect(readBlocks(doc)).toEqual(readBlocks(fixtureDoc()));
});

test('reads the update the Rust side produced', () => {
  const file = join(DIR, 'from_yrs.bin');
  if (!existsSync(file)) return;
  const doc = fixtureDoc();
  Y.applyUpdate(doc, readFileSync(file));
  const blocks = readBlocks(doc);
  // What doc/tests.rs `cross_check_writes_from_yrs` does to the fixture.
  expect(blocks.map(b => b.id)).toEqual(['title', 'focus', 'p-new', 'qa', 'cr', 'todo', 'h', 'd']);
  expect(blocks[0].text).toBe('**Semana** 52 🚀');
  expect(blocks[2]).toEqual({ id: 'p-new', type: 'paragraph', text: 'Hola' });
expect(blocks[3].rows!.map(r => r.cells)).toEqual([{ ticket: 'FEAT-F90', titulo: 'OnSwitch: agua', next: 'Esperar a *Alex*', who: 'A', pr: '#612', monto: '12' }]);
  expect(blocks[3].columns!.map(c => [c.name, c.kind])).toEqual([['Ticket', 'id'], ['Título', 'text'], ['Siguiente', 'text'], ['Quién', 'person'], ['PR', 'link'], ['Monto', 'number']]);
  expect(blocks[5].items!.map(i => i.checked)).toEqual([true, true]);
});
