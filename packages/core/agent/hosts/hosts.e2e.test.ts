/**
 * Phase 3 of docs/hub.md: the agent's host tools against a real hub and a
 * real host in temporary homes ("open a session on my Mac in repo X").
 */

import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import { readFileSync } from 'fs';
import { join } from 'path';
import { startTestBridge, type TestBridge } from '../../api/test-bridge';
import { _setHubDeviceForTest } from './client';
import { executeHostTool } from './tools';
import { sessions } from '../../session/sessions';
import { appendMessage } from '../../session/storage';
import { AGENT_SESSION_ID } from '../session';
import type { Session } from '../../types';

let hub: TestBridge;
let host: TestBridge;

const parse = (r: { content: { type: string; text?: string }[]; isError?: boolean }) => {
  if (r.isError) throw new Error(r.content[0]?.text);
  return JSON.parse(r.content[0]!.text!);
};

beforeAll(async () => {
  [hub, host] = await Promise.all([startTestBridge({ role: 'hub' }), startTestBridge()]);
  const code = async (kind: string) => ((await (await fetch(`${hub.base}/hub/local/codes`, { method: 'POST', body: JSON.stringify({ kind }), headers: { 'content-type': 'application/json' } })).json()) as { code: string }).code;
  const device = await (await fetch(`${hub.base}/hub/devices/enroll`, {
    method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ code: await code('device'), name: 'Codiby Agent', kind: 'agent' }),
  })).json() as { token: string; deviceId: string };
  _setHubDeviceForTest({ url: hub.base, token: device.token, deviceId: device.deviceId });
  const hostToken = readFileSync(join(host.home, 'data', 'ui-mobile-token'), 'utf8').trim();
  await fetch(`${host.base}/hub/link`, {
    method: 'POST', headers: { authorization: `Bearer ${hostToken}`, 'content-type': 'application/json' },
    body: JSON.stringify({ hubUrl: hub.base, code: await code('host'), name: 'Mac' }),
  });
  for (let i = 0; i < 50; i++) {
    const { hosts } = parse(await executeHostTool('hosts_list', {}));
    if (hosts[0]?.status === 'online') break;
    await Bun.sleep(100);
  }
}, 60_000);

afterAll(() => { _setHubDeviceForTest(undefined); host?.stop(); hub?.stop(); });

describe('agent host tools through the hub', () => {
  test('lists the machines', async () => {
    const { hosts } = parse(await executeHostTool('hosts_list', {}));
    expect(hosts).toEqual([expect.objectContaining({ name: 'Mac', status: 'online' })]);
  });

  test('starts a session on a machine by name, then finds and routes to it', async () => {
    const spawned = parse(await executeHostTool('host_session_spawn', { host: 'mac', cwd: host.home, name: 'desde el agente' }));
    expect(spawned).toMatchObject({ host: 'Mac', name: 'desde el agente' });
    let listed: any[] = [];
    for (let i = 0; i < 50 && !listed.length; i++) {
      listed = parse(await executeHostTool('host_sessions', { host: 'Mac', query: 'agente' })).sessions;
      if (!listed.length) await Bun.sleep(100);
    }
    expect(listed[0]).toMatchObject({ id: spawned.sessionId, host: 'Mac' });
    const { candidates } = parse(await executeHostTool('route_request', { request: `algo en ${host.home.split('/').pop()}` }));
    expect(candidates[0]).toMatchObject({ host: 'Mac', cwd: host.home });
  });

  test('moves this chat to a machine with what was said, then lets the chat expire', async () => {
    const id = 'move-me';
    const chat = { id, name: 'Direct chat', cwd: '/', createdAt: 1, updatedAt: 1, lastUserMessageAt: 0, status: 'open', provider: 'claude', savedCommands: [], portForwards: [], disposableTtlMs: 3_600_000 } as unknown as Session;
    sessions.set(id, chat);
    try {
      appendMessage(id, { id: 'm1', role: 'user', content: 'the export is missing the partner column', timestamp: 1, seq: 1 } as never);
      const args = { host: 'Mac', cwd: host.home, name: 'Export columns', message: 'Add the column' };
      // The agent's own session never moves, and a failed move changes nothing.
      expect((await executeHostTool('host_session_move', args, { sessionId: AGENT_SESSION_ID })).isError).toBe(true);
      expect((await executeHostTool('host_session_move', { ...args, host: 'nope' }, { sessionId: id })).isError).toBe(true);
      expect(chat.disposableTtlMs).toBe(3_600_000);

      const moved = parse(await executeHostTool('host_session_move', args, { sessionId: id }));
      expect(moved).toMatchObject({ moved: true, host: 'Mac', name: 'Export columns', link: `[Export columns](codiby-session:${moved.sessionId})` });
      expect(chat.disposableTtlMs).toBe(300_000);

      const token = readFileSync(join(host.home, 'data', 'ui-mobile-token'), 'utf8').trim();
      const there = await (await fetch(`${host.base}/sessions`, { headers: { authorization: `Bearer ${token}` } })).json() as any[];
      const session = there.find((s) => s.id === moved.sessionId);
      expect(session).toMatchObject({ name: 'Export columns', disposable_ttl_ms: null });
    } finally {
      sessions.delete(id);
    }
  });

  test('an unknown machine is explained', async () => {
    const res = await executeHostTool('host_status', { host: 'ryzen' });
    expect(res.isError).toBe(true);
    expect(JSON.stringify(res.content)).toContain('Known: Mac');
  });

  test('messages to an offline machine wait in its queue', async () => {
    const spawned = parse(await executeHostTool('host_session_spawn', { host: 'Mac', cwd: host.home, name: 'para después' }));
    await host.kill();
    for (let i = 0; i < 50; i++) {
      if (parse(await executeHostTool('hosts_list', {})).hosts[0].status === 'offline') break;
      await Bun.sleep(100);
    }
    expect(parse(await executeHostTool('host_session_send', { host: 'Mac', sessionId: spawned.sessionId, text: 'cuando vuelvas' }))).toMatchObject({ queued: true });
    const queue = parse(await executeHostTool('host_queue', { host: 'Mac' }));
    expect(queue.items.some((i: any) => i.summary === 'cuando vuelvas' && i.status === 'queued')).toBe(true);
  });
});
