import { inlineSegments, notebookSummary, parseNotebook } from './notebook';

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
        { id: 'k', type: 'tickets', label: 'En QA', tone: 'amber', rows: [{ id: 'r', ticket: 'FEAT-F90', title: 'x', next: 'y', who: 'Veni', pr: '#612' }] },
        { id: 'c', type: 'checklist', items: [{ id: 'i', text: 'a', checked: true }, { id: 'j', text: 'b' }] },
        { id: 'z', type: 'gallery' },
      ],
    });
    expect(nb.canUndoAgent).toBe(true);
    expect(nb.blocks.map(b => b.type)).toEqual(['title', 'tickets', 'checklist', 'unknown']);
    expect(nb.blocks[1]!.rows[0]!.ticket).toBe('FEAT-F90');
    expect(notebookSummary(nb.blocks)).toBe('1 ticket · 1/2 pendientes');
    expect(parseNotebook(null).blocks).toEqual([]);
  });
});
