import { describe, expect, test } from 'bun:test';
import * as Y from 'yjs';
import { AGENT_ORIGIN, applyOps, blocksOf, diffBlocks, migrateTickets, pointTargetOf, readBlocks, type EditOp } from './doc';
import { parseInline, toInline } from './inline';

function seeded(): Y.Doc {
  const doc = new Y.Doc();
  const res = applyOps(doc, [{
    op: 'replace',
    blocks: [
      { id: 'title', type: 'title', text: 'Semana 52' },
      { id: 'cr', type: 'tickets', label: 'En code review', tone: 'violet', rows: [{ id: 'f90', ticket: 'FEAT-F90', title: 'OnSwitch', next: 'Esperar a **Alex**', who: 'A', pr: '#612' }] },
      { id: 'qa', type: 'tickets', label: 'En QA', tone: 'amber', rows: [] },
      { id: 'todo', type: 'checklist', items: [{ id: 'i1', text: 'Contestar', checked: false }] },
    ],
  }]);
  if ('error' in res) throw new Error(res.error);
  return doc;
}

describe('inline markdown', () => {
  test('parses marks into attributes', () => {
    expect(parseInline('a **b** *c* ~~d~~ `e` [f](http://x)')).toEqual([
      { insert: 'a ' }, { insert: 'b', attributes: { bold: true } }, { insert: ' ' },
      { insert: 'c', attributes: { italic: true } }, { insert: ' ' },
      { insert: 'd', attributes: { strike: true } }, { insert: ' ' },
      { insert: 'e', attributes: { code: true } }, { insert: ' ' },
      { insert: 'f', attributes: { link: 'http://x' } },
    ]);
  });

  test('nests marks and leaves snake_case alone', () => {
    expect(parseInline('**bold *both***')).toEqual([
      { insert: 'bold ', attributes: { bold: true } }, { insert: 'both', attributes: { bold: true, italic: true } },
    ]);
    expect(parseInline('a snake_case_name')).toEqual([{ insert: 'a snake_case_name' }]);
  });

  test('round-trips', () => {
    for (const md of ['plain', 'a **b** c', '*i* and ~~s~~', '`x*y`', '[**PR**](https://g/1) ok', 'esc \\*not\\*', 'ver [Board](codiby-session:ab-1)']) {
      expect(toInline(parseInline(md))).toBe(md);
    }
  });
});

describe('applyOps', () => {
  test('replace builds the blocks and rich text reads back as markdown', () => {
    const blocks = readBlocks(seeded());
    expect(blocks.map(b => b.id)).toEqual(['title', 'cr', 'qa', 'todo']);
    expect(blocks[1].rows![0].cells.next).toBe('Esperar a **Alex**');
    expect(blocks[1].columns!.map(c => [c.id, c.kind])).toEqual([['ticket', 'id'], ['title', 'text'], ['next', 'text'], ['who', 'person'], ['pr', 'link']]);
  });

  test('stores formatting as Y.Text attributes', () => {
    const doc = seeded();
    const row = (blocksOf(doc).get(1).get('rows') as Y.Array<Y.Map<unknown>>).get(0);
    expect((row.get('c:next') as Y.Text).toDelta()).toEqual([{ insert: 'Esperar a ' }, { insert: 'Alex', attributes: { bold: true } }]);
  });

  test('move_row carries the row, its rich text and a patch', () => {
    const doc = seeded();
    const res = applyOps(doc, [{ op: 'move_row', id: 'cr', row_id: 'f90', to: 'qa', row: { next: 'Pedir QA a *Veni*' } }]);
    expect('error' in res).toBe(false);
    const [, cr, qa] = readBlocks(doc);
    expect(cr.rows).toEqual([]);
    expect(qa.rows).toEqual([{ id: 'f90', cells: { ticket: 'FEAT-F90', title: 'OnSwitch', next: 'Pedir QA a *Veni*', who: 'A', pr: '#612' } }]);
  });

  test('is all or nothing', () => {
    const doc = seeded();
    const before = readBlocks(doc);
    const res = applyOps(doc, [
      { op: 'delete', id: 'title' },
      { op: 'update', id: 'nope', block: { text: 'x' } },
    ]);
    expect(res).toEqual({ error: 'No block with id "nope". Call notebook_read for the current ids.' });
    expect(readBlocks(doc)).toEqual(before);
  });

  test('insert after, move and checklist items', () => {
    const doc = seeded();
    const ops: EditOp[] = [
      { op: 'insert', after: 'title', block: { id: 'note', type: 'callout', tone: 'amber', icon: '⚠️', text: 'Ojo' } },
      { op: 'move', id: 'todo', after: 'start' },
      { op: 'add_item', id: 'todo', item: { text: 'Demo' } },
      { op: 'update_item', id: 'todo', item_id: 'i1', item: { checked: true } },
    ];
    const res = applyOps(doc, ops);
    if ('error' in res) throw new Error(res.error);
    const blocks = readBlocks(doc);
    expect(blocks.map(b => b.id)).toEqual(['todo', 'title', 'note', 'cr', 'qa']);
    expect(blocks[0].items!.map(i => [i.text, i.checked])).toEqual([['Contestar', true], ['Demo', false]]);
    expect(res.touched.sort()).toEqual(['note', 'todo']);
  });

  test('refuses a type change and unknown tones', () => {
    const doc = seeded();
    expect(applyOps(doc, [{ op: 'update', id: 'title', block: { type: 'paragraph' } }])).toHaveProperty('error');
    expect(applyOps(doc, [{ op: 'update', id: 'cr', block: { tone: 'pink' } }])).toHaveProperty('error');
  });

  test('an update only rewrites the part of the text that changed, so a concurrent edit survives', () => {
    const agent = seeded();
    const user = new Y.Doc();
    Y.applyUpdate(user, Y.encodeStateAsUpdate(agent));
    // The user types at the end of the title while the agent edits its start.
    (blocksOf(user).get(0).get('text') as Y.Text).insert(9, ' (corta)');
    applyOps(agent, [{ op: 'update', id: 'title', block: { text: '**Semana** 52' } }]);
    Y.applyUpdate(agent, Y.encodeStateAsUpdate(user));
    Y.applyUpdate(user, Y.encodeStateAsUpdate(agent));
    expect(readBlocks(agent)[0].text).toBe('**Semana** 52 (corta)');
    expect(readBlocks(user)[0].text).toBe('**Semana** 52 (corta)');
  });

  test('an undo manager tracking the agent origin reverts only agent changes', () => {
    const doc = seeded();
    const undo = new Y.UndoManager(blocksOf(doc), { trackedOrigins: new Set([AGENT_ORIGIN]), captureTimeout: 0 });
    applyOps(doc, [{ op: 'delete', id: 'qa' }]);
    doc.transact(() => { (blocksOf(doc).get(0).get('text') as Y.Text).insert(0, '¡'); }, 'user');
    undo.undo();
    const blocks = readBlocks(doc);
    expect(blocks.map(b => b.id)).toEqual(['title', 'cr', 'qa', 'todo']);
    expect(blocks[0].text).toBe('¡Semana 52');
  });
});

test('diffBlocks', () => {
  const a = readBlocks(seeded());
  const b = structuredClone(a);
  b[0].text = 'X';
  b.splice(2, 1);
  b.push({ id: 'n', type: 'divider' });
  const d = diffBlocks(a, b);
  expect([d.added.map(x => x.id), d.removed.map(x => x.id), d.changed.map(x => x.id)]).toEqual([['n'], ['qa'], ['title']]);
});

describe('tables with free columns', () => {
  const run = (doc: Y.Doc, ops: EditOp[]) => { const r = applyOps(doc, ops); if ('error' in r) throw new Error(r.error); return readBlocks(doc); };
  const table = () => {
    const doc = new Y.Doc();
    run(doc, [{ op: 'insert', block: { id: 'g', type: 'table', label: 'Gastos', columns: [{ name: 'Concepto' }, { name: 'Fecha límite', kind: 'date' }], rows: [{ id: 'a', cells: { Concepto: '**Renta**', 'fecha límite': '5 ene' } }] } }]);
    return doc;
  };

  test('any columns, cells by name or id', () => {
    const [b] = readBlocks(table());
    expect(b.columns).toEqual([{ id: 'concepto', name: 'Concepto', kind: 'text' }, { id: 'fecha-limite', name: 'Fecha límite', kind: 'date' }]);
    expect(b.rows).toEqual([{ id: 'a', cells: { concepto: '**Renta**', 'fecha-limite': '5 ene' } }]);
  });

  test('add, rename, move and delete columns keep the other cells', () => {
    const doc = table();
    let [b] = run(doc, [
      { op: 'add_column', id: 'g', after: 'Concepto', column: { name: 'Pagado', kind: 'checkbox' } },
      { op: 'update_row', id: 'g', row_id: 'a', row: { cells: { Pagado: 'x' } } },
      { op: 'update_column', id: 'g', column_id: 'Concepto', column: { name: 'Qué' } },
      { op: 'move_column', id: 'g', column_id: 'Pagado', after: 'start' },
    ]);
    expect(b.columns!.map(c => c.name)).toEqual(['Pagado', 'Qué', 'Fecha límite']);
    expect(b.rows![0].cells).toEqual({ pagado: 'x', concepto: '**Renta**', 'fecha-limite': '5 ene' });
    [b] = run(doc, [{ op: 'delete_column', id: 'g', column_id: 'Fecha límite' }, { op: 'add_column', id: 'g', column: { name: 'Fecha límite' } }]);
    expect(b.rows![0].cells).toEqual({ pagado: 'x', concepto: '**Renta**' });
  });

  test('replacing the columns keeps the cells of those that stay', () => {
    const [b] = run(table(), [{ op: 'update', id: 'g', block: { columns: [{ name: 'Monto', kind: 'number' }, { name: 'Concepto' }] } }]);
    expect([b.columns!.map(c => c.id), b.rows![0].cells]).toEqual([['monto', 'concepto'], { concepto: '**Renta**' }]);
  });

  test('moving a row brings along the columns the other table lacks', () => {
    const doc = table();
    const blocks = run(doc, [
      { op: 'insert', block: { id: 'p', type: 'table', columns: [{ name: 'Concepto' }], rows: [] } },
      { op: 'move_row', id: 'g', row_id: 'a', to: 'p' },
    ]);
    expect(blocks[1].columns!.map(c => c.name)).toEqual(['Concepto', 'Fecha límite']);
    expect(blocks[1].rows).toEqual([{ id: 'a', cells: { concepto: '**Renta**', 'fecha-limite': '5 ene' } }]);
  });

  test('says which columns exist when one is missing or repeated', () => {
    const doc = table();
    expect(applyOps(doc, [{ op: 'update_row', id: 'g', row_id: 'a', row: { cells: { Monto: '1' } } }])).toEqual({ error: 'Table "g" has no column "Monto". Its columns: Concepto, Fecha límite. Add it first with add_column.' });
    expect(applyOps(doc, [{ op: 'add_column', id: 'g', column: { name: 'concepto' } }])).toHaveProperty('error');
    expect(applyOps(doc, [{ op: 'insert', block: { type: 'table' } }])).toHaveProperty('error');
    expect(pointTargetOf(doc, { op: 'update_row', id: 'g', row_id: 'a', row: { cells: { 'Fecha límite': 'x' } } })).toEqual({ row: 'a', column: 'fecha-limite' });
  });

  test('converts the old fixed tickets table, dropping unused columns', () => {
    const doc = new Y.Doc();
    doc.transact(() => {
      const m = new Y.Map<unknown>(); blocksOf(doc).insert(0, [m]);
      m.set('id', 'old'); m.set('type', 'tickets'); m.set('label', 'PRs'); m.set('tone', 'green'); m.set('rows', new Y.Array());
      const r = new Y.Map<unknown>(); (m.get('rows') as Y.Array<unknown>).insert(0, [r]);
      r.set('id', 'r1'); r.set('ticket', '#368'); r.set('who', ''); r.set('pr', '#368');
      r.set('title', new Y.Text()); (r.get('title') as Y.Text).insert(0, 'Panel', { bold: true }); r.set('next', new Y.Text());
    });
    expect(migrateTickets(doc)).toBe(true);
    expect(readBlocks(doc)).toEqual([{ id: 'old', type: 'table', label: 'PRs', tone: 'green',
      columns: [{ id: 'ticket', name: 'Ticket', kind: 'id' }, { id: 'title', name: 'Título', kind: 'text' }, { id: 'pr', name: 'PR', kind: 'link' }],
      rows: [{ id: 'r1', cells: { ticket: '#368', title: '**Panel**', pr: '#368' } }] }]);
    expect(migrateTickets(doc)).toBe(false);
  });
});
