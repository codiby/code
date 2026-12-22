import { inlineSegments, isCellChecked, linkedSegments, notebookSummary, parseNotebook } from './notebook';

describe('inlineSegments', () => {
  it('splits marks into styled runs', () => {
    expect(inlineSegments('a **b** *c* ~~d~~ `e` [f](http://x)')).toEqual([
      { text: 'a ' },
      { text: 'b', bold: true },
      { text: ' ' },
      { text: 'c', italic: true },
      { text: ' ' },
      { text: 'd', strike: true },
      { text: ' ' },
      { text: 'e', code: true },
      { text: ' ' },
      { text: 'f', link: 'http://x' },
    ]);
  });

  it('nests marks and keeps snake_case and escapes plain', () => {
    expect(inlineSegments('**bold *both***')).toEqual([
      { text: 'bold ', bold: true },
      { text: 'both', bold: true, italic: true },
    ]);
    expect(inlineSegments('snake_case_name \\*no\\*')).toEqual([{ text: 'snake_case_name *no*' }]);
  });
});

describe('parseNotebook', () => {
  it('reads the bridge payload and tolerates unknown shapes', () => {
    const nb = parseNotebook({
      canUndoAgent: true,
      blocks: [
        { id: 't', type: 'title', text: 'Semana 52' },
        { id: 'k', type: 'table', label: 'En QA', tone: 'amber', columns: [{ id: 'pr', name: 'PR', kind: 'link' }, { id: 'n', name: 'Nuevo', kind: 'futuro' }], rows: [{ id: 'r', cells: { pr: '#612', raro: 3 } }] },
        { id: 'c', type: 'checklist', items: [{ id: 'i', text: 'a', checked: true }, { id: 'j', text: 'b' }] },
        { id: 'z', type: 'gallery' },
      ],
    });
    expect(nb.canUndoAgent).toBe(true);
    expect(nb.blocks.map(b => b.type)).toEqual(['title', 'table', 'checklist', 'unknown']);
    expect(nb.blocks[1]!.rows[0]!.cells).toEqual({ pr: '#612' });
    expect(nb.blocks[1]!.columns.map(c => c.kind)).toEqual(['link', 'text']);
    expect(nb.repoUrl).toBeNull();
    expect(notebookSummary(nb.blocks)).toBe('1 fila · 1/2 pendientes');
    expect(parseNotebook(null).blocks).toEqual([]);
  });
});

describe('linkedSegments', () => {
  const repo = 'https://github.com/o/r';
  it('finds marked links, bare URLs and issue numbers', () => {
    expect(linkedSegments('[ver](https://a.b) y https://c.d/e. **#36** ok', repo)).toEqual([
      { text: 'ver', link: 'https://a.b' },
      { text: ' y ' },
      { text: 'https://c.d/e', link: 'https://c.d/e' },
      { text: '. ' },
      { text: '#36', bold: true, link: `${repo}/issues/36` },
      { text: ' ok' },
    ]);
  });

  it('keeps links to other sessions', () => {
    expect(linkedSegments('[Board](codiby-session:ab-1)', null)).toEqual([{ text: 'Board', link: 'codiby-session:ab-1' }]);
  });

  it('leaves alone what must not open', () => {
    expect(linkedSegments('[x](javascript:alert) color#12 #7', null)).toEqual([{ text: 'x', link: undefined }, { text: ' color#12 #7' }]);
    expect(linkedSegments('example.com/a', null)).toEqual([{ text: 'example.com/a' }]);
    expect(linkedSegments('example.com/a', null, true)).toEqual([{ text: 'example.com/a', link: 'https://example.com/a' }]);
  });
});

it('reads a checkbox cell', () => {
  expect([isCellChecked('x'), isCellChecked('Sí'), isCellChecked(''), isCellChecked(undefined)]).toEqual([true, true, false, false]);
});
