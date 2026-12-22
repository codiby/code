/**
 * The session notebook's document model: a Y.Doc shared by the bridge (yjs) and
 * the native app (yrs), and the block operations the agent applies to it.
 *
 * Layout (keep in sync with packages/native/src/notebook/doc.rs):
 *
 *   doc.getArray('blocks'): Y.Array<Y.Map>
 *     every block   id: string, type: BlockType
 *     title | heading | paragraph | callout
 *                   text: Y.Text (rich: bold, italic, strike, code, link)
 *                   level: 1|2|3 (heading), tone + icon (callout)
 *     divider       nothing else
 *     checklist     items: Y.Array<Y.Map{ id, text: Y.Text, checked: boolean }>
 *     table         label: string, tone: string,
 *                   columns: Y.Array<Y.Map{ id, name: string, kind: ColumnKind }>
 *                   rows: Y.Array<Y.Map{ id, 'c:<column id>': Y.Text }>
 *
 * A table has whatever columns the user or the agent give it. A column's kind
 * only decides how its cells are drawn: every cell is rich text (a checkbox is
 * "x" or empty). `tickets`, the fixed-column table of the first version, is
 * still accepted from the agent as a preset, and stored ones are converted on
 * load (migrateTickets).
 *
 * The agent sees rich text as inline markdown (notebook/inline.ts). There is no
 * content schema beyond these types: what goes in the notebook is decided by
 * the user's memory notes, not by the bridge.
 */

import * as Y from 'yjs';
import { INLINE_ATTRS, parseInline, plainOf, toInline, type DeltaOp } from './inline';

export const AGENT_ORIGIN = 'agent';

export const BLOCK_TYPES = ['title', 'heading', 'paragraph', 'callout', 'divider', 'checklist', 'table'] as const;
export type BlockType = typeof BLOCK_TYPES[number];
export const COLUMN_KINDS = ['text', 'id', 'tag', 'person', 'date', 'number', 'checkbox', 'link'] as const;
export type ColumnKind = typeof COLUMN_KINDS[number];
export const TONES = ['violet', 'blue', 'amber', 'green', 'red', 'gray'] as const;
const TEXT_TYPES = new Set<BlockType>(['title', 'heading', 'paragraph', 'callout']);

export interface ColumnJSON { id: string; name: string; kind: ColumnKind }
/** `cells` by column id; empty cells are left out. */
export interface RowJSON { id: string; cells: Record<string, string> }
export interface ItemJSON { id: string; text: string; checked: boolean }
export interface BlockJSON {
  id: string;
  type: BlockType;
  text?: string;
  level?: number;
  tone?: string;
  icon?: string;
  label?: string;
  items?: ItemJSON[];
  columns?: ColumnJSON[];
  rows?: RowJSON[];
}

/** The fields a row of the old fixed `tickets` table had; still accepted, as cells of those columns. */
const TICKET_COLUMNS: ColumnJSON[] = [
  { id: 'ticket', name: 'Ticket', kind: 'id' },
  { id: 'title', name: 'Título', kind: 'text' },
  { id: 'next', name: 'Siguiente', kind: 'text' },
  { id: 'who', name: 'Quién', kind: 'person' },
  { id: 'pr', name: 'PR', kind: 'link' },
];
type TicketFields = { ticket?: string; title?: string; next?: string; who?: string; pr?: string };

/** What the agent may pass: every field optional; `cells` by column id or name. */
export type ColumnInput = { id?: string; name?: string; kind?: ColumnKind };
export type RowInput = { id?: string; cells?: Record<string, string> } & TicketFields;
export type BlockInput = Partial<Omit<BlockJSON, 'type' | 'items' | 'columns' | 'rows'>> & {
  type?: BlockType | 'tickets'; items?: Partial<ItemJSON>[]; columns?: ColumnInput[]; rows?: RowInput[];
};
export type ItemInput = Partial<ItemJSON>;

export interface EditOp {
  op: 'insert' | 'update' | 'delete' | 'move' | 'replace'
    | 'add_row' | 'update_row' | 'delete_row' | 'move_row'
    | 'add_column' | 'update_column' | 'delete_column' | 'move_column'
    | 'add_item' | 'update_item' | 'delete_item';
  /** The block the op targets (all but insert/replace). */
  id?: string;
  /** Block id, row id or item id to place after; "start" for the top; omitted for the end. */
  after?: string;
  /** move_row: the table that receives the row. */
  to?: string;
  row_id?: string;
  item_id?: string;
  /** Column id or name. */
  column_id?: string;
  column?: ColumnInput;
  block?: BlockInput;
  blocks?: BlockInput[];
  row?: RowInput;
  item?: ItemInput;
}

export function blocksOf(doc: Y.Doc): Y.Array<Y.Map<unknown>> {
  return doc.getArray('blocks');
}

const rand = () => Math.random().toString(36).slice(2, 8);
export const newId = (prefix: string) => `${prefix}-${rand()}`;

// ── Rich text ───────────────────────────────────────────────────────────────

/** Replace a Y.Text's content with `md`, touching only the part that changed. */
export function setRich(t: Y.Text, md: string): void {
  setDelta(t, parseInline(md));
}

export function setDelta(t: Y.Text, delta: DeltaOp[]): void {
  const next = plainOf(delta);
  const prev = t.toString();
  let start = 0;
  while (start < prev.length && start < next.length && prev[start] === next[start]) start++;
  let endPrev = prev.length, endNext = next.length;
  while (endPrev > start && endNext > start && prev[endPrev - 1] === next[endNext - 1]) { endPrev--; endNext--; }
  if (endPrev > start) t.delete(start, endPrev - start);
  if (endNext > start) t.insert(start, next.slice(start, endNext));
  // Then make every run carry exactly the attributes the delta asks for.
  let pos = 0;
  for (const op of delta) {
    const attrs: Record<string, unknown> = {};
    for (const k of INLINE_ATTRS) attrs[k] = op.attributes?.[k] ?? null;
    t.format(pos, op.insert.length, attrs);
    pos += op.insert.length;
  }
}

const richOf = (v: unknown): string => (v instanceof Y.Text ? toInline(v.toDelta()) : typeof v === 'string' ? v : '');
const deltaOf = (v: unknown): DeltaOp[] => (v instanceof Y.Text ? v.toDelta() : typeof v === 'string' && v ? [{ insert: v }] : []);

// ── Read ────────────────────────────────────────────────────────────────────

const CELL = 'c:';

function columnToJSON(m: Y.Map<unknown>): ColumnJSON {
  const kind = m.get('kind') as ColumnKind;
  return { id: String(m.get('id') ?? ''), name: String(m.get('name') ?? ''), kind: COLUMN_KINDS.includes(kind) ? kind : 'text' };
}

function rowToJSON(m: Y.Map<unknown>, columns: ColumnJSON[]): RowJSON {
  const cells: Record<string, string> = {};
  for (const c of columns) {
    const v = richOf(m.get(CELL + c.id));
    if (v) cells[c.id] = v;
  }
  return { id: String(m.get('id') ?? ''), cells };
}

function itemToJSON(m: Y.Map<unknown>): ItemJSON {
  return { id: String(m.get('id') ?? ''), text: richOf(m.get('text')), checked: m.get('checked') === true };
}

export function blockToJSON(m: Y.Map<unknown>): BlockJSON {
  const type = m.get('type') as BlockType;
  const out: BlockJSON = { id: String(m.get('id')), type };
  if (TEXT_TYPES.has(type)) out.text = richOf(m.get('text'));
  if (type === 'heading') out.level = Number(m.get('level') ?? 2);
  if (type === 'callout') { out.tone = String(m.get('tone') ?? 'gray'); out.icon = String(m.get('icon') ?? ''); }
  if (type === 'checklist') out.items = ((m.get('items') as Y.Array<Y.Map<unknown>>)?.toArray() ?? []).map(itemToJSON);
  if (type === 'table') {
    out.label = String(m.get('label') ?? '');
    out.tone = String(m.get('tone') ?? 'gray');
    const columns = ((m.get('columns') as Y.Array<Y.Map<unknown>>)?.toArray() ?? []).map(columnToJSON);
    out.columns = columns;
    out.rows = ((m.get('rows') as Y.Array<Y.Map<unknown>>)?.toArray() ?? []).map(r => rowToJSON(r, columns));
  }
  return out;
}

export function readBlocks(doc: Y.Doc): BlockJSON[] {
  return blocksOf(doc).toArray().map(blockToJSON);
}

// ── Write helpers ───────────────────────────────────────────────────────────

class EditError extends Error {}
const fail = (msg: string): never => { throw new EditError(msg); };

function indexOfId(arr: Y.Array<Y.Map<unknown>>, id: string): number {
  return arr.toArray().findIndex(m => m.get('id') === id);
}

function findBlock(doc: Y.Doc, id: string | undefined, what: string): { block: Y.Map<unknown>; index: number } {
  if (!id) fail(`${what} needs \`id\` (the block id).`);
  const arr = blocksOf(doc);
  const index = indexOfId(arr, id!);
  if (index < 0) fail(`No block with id "${id}". Call notebook_read for the current ids.`);
  return { block: arr.get(index), index };
}

/** Where `after` puts a new element in `arr`: "start" → 0, an id → after it, omitted → end. */
function insertIndex(arr: Y.Array<Y.Map<unknown>>, after: string | undefined): number {
  if (after === undefined || after === '') return arr.length;
  if (after === 'start') return 0;
  const i = indexOfId(arr, after);
  if (i < 0) fail(`\`after\`: no element with id "${after}".`);
  return i + 1;
}

/** Put a fresh Y.Text under `key` (integrated first, so formatting applies) and fill it. */
function putText(m: Y.Map<unknown>, key: string, value: string | DeltaOp[]): void {
  m.set(key, new Y.Text());
  const t = m.get(key) as Y.Text;
  if (typeof value === 'string') setRich(t, value); else setDelta(t, value);
}

function editText(m: Y.Map<unknown>, key: string, md: string): void {
  const t = m.get(key);
  if (t instanceof Y.Text) setRich(t, md); else putText(m, key, md);
}

function checkType(type: unknown): BlockType {
  if (!BLOCK_TYPES.includes(type as BlockType)) fail(`Unknown block type "${String(type)}". Use one of: ${BLOCK_TYPES.join(', ')}.`);
  return type as BlockType;
}

function checkTone(tone: string | undefined): string | undefined {
  if (tone !== undefined && !TONES.includes(tone as typeof TONES[number])) fail(`Unknown tone "${tone}". Use one of: ${TONES.join(', ')}.`);
  return tone;
}

// ── Tables ──────────────────────────────────────────────────────────────────

type YList = Y.Array<Y.Map<unknown>>;
const columnsOf = (table: Y.Map<unknown>): ColumnJSON[] => (table.get('columns') as YList).toArray().map(columnToJSON);
const norm = (s: string) => s.trim().toLowerCase();

/** A column by id, or by its name. */
function findColumn(columns: ColumnJSON[], ref: string): ColumnJSON | undefined {
  return columns.find(c => c.id === ref) ?? columns.find(c => norm(c.name) === norm(ref));
}

/** A readable, unique id from a column's name ("Fecha límite" → "fecha-limite"). */
function columnId(name: string, taken: ColumnJSON[]): string {
  const base = name.normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 40) || 'col';
  let id = base;
  for (let n = 2; taken.some(c => c.id === id); n++) id = `${base}-${n}`;
  return id;
}

function checkKind(kind: ColumnKind | undefined): ColumnKind {
  if (kind !== undefined && !COLUMN_KINDS.includes(kind)) fail(`Unknown column kind "${kind}". Use one of: ${COLUMN_KINDS.join(', ')}.`);
  return kind ?? 'text';
}

function insertColumn(table: Y.Map<unknown>, index: number, c: ColumnInput): ColumnJSON {
  const existing = columnsOf(table);
  const name = c.name?.trim() || c.id || 'Columna';
  if (existing.some(e => norm(e.name) === norm(name))) fail(`The table already has a column "${name}".`);
  if (c.id && existing.some(e => e.id === c.id)) fail(`The table already has a column with id "${c.id}".`);
  const col: ColumnJSON = { id: c.id || columnId(name, existing), name, kind: checkKind(c.kind) };
  const list = table.get('columns') as YList;
  list.insert(index, [new Y.Map()]);
  const m = list.get(index);
  m.set('id', col.id);
  m.set('name', col.name);
  m.set('kind', col.kind);
  return col;
}

/** Remove a column and its cells. */
function removeColumn(table: Y.Map<unknown>, id: string): void {
  const list = table.get('columns') as YList;
  list.delete(indexOfId(list, id), 1);
  for (const row of (table.get('rows') as YList).toArray()) row.delete(CELL + id);
}

/** A row input's cells, the old ticket fields included. */
function cellsOf(r: RowInput): [string, string][] {
  const legacy = TICKET_COLUMNS.flatMap(c => {
    const v = r[c.id as keyof TicketFields];
    return v === undefined ? [] : [[c.id, v] as [string, string]];
  });
  return [...legacy, ...Object.entries(r.cells ?? {})];
}

function fillRow(table: Y.Map<unknown>, m: Y.Map<unknown>, r: RowInput, fresh: boolean): void {
  if (fresh) m.set('id', r.id || newId('r'));
  const columns = columnsOf(table);
  for (const [ref, value] of cellsOf(r)) {
    const col = findColumn(columns, ref)
      ?? fail(`Table "${String(table.get('id'))}" has no column "${ref}". Its columns: ${columns.map(c => c.name).join(', ') || 'none'}. Add it first with add_column.`);
    editText(m, CELL + col.id, value);
  }
}

function setColumns(table: Y.Map<unknown>, wanted: ColumnInput[]): void {
  // Columns that stay (matched by id or name) keep their cells; the rest go.
  const old = columnsOf(table);
  const next = wanted.map(c => {
    const same = findColumn(old, c.id ?? c.name ?? '');
    return same ? { id: same.id, name: c.name?.trim() || same.name, kind: c.kind ? checkKind(c.kind) : same.kind } : c;
  });
  for (const c of old) if (!next.some(n => n.id === c.id)) removeColumn(table, c.id);
  const list = table.get('columns') as YList;
  list.delete(0, list.length);
  next.forEach((c, i) => insertColumn(table, i, c));
}

function fillItem(m: Y.Map<unknown>, it: ItemInput, fresh: boolean): void {
  if (fresh) m.set('id', it.id || newId('i'));
  if (it.checked !== undefined || fresh) m.set('checked', it.checked === true);
  if (fresh) putText(m, 'text', it.text ?? '');
  else if (it.text !== undefined) editText(m, 'text', it.text);
}

function insertRow(table: Y.Map<unknown>, index: number, r: RowInput): Y.Map<unknown> {
  const rows = table.get('rows') as YList;
  rows.insert(index, [new Y.Map()]);
  fillRow(table, rows.get(index), r, true);
  return rows.get(index);
}

/** The columns a new table starts with: the ones given, the tickets preset, or the ones its rows use. */
function startingColumns(b: BlockInput): ColumnInput[] {
  if (b.columns?.length) return b.columns;
  if (b.type === 'tickets') return TICKET_COLUMNS;
  const used = new Map<string, ColumnInput>();
  for (const r of b.rows ?? []) for (const [ref] of cellsOf(r)) if (!used.has(norm(ref))) used.set(norm(ref), TICKET_COLUMNS.find(c => c.id === ref) ?? { name: ref });
  if (!used.size) fail('A new table needs `columns` (e.g. [{"name": "Tarea"}, {"name": "Fecha", "kind": "date"}]).');
  return [...used.values()];
}

function insertItem(items: Y.Array<Y.Map<unknown>>, index: number, it: ItemInput): void {
  items.insert(index, [new Y.Map()]);
  fillItem(items.get(index), it, true);
}

/** Create a block at `index` from agent input. */
function insertBlock(doc: Y.Doc, index: number, b: BlockInput): string {
  const type = checkType(b.type === 'tickets' ? 'table' : b.type);
  const arr = blocksOf(doc);
  const id = b.id || newId(type.slice(0, 3));
  if (indexOfId(arr, id) >= 0) fail(`A block with id "${id}" already exists.`);
  arr.insert(index, [new Y.Map()]);
  const m = arr.get(index);
  m.set('id', id);
  m.set('type', type);
  applyBlockFields(m, type, b, true);
  return id;
}

function applyBlockFields(m: Y.Map<unknown>, type: BlockType, b: BlockInput, fresh: boolean): void {
  if (b.type !== undefined && b.type !== type && !(b.type === 'tickets' && type === 'table')) fail(`Block "${String(m.get('id'))}" is a ${type}; a block cannot change type. Delete it and insert a new one.`);
  if (TEXT_TYPES.has(type)) {
    if (fresh) putText(m, 'text', b.text ?? '');
    else if (b.text !== undefined) editText(m, 'text', b.text);
  }
  if (type === 'heading' && (b.level !== undefined || fresh)) {
    const level = b.level ?? 2;
    if (![1, 2, 3].includes(level)) fail('Heading `level` must be 1, 2 or 3.');
    m.set('level', level);
  }
  if (type === 'callout') {
    if (b.tone !== undefined || fresh) m.set('tone', checkTone(b.tone) ?? 'gray');
    if (b.icon !== undefined || fresh) m.set('icon', b.icon ?? '💡');
  }
  if (type === 'table') {
    if (b.label !== undefined || fresh) m.set('label', b.label ?? '');
    if (b.tone !== undefined || fresh) m.set('tone', checkTone(b.tone) ?? 'gray');
    if (fresh) {
      m.set('columns', new Y.Array());
      m.set('rows', new Y.Array());
      startingColumns(b).forEach((c, i) => insertColumn(m, i, c));
    } else if (b.columns !== undefined) setColumns(m, b.columns);
    if (b.rows !== undefined) {
      const rows = m.get('rows') as YList;
      if (!fresh) rows.delete(0, rows.length);
      b.rows.forEach((r, i) => insertRow(m, i, r));
    }
  }
  if (type === 'checklist') {
    if (fresh) m.set('items', new Y.Array());
    if (b.items !== undefined) {
      const items = m.get('items') as Y.Array<Y.Map<unknown>>;
      if (!fresh) items.delete(0, items.length);
      b.items.forEach((it, i) => insertItem(items, i, it));
    }
  }
}

/**
 * A deep copy of a block (or row) as plain values with rich text kept as
 * deltas, so it can be re-created elsewhere: Yjs cannot move a shared type.
 */
type Snapshot = Record<string, unknown>;
function snapshotMap(m: Y.Map<unknown>): Snapshot {
  const out: Snapshot = {};
  for (const [k, v] of m.entries()) {
    if (v instanceof Y.Text) out[k] = { __delta: deltaOf(v) };
    else if (v instanceof Y.Array) out[k] = { __array: v.toArray().map(x => snapshotMap(x as Y.Map<unknown>)) };
    else out[k] = v;
  }
  return out;
}
function restoreMap(m: Y.Map<unknown>, s: Snapshot): void {
  for (const [k, v] of Object.entries(s)) {
    if (v && typeof v === 'object' && '__delta' in v) putText(m, k, (v as { __delta: DeltaOp[] }).__delta);
    else if (v && typeof v === 'object' && '__array' in v) {
      m.set(k, new Y.Array());
      const arr = m.get(k) as Y.Array<Y.Map<unknown>>;
      (v as { __array: Snapshot[] }).__array.forEach((child, i) => { arr.insert(i, [new Y.Map()]); restoreMap(arr.get(i), child); });
    } else m.set(k, v);
  }
}

function tableRows(block: Y.Map<unknown>, what: string): YList {
  if (block.get('type') !== 'table') fail(`${what}: block "${String(block.get('id'))}" is not a table.`);
  return block.get('rows') as YList;
}
/** The column an op names, by id or name. */
function opColumn(block: Y.Map<unknown>, ref: string | undefined, what: string): ColumnJSON {
  tableRows(block, what);
  if (!ref) fail(`${what} needs \`column_id\` (a column id or name).`);
  const columns = columnsOf(block);
  return findColumn(columns, ref!) ?? fail(`${what}: no column "${ref}". Columns: ${columns.map(c => c.name).join(', ')}.`);
}
function itemsOf(block: Y.Map<unknown>, what: string): Y.Array<Y.Map<unknown>> {
  if (block.get('type') !== 'checklist') fail(`${what}: block "${String(block.get('id'))}" is not a checklist.`);
  return block.get('items') as Y.Array<Y.Map<unknown>>;
}
function childIndex(arr: Y.Array<Y.Map<unknown>>, id: string | undefined, what: string, field: string): number {
  if (!id) fail(`${what} needs \`${field}\`.`);
  const i = indexOfId(arr, id!);
  if (i < 0) fail(`${what}: no element with id "${id}".`);
  return i;
}

// ── Apply ───────────────────────────────────────────────────────────────────

/** Give every new block/row/item an id up front, so a dry run and the real run agree. */
function assignIds(ops: EditOp[]): void {
  const stamp = (b: BlockInput | undefined) => {
    if (!b) return;
    if (!b.id && b.type) b.id = newId(String(b.type).slice(0, 3));
    b.rows?.forEach(r => { if (!r.id) r.id = newId('r'); });
    b.items?.forEach(it => { if (!it.id) it.id = newId('i'); });
  };
  for (const o of ops) {
    if (o.op === 'insert') stamp(o.block);
    if (o.op === 'update' && o.block) { o.block.rows?.forEach(r => { if (!r.id) r.id = newId('r'); }); o.block.items?.forEach(it => { if (!it.id) it.id = newId('i'); }); }
    if (o.op === 'replace') o.blocks?.forEach(stamp);
    if (o.op === 'add_row' && o.row && !o.row.id) o.row.id = newId('r');
    if (o.op === 'add_item' && o.item && !o.item.id) o.item.id = newId('i');
  }
}

export interface ApplyResult {
  applied: string[];
  /** Block ids the edit touched (for the agent-presence highlight). */
  touched: string[];
}

function applyOne(doc: Y.Doc, o: EditOp, i: number, touched: Set<string>): string {
  const what = `ops[${i}] (${o.op})`;
  const arr = blocksOf(doc);
  switch (o.op) {
    case 'insert': {
      if (!o.block) fail(`${what} needs \`block\`.`);
      const id = insertBlock(doc, insertIndex(arr, o.after), o.block!);
      touched.add(id);
      return `inserted ${o.block!.type} ${id}`;
    }
    case 'update': {
      if (!o.block) fail(`${what} needs \`block\` with the fields to change.`);
      const { block } = findBlock(doc, o.id, what);
      applyBlockFields(block, block.get('type') as BlockType, o.block!, false);
      touched.add(o.id!);
      return `updated ${o.id}`;
    }
    case 'delete': {
      const { index } = findBlock(doc, o.id, what);
      arr.delete(index, 1);
      return `deleted ${o.id}`;
    }
    case 'move': {
      const { block, index } = findBlock(doc, o.id, what);
      if (o.after === o.id) fail(`${what}: a block cannot go after itself.`);
      const snap = snapshotMap(block);
      arr.delete(index, 1);
      const to = insertIndex(arr, o.after);
      arr.insert(to, [new Y.Map()]);
      restoreMap(arr.get(to), snap);
      touched.add(o.id!);
      return `moved ${o.id}`;
    }
    case 'replace': {
      if (!o.blocks) fail(`${what} needs \`blocks\`.`);
      arr.delete(0, arr.length);
      o.blocks!.forEach((b, j) => touched.add(insertBlock(doc, j, b)));
      return `replaced the notebook (${o.blocks!.length} blocks)`;
    }
    case 'add_row': {
      if (!o.row) fail(`${what} needs \`row\`.`);
      const { block } = findBlock(doc, o.id, what);
      const rows = tableRows(block, what);
      insertRow(block, insertIndex(rows, o.after), o.row!);
      touched.add(o.id!);
      return `added row ${o.row!.id} to ${o.id}`;
    }
    case 'update_row': {
      const { block } = findBlock(doc, o.id, what);
      const rows = tableRows(block, what);
      const rid = o.row_id ?? o.row?.id;
      fillRow(block, rows.get(childIndex(rows, rid, what, 'row_id')), o.row ?? {}, false);
      touched.add(o.id!);
      return `updated row ${rid}`;
    }
    case 'delete_row': {
      const { block } = findBlock(doc, o.id, what);
      const rows = tableRows(block, what);
      rows.delete(childIndex(rows, o.row_id, what, 'row_id'), 1);
      touched.add(o.id!);
      return `deleted row ${o.row_id}`;
    }
    case 'move_row': {
      const { block } = findBlock(doc, o.id, what);
      const rows = tableRows(block, what);
      const from = childIndex(rows, o.row_id, what, 'row_id');
      const target = o.to ? findBlock(doc, o.to, what).block : block;
      const dest = tableRows(target, what);
      const row = rows.get(from);
      // Cells follow their column by id or name; a filled one the target table
      // does not have brings its column along, so nothing is lost.
      const cells = columnsOf(block)
        .map(c => ({ column: c, delta: deltaOf(row.get(CELL + c.id)) }))
        .filter(c => plainOf(c.delta) !== '');
      rows.delete(from, 1);
      const moved = insertRow(target, insertIndex(dest, o.after), { id: o.row_id });
      for (const { column, delta } of cells) {
        const have = columnsOf(target);
        const col = findColumn(have, column.id) ?? findColumn(have, column.name)
          ?? insertColumn(target, have.length, { name: column.name, kind: column.kind });
        putText(moved, CELL + col.id, delta);
      }
      if (o.row) fillRow(target, moved, o.row, false);
      touched.add(o.id!); touched.add(o.to ?? o.id!);
      return `moved row ${o.row_id}${o.to ? ` to ${o.to}` : ''}`;
    }
    case 'add_column': {
      if (!o.column) fail(`${what} needs \`column\`.`);
      const { block } = findBlock(doc, o.id, what);
      tableRows(block, what);
      const columns = columnsOf(block);
      const at = !o.after ? columns.length : o.after === 'start' ? 0 : columns.findIndex(c => c.id === opColumn(block, o.after, what).id) + 1;
      const col = insertColumn(block, at, o.column!);
      touched.add(o.id!);
      return `added column ${col.id} to ${o.id}`;
    }
    case 'update_column': {
      const { block } = findBlock(doc, o.id, what);
      const col = opColumn(block, o.column_id ?? o.column?.id, what);
      const list = block.get('columns') as YList;
      const m = list.get(indexOfId(list, col.id));
      const name = o.column?.name?.trim();
      if (name) {
        if (columnsOf(block).some(c => c.id !== col.id && norm(c.name) === norm(name))) fail(`${what}: there is already a column "${name}".`);
        m.set('name', name);
      }
      if (o.column?.kind) m.set('kind', checkKind(o.column.kind));
      touched.add(o.id!);
      return `updated column ${col.id}`;
    }
    case 'delete_column': {
      const { block } = findBlock(doc, o.id, what);
      const col = opColumn(block, o.column_id, what);
      removeColumn(block, col.id);
      touched.add(o.id!);
      return `deleted column ${col.id}`;
    }
    case 'move_column': {
      const { block } = findBlock(doc, o.id, what);
      const col = opColumn(block, o.column_id, what);
      const rest = columnsOf(block).filter(c => c.id !== col.id);
      const at = !o.after ? rest.length : o.after === 'start' ? 0 : rest.findIndex(c => c.id === opColumn(block, o.after, what).id) + 1;
      const list = block.get('columns') as YList;
      list.delete(indexOfId(list, col.id), 1);
      insertColumn(block, at, col);
      touched.add(o.id!);
      return `moved column ${col.id}`;
    }
    case 'add_item': {
      if (!o.item) fail(`${what} needs \`item\`.`);
      const { block } = findBlock(doc, o.id, what);
      const items = itemsOf(block, what);
      insertItem(items, insertIndex(items, o.after), o.item!);
      touched.add(o.id!);
      return `added item to ${o.id}`;
    }
    case 'update_item': {
      const { block } = findBlock(doc, o.id, what);
      const items = itemsOf(block, what);
      const iid = o.item_id ?? o.item?.id;
      fillItem(items.get(childIndex(items, iid, what, 'item_id')), o.item ?? {}, false);
      touched.add(o.id!);
      return `updated item ${iid}`;
    }
    case 'delete_item': {
      const { block } = findBlock(doc, o.id, what);
      const items = itemsOf(block, what);
      items.delete(childIndex(items, o.item_id, what, 'item_id'), 1);
      touched.add(o.id!);
      return `deleted item ${o.item_id}`;
    }
    default:
      return fail(`${what}: unknown op.`);
  }
}

function applyAll(doc: Y.Doc, ops: EditOp[]): ApplyResult {
  const touched = new Set<string>();
  const applied = ops.map((o, i) => applyOne(doc, o, i, touched));
  const alive = new Set(blocksOf(doc).toArray().map(m => String(m.get('id'))));
  return { applied, touched: [...touched].filter(id => alive.has(id)) };
}

/**
 * Apply the agent's ops all or nothing: first on a throwaway copy (a Y.Doc
 * cannot roll back a half-done transaction), then for real in one transaction
 * tagged AGENT_ORIGIN, so the undo manager and the clients see one change.
 */
export function applyOps(doc: Y.Doc, ops: EditOp[]): ApplyResult | { error: string } {
  const error = prepareOps(doc, ops);
  if (error) return { error };
  let result: ApplyResult = { applied: [], touched: [] };
  doc.transact(() => { result = applyAll(doc, ops); }, AGENT_ORIGIN);
  return result;
}

/**
 * Check the agent's ops without touching `doc`: give new elements their ids,
 * then run everything on a throwaway copy (a Y.Doc cannot roll back a
 * half-done transaction). Null when they all apply.
 */
export function prepareOps(doc: Y.Doc, ops: EditOp[]): string | null {
  assignIds(ops);
  const dry = new Y.Doc();
  Y.applyUpdate(dry, Y.encodeStateAsUpdate(doc));
  try {
    applyAll(dry, structuredClone(ops));
    return null;
  } catch (e) {
    if (e instanceof EditError) return e.message;
    throw e;
  } finally {
    dry.destroy();
  }
}

/** Apply one prepared op in its own agent transaction (the stepwise path, so viewers see each change land). */
export function applyStep(doc: Y.Doc, op: EditOp, i: number): { applied: string; touched: string[] } | { error: string } {
  const touched = new Set<string>();
  let applied = '';
  try {
    doc.transact(() => { applied = applyOne(doc, op, i, touched); }, AGENT_ORIGIN);
  } catch (e) {
    if (e instanceof EditError) return { error: e.message };
    throw e;
  }
  const alive = new Set(blocksOf(doc).toArray().map(m => String(m.get('id'))));
  return { applied, touched: [...touched].filter(id => alive.has(id)) };
}

/** The block the agent's cursor should sit on while `op` is applied (null: nowhere to point). */
export function pointOf(doc: Y.Doc, op: EditOp): string | null {
  const ids = blocksOf(doc).toArray().map(m => String(m.get('id')));
  const has = (id: string | undefined) => (id && ids.includes(id) ? id : null);
  switch (op.op) {
    case 'insert': return has(op.after) ?? (op.after === 'start' ? ids[0] ?? null : ids[ids.length - 1] ?? null);
    case 'replace': return ids[0] ?? null;
    default: return has(op.id);
  }
}

/**
 * Where inside the block the op writes, so the agent's cursor can go to that
 * exact field: a table cell, a checklist item, or the block's text.
 */
export interface PointTarget { row?: string; item?: string; column?: string; field?: 'text' }

export function pointTargetOf(doc: Y.Doc, op: EditOp): PointTarget {
  switch (op.op) {
    case 'update': return op.block?.text !== undefined ? { field: 'text' } : {};
    case 'update_row': {
      const table = blocksOf(doc).toArray().find(m => m.get('id') === op.id);
      const first = op.row ? cellsOf(op.row)[0]?.[0] : undefined;
      const column = table?.get('type') === 'table' && first ? findColumn(columnsOf(table), first)?.id : undefined;
      return { row: op.row_id ?? op.row?.id, column };
    }
    case 'move_row': return { row: op.row_id };
    case 'update_item': return { item: op.item_id ?? op.item?.id, field: 'text' };
    default: return {};
  }
}

/** Characters of text an op writes: how long the viewers' typing animation runs. */
export function typedLength(op: EditOp): number {
  const plain = (s: string | undefined) => (s ?? '').replace(/[*_~`]|\[|\]\([^)]*\)/g, '').length;
  const b = op.block;
  const cells = (r: RowInput | undefined) => (r ? cellsOf(r) : []).reduce((n, [, v]) => n + plain(v), 0);
  return plain(b?.text) + cells(op.row) + plain(op.item?.text)
    + (b?.rows ?? []).reduce((n, r) => n + cells(r), 0)
    + (b?.items ?? []).reduce((n, i) => n + plain(i.text), 0);
}

/** Which blocks differ between two reads, for telling the agent what the user changed. */
export function diffBlocks(before: BlockJSON[], after: BlockJSON[]): { added: BlockJSON[]; removed: BlockJSON[]; changed: BlockJSON[] } {
  const prev = new Map(before.map(b => [b.id, JSON.stringify(b)]));
  const next = new Map(after.map(b => [b.id, b]));
  return {
    added: after.filter(b => !prev.has(b.id)),
    removed: before.filter(b => !next.has(b.id)),
    changed: after.filter(b => prev.has(b.id) && prev.get(b.id) !== JSON.stringify(b)),
  };
}

/**
 * Turn the fixed-column `tickets` blocks of the first version into tables,
 * dropping the columns no row used. Returns whether anything changed.
 */
export function migrateTickets(doc: Y.Doc): boolean {
  const old = blocksOf(doc).toArray().filter(m => m.get('type') === 'tickets');
  if (!old.length) return false;
  doc.transact(() => {
    for (const m of old) {
      const rows = ((m.get('rows') as YList | undefined)?.toArray() ?? []).map(r => ({
        id: String(r.get('id') ?? newId('r')),
        cells: TICKET_COLUMNS.map(c => {
          const v = r.get(c.id);
          return { id: c.id, delta: v instanceof Y.Text ? deltaOf(v) : parseInline(typeof v === 'string' ? v : '') };
        }),
      }));
      const used = TICKET_COLUMNS.filter(c => !rows.length || c.id === 'title'
        || rows.some(r => plainOf(r.cells.find(x => x.id === c.id)!.delta) !== ''));
      m.set('type', 'table');
      m.set('columns', new Y.Array());
      m.set('rows', new Y.Array());
      used.forEach((c, i) => insertColumn(m, i, c));
      rows.forEach((r, i) => {
        const row = insertRow(m, i, { id: r.id });
        for (const c of r.cells) if (plainOf(c.delta) !== '') putText(row, CELL + c.id, c.delta);
      });
    }
  }, 'migrate');
  return true;
}
