/**
 * The shared memory end to end: a hub and two linked hosts. One host's agent
 * tools save, the other's read, through real MCP; and the REST API an admin
 * panel would use.
 */

import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import { mkdirSync, readFileSync } from 'fs';
import { join } from 'path';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import { startTestBridge, type TestBridge } from '../api/test-bridge';
import type { Memory, MemoryProject } from './memory';

let hub: TestBridge;
let mac: TestBridge;
let w9: TestBridge;
let key = '';
const clients: Client[] = [];
let macTool: (name: string, args: object) => Promise<string>;
let w9Tool: typeof macTool;

const localCode = async (kind: string) => ((await (await fetch(`${hub.base}/hub/local/codes`, { method: 'POST', body: JSON.stringify({ kind }), headers: { 'content-type': 'application/json' } })).json()) as { code: string }).code;
async function api<T = any>(path: string, body?: unknown, expected = 200): Promise<T> {
  const res = await fetch(`${hub.base}${path}`, {
    method: body === undefined ? 'GET' : 'POST',
    headers: { authorization: `Bearer ${key}`, 'content-type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const parsed = await res.json();
  expect([path, res.status, parsed]).toEqual([path, expected, parsed]);
  return parsed as T;
}
async function until<T>(get: () => T | Promise<T>): Promise<NonNullable<T>> {
  for (let i = 0; i < 150; i++) {
    const value = await Promise.resolve().then(get).catch(() => null);
    if (value) return value as NonNullable<T>;
    await Bun.sleep(100);
  }
  throw new Error('never happened');
}
const copyOf = (host: TestBridge) => JSON.parse(readFileSync(join(host.home, 'data', 'hub-memory.json'), 'utf8')) as { memories: Memory[]; projects: MemoryProject[] };

/** Links a host, opens a session in a clone of the repository and returns its agent's tools. */
async function link(host: TestBridge, name: string, remote: string): Promise<typeof macTool> {
  const token = readFileSync(join(host.home, 'data', 'ui-mobile-token'), 'utf8').trim();
  const headers = { authorization: `Bearer ${token}`, 'content-type': 'application/json' };
  await fetch(`${host.base}/hub/link`, { method: 'POST', headers, body: JSON.stringify({ hubUrl: hub.base, code: await localCode('host'), name }) });
  const cwd = join(host.home, `clone-of-${name}`);
  mkdirSync(cwd);
  Bun.spawnSync(['git', 'init', '-q', cwd]);
  Bun.spawnSync(['git', '-C', cwd, 'remote', 'add', 'origin', remote]);
  const session = await (await fetch(`${host.base}/sessions`, { method: 'POST', headers, body: JSON.stringify({ cwd, name: `on ${name}` }) })).json() as { id: string };
  const client = new Client({ name: 'memory-test', version: '1' });
  clients.push(client);
  await client.connect(new StreamableHTTPClientTransport(new URL(`/mcp?session_id=${session.id}`, host.base)));
  await until(async () => (await client.listTools()).tools.some(t => t.name === 'memory_save'));
  return async (tool, args) => ((await client.callTool({ name: tool, arguments: args as Record<string, unknown> })).content as { text: string }[])[0]!.text;
}

beforeAll(async () => {
  [hub, mac, w9] = await Promise.all([startTestBridge({ role: 'hub' }), startTestBridge(), startTestBridge()]);
  const phone = await (await fetch(`${hub.base}/hub/devices/enroll`, {
    method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ code: await localCode('device'), name: 'Pixel', kind: 'android' }),
  })).json() as { token: string };
  key = ((await (await fetch(`${hub.base}/devices/api-keys`, { method: 'POST', headers: { authorization: `Bearer ${phone.token}`, 'content-type': 'application/json' }, body: JSON.stringify({ name: 'panel' }) })).json()) as { token: string }).token;
  [macTool, w9Tool] = await Promise.all([link(mac, 'Mac', 'git@github.com:codiby/code.git'), link(w9, 'w9', 'https://github.com/Codiby/Code')]);
}, 90_000);

afterAll(async () => {
  await Promise.all(clients.map(c => c.close().catch(() => {})));
  for (const b of [mac, w9, hub]) b?.stop();
});

describe('shared memory', () => {
  let project: MemoryProject;
  let decision: Memory;

  test('what one host saves, the other knows: same repository, another folder and remote style', async () => {
    expect(await macTool('memory_save', { content: 'Deploys are manual, from Dokploy.', kind: 'decision', tags: ['deploy'] })).toContain('in codiby/code');
    expect(await macTool('memory_save', { content: 'Prefiere respuestas en español.', kind: 'preference', scope: 'general' })).toContain('in general');
    expect(await w9Tool('memory_search', { scope: 'project' })).toContain('Deploys are manual');
    expect(await w9Tool('memory_search', { scope: 'project' })).not.toContain('español');
    expect(await w9Tool('memory_search', { query: 'ESPANOL' })).toContain('Prefiere respuestas');
    expect(await w9Tool('memory_save', { content: 'deploys are manual, from dokploy' })).toContain('Already known');
    expect(await w9Tool('memory_projects', {})).toBe('- codiby/code: 1');
  });

  test('secrets and unknown projects are refused with a reason', async () => {
    expect(await macTool('memory_save', { content: 'password: hunter2secret' })).toContain('Not saved');
    expect(await macTool('memory_save', { content: 'x', project: 'nope' })).toContain('Known: codiby/code');
  });

  test('the API lists, filters and searches with who saved it', async () => {
    project = (await api<{ projects: MemoryProject[] }>('/memory-projects')).projects[0]!;
    expect(project).toMatchObject({ name: 'codiby/code', aliases: ['github.com/codiby/code'], memories: 1 });
    const { memories, total } = await api<{ memories: Memory[]; total: number }>('/memories?project=code&kind=decision&tag=deploy');
    expect(total).toBe(1);
    decision = memories[0]!;
    expect(decision).toMatchObject({ scope: 'project', projectName: 'codiby/code', source: { session: 'on Mac' } });
    expect((await api('/memories?scope=general')).total).toBe(1);
    expect((await api('/memories?projectKey=github.com/codiby/code&includeGeneral=true&limit=1')).total).toBe(2);
    expect((await api('/memories?projectKey=github.com/never/seen')).total).toBe(0);
    await api('/memories?project=nope', undefined, 404);
    await api('/memories?limit=-1', undefined, 400);
    await api('/memories', { content: '' }, 400);
    await api('/memories', { content: 'api key = sk1234567890' }, 422);
    expect((await fetch(`${hub.base}/memories`)).status).toBe(401);
  });

  test('editing, trash, restore and erase; hosts\' copies follow', async () => {
    const edited = await api<Memory>(`/memories/${decision.id}/update`, { content: 'Deploys go out by hand.', pinned: true });
    expect(edited).toMatchObject({ content: 'Deploys go out by hand.', pinned: true, kind: 'decision', projectName: 'codiby/code' });
    await api(`/memories/${decision.id}/erase`, {}, 409);
    expect(await w9Tool('memory_delete', { id: decision.id, what: 'deploys' })).toContain('by hand');
    await until(() => copyOf(w9).memories.length === 1);
    await api(`/memories/${decision.id}/update`, { pinned: false }, 409);
    expect((await api('/memories?deleted=only')).memories.map((m: Memory) => m.id)).toEqual([decision.id]);
    await api(`/memories/${decision.id}/restore`, {});
    // Any save refreshes that host's copy.
    await w9Tool('memory_save', { content: 'Second fact.' });
    const fresh = await until(() => { const copy = copyOf(w9); return copy.memories.some(m => m.content === 'Second fact.') ? copy : null; });
    expect(fresh.memories.map(m => m.content).sort())
      .toEqual(['Deploys go out by hand.', 'Prefiere respuestas en español.', 'Second fact.']);
    const spare = await api<{ memory: Memory }>('/memories', { content: 'Temporary.' }, 201);
    await api(`/memories/${spare.memory.id}/delete`, {});
    await api(`/memories/${spare.memory.id}/erase`, {});
    await api(`/memories/${spare.memory.id}`, undefined, 404);
  });

  test('projects are renamed, joined and removed', async () => {
    const other = await api<MemoryProject>('/memory-projects', { name: 'old', aliases: ['github.com/codiby/old'] }, 201);
    await api('/memory-projects', { name: 'OLD' }, 409);
    await api('/memories', { content: 'From the old repository.', project: 'old' }, 201);
    await api(`/memory-projects/${other.id}/delete`, {}, 409);
    expect(await api(`/memory-projects/${other.id}/merge`, { into: 'codiby/code' })).toMatchObject({ id: project.id, memories: 3, aliases: ['github.com/codiby/code', 'github.com/codiby/old'] });
    expect((await api('/memories?project=github.com/codiby/old&q=repository')).total).toBe(1);
    expect((await api(`/memory-projects/${project.id}/update`, { name: 'Codiby' })).name).toBe('Codiby');
    expect(await macTool('memory_save', { content: 'After the rename.' })).toContain('in Codiby');
  });

  test('a session is told about the memory, and still is while the hub is away', async () => {
    await macTool('memory_save', { content: 'Always pinned.', scope: 'general', pinned: true });
    await until(() => copyOf(mac).memories.some(m => m.pinned));
    await hub.kill();
    expect(await macTool('memory_search', { query: 'pinned' })).toContain('The hub is not answering');
    const prompt = Bun.spawnSync(['bun', '-e', `
      const { hubMemoryPrompt } = await import(${JSON.stringify(join(import.meta.dir, '../mcp/hub-memory.ts'))});
      console.log('<<' + hubMemoryPrompt(${JSON.stringify(join(mac.home, 'clone-of-Mac'))}) + '>>' + hubMemoryPrompt(null)); process.exit(0);`], {
      env: { ...process.env, HOME: mac.home, CODIBY_DATA_DIR: join(mac.home, 'data'), CODIBY_DATABASE_FILE: join(mac.home, 'prompt.sqlite') } as Record<string, string>,
    }).stdout.toString();
    const [project, general] = prompt.split('<<')[1]!.split('>>') as [string, string];
    expect(project).toContain('### General\n- [m');
    expect(project.indexOf('Always pinned.')).toBeLessThan(project.indexOf('Prefiere respuestas'));
    expect(project).toContain('### Project Codiby');
    expect(project).toContain('After the rename.');
    expect(general).toContain('Projects with memories of their own: Codiby.');
    expect(general).not.toContain('After the rename.');
  }, 30_000);
});
