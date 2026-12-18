/**
 * `route_request`: which machine and folder a request belongs to. Folders of
 * open sessions are the candidates (where the owner already works); each is
 * scored by the words of the request found in its path and session names,
 * then by recency, with online machines first.
 */

export interface RouteCandidate {
  hostId: string;
  host: string;
  hostStatus: string;
  cwd: string;
  name: string;
  updatedAt: number;
}

export interface RankedRoute {
  hostId: string;
  host: string;
  hostStatus: string;
  cwd: string;
  score: number;
  reason: string;
}

const STOP = new Set(['the', 'a', 'an', 'in', 'on', 'of', 'to', 'and', 'my', 'for', 'with', 'el', 'la', 'los', 'las', 'en', 'de', 'del', 'y', 'mi', 'un', 'una', 'que', 'por', 'para', 'repo', 'project', 'proyecto', 'abre', 'open', 'session', 'sesion', 'sesión']);

function words(text: string): string[] {
  return text.toLowerCase().normalize('NFD').replace(/[̀-ͯ]/g, '')
    .split(/[^a-z0-9]+/).filter((w) => w.length >= 3 && !STOP.has(w));
}

export function rankRoutes(request: string, candidates: RouteCandidate[], now = Date.now()): RankedRoute[] {
  const want = words(request);
  // One entry per machine + folder: its sessions' names and latest activity pooled.
  const folders = new Map<string, { c: RouteCandidate; names: string[]; updatedAt: number }>();
  for (const c of candidates) {
    if (!c.cwd) continue;
    const key = `${c.hostId}\u0000${c.cwd}`;
    const f = folders.get(key);
    if (f) { f.names.push(c.name); f.updatedAt = Math.max(f.updatedAt, c.updatedAt); }
    else folders.set(key, { c, names: [c.name], updatedAt: c.updatedAt });
  }
  const mentioned = (host: string) => want.some((w) => host.toLowerCase().includes(w));
  const ranked = [...folders.values()].map(({ c, names, updatedAt }) => {
    const pathWords = new Set(words(c.cwd));
    const last = words(c.cwd.split(/[\\/]/).filter(Boolean).pop() ?? '');
    const nameWords = new Set(words(names.join(' ')));
    let score = 0;
    const hits: string[] = [];
    for (const w of want) {
      if (last.includes(w)) { score += 5; hits.push(w); }
      else if (pathWords.has(w)) { score += 3; hits.push(w); }
      else if (nameWords.has(w)) { score += 1; hits.push(w); }
    }
    if (mentioned(c.host)) score += 4;
    if (c.hostStatus === 'online') score += 1;
    const days = Math.max(0, (now - updatedAt) / 86_400_000);
    score += Math.max(0, 1 - days / 30);
    const reason = [
      hits.length ? `matches ${[...new Set(hits)].join(', ')}` : 'recent folder',
      mentioned(c.host) ? `${c.host} named in the request` : null,
      c.hostStatus === 'online' ? null : `${c.host} is ${c.hostStatus}`,
    ].filter(Boolean).join('; ');
    return { hostId: c.hostId, host: c.host, hostStatus: c.hostStatus, cwd: c.cwd, score: Math.round(score * 100) / 100, reason };
  });
  return ranked.sort((a, b) => b.score - a.score);
}
