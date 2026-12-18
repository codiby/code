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
