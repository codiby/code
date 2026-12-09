/**
 * Full-text search over session transcripts: `GET /sessions/search?q=…&status=archived`.
 * ripgrep picks the matching lines out of each session's `messages.jsonl`;
 * only user and assistant text counts as a hit (tool output and system notes
 * would drown the results).
 *
 * Response: `{ results: [{ sessionId, matches: [{ role, snippet, seq }] }] }`,
 * sessions in the order given, at most `MAX_MATCHES_PER_SESSION` each.
 */

import { existsSync } from 'fs';
import { corsHeaders } from '../config/config';
import { messagesFile } from '../session/storage';
import { getRgPath, runWithTimeout } from './search';

const MAX_SESSIONS = 100;
const MAX_MATCHES_PER_SESSION = 3;
/** Lines rg may return per file before we filter by role. */
const RG_MAX_COUNT = 20;
const SNIPPET_RADIUS = 70;

export interface TranscriptMatch { role: string; snippet: string; seq: number | null }
export interface SessionMatches { sessionId: string; matches: TranscriptMatch[] }

/** The text around the first case-insensitive hit, on one line. */
export function snippetAround(text: string, query: string, radius = SNIPPET_RADIUS): string | null {
  const flat = text.replace(/\s+/g, ' ');
  const at = flat.toLowerCase().indexOf(query.toLowerCase());
  if (at < 0) return null;
  const start = Math.max(0, at - radius);
  const end = Math.min(flat.length, at + query.length + radius);
  return `${start > 0 ? '…' : ''}${flat.slice(start, end).trim()}${end < flat.length ? '…' : ''}`;
}

/** A transcript line as a match, when it is user/assistant text containing the query. */
export function matchFromLine(line: string, query: string): TranscriptMatch | null {
  let msg: any;
  try { msg = JSON.parse(line); } catch { return null; }
  if (msg?.role !== 'user' && msg?.role !== 'assistant') return null;
  if (typeof msg.content !== 'string') return null;
  const snippet = snippetAround(msg.content, query);
  if (!snippet) return null;
  return { role: msg.role, snippet, seq: typeof msg.seq === 'number' ? msg.seq : null };
}

/** Groups rg's `path:text` output by session, keeping the input order. */
export function collectMatches(stdout: string, query: string, files: Map<string, string>, order: string[]): SessionMatches[] {
  const bySession = new Map<string, TranscriptMatch[]>();
  for (const raw of stdout.split('\n')) {
    if (!raw) continue;
    // `--with-filename --no-line-number`: the path ends at `messages.jsonl:`.
    const cut = raw.indexOf('messages.jsonl:');
    if (cut < 0) continue;
    const sessionId = files.get(raw.slice(0, cut + 'messages.jsonl'.length));
    if (!sessionId) continue;
    const list = bySession.get(sessionId) ?? [];
    if (list.length >= MAX_MATCHES_PER_SESSION) continue;
    const m = matchFromLine(raw.slice(cut + 'messages.jsonl:'.length), query);
    if (!m) continue;
    list.push(m);
    bySession.set(sessionId, list);
  }
  return order.filter((id) => bySession.has(id)).slice(0, MAX_SESSIONS).map((id) => ({ sessionId: id, matches: bySession.get(id)! }));
}

/** Searches the transcripts of `sessionIds` (most relevant first) for `query`. */
export async function handleSessionSearch(query: string, sessionIds: string[]): Promise<Response> {
  const q = query.trim();
  if (q.length < 2) return Response.json({ results: [] }, { headers: corsHeaders });
  const files = new Map<string, string>();
  for (const id of sessionIds) {
    const f = messagesFile(id);
    if (existsSync(f)) files.set(f, id);
  }
  const rg = getRgPath();
  if (!rg || files.size === 0) return Response.json({ results: [] }, { headers: corsHeaders });
  const args = [
    '--fixed-strings', '--ignore-case',
    '--with-filename', '--no-line-number', '--no-heading',
    '--color', 'never',
    '--max-count', String(RG_MAX_COUNT),
    '--threads', '0',
    '-e', q,
    ...files.keys(),
  ];
  const proc = Bun.spawn([rg, ...args], { stdout: 'pipe', stderr: 'ignore' });
  const { stdout, timedOut } = await runWithTimeout(proc, 15_000);
  const results = collectMatches(stdout, q, files, sessionIds);
  return Response.json({ results, truncated: timedOut }, { headers: corsHeaders });
}
