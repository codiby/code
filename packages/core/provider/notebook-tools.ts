/**
 * The session notebook tools (notebook/doc.ts, notebook/store.ts): read the
 * notebook, edit it with block ops, and open it beside the chat. The agent has
 * full control of the notebook; what belongs in it is up to the user's memory
 * notes, which the descriptions tell the agent to follow.
 *
 * Schemas are flat for the same reason as checklist-tools.ts: an `op` enum
 * plus optional fields, never `oneOf`, which some providers' converters drop.
 */

import type { CallToolResult } from '@modelcontextprotocol/sdk/types.js';
import { z } from 'zod';
import { applyStep, BLOCK_TYPES, COLUMN_KINDS, pointOf, pointTargetOf, prepareOps, readBlocks, TONES, typedLength, type EditOp } from '../notebook/doc';
import { beginAgentEdit, getNotebook, hasNotebook, markNotebookSeen, sealAgentEdit } from '../notebook/store';
import type { SessionToolDef } from './sdk-tools';

const ok = (text: string): CallToolResult => ({ content: [{ type: 'text', text }] });
const err = (text: string): CallToolResult => ({ content: [{ type: 'text', text }], isError: true });

/** How long the agent's cursor rests on a block before the change lands, and the cap for a whole call. */
const STEP_MS = 350;
const STEP_BUDGET_MS = 4000;
/** The viewers type the agent's text out at about this pace; the next op waits for it (capped). */
const TYPE_MS_PER_CHAR = 28;
const TYPE_MAX_MS = 1400;
const sleep = (ms: number) => new Promise(r => setTimeout(r, ms));

const RICH = 'Inline markdown: **bold**, *italic*, ~~strike~~, `code`, [text](url).';

export const NOTEBOOK_READ_DESCRIPTION = [
  'Read this session\'s notebook: the document the user keeps in a tab beside the chat (their tickets, plans, notes). Returns every block as JSON with its id; rich text comes back as inline markdown.',
  '',
  'Call it before editing when you have not read it this turn, and whenever you were told the user edited it.',
].join('\n');

export const NOTEBOOK_EDIT_DESCRIPTION = [
  'Edit this session\'s notebook. Several ops in one call are applied in order, all or nothing, as ONE change the user can undo with a single click. The user watches the blocks you touch light up.',
  '',
  'Before writing, follow the user\'s memory notes about the notebook (format, what to keep out of it). If none apply, keep it short: a notebook is for scanning, not for logs, transcripts or long prose.',
  '',
  'Block types: title, heading (level 1-3), paragraph, callout (tone, icon), divider, checklist (items: {text, checked}), table (label, tone, columns, rows). Every text field and table cell takes ' + RICH + ' Link what the user will want to open: write the full URL, or [label](url); another session is [its name](codiby-session:<id>), as in the chat. A bare PR or issue number ("#612") opens in the session\'s own GitHub repo.',
  '',
  'Tables have whatever columns fit the data: `columns: [{name, kind}]`, `rows: [{cells: {"<column name or id>": "text"}}]`. Do not repeat the same value in two columns. Kinds: text (default), id (a code, shown as a chip), tag (a status or category, shown as a coloured chip), person, date, number, checkbox (cell "x" = checked, "" = not), link.',
  `Tones: ${TONES.join(', ')}.`,
  '',
  'Ops (`id` is the target block id; `after` is an id to place after, "start" for the top, omitted for the end):',
  '- insert {block, after?}: a new block (give block.id to refer to it in later ops).',
  '- update {id, block}: change the fields you pass; text is rewritten minimally so the user\'s concurrent typing survives. Passing `rows`, `columns` or `items` replaces them all (a column you leave out is deleted with its cells); prefer the row/column/item ops.',
  '- delete {id}; move {id, after}.',
  '- replace {blocks}: rewrite the whole notebook. Only to build it from scratch.',
  '- add_row {id, row, after?}; update_row {id, row_id, row}; delete_row {id, row_id}; move_row {id, row_id, to?, after?, row?} (to: another table; row: cells to change on the way). update_row only touches the cells you pass; "" clears one.',
  '- add_column {id, column: {name, kind?}, after?}; update_column {id, column_id, column} (rename or change kind); delete_column {id, column_id}; move_column {id, column_id, after}. column_id takes the id or the name.',
  '- add_item {id, item, after?}; update_item {id, item_id, item}; delete_item {id, item_id}.',
].join('\n');

export const NOTEBOOK_OPEN_DESCRIPTION =
  'Open this session\'s notebook in the side panel. Editing it with notebook_edit opens it too the first time; call this when the user asks to see it.';

const columnSchema = z.object({
  id: z.string().max(60).optional(),
  name: z.string().max(80).optional().describe('Shown in the header.'),
  kind: z.enum(COLUMN_KINDS).optional().describe('How its cells are drawn. Default "text".'),
});
const rowSchema = z.object({
  id: z.string().max(60).optional(),
  cells: z.record(z.string(), z.string().max(4000)).optional().describe('Cell text by column name or id, e.g. {"Tarea": "Subir el PR", "Fecha": "2026-01-05"}.'),
});
const itemSchema = z.object({
  id: z.string().max(60).optional(),
  text: z.string().max(2000).optional(),
  checked: z.boolean().optional(),
});
const blockSchema = z.object({
  id: z.string().max(60).optional(),
  type: z.enum(BLOCK_TYPES).optional().describe('Required for insert/replace.'),
  text: z.string().max(20_000).optional(),
  level: z.number().int().min(1).max(3).optional(),
  tone: z.enum(TONES).optional(),
  icon: z.string().max(16).optional(),
  label: z.string().max(200).optional(),
  items: z.array(itemSchema).max(500).optional(),
  columns: z.array(columnSchema).max(30).optional().describe('table: its columns, in order. Required to insert a table.'),
  rows: z.array(rowSchema).max(500).optional(),
});

export function notebookTools(sessionId: string, broadcastToSession: (sessionId: string, msg: object) => void): SessionToolDef[] {
  const def = <T extends z.ZodRawShape>(
    name: string, description: string, inputSchema: T,
    handler: (args: z.infer<z.ZodObject<T>>) => Promise<CallToolResult>,
  ): SessionToolDef => ({ name, description, inputSchema, handler });

  const open = () => broadcastToSession(sessionId, { type: 'open_notebook', sessionId });

  return [
    def('notebook_read', NOTEBOOK_READ_DESCRIPTION, {}, async () => {
      const blocks = readBlocks(getNotebook(sessionId));
      markNotebookSeen(sessionId);
      if (!blocks.length) return ok('The notebook is empty. Build it with notebook_edit (op "replace" or "insert").');
      return ok(JSON.stringify(blocks, null, 1));
    }),

    def('notebook_edit', NOTEBOOK_EDIT_DESCRIPTION, {
      ops: z.array(z.object({
        op: z.enum(['insert', 'update', 'delete', 'move', 'replace', 'add_row', 'update_row', 'delete_row', 'move_row', 'add_column', 'update_column', 'delete_column', 'move_column', 'add_item', 'update_item', 'delete_item']),
        id: z.string().max(60).optional().describe('Target block id (every op but insert/replace).'),
        after: z.string().max(60).optional().describe('Block, row, column or item id to place after; "start" for the top; omit for the end.'),
        to: z.string().max(60).optional().describe('move_row: the table that receives the row.'),
        row_id: z.string().max(60).optional(),
        item_id: z.string().max(60).optional(),
        column_id: z.string().max(80).optional().describe('Column id or name.'),
        column: columnSchema.optional(),
        block: blockSchema.optional(),
        blocks: z.array(blockSchema).max(200).optional().describe('replace: the whole notebook.'),
        row: rowSchema.optional(),
        item: itemSchema.optional(),
      })).min(1).max(50),
    }, async (args) => {
      const wasEmpty = !hasNotebook(sessionId);
      const doc = getNotebook(sessionId);
      const ops = args.ops as EditOp[];
      const error = prepareOps(doc, ops);
      if (error) return err(error);
      if (wasEmpty) open();
      // One op at a time: the viewers' agent cursor travels to the block, then
      // the change lands there. All of it is still one undo step.
      const pause = ops.length > 1 ? Math.max(120, Math.min(STEP_MS, Math.floor(STEP_BUDGET_MS / ops.length))) : STEP_MS;
      const applied: string[] = [];
      beginAgentEdit(sessionId);
      try {
        for (const [i, op] of ops.entries()) {
          const target = pointOf(doc, op);
          if (target) broadcastToSession(sessionId, { type: 'notebook_presence', sessionId, actor: 'agent', phase: 'point', blocks: [target], ...pointTargetOf(doc, op) });
          await sleep(pause);
          const res = applyStep(doc, op, i);
          // Only a concurrent user edit can make a checked op fail here.
          if ('error' in res) return err(`Stopped after ${applied.length} of ${ops.length} ops (the user changed the notebook meanwhile): ${res.error}${applied.length ? `\nApplied: ${applied.join('; ')}.` : ''}`);
          applied.push(res.applied);
          broadcastToSession(sessionId, { type: 'notebook_presence', sessionId, actor: 'agent', phase: 'edit', blocks: res.touched });
          // Let the typing animation finish before the cursor moves on.
          if (i < ops.length - 1) await sleep(Math.min(TYPE_MAX_MS, typedLength(op) * TYPE_MS_PER_CHAR));
        }
      } finally {
        sealAgentEdit(sessionId);
      }
      markNotebookSeen(sessionId);
      broadcastToSession(sessionId, { type: 'notebook_presence', sessionId, actor: 'agent', phase: 'done', blocks: [] });
      return ok(`Applied: ${applied.join('; ')}.`);
    }),

    def('notebook_open', NOTEBOOK_OPEN_DESCRIPTION, {}, async () => {
      open();
      return ok(hasNotebook(sessionId) ? 'Opened the notebook.' : 'Opened the notebook (it is empty).');
    }),
  ];
}
