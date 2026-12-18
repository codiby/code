/**
 * The hub's views across every host (docs/hub.md, "Hub API → Aggregates"),
 * behind `deviceOnly`:
 *
 * - `GET /sessions`: every host's sessions with `hostId`, from the last list
 *   each host reported, so an offline host's sessions still show.
 * - `GET /inbox`, `GET /search`: asked of every online host at once.
 * - `GET /events`: the hub's event stream as server-sent events.
 */

import { corsHeaders } from '../../config/config';
import { hostSessions, onHubEvent, type HubEvent } from '../../hub/events';
import { getLink } from '../../hub/links';
import { listHosts, type PublicHost } from '../../hub/store';
import { createRouter, type Router } from '../router';

const json = (body: unknown, status = 200) => Response.json(body, { status, headers: corsHeaders });

const ASK_TIMEOUT_MS = 8_000;
const KEEPALIVE_MS = 25_000;

/** GET `path` on every online host that grants reads; answers and failures by host. */
async function askOnlineHosts(path: string, query: string): Promise<{ host: PublicHost; body?: unknown; error?: string }[]> {
  const hosts = listHosts().filter((h) => h.status === 'online' && h.permissions.read && getLink(h.id));
  return Promise.all(hosts.map(async (host) => {
    try {
      const res = await Promise.race([
        getLink(host.id)!.request({ method: 'GET', path, query, headers: { accept: 'application/json' } }),
        new Promise<never>((_, reject) => setTimeout(() => reject(new Error('timed out')), ASK_TIMEOUT_MS)),
      ]);
      if (!res.ok) return { host, error: `HTTP ${res.status}` };
      return { host, body: await res.json() };
    } catch (err) {
      return { host, error: err instanceof Error ? err.message : String(err) };
    }
  }));
}

const time = (v: unknown) => (typeof v === 'number' ? v : typeof v === 'string' ? Date.parse(v) || 0 : 0);

export function createHubAggregatesRouter(): Router {
  const router = createRouter();

  router.get('/sessions', (c) => {
    const onlyHost = c.req.query('hostId');
    const status = c.req.query('status');
    const q = c.req.query('q')?.toLowerCase();
    const hosts = listHosts().filter((h) => !onlyHost || h.id === onlyHost || h.name.toLowerCase() === onlyHost.toLowerCase());
    const sessions: Record<string, unknown>[] = hosts.flatMap((host) => (hostSessions(host.id)?.sessions ?? []).map((s): Record<string, unknown> => ({
      ...s, hostId: host.id, hostName: host.name, hostStatus: host.status,
    })))
      .filter((s) => !status || s.status === status)
      .filter((s) => !q || `${s.name ?? ''} ${s.cwd ?? ''}`.toLowerCase().includes(q));
    sessions.sort((a, b) => time(b.updated_at) - time(a.updated_at));
    return json({
      sessions,
      hosts: hosts.map((h) => ({ id: h.id, name: h.name, status: h.status, sessionsUpdatedAt: hostSessions(h.id)?.updatedAt ?? null })),
    });
  });

  router.get('/inbox', async () => {
    const answers = await askOnlineHosts('/inbox', '');
    const items: Record<string, unknown>[] = answers.flatMap(({ host, body }) => (Array.isArray(body) ? body : [])
      .map((item: Record<string, unknown>) => ({ ...item, hostId: host.id, hostName: host.name })));
    items.sort((a, b) => time(b.occurredAt ?? b.occurred_at) - time(a.occurredAt ?? a.occurred_at));
    return json({ items, errors: answers.filter((a) => a.error).map((a) => ({ hostId: a.host.id, error: a.error })) });
  });

  router.get('/search', async (c) => {
    const q = c.req.query('q') ?? '';
    const status = c.req.query('status');
    if (q.trim().length < 2) return json({ results: [], errors: [] });
    const params = new URLSearchParams({ q, ...(status ? { status } : {}) });
    const answers = await askOnlineHosts('/sessions/search', `?${params}`);
    const results = answers.flatMap(({ host, body }) => ((body as { results?: Record<string, unknown>[] })?.results ?? [])
      .map((r) => ({ ...r, hostId: host.id, hostName: host.name })));
    return json({ results, errors: answers.filter((a) => a.error).map((a) => ({ hostId: a.host.id, error: a.error })) });
  });

  router.get('/events', (c) => {
    const only = c.req.query('hostId');
    const encoder = new TextEncoder();
    let off: (() => void) | null = null;
    let keepalive: ReturnType<typeof setInterval> | null = null;
    const stream = new ReadableStream<Uint8Array>({
      start(controller) {
        const send = (text: string) => { try { controller.enqueue(encoder.encode(text)); } catch {} };
        // Where things stand now, so a client needs no separate first request.
        for (const host of listHosts()) {
          if (!only || host.id === only) send(`event: host.status\ndata: ${JSON.stringify({ type: 'host.status', hostId: host.id, data: { status: host.status }, at: Date.now() })}\n\n`);
        }
        off = onHubEvent((e: HubEvent) => {
          if (only && e.hostId !== only) return;
          send(`event: ${e.type}\ndata: ${JSON.stringify(e)}\n\n`);
        });
        keepalive = setInterval(() => send(': keepalive\n\n'), KEEPALIVE_MS);
      },
      cancel() {
        off?.();
        if (keepalive) clearInterval(keepalive);
      },
    });
    return new Response(stream, {
      headers: { ...corsHeaders, 'content-type': 'text/event-stream', 'cache-control': 'no-cache', connection: 'keep-alive' },
    });
  });

  return router;
}
