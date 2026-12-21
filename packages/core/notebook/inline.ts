/**
 * Inline markdown <-> Yjs text delta, for the notebook's rich text fields.
 *
 * The agent reads and writes a field as one line of inline markdown
 * (`**bold**`, `*italic*`, `~~strike~~`, `` `code` ``, `[text](url)`); the
 * document stores it as a Y.Text whose runs carry the matching attributes, which
 * is what the native editor renders and edits. Block syntax (headings, lists)
 * is not parsed here: blocks are their own types in notebook/doc.ts.
 */

export interface InlineAttrs {
  bold?: true;
  italic?: true;
  strike?: true;
  code?: true;
  link?: string;
}

export interface DeltaOp {
  insert: string;
  attributes?: InlineAttrs;
}

export const INLINE_ATTRS = ['bold', 'italic', 'strike', 'code', 'link'] as const;

function sameAttrs(a: InlineAttrs | undefined, b: InlineAttrs | undefined): boolean {
  for (const k of INLINE_ATTRS) if ((a?.[k] ?? null) !== (b?.[k] ?? null)) return false;
  return true;
}

function push(out: DeltaOp[], text: string, attrs: InlineAttrs): void {
  if (!text) return;
  const clean: InlineAttrs = {};
  for (const k of INLINE_ATTRS) if (attrs[k]) (clean as Record<string, unknown>)[k] = attrs[k];
  const has = Object.keys(clean).length > 0;
  const last = out[out.length - 1];
  if (last && sameAttrs(last.attributes, has ? clean : undefined)) { last.insert += text; return; }
  out.push(has ? { insert: text, attributes: clean } : { insert: text });
}

/** Index of the closing `marker` after `from`, skipping escaped characters. */
function findClose(s: string, marker: string, from: number): number {
  for (let i = from; i <= s.length - marker.length; i++) {
    if (s[i] === '\\') { i++; continue; }
    if (s.startsWith(marker, i)) {
      // `*` must not be the start of a `**`.
      if (marker === '*' && s[i + 1] === '*') { i++; continue; }
      // In a `***` run, `**` closes on its last two stars (`**a *b***`).
      if (marker === '**' && s[i + 2] === '*') continue;
      if (i > from) return i;
    }
  }
  return -1;
}

function parseInto(s: string, attrs: InlineAttrs, out: DeltaOp[]): void {
  let plain = '';
  const flush = () => { push(out, plain, attrs); plain = ''; };
  let i = 0;
  while (i < s.length) {
    const c = s[i];
    if (c === '\\' && i + 1 < s.length) { plain += s[i + 1]; i += 2; continue; }
    if (c === '`') {
      const end = s.indexOf('`', i + 1);
      if (end > i + 1) { flush(); push(out, s.slice(i + 1, end), { ...attrs, code: true }); i = end + 1; continue; }
    }
    if (s.startsWith('**', i)) {
      const end = findClose(s, '**', i + 2);
      if (end > 0) { flush(); parseInto(s.slice(i + 2, end), { ...attrs, bold: true }, out); i = end + 2; continue; }
    }
    if (s.startsWith('~~', i)) {
      const end = findClose(s, '~~', i + 2);
      if (end > 0) { flush(); parseInto(s.slice(i + 2, end), { ...attrs, strike: true }, out); i = end + 2; continue; }
    }
    if (c === '*' || c === '_') {
      // `_` only opens italics at a word boundary, so snake_case stays plain.
      const opens = c === '*' || i === 0 || /\W/.test(s[i - 1]);
      const end = opens ? findClose(s, c, i + 1) : -1;
      if (end > 0 && (c === '*' || end + 1 >= s.length || /\W/.test(s[end + 1]))) {
        flush(); parseInto(s.slice(i + 1, end), { ...attrs, italic: true }, out); i = end + 1; continue;
      }
    }
    if (c === '[') {
      const mid = findClose(s, '](', i + 1);
      const end = mid > 0 ? s.indexOf(')', mid + 2) : -1;
      if (mid > 0 && end > mid + 2) {
        flush(); parseInto(s.slice(i + 1, mid), { ...attrs, link: s.slice(mid + 2, end) }, out); i = end + 1; continue;
      }
    }
    plain += c;
    i++;
  }
  flush();
}

/** Inline markdown -> delta. Line breaks are kept as text. */
export function parseInline(md: string): DeltaOp[] {
  const out: DeltaOp[] = [];
  parseInto(md, {}, out);
  return out;
}

const ESCAPE = /([\\*_~`[\]])/g;

/** Delta -> inline markdown; the inverse of parseInline for what it produces. */
export function toInline(delta: readonly { insert?: unknown; attributes?: object }[]): string {
  let out = '';
  for (const op of delta) {
    if (typeof op.insert !== 'string') continue;
    const a = (op.attributes ?? {}) as InlineAttrs;
    // Markers cannot wrap leading/trailing spaces (`** x**` is not bold).
    const m = /^(\s*)([\s\S]*?)(\s*)$/.exec(op.insert)!;
    let body = m[2];
    if (!body) { out += op.insert; continue; }
    body = a.code ? '`' + body.replace(/`/g, '\u02cb') + '`' : body.replace(ESCAPE, '\\$1');
    if (a.italic) body = `*${body}*`;
    if (a.bold) body = `**${body}**`;
    if (a.strike) body = `~~${body}~~`;
    if (a.link) body = `[${body}](${a.link})`;
    out += m[1] + body + m[3];
  }
  return out;
}

export function plainOf(delta: readonly DeltaOp[]): string {
  return delta.map(d => d.insert).join('');
}
