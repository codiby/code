/**
 * The Codiby Agent's tools for the owner's machines (docs/hub.md, "Agent MCP
 * tools"), on the `codiby-code` MCP server. Only the hub's agent bridge has
 * them (it alone has a hub device), and there every session gets them: the
 * agent's own and the apps' direct chats. They work
 * through the hub as an enrolled device (client.ts): reads and session work
 * go through the proxy, orders for an offline host wait in its queue, and
 * `host_exec` never runs anything itself — it asks the owner's phone for a
 * signed approval (phase 4).
 */

import { registerPromptSection, registerToolGroup } from '../registry';
import { jsonResult, textResult } from '../tools';
import type { AgentTool, CallToolResult, ToolContext } from '../types';
import { buildHandoffPrompt } from '../../provider/handoff';
import { saveSessions, sessions } from '../../session/sessions';
import { loadMessages } from '../../session/storage';
import { AGENT_SESSION_ID } from '../session';
import { HubApiError, hubApi, hubDevice } from './client';
import { rankRoutes, type RouteCandidate } from './route';

interface Host {
  id: string;
  name: string;
  status: 'online' | 'offline' | 'needs_update';
  version: string | null;
  providers: string[];
  permissions: { read: boolean; write: boolean; control: boolean; exec: boolean };
  lastSeenAt: number | null;
}

const HOST = { type: 'string', description: 'Host name (as in hosts_list, case-insensitive) or id.' };

export const HOST_TOOLS: AgentTool[] = [
  { name: 'hosts_list', scope: 'all', description: 'The owner\'s machines linked to the hub: name, id, online/offline, version, enabled agents and what each lets you do (read, write, control, exec).', inputSchema: { type: 'object', properties: {} } },
  { name: 'host_status', scope: 'all', description: 'One machine in detail, with what waits in its offline queue.', inputSchema: { type: 'object', properties: { host: HOST }, required: ['host'] } },
  {
    name: 'host_sessions', scope: 'all',
    description: 'Open sessions on a machine (or on every machine when host is omitted): id, name, folder, agent, status. Works for offline machines too, from their last report.',
    inputSchema: { type: 'object', properties: { host: HOST, query: { type: 'string', description: 'Only sessions whose name or folder contains this.' } } },
  },
  {
    name: 'host_session_read', scope: 'all',
    description: 'The latest messages of a session on a machine (online only).',
    inputSchema: { type: 'object', properties: { host: HOST, sessionId: { type: 'string' }, limit: { type: 'number', description: 'Default 20, max 100.' } }, required: ['host', 'sessionId'] },
  },
  {
    name: 'host_session_spawn', scope: 'all',
    description: 'Start a session on a machine in a folder, optionally with a first message. Use route_request first if the owner did not say which machine or folder. Queued when the machine is offline.',
    inputSchema: {
      type: 'object',
      properties: {
        host: HOST,
        cwd: { type: 'string', description: 'Absolute folder on that machine.' },
        name: { type: 'string' },
        provider: { type: 'string', description: 'claude, codex, opencode or antigravity (must be enabled on the host).' },
        message: { type: 'string', description: 'First message for the new session.' },
      },
      required: ['host', 'cwd'],
    },
  },
  {
    name: 'host_session_move', scope: 'all',
    description: 'Move THIS conversation to a machine: it becomes a regular session there, in the folder you give, with what was said here, and keeps working on its own. This temporary chat then closes by itself. Use it when the talk turns into work on one machine, or the owner asks to send it to one; use host_session_spawn for separate work. The machine has to be online. Finish with a link to the new session.',
    inputSchema: {
      type: 'object',
      properties: {
        host: HOST,
        cwd: { type: 'string', description: 'Absolute folder on that machine (route_request or host_sessions finds it).' },
        name: { type: 'string', description: 'Short name for the session.' },
        message: { type: 'string', description: 'What it should do next, in the owner\'s language. The conversation goes along, so there is no need to repeat it.' },
        provider: { type: 'string', description: 'claude, codex, opencode or antigravity (must be enabled on the host).' },
      },
      required: ['host', 'cwd', 'name', 'message'],
    },
  },
  {
    name: 'host_session_send', scope: 'all',
    description: 'Send a message to a session on a machine. Queued (and delivered when it is back, within 24 h) if the machine is offline.',
    inputSchema: { type: 'object', properties: { host: HOST, sessionId: { type: 'string' }, text: { type: 'string' } }, required: ['host', 'sessionId', 'text'] },
  },
  { name: 'host_session_stop', scope: 'all', description: 'Stop the running turn of a session on a machine.', inputSchema: { type: 'object', properties: { host: HOST, sessionId: { type: 'string' } }, required: ['host', 'sessionId'] } },
  {
    name: 'host_permission_respond', scope: 'all',
    description: 'Answer a permission request of an agent session on a machine (its requestId comes with the request).',
    inputSchema: { type: 'object', properties: { host: HOST, requestId: { type: 'string' }, allow: { type: 'boolean' } }, required: ['host', 'requestId', 'allow'] },
  },
  { name: 'host_update', scope: 'all', description: 'Update a machine\'s Codiby bridge to the latest release and restart it. Queued if offline (the latest update wins).', inputSchema: { type: 'object', properties: { host: HOST }, required: ['host'] } },
  {
    name: 'host_exec', scope: 'all',
    description: 'Ask to run a shell command on a machine. Never runs directly: the owner sees the exact command, machine and folder on their phone and signs it; the machine checks that signature. Returns the approval to wait for.',
    inputSchema: { type: 'object', properties: { host: HOST, cmd: { type: 'string' }, cwd: { type: 'string', description: 'Absolute folder; the host\'s home when omitted.' } }, required: ['host', 'cmd'] },
  },
  { name: 'host_queue', scope: 'all', description: 'What waits for an offline machine, and the last orders delivered.', inputSchema: { type: 'object', properties: { host: HOST }, required: ['host'] } },
  { name: 'host_queue_cancel', scope: 'all', description: 'Cancel an order still waiting in a machine\'s queue.', inputSchema: { type: 'object', properties: { host: HOST, id: { type: 'string' } }, required: ['host', 'id'] } },
  {
    name: 'route_request', scope: 'all',
    description: 'Pick the machine and folder for a request ("fix the login bug in the web app"): ranks the folders of open sessions on every machine by how well they match, preferring online machines. Returns the best candidates with a reason; ask the owner when it is a close call.',
    inputSchema: { type: 'object', properties: { request: { type: 'string' } }, required: ['request'] },
  },
];

let hostsCache: { at: number; hosts: Host[]; device: string } | null = null;

async function listHosts(): Promise<Host[]> {
  const device = hubDevice();
  if (!device) throw new HubApiError('This bridge is not connected to a hub as the agent', 503);
  if (hostsCache && hostsCache.device === device.deviceId && Date.now() - hostsCache.at < 5_000) return hostsCache.hosts;
  const { hosts } = await hubApi<{ hosts: Host[] }>('/hosts');
  hostsCache = { at: Date.now(), hosts, device: device.deviceId };
  return hosts;
}

async function findHost(ref: unknown): Promise<Host> {
  const want = String(ref ?? '').trim().toLowerCase();
  if (!want) throw new HubApiError('Say which host', 400);
  const hosts = await listHosts();
  const host = hosts.find((h) => h.id === want || h.name.toLowerCase() === want)
    ?? hosts.find((h) => h.name.toLowerCase().includes(want));
  if (!host) throw new HubApiError(`No host "${ref}". Known: ${hosts.map((h) => h.name).join(', ') || 'none'}`, 404);
  return host;
}

const api = (host: Host, path: string) => `/hosts/${encodeURIComponent(host.id)}/api${path}`;

function requireOnline(host: Host): void {
  if (host.status !== 'online') throw new HubApiError(`${host.name} is ${host.status === 'needs_update' ? 'outdated' : 'offline'}`, 503);
}

/** How long a moved chat stays around, so its last answer can be read. */
const MOVED_TTL_MS = 5 * 60_000;

/**
 * The first message of a moved conversation: what to do next, then what was
 * said. The apps hide everything after the marker (it is the direct chat's
 * own), so the owner reads just the first part.
 */
function movedMessage(sessionId: string, message: string): string {
  const said = buildHandoffPrompt(loadMessages(sessionId), null);
  return said ? `${message}\n\n<codiby-direct-context>\n${said}\n</codiby-direct-context>` : message;
}

export async function executeHostTool(name: string, args: Record<string, unknown>, ctx?: Pick<ToolContext, 'sessionId'>): Promise<CallToolResult> {
  try {
    switch (name) {
      case 'hosts_list':
        return jsonResult({ hosts: (await listHosts()).map(({ id, name, status, version, providers, permissions, lastSeenAt }) => ({ id, name, status, version, providers, permissions, lastSeenAt })) });
      case 'host_status': {
        const host = await findHost(args.host);
        const { items } = await hubApi<{ items: { status: string }[] }>(`/hosts/${host.id}/queue`);
        return jsonResult({ ...host, queued: items.filter((i) => i.status === 'queued').length });
      }
      case 'host_sessions': {
        const host = args.host ? await findHost(args.host) : null;
        const q = typeof args.query === 'string' ? args.query.toLowerCase() : '';
        const { sessions } = await hubApi<{ sessions: Record<string, unknown>[] }>('/sessions');
        const rows = sessions
          .filter((s) => !host || s.hostId === host.id)
          .filter((s) => !q || `${s.name} ${s.cwd}`.toLowerCase().includes(q))
          .slice(0, 50)
          .map((s) => ({ id: s.id, name: s.name, cwd: s.cwd, provider: s.provider, status: s.runtime_status ?? s.status, host: s.hostName, hostStatus: s.hostStatus }));
        return jsonResult({ sessions: rows });
      }
      case 'host_session_read': {
        const host = await findHost(args.host);
        requireOnline(host);
        const limit = Math.min(100, Math.max(1, Number(args.limit) || 20));
        const page = await hubApi<{ messages: { role: string; content: string; toolName?: string | null }[] }>(
          api(host, `/sessions/${encodeURIComponent(String(args.sessionId))}/messages?before_seq=${Number.MAX_SAFE_INTEGER}&limit=${limit}`),
        );
        return jsonResult({ messages: page.messages.map((m) => ({ role: m.role, text: String(m.content ?? '').slice(0, 2_000), ...(m.toolName ? { tool: m.toolName } : {}) })) });
      }
      case 'host_session_spawn': {
        const host = await findHost(args.host);
        const session = {
          cwd: String(args.cwd ?? ''),
          ...(args.name ? { name: String(args.name) } : {}),
          ...(args.provider ? { provider: String(args.provider) } : {}),
          defer_start: true,
        };
        if (host.status !== 'online') {
          const item = await hubApi(`/hosts/${host.id}/queue`, { method: 'POST', body: { kind: 'session.create', session } });
          return jsonResult({ queued: true, note: `${host.name} is offline: the session is created when it comes back${args.message ? ' (send the first message after that)' : ''}.`, item });
        }
        const created = await hubApi<{ id: string; name: string }>(api(host, '/sessions'), { method: 'POST', body: session });
        if (typeof args.message === 'string' && args.message.trim()) {
          await hubApi(api(host, `/sessions/${created.id}/messages`), { method: 'POST', body: { text: args.message } });
        }
        return jsonResult({ host: host.name, sessionId: created.id, name: created.name });
      }
      case 'host_session_move': {
        const here = ctx ? sessions.get(ctx.sessionId) : undefined;
        // The agent's own session is permanent: work leaves it as new sessions.
        if (!here || here.id === AGENT_SESSION_ID) throw new HubApiError('Only a direct chat can be moved; use host_session_spawn here', 400);
        const message = String(args.message ?? '').trim();
        const cwd = String(args.cwd ?? '').trim();
        if (!message || !cwd) throw new HubApiError('cwd and message are required', 400);
        const host = await findHost(args.host);
        requireOnline(host);
        const created = await hubApi<{ id: string; name: string }>(api(host, '/sessions'), {
          method: 'POST',
          body: { cwd, name: String(args.name ?? here.name), ...(args.provider ? { provider: String(args.provider) } : {}), defer_start: true },
        });
        // Nothing here changes until the machine has the conversation.
        try {
          await hubApi(api(host, `/sessions/${created.id}/messages`), { method: 'POST', body: { text: movedMessage(here.id, message) } });
        } catch (err) {
          await hubApi(api(host, `/sessions/${created.id}/delete`), { method: 'POST', body: {} }).catch(() => {});
          throw err;
        }
        here.disposableTtlMs = MOVED_TTL_MS;
        saveSessions();
        return jsonResult({ moved: true, host: host.name, sessionId: created.id, name: created.name, link: `[${created.name}](codiby-session:${created.id})`, note: 'It works there now. Do not do the work here as well; answer with the link. This chat closes by itself in a few minutes.' });
      }
      case 'host_session_send': {
        const host = await findHost(args.host);
        const result = await hubApi<{ ok?: boolean; queued?: boolean }>(
          api(host, `/sessions/${encodeURIComponent(String(args.sessionId))}/messages`), { method: 'POST', body: { text: String(args.text ?? '') } },
        );
        return jsonResult(result?.queued ? { queued: true, note: `${host.name} is offline; delivered when it is back (24 h).` } : { sent: result?.ok !== false });
      }
      case 'host_session_stop': {
        const host = await findHost(args.host);
        requireOnline(host);
        return jsonResult(await hubApi(api(host, `/sessions/${encodeURIComponent(String(args.sessionId))}/stop`), { method: 'POST', body: {} }));
      }
      case 'host_permission_respond': {
        const host = await findHost(args.host);
        requireOnline(host);
        return jsonResult(await hubApi(api(host, `/agent/approvals/${encodeURIComponent(String(args.requestId))}`), { method: 'POST', body: { allow: args.allow === true } }));
      }
      case 'host_update': {
        const host = await findHost(args.host);
        if (host.status === 'online') return jsonResult(await hubApi(api(host, '/host/update'), { method: 'POST', body: {}, timeoutMs: 120_000 }));
        return jsonResult({ queued: true, item: await hubApi(`/hosts/${host.id}/queue`, { method: 'POST', body: { kind: 'update' } }) });
      }
      case 'host_exec': {
        const host = await findHost(args.host);
        const approval = await hubApi(`/approvals`, { method: 'POST', body: { hostId: host.id, cmd: String(args.cmd ?? ''), cwd: typeof args.cwd === 'string' ? args.cwd : null } });
        return jsonResult({ approval, note: 'Waiting for the owner to sign it on their phone. It runs on the host only then; check with host_queue.' });
      }
      case 'host_queue': {
        const host = await findHost(args.host);
        return jsonResult(await hubApi(`/hosts/${host.id}/queue`));
      }
      case 'host_queue_cancel': {
        const host = await findHost(args.host);
        return jsonResult(await hubApi(`/hosts/${host.id}/queue/${encodeURIComponent(String(args.id))}/cancel`, { method: 'POST', body: {} }));
      }
      case 'route_request': {
        const { sessions } = await hubApi<{ sessions: Record<string, unknown>[] }>('/sessions');
        const candidates: RouteCandidate[] = sessions.map((s) => ({
          hostId: String(s.hostId), host: String(s.hostName), hostStatus: String(s.hostStatus),
          cwd: String(s.cwd ?? ''), name: String(s.name ?? ''), updatedAt: Number(s.updated_at) || 0,
        }));
        return jsonResult({ candidates: rankRoutes(String(args.request ?? ''), candidates).slice(0, 5) });
      }
      default:
        return textResult(`Unknown tool ${name}`, true);
    }
  } catch (err) {
    return textResult(err instanceof Error ? err.message : String(err), true);
  }
}

/** The machines, in the agent's prompt: what it can reach right now. */
export function renderInventory(hosts: Host[]): string {
  if (hosts.length === 0) return '## Machines\nNo machine is linked to the hub yet.';
  const lines = hosts.map((h) => {
    const can = (['read', 'write', 'control', 'exec'] as const).filter((k) => h.permissions[k]).join('/') || 'nothing';
    return `- ${h.name} (${h.status}${h.version ? `, ${h.version}` : ''}; agents: ${h.providers.join(', ') || '?'}; allows ${can})`;
  });
  return [
    '## Machines',
    'The owner\'s machines, linked to the hub. Work on them with the host_* tools; use route_request when the owner does not say where.',
    'Offline machines get messages and new sessions queued until they return. Commands (host_exec) always need the owner\'s signature on the phone.',
    ...lines,
  ].join('\n');
}

let refresher: ReturnType<typeof setInterval> | null = null;

export function registerHostTools(): void {
  registerToolGroup({
    id: 'hosts',
    tools: () => (hubDevice() ? HOST_TOOLS : []),
    execute: (name, args, ctx) => executeHostTool(name, args, ctx),
  });
  registerPromptSection({
    id: 'hosts',
    order: 85,
    render: () => (hubDevice() && hostsCache ? renderInventory(hostsCache.hosts) : null),
  });
  // Keep the inventory in the prompt fresh without a request per turn.
  refresher ??= setInterval(() => { if (hubDevice()) void listHosts().catch(() => {}); }, 30_000);
  if (hubDevice()) void listHosts().catch(() => {});
}
