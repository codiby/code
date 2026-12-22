/**
 * The session notebook as the phone reads it: the blocks the bridge serves on
 * `GET /sessions/:id/notebook` (packages/core/notebook/doc.ts `readBlocks`),
 * with rich text as one line of inline markdown, and the pieces the view
 * needs to draw them.
 */

export type NotebookBlockType =
  | 'title'
  | 'heading'
  | 'paragraph'
  | 'callout'
  | 'divider'
  | 'checklist'
  | 'tickets';

export interface NotebookRow {
  readonly id: string;
  readonly ticket: string;
  readonly title: string;
  readonly next: string;
  readonly who: string;
  readonly pr: string;
}

export interface NotebookItem {
  readonly id: string;
  readonly text: string;
  readonly checked: boolean;
}

export interface NotebookBlock {
  readonly id: string;
  readonly type: NotebookBlockType | 'unknown';
  readonly text: string;
  readonly level: number;
  readonly tone: string;
  readonly icon: string;
  readonly label: string;
  readonly items: readonly NotebookItem[];
  readonly rows: readonly NotebookRow[];
}

export interface Notebook {
  readonly blocks: readonly NotebookBlock[];
  readonly canUndoAgent: boolean;
}

const TYPES = new Set(['title', 'heading', 'paragraph', 'callout', 'divider', 'checklist', 'tickets']);

const str = (v: unknown): string => (typeof v === 'string' ? v : '');
const obj = (v: unknown): Record<string, unknown> =>
  typeof v === 'object' && v !== null ? (v as Record<string, unknown>) : {};

export function parseNotebook(body: unknown): Notebook {
  const root = obj(body);
  const blocks = Array.isArray(root.blocks) ? root.blocks : [];
  return {
    canUndoAgent: root.canUndoAgent === true,
    blocks: blocks.map(raw => {
      const b = obj(raw);
      const type = str(b.type);
      return {
        id: str(b.id),
        type: TYPES.has(type) ? (type as NotebookBlockType) : 'unknown',
        text: str(b.text),
        level: typeof b.level === 'number' ? b.level : 2,
        tone: str(b.tone) || 'gray',
        icon: str(b.icon),
        label: str(b.label),
        items: (Array.isArray(b.items) ? b.items : []).map(i => {
          const it = obj(i);
          return { id: str(it.id), text: str(it.text), checked: it.checked === true };
        }),
        rows: (Array.isArray(b.rows) ? b.rows : []).map(r => {
          const row = obj(r);
          return {
            id: str(row.id),
            ticket: str(row.ticket),
            title: str(row.title),
            next: str(row.next),
            who: str(row.who),
            pr: str(row.pr),
          };
        }),
      };
    }),
  };
}

export interface InlineSegment {
  readonly text: string;
  readonly bold?: boolean;
  readonly italic?: boolean;
  readonly strike?: boolean;
  readonly code?: boolean;
  readonly link?: string;
}

type Marks = Omit<InlineSegment, 'text'>;

/** Index of the closing `marker` at or after `from`, skipping escapes. */
function close(s: string, marker: string, from: number): number {
  for (let i = from; i <= s.length - marker.length; i++) {
    if (s[i] === '\\') {
      i++;
      continue;
    }
    if (s.startsWith(marker, i)) {
      if (marker === '*' && s[i + 1] === '*') {
        i++;
        continue;
      }
      if (marker === '**' && s[i + 2] === '*') {
        continue;
      }
      if (i > from) {
        return i;
      }
    }
  }
  return -1;
}

function parseInto(s: string, marks: Marks, out: InlineSegment[]): void {
  let plain = '';
  const flush = () => {
    if (plain) {
      out.push({ text: plain, ...marks });
      plain = '';
    }
  };
  let i = 0;
  while (i < s.length) {
    const c = s[i]!;
    if (c === '\\' && i + 1 < s.length) {
      plain += s[i + 1];
      i += 2;
      continue;
    }
    if (c === '`') {
      const end = s.indexOf('`', i + 1);
      if (end > i + 1) {
        flush();
        out.push({ text: s.slice(i + 1, end), ...marks, code: true });
        i = end + 1;
        continue;
      }
    }
    if (s.startsWith('**', i)) {
      const end = close(s, '**', i + 2);
      if (end > 0) {
        flush();
        parseInto(s.slice(i + 2, end), { ...marks, bold: true }, out);
        i = end + 2;
        continue;
      }
    }
    if (s.startsWith('~~', i)) {
      const end = close(s, '~~', i + 2);
      if (end > 0) {
        flush();
        parseInto(s.slice(i + 2, end), { ...marks, strike: true }, out);
        i = end + 2;
        continue;
      }
    }
    if (c === '*' || (c === '_' && (i === 0 || /\W/.test(s[i - 1]!)))) {
      const end = close(s, c, i + 1);
      if (end > 0 && (c === '*' || end + 1 >= s.length || /\W/.test(s[end + 1]!))) {
        flush();
        parseInto(s.slice(i + 1, end), { ...marks, italic: true }, out);
        i = end + 1;
        continue;
      }
    }
    if (c === '[') {
      const mid = close(s, '](', i + 1);
      const end = mid > 0 ? s.indexOf(')', mid + 2) : -1;
      if (mid > 0 && end > mid + 2) {
        flush();
        parseInto(s.slice(i + 1, mid), { ...marks, link: s.slice(mid + 2, end) }, out);
        i = end + 1;
        continue;
      }
    }
    plain += c;
    i++;
  }
  flush();
}

/** Inline markdown (`**bold**`, `*italic*`, `~~strike~~`, `` `code` ``, `[text](url)`) as styled runs. */
export function inlineSegments(md: string): InlineSegment[] {
  const out: InlineSegment[] = [];
  parseInto(md, {}, out);
  return out;
}

/** "5 tickets · 1/3 pendientes" under the title. */
export function notebookSummary(blocks: readonly NotebookBlock[]): string {
  let tickets = 0;
  let done = 0;
  let total = 0;
  for (const b of blocks) {
    tickets += b.rows.length;
    total += b.items.length;
    done += b.items.filter(i => i.checked).length;
  }
  const parts: string[] = [];
  if (tickets > 0) {
    parts.push(`${tickets} ${tickets === 1 ? 'ticket' : 'tickets'}`);
  }
  if (total > 0) {
    parts.push(`${done}/${total} pendientes`);
  }
  return parts.join(' · ');
}

/** The colour of a status tone (the desktop's `tone_color`). */
export function toneColor(tone: string): string {
  switch (tone) {
    case 'violet':
      return '#8b5cf6';
    case 'blue':
      return '#3b82f6';
    case 'amber':
      return '#d97706';
    case 'green':
      return '#10b981';
    case 'red':
      return '#ef4444';
    default:
      return '#94a3b8';
  }
}

/** A stable colour per person for the "who" avatar. */
export function personColor(who: string): string {
  const palette = ['#ec4899', '#3b82f6', '#10b981', '#f59e0b', '#8b5cf6', '#f97316'];
  let h = 7;
  for (const ch of who) {
    h = (h * 31 + ch.charCodeAt(0)) >>> 0;
  }
  return palette[h % palette.length]!;
}
