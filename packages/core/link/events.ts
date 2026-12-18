/**
 * What a host tells its hub without being asked (docs/hub.md, frame `event`):
 *
 * | event              | data                                                       |
 * |--------------------|------------------------------------------------------------|
 * | sessions           | the session list, compact (on link and on every change)   |
 * | approval.requested | requestId, sessionId, sessionName, toolName, title, summary |
 * | approval.resolved  | requestId, allow, via                                      |
 * | turn.complete      | sessionId, sessionName, preview                            |
 *
 * The bridge emits here; the link client (link/client.ts) forwards while it is
 * connected. Nothing is buffered: the hub gets a fresh `sessions` on every
 * link, and missed approvals are still answerable on the host.
 */

export interface HostEvent {
  event: string;
  data?: unknown;
}

const listeners = new Set<(e: HostEvent) => void>();

export function onHostEvent(fn: (e: HostEvent) => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

export function emitHostEvent(event: string, data?: unknown): void {
  for (const fn of listeners) {
    try { fn({ event, data }); } catch {}
  }
}

/** Fields of a session the hub keeps (and lists for hosts that are offline). */
export const SESSION_SUMMARY_FIELDS = [
  'id', 'name', 'cwd', 'status', 'runtime_status', 'ready', 'provider', 'model',
  'created_at', 'updated_at', 'last_sent_at', 'group_id',
] as const;

/**
 * Archived sessions stay off the report: a host keeps every session it ever
 * had (a Mac had 1205 archived of 1284, 368 KB on every change), and the hub
 * lists sessions to work in. Archived ones remain reachable through the proxy.
 */
export function summarizeSessions(list: Record<string, unknown>[]): Record<string, unknown>[] {
  return list
    .filter((s) => s.status !== 'archived')
    .map((s) => Object.fromEntries(SESSION_SUMMARY_FIELDS.filter((k) => k in s).map((k) => [k, s[k]])));
}

let sessionsTimer: ReturnType<typeof setTimeout> | null = null;
let sessionsSource: (() => Record<string, unknown>[]) | null = null;

/** Where the session list comes from (index.ts sets it at boot). */
export function setSessionsSource(fn: () => Record<string, unknown>[]): void {
  sessionsSource = fn;
}

export function currentSessions(): Record<string, unknown>[] {
  return sessionsSource ? summarizeSessions(sessionsSource()) : [];
}

/** The list changed: tell the hub once things settle (bursts of renames, status flips). */
export function sessionsChanged(delayMs = 1500): void {
  if (!sessionsSource || listeners.size === 0) return;
  if (sessionsTimer) clearTimeout(sessionsTimer);
  sessionsTimer = setTimeout(() => {
    sessionsTimer = null;
    emitHostEvent('sessions', currentSessions());
  }, delayMs);
}
