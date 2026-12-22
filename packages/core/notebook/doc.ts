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
 *     tickets       label: string, tone: string,
 *                   rows: Y.Array<Y.Map{ id, ticket, title: Y.Text, next: Y.Text, who, pr }>
 *
 * The agent sees rich text as inline markdown (notebook/inline.ts). There is no
 * content schema beyond these types: what goes in the notebook is decided by
 * the user's memory notes, not by the bridge.
 */

import * as Y from 'yjs';
import { INLINE_ATTRS, parseInline, plainOf, toInline, type DeltaOp } from './inline';

export const AGENT_ORIGIN = 'agent';

export const BLOCK_TYPES = ['title', 'heading', 'paragraph', 'callout', 'divider', 'checklist', 'tickets'] as const;
export type BlockType = typeof BLOCK_TYPES[number];
export const TONES = ['violet', 'blue', 'amber', 'green', 'red', 'gray'] as const;
const TEXT_TYPES = new Set<BlockType>(['title', 'heading', 'paragraph', 'callout']);

export interface RowJSON { id: string; ticket: string; title: string; next: string; who: string; pr: string }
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
  rows?: RowJSON[];
}

/** What the agent may pass for a block, row or item: every field optional. */
export type BlockInput = Partial<Omit<BlockJSON, 'items' | 'rows'>> & { items?: Partial<ItemJSON>[]; rows?: Partial<RowJSON>[] };
export type RowInput = Partial<RowJSON>;
export type ItemInput = Partial<ItemJSON>;

export interface EditOp {
  op: 'insert' | 'update' | 'delete' | 'move' | 'replace'
    | 'add_row' | 'update_row' | 'delete_row' | 'move_row'
    | 'add_item' | 'update_item' | 'delete_item';
  /** The block the op targets (all but insert/replace). */
  id?: string;
  /** Block id, row id or item id to place after; "start" for the top; omitted for the end. */
  after?: string;
  /** move_row: the tickets block that receives the row. */
  to?: string;
  row_id?: string;
  item_id?: string;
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

function rowToJSON(m: Y.Map<unknown>): RowJSON {
  return {
    id: String(m.get('id') ?? ''),
    ticket: String(m.get('ticket') ?? ''),
    title: richOf(m.get('title')),
    next: richOf(m.get('next')),
    who: String(m.get('who') ?? ''),
    pr: String(m.get('pr') ?? ''),
  };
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
  if (type === 'tickets') {
    out.label = String(m.get('label') ?? '');
    out.tone = String(m.get('tone') ?? 'gray');
    out.rows = ((m.get('rows') as Y.Array<Y.Map<unknown>>)?.toArray() ?? []).map(rowToJSON);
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

function fillRow(m: Y.Map<unknown>, r: RowInput, fresh: boolean): void {
  if (fresh) m.set('id', r.id || newId('r'));
  for (const k of ['ticket', 'who', 'pr'] as const) if (r[k] !== undefined || fresh) m.set(k, r[k] ?? '');
  for (const k of ['title', 'next'] as const) {
    if (fresh) putText(m, k, r[k] ?? '');
    else if (r[k] !== undefined) editText(m, k, r[k]!);
  }
}

function fillItem(m: Y.Map<unknown>, it: ItemInput, fresh: boolean): void {
  if (fresh) m.set('id', it.id || newId('i'));
  if (it.checked !== undefined || fresh) m.set('checked', it.checked === true);
  if (fresh) putText(m, 'text', it.text ?? '');
  else if (it.text !== undefined) editText(m, 'text', it.text);
}

function insertRow(rows: Y.Array<Y.Map<unknown>>, index: number, r: RowInput): void {
  rows.insert(index, [new Y.Map()]);
  fillRow(rows.get(index), r, true);
}

function insertItem(items: Y.Array<Y.Map<unknown>>, index: number, it: ItemInput): void {
  items.insert(index, [new Y.Map()]);
  fillItem(items.get(index), it, true);
}

/** Create a block at `index` from agent input. */
function insertBlock(doc: Y.Doc, index: number, b: BlockInput): string {
  const type = checkType(b.type);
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
  if (b.type !== undefined && b.type !== type) fail(`Block "${String(m.get('id'))}" is a ${type}; a block cannot change type. Delete it and insert a new one.`);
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
  if (type === 'tickets') {
    if (b.label !== undefined || fresh) m.set('label', b.label ?? '');
    if (b.tone !== undefined || fresh) m.set('tone', checkTone(b.tone) ?? 'gray');
    if (fresh) m.set('rows', new Y.Array());
    if (b.rows !== undefined) {
      const rows = m.get('rows') as Y.Array<Y.Map<unknown>>;
      if (!fresh) rows.delete(0, rows.length);
      b.rows.forEach((r, i) => insertRow(rows, i, r));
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

function rowsOf(block: Y.Map<unknown>, what: string): Y.Array<Y.Map<unknown>> {
  if (block.get('type') !== 'tickets') fail(`${what}: block "${String(block.get('id'))}" is not a tickets block.`);
  return block.get('rows') as Y.Array<Y.Map<unknown>>;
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
      const rows = rowsOf(block, what);
      insertRow(rows, insertIndex(rows, o.after), o.row!);
      touched.add(o.id!);
      return `added row ${o.row!.ticket || o.row!.id} to ${o.id}`;
    }
    case 'update_row': {
      const { block } = findBlock(doc, o.id, what);
      const rows = rowsOf(block, what);
      const rid = o.row_id ?? o.row?.id;
      fillRow(rows.get(childIndex(rows, rid, what, 'row_id')), o.row ?? {}, false);
      touched.add(o.id!);
      return `updated row ${rid}`;
    }
    case 'delete_row': {
      const { block } = findBlock(doc, o.id, what);
      const rows = rowsOf(block, what);
      rows.delete(childIndex(rows, o.row_id, what, 'row_id'), 1);
      touched.add(o.id!);
      return `deleted row ${o.row_id}`;
    }
    case 'move_row': {
      const { block } = findBlock(doc, o.id, what);
      const rows = rowsOf(block, what);
      const from = childIndex(rows, o.row_id, what, 'row_id');
      const target = o.to ? findBlock(doc, o.to, what).block : block;
      const dest = rowsOf(target, what);
      const snap = snapshotMap(rows.get(from));
      rows.delete(from, 1);
      const at = insertIndex(dest, o.after);
      dest.insert(at, [new Y.Map()]);
      restoreMap(dest.get(at), snap);
      if (o.row) fillRow(dest.get(at), o.row, false);
      touched.add(o.id!); touched.add(o.to ?? o.id!);
      return `moved row ${o.row_id}${o.to ? ` to ${o.to}` : ''}`;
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
 * exact field: a row's title/next, a checklist item, or the block's text.
 */
export interface PointTarget { row?: string; item?: string; field?: 'text' | 'title' | 'next' }

export function pointTargetOf(op: EditOp): PointTarget {
  switch (op.op) {
    case 'update': return op.block?.text !== undefined ? { field: 'text' } : {};
    case 'update_row': {
      const row = op.row_id ?? op.row?.id;
      return { row, field: op.row?.next !== undefined ? 'next' : op.row?.title !== undefined ? 'title' : undefined };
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
  return plain(b?.text) + plain(op.row?.title) + plain(op.row?.next) + plain(op.item?.text)
    + (b?.rows ?? []).reduce((n, r) => n + plain(r.title) + plain(r.next), 0)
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
