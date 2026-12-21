/**
 * The hub's other hosts as remotes (docs/hub.md, phase 6). With a desktop
 * device token (link/desktop.ts) this bridge lists every other host linked to
 * the same hub as a remote `hub_<hostId>`, with write coordination. Acquiring
 * its "tunnel" starts a local proxy on 127.0.0.1 that forwards the host's API
 * and `/ws` to the hub, so the desktop app, project sync and cross-host tools
 * reach it the same way they reach an SSH remote — with no port open on any
 * host and no SSH pairing.
 *
 * Bridge-to-bridge routes go to the host's `/hub/peer/*` versions (the
 * `/peer/*` ones only answer a loopback/SSH connection).
 */

import type { Server, ServerWebSocket, Socket, TCPSocketListener } from 'bun';
import { loadNodeConfig } from '../config/node';
import { desktopDevice, onDesktopDevice } from '../link/desktop';
import { P2PClientPool, type DirectSocket } from '../link/p2p-client';
import { log, logError } from '../lib/logger';
import type { Remote } from '../types';
import { TcpWriteQueue } from './hub-tcp-tunnel';

export const HUB_REMOTE_PREFIX = 'hub_';
export const isHubRemote = (id: string) => id.startsWith(HUB_REMOTE_PREFIX);

interface HubHost { id: string; name: string; status: string; publicKey?: string }

const COLORS = ['blue', 'violet', 'amber', 'green', 'pink', 'cyan'];
let hosts: HubHost[] = [];
/** Identities learned through each hub remote (`pinRemoteHost`), in memory only. */
const pinned = new Map<string, string>();
const changeListeners = new Set<() => void>();
const p2pPool = new P2PClientPool();

function maybeUpgradeP2P(hostId: string): void {
  const device = desktopDevice();
  if (!device?.privateKeyPem) return;
  const host = hosts.find((h) => h.id === hostId);
  if (!host || host.status !== 'online' || !host.publicKey) return;
  p2pPool.ensure({
    hubUrl: device.hubUrl,
    token: device.token,
    hostId,
    hostName: host.name,
    hostPublicKey: host.publicKey,
    privateKeyPem: device.privateKeyPem,
  });
}

export function hubRemoteTransport(remoteId: string): 'p2p' | 'hub' {
  const hostId = remoteId.slice(HUB_REMOTE_PREFIX.length);
  return p2pPool.get(hostId) ? 'p2p' : 'hub';
}

export function onHubRemotesChange(fn: () => void): () => void {
  changeListeners.add(fn);
  return () => changeListeners.delete(fn);
}

function colorFor(id: string): string {
  let h = 0;
  for (const ch of id) h = (h * 31 + ch.charCodeAt(0)) | 0;
  return COLORS[Math.abs(h) % COLORS.length]!;
}

/** Remotes for the hub's other hosts (empty without a hub or a desktop token). */
export function hubRemotes(): Remote[] {
  if (!desktopDevice()) return [];
  const self = loadNodeConfig().hub?.hostId;
  return hosts.filter((h) => h.id !== self).map((h) => {
    const id = `${HUB_REMOTE_PREFIX}${h.id}`;
    return {
      id, name: h.name, alias: `hub:${h.name}`, bunPort: 0, color: colorFor(h.id), createdAt: 0,
      coordination: 'write' as const, hub: { hostId: h.id, status: h.status },
      ...(pinned.has(id) ? { hostId: pinned.get(id) } : {}),
    };
  });
}

export function pinHubRemote(id: string, hostId: string): void {
  const current = pinned.get(id);
  if (current && current !== hostId) throw new Error('Remote host identity changed; verify the hub');
  pinned.set(id, hostId);
}

async function hubFetch(path: string, init: RequestInit = {}): Promise<Response> {
  const device = desktopDevice();
  if (!device) throw new Error('This bridge has no hub access for the desktop app');
  return fetch(`${device.hubUrl}${path}`, {
    ...init,
    headers: { ...(init.headers as Record<string, string> | undefined), authorization: `Bearer ${device.token}` },
    signal: init.signal ?? AbortSignal.timeout(15_000),
  });
}

export async function refreshHubRemotes(): Promise<void> {
  if (!desktopDevice()) { if (hosts.length) { hosts = []; p2pPool.closeAll(); notify(); } return; }
  try {
    const res = await hubFetch('/hosts');
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const prevById = new Map(hosts.map((h) => [h.id, h]));
    const next = ((await res.json()) as { hosts: HubHost[] }).hosts.map(({ id, name, status, publicKey }) => ({ id, name, status, ...(publicKey ? { publicKey } : {}) }));
    const changed = JSON.stringify(next) !== JSON.stringify(hosts);
    hosts = next;
    for (const h of hosts) {
      const remoteId = `${HUB_REMOTE_PREFIX}${h.id}`;
      setTunnelStatus(remoteId, h.status === 'online' ? 'online' : 'offline', h.status === 'online' ? null : `${h.name} is ${h.status}`);
      const active = proxies.has(remoteId) || (hubForwards.get(remoteId)?.size ?? 0) > 0;
      if (h.status === 'online') {
        if (prevById.get(h.id)?.status !== 'online') p2pPool.resetBackoff(h.id);
        if (active) maybeUpgradeP2P(h.id);
      } else {
        p2pPool.close(h.id);
      }
    }
    if (changed) notify();
  } catch (err) {
    logError(`[hub-remotes] cannot list the hub's hosts: ${err instanceof Error ? err.message : err}`);
  }
}

function notify(): void {
  for (const fn of changeListeners) { try { fn(); } catch {} }
}

let timer: ReturnType<typeof setInterval> | null = null;
export function startHubRemotes(): void {
  onDesktopDevice(() => void refreshHubRemotes());
  timer ??= setInterval(() => void refreshHubRemotes(), 30_000);
  void refreshHubRemotes();
}

// ---------------------------------------------------------------------------
// The "tunnel": a local proxy per hub host
// ---------------------------------------------------------------------------

type Status = 'idle' | 'connecting' | 'online' | 'reconnecting' | 'offline';

interface Proxy {
  remoteId: string;
  hostId: string;
  server: Server<unknown> | null;
  refs: number;
  grace: ReturnType<typeof setTimeout> | null;
  status: Status;
  lastError: string | null;
}

const proxies = new Map<string, Proxy>();
let statusSink: (remoteId: string, status: Status, lastError: string | null) => void = () => {};

/** network/ssh-tunnel.ts passes its status emitter, so one event stream covers both kinds. */
export function setHubTunnelStatusSink(fn: typeof statusSink): void {
  statusSink = fn;
}

function setTunnelStatus(remoteId: string, status: Status, lastError: string | null): void {
  const p = proxies.get(remoteId);
  if (!p) return;
  if (p.status === status && p.lastError === lastError) return;
  p.status = status;
  p.lastError = lastError;
  statusSink(remoteId, status, lastError);
}

const PEER_PATHS: Record<string, string> = { '/peer/tools': '/hub/peer/tools', '/peer/projects': '/hub/peer/projects' };
const PASS_HEADERS = ['accept', 'content-type', 'x-session-id', 'x-codiby-client'];

type UpstreamSocket = WebSocket | DirectSocket;

interface WsData { hostId: string; query: string; upstream: UpstreamSocket | null; queue: (string | Uint8Array)[] }

function startProxy(p: Proxy): Server<unknown> {
  const server = Bun.serve<WsData>({
    hostname: '127.0.0.1',
    port: 0,
    idleTimeout: 255,
    async fetch(req, srv) {
      const url = new URL(req.url);
      const device = desktopDevice();
      if (!device) return Response.json({ error: 'No hub access' }, { status: 503 });
      const params = new URLSearchParams(url.search);
      params.delete('t');
      const query = params.toString() ? `?${params}` : '';
      if (url.pathname === '/ws' && req.headers.get('upgrade')?.toLowerCase() === 'websocket') {
        return srv.upgrade(req, { data: { hostId: p.hostId, query, upstream: null, queue: [] } }) ? undefined : new Response('upgrade failed', { status: 500 });
      }
      const path = PEER_PATHS[url.pathname] ?? url.pathname;
      const headers: Record<string, string> = {};
      for (const h of PASS_HEADERS) { const v = req.headers.get(h); if (v) headers[h] = v; }
      const method = req.method === 'GET' || req.method === 'HEAD' ? 'GET' : 'POST';
      const bodyBytes = method === 'GET' ? undefined : new Uint8Array(await req.arrayBuffer());
      const direct = p2pPool.get(p.hostId);
      if (direct) {
        try {
          const res = await direct.request({ method, path, query, headers, body: bodyBytes, signal: AbortSignal.timeout(120_000) });
          return new Response(res.body, {
            status: res.status,
            headers: {
              'content-type': res.headers.get('content-type') ?? 'application/json',
              'x-codiby-transport': 'p2p',
            },
          });
        } catch {
          // Direct P2P channel closed or failed; fall back transparently to the hub.
        }
      }
      maybeUpgradeP2P(p.hostId);
      try {
        const res = await hubFetch(`/hosts/${encodeURIComponent(p.hostId)}/api${path}${query}`, {
          method,
          headers,
          body: bodyBytes,
          signal: AbortSignal.timeout(120_000),
        });
        return new Response(res.body, {
          status: res.status,
          headers: {
            'content-type': res.headers.get('content-type') ?? 'application/json',
            'x-codiby-transport': 'hub',
          },
        });
      } catch (err) {
        return Response.json({ error: `hub: ${err instanceof Error ? err.message : err}` }, { status: 502 });
      }
    },
    websocket: {
      open(ws: ServerWebSocket<WsData>) {
        const device = desktopDevice();
        if (!device) return ws.close(1011, 'no hub access');
        const direct = p2pPool.get(ws.data.hostId);
        let up: UpstreamSocket;
        if (direct) {
          up = direct.openSocket('/ws', ws.data.query);
        } else {
          maybeUpgradeP2P(ws.data.hostId);
          const sep = ws.data.query ? '&' : '?';
          up = new WebSocket(`${device.hubUrl.replace(/^http/, 'ws')}/hosts/${encodeURIComponent(ws.data.hostId)}/ws${ws.data.query}${sep}t=${encodeURIComponent(device.token)}`);
        }
        ws.data.upstream = up;
        up.onopen = () => { for (const m of ws.data.queue.splice(0)) up.send(m); };
        up.onmessage = (e: { data: unknown }) => {
          try {
            const d = e.data;
            ws.send(typeof d === 'string' ? d : d instanceof Uint8Array ? d : new Uint8Array(d as ArrayBuffer));
          } catch {}
        };
        up.onclose = (e: { code: number; reason: string }) => { try { ws.close(e.code >= 3000 ? e.code : 1000, e.reason); } catch {} };
      },
      message(ws: ServerWebSocket<WsData>, message) {
        const up = ws.data.upstream;
        const m = typeof message === 'string' ? message : new Uint8Array(message);
        if (up?.readyState === 1) up.send(m); else ws.data.queue.push(m);
      },
      close(ws: ServerWebSocket<WsData>) {
        try { ws.data.upstream?.close(); } catch {}
      },
    },
  });
  log(`[hub-remotes] ${p.remoteId} on 127.0.0.1:${server.port}`);
  return server;
}

const GRACE_MS = 5 * 60_000;

export function acquireHubTunnel(remoteId: string): { localTunnelPort: number } {
  const hostId = remoteId.slice(HUB_REMOTE_PREFIX.length);
  let p = proxies.get(remoteId);
  if (!p) {
    p = { remoteId, hostId, server: null, refs: 0, grace: null, status: 'idle', lastError: null };
    proxies.set(remoteId, p);
  }
  if (p.grace) { clearTimeout(p.grace); p.grace = null; }
  p.refs++;
  p.server ??= startProxy(p);
  const host = hosts.find((h) => h.id === hostId);
  setTunnelStatus(remoteId, host?.status === 'online' ? 'online' : 'offline', host?.status === 'online' ? null : `${host?.name ?? 'host'} is ${host?.status ?? 'unknown'}`);
  maybeUpgradeP2P(hostId);
  return { localTunnelPort: p.server.port! };
}

export function releaseHubTunnel(remoteId: string): void {
  const p = proxies.get(remoteId);
  if (!p) return;
  p.refs = Math.max(0, p.refs - 1);
  if (p.refs > 0 || p.grace) return;
  p.grace = setTimeout(() => closeHubTunnel(remoteId), GRACE_MS);
}

export function closeHubTunnel(remoteId: string): void {
  closeAllHubForwards(remoteId);
  const p = proxies.get(remoteId);
  if (!p) return;
  if (p.grace) clearTimeout(p.grace);
  p.server?.stop(true);
  p2pPool.close(p.hostId);
  proxies.delete(remoteId);
  statusSink(remoteId, 'idle', null);
}

export function hubTunnelStatus(remoteId: string): { status: Status; lastError: string | null } {
  const p = proxies.get(remoteId);
  if (p) return { status: p.status, lastError: p.lastError };
  const host = hosts.find((h) => `${HUB_REMOTE_PREFIX}${h.id}` === remoteId);
  return { status: 'idle', lastError: host && host.status !== 'online' ? `${host.name} is ${host.status}` : null };
}

export function hubTunnelPort(remoteId: string): number | null {
  const p = proxies.get(remoteId);
  return p?.server && p.status === 'online' ? p.server.port! : null;
}

export async function probeHubRemote(remoteId: string): Promise<{ ok: true; bridgeUp: true } | { ok: false; reason: string }> {
  const hostId = remoteId.slice(HUB_REMOTE_PREFIX.length);
  try {
    const res = await hubFetch(`/hosts/${encodeURIComponent(hostId)}`);
    const host = (await res.json()) as HubHost;
    return host.status === 'online' ? { ok: true, bridgeUp: true } : { ok: false, reason: `${host.name} is ${host.status}` };
  } catch (err) {
    return { ok: false, reason: err instanceof Error ? err.message : String(err) };
  }
}

// ---------------------------------------------------------------------------
// Port forwarding over the hub link (equivalent to `ssh -L`)
// ---------------------------------------------------------------------------

interface HubForwardConn {
  ws: UpstreamSocket;
  writer: TcpWriteQueue;
  pendingOut: Uint8Array[];
  closed: boolean;
}

interface HubForward {
  localPort: number;
  remotePort: number;
  label?: string;
  listener: TCPSocketListener<HubForwardConn | undefined>;
  sockets: Set<Socket<HubForwardConn | undefined>>;
}

/** remoteId -> (`${localPort}:${remotePort}` -> HubForward) */
const hubForwards = new Map<string, Map<string, HubForward>>();

function listenHubForward(hostId: string, remotePort: number, port: number, sockets: Set<Socket<HubForwardConn | undefined>>): TCPSocketListener<HubForwardConn | undefined> {
  return Bun.listen<HubForwardConn | undefined>({
    hostname: '127.0.0.1',
    port,
    socket: {
      open(socket) {
        const device = desktopDevice();
        if (!device) {
          try { socket.end(); } catch {}
          return;
        }
        const direct = p2pPool.get(hostId);
        let ws: UpstreamSocket;
        if (direct) {
          ws = direct.openSocket('/tcp/ws', `?port=${remotePort}`);
        } else {
          maybeUpgradeP2P(hostId);
          const hubWs = new WebSocket(
            `${device.hubUrl.replace(/^http/, 'ws')}/hosts/${encodeURIComponent(hostId)}/tcp?port=${remotePort}&t=${encodeURIComponent(device.token)}`,
          );
          hubWs.binaryType = 'arraybuffer';
          ws = hubWs;
        }
        const state: HubForwardConn = { ws, writer: new TcpWriteQueue(socket), pendingOut: [], closed: false };
        socket.data = state;
        sockets.add(socket);

        ws.onopen = () => {
          if (state.closed) {
            try { ws.close(); } catch {}
            return;
          }
          for (const chunk of state.pendingOut.splice(0)) {
            ws.send(chunk);
          }
        };
        ws.onmessage = (e: { data: unknown }) => {
          if (state.closed) return;
          const bytes = e.data instanceof ArrayBuffer
            ? new Uint8Array(e.data)
            : e.data instanceof Uint8Array
            ? e.data
            : new TextEncoder().encode(String(e.data));
          state.writer.write(bytes);
        };
        ws.onclose = () => {
          if (state.closed) return;
          state.closed = true;
          state.writer.end();
        };
        ws.onerror = () => {
          if (state.closed) return;
          state.closed = true;
          state.writer.end();
        };
      },
      data(socket, data) {
        const state = socket.data;
        if (!state || state.closed) return;
        const copy = new Uint8Array(data);
        if (state.ws.readyState === 1) {
          state.ws.send(copy);
        } else {
          state.pendingOut.push(copy);
        }
      },
      drain(socket) {
        socket.data?.writer.drain();
      },
      end(socket) {
        sockets.delete(socket);
        const state = socket.data;
        if (state && !state.closed) {
          state.closed = true;
          state.pendingOut.length = 0;
          try { state.ws.close(1000); } catch {}
        }
      },
      close(socket) {
        sockets.delete(socket);
        const state = socket.data;
        if (state && !state.closed) {
          state.closed = true;
          state.pendingOut.length = 0;
          try { state.ws.close(1000); } catch {}
        }
      },
      error(socket) {
        sockets.delete(socket);
        const state = socket.data;
        if (state && !state.closed) {
          state.closed = true;
          state.pendingOut.length = 0;
          try { state.ws.close(1011); } catch {}
        }
      },
    },
  });
}

function stopHubForward(fwd: HubForward): void {
  try { fwd.listener.stop(true); } catch {}
  for (const sock of fwd.sockets) {
    const state = sock.data;
    if (state && !state.closed) {
      state.closed = true;
      state.pendingOut.length = 0;
      try { state.ws.close(1000); } catch {}
    }
    try { sock.end(); } catch {}
  }
  fwd.sockets.clear();
}

function closeAllHubForwards(remoteId: string): void {
  const map = hubForwards.get(remoteId);
  if (!map) return;
  for (const fwd of map.values()) stopHubForward(fwd);
  hubForwards.delete(remoteId);
}

/** Opens a local loopback listener on this machine that tunnels TCP over the hub to `127.0.0.1:<remotePort>` on the remote host. */
export async function addHubPortForward(
  remoteId: string,
  remotePort: number,
  localPortHint: number | null,
  label?: string,
): Promise<{ localPort: number }> {
  if (!desktopDevice()) throw new Error('This bridge has no hub access for port forwarding');
  const hostId = remoteId.slice(HUB_REMOTE_PREFIX.length);
  let map = hubForwards.get(remoteId);
  if (!map) {
    map = new Map();
    hubForwards.set(remoteId, map);
  }
  for (const existing of map.values()) {
    if (existing.remotePort === remotePort && (localPortHint == null || existing.localPort === localPortHint)) {
      return { localPort: existing.localPort };
    }
  }
  const sockets = new Set<Socket<HubForwardConn | undefined>>();
  let listener: TCPSocketListener<HubForwardConn | undefined>;
  if (localPortHint != null) {
    listener = listenHubForward(hostId, remotePort, localPortHint, sockets);
  } else {
    try {
      listener = listenHubForward(hostId, remotePort, remotePort, sockets);
    } catch {
      listener = listenHubForward(hostId, remotePort, 0, sockets);
    }
  }
  const localPort = listener.port;
  const key = `${localPort}:${remotePort}`;
  map.set(key, { localPort, remotePort, label, listener, sockets });
  maybeUpgradeP2P(hostId);
  log(`[hub-remotes:${remoteId}] forward +L 127.0.0.1:${localPort} -> ${hostId}:127.0.0.1:${remotePort}`);
  return { localPort };
}

export async function removeHubPortForward(remoteId: string, localPort: number, remotePort: number): Promise<void> {
  const map = hubForwards.get(remoteId);
  if (!map) return;
  const key = `${localPort}:${remotePort}`;
  const fwd = map.get(key);
  if (!fwd) return;
  stopHubForward(fwd);
  map.delete(key);
  if (map.size === 0) hubForwards.delete(remoteId);
  log(`[hub-remotes:${remoteId}] forward -L ${localPort}:${remotePort}`);
}

export function listHubForwards(remoteId: string): Array<{ localPort: number; remotePort: number; label?: string }> {
  const map = hubForwards.get(remoteId);
  if (!map) return [];
  return [...map.values()].map(({ localPort, remotePort, label }) => ({ localPort, remotePort, ...(label ? { label } : {}) }));
}
