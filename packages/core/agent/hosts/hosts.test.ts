import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import { classifyToolCall } from '../policy/classify';
import { _setHubDeviceForTest } from './client';
import { rankRoutes } from './route';
import { executeHostTool, renderInventory } from './tools';

describe('route_request ranking', () => {
  const now = Date.now();
  const rows = [
    { hostId: 'm', host: 'Mac', hostStatus: 'online', cwd: '/Users/j/src/up/utilityprofit', name: 'FEAT-1 checkout', updatedAt: now },
    { hostId: 'w', host: 'Windows', hostStatus: 'offline', cwd: '/home/j/codiby/website', name: 'landing copy', updatedAt: now - 5 * 86_400_000 },
    { hostId: 'm', host: 'Mac', hostStatus: 'online', cwd: '/Users/j/src/codiby/code', name: 'hub fase 2', updatedAt: now - 86_400_000 },
  ];

  test('the folder named in the request wins', () => {
    expect(rankRoutes('arregla el header del website', rows, now)[0]).toMatchObject({ host: 'Windows', cwd: '/home/j/codiby/website' });
    expect(rankRoutes('open a session in utilityprofit', rows, now)[0]).toMatchObject({ host: 'Mac', cwd: '/Users/j/src/up/utilityprofit' });
  });

  test('naming the machine counts, and offline machines say so', () => {
    const top = rankRoutes('en mi windows', rows, now)[0]!;
    expect(top.host).toBe('Windows');
    expect(top.reason).toContain('offline');
  });

  test('one entry per machine and folder', () => {
    const ranked = rankRoutes('codiby', [...rows, { ...rows[2]!, name: 'otra' }], now);
    expect(ranked.filter((r) => r.cwd === '/Users/j/src/codiby/code')).toHaveLength(1);
  });
});

describe('host tools', () => {
  beforeAll(() => _setHubDeviceForTest(null));
  afterAll(() => _setHubDeviceForTest(undefined));

  test('without the hub they explain instead of failing', async () => {
    const res = await executeHostTool('hosts_list', {});
    expect(res.isError).toBe(true);
    expect(JSON.stringify(res.content)).toContain('not connected to a hub');
  });

  test('the inventory names machines, status and what they allow', () => {
    const text = renderInventory([{ id: 'a', name: 'Mac', status: 'online', version: '0.31', providers: ['claude'], permissions: { read: true, write: true, control: false, exec: false }, lastSeenAt: 1 }]);
    expect(text).toContain('- Mac (online, 0.31; agents: claude; allows read/write)');
  });

  test('policy: reads allowed, session work is delegation, exec only files a request', () => {
    const ctx = { workspaceDir: '/tmp', home: '/tmp', codibyDir: '/tmp/.codiby', permissionMode: 'default', owner: null } as any;
    expect(classifyToolCall('mcp__codiby-code__hosts_list', {}, ctx).category).toBe('read');
    expect(classifyToolCall('mcp__codiby-code__host_session_send', { host: 'Mac', text: 'hola' }, ctx)).toMatchObject({ category: 'other', qualifier: 'delegation' });
    expect(classifyToolCall('mcp__codiby-code__host_exec', { host: 'Mac', cmd: 'ls' }, ctx)).toMatchObject({ category: 'agent_internal', qualifier: 'signed_exec' });
  });
});
