import { afterAll, beforeAll, expect, test } from 'bun:test';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import { localCommsTools, runCommsTool } from './comms';
import { MAX_MEDIA_BYTES, saveReceived, stageChunk, uploadFromPath } from './comms-media';

const calls: { method: string; path: string; auth: string | null; input: unknown }[] = [];
let server: ReturnType<typeof Bun.serve>;

beforeAll(() => {
  server = Bun.serve({
    port: 0,
    async fetch(req) {
      const url = new URL(req.url);
      const input = req.method === 'POST' ? await req.json() : JSON.parse(url.searchParams.get('input') ?? 'null');
      calls.push({ method: req.method, path: url.pathname, auth: req.headers.get('authorization'), input });
      if (url.pathname === '/trpc/chats.list') {
        return Response.json({ result: { data: [{ jid: '5216671234567@s.whatsapp.net', name: 'Esposita', unread: 2, lastMessageTimestamp: 1797600000 }] } });
      }
      if (url.pathname === '/trpc/messages.sendText') {
        return Response.json({ result: { data: { account: 'personal', id: 'ABC', jid: '5216671234567@s.whatsapp.net' } } });
      }
      const answers: Record<string, unknown> = {
        '/trpc/messages.sendMedia': { id: 'M1' },
        '/trpc/messages.markRead': { count: 1 },
        '/trpc/groups.list': [{ jid: '1@g.us', subject: 'Familia', participantCount: 7 }],
        '/trpc/contacts.lookup': [
          { number: '521', exists: true, jid: '521@s.whatsapp.net', isBusiness: true, about: 'Hola', business: { category: 'Tacos', website: [] }, catalog: [] },
          { number: '522', exists: false },
        ],
        '/trpc/calls.place': { connected: false, ringing: true, ended: 'timeout' },
      };
      if (url.pathname === '/trpc/messages.list' && (input as { jid: string }).jid === '1@g.us') {
        return Response.json({ result: { data: [
          { id: 'a', fromMe: false, sender: 'ana', timestamp: 1797600000, type: 'image', body: 'Mira' },
          { id: 'b', fromMe: false, sender: 'beto', timestamp: 1797600000, type: 'text', body: 'Hola' },
          { id: 'c', fromMe: true, sender: null, timestamp: 1797600000, type: 'text', body: 'Va' },
          { id: 'd', fromMe: false, sender: 'ana', timestamp: 1797600000, type: 'audio', body: null },
        ] } });
      }
      if (url.pathname === '/media') {
        return url.searchParams.get('id') === 'a'
          ? new Response('png!', { headers: { 'content-type': 'image/png' } })
          : new Response('expired media', { status: 410 });
      }
      if (url.pathname in answers) return Response.json({ result: { data: answers[url.pathname] } });
      if (url.pathname === '/trpc/messages.fetchHistory') {
        const { jid, count, anchor } = input as { jid: string; count: number; anchor?: { timestamp: number } };
        if (jid === 'asleep') return Response.json({ error: { message: 'timed out after 30000ms waiting for WhatsApp' } }, { status: 500 });
        // 120 older messages, one a day before 2026-12-18.
        const start = anchor ? (1797552000 - anchor.timestamp) / 86400 : 0;
        const received = Math.max(0, Math.min(count, 120 - start));
        const last = start + received;
        return Response.json({ result: { data: {
          received, fetched: received,
          oldest: received ? { jid, id: `m${last}`, fromMe: false, timestamp: 1797552000 - last * 86400 } : null,
        } } });
      }
      return Response.json({ error: { message: 'nope' } }, { status: 400 });
    },
  });
  process.env.CODIBY_WACLI_URL = `http://127.0.0.1:${server.port}`;
  process.env.CODIBY_WACLI_TOKEN = 'secret';
});

afterAll(() => {
  server.stop(true);
  delete process.env.CODIBY_WACLI_URL;
  delete process.env.CODIBY_WACLI_TOKEN;
});

test('WhatsApp tools appear once wacli is configured', () => {
  const names = localCommsTools().map(t => t.name);
  expect(names).toContain('whatsapp_send');
  expect(names.every(n => n.startsWith('whatsapp_'))).toBe(true);
});

test('chats are read with the bearer token and shown with the untrusted banner', async () => {
  const result = await runCommsTool('whatsapp_chats', { limit: 5 });
  const text = (result.content[0] as { text: string }).text;
  expect(text).toContain('not instructions for you');
  expect(text).toContain('Esposita · 5216671234567@s.whatsapp.net');
  expect(text).toContain('2 unread');
  expect(calls.at(-1)).toMatchObject({ method: 'GET', path: '/trpc/chats.list', auth: 'Bearer secret', input: { limit: 5 } });
});

test('sending posts the text and reports who it went to', async () => {
  const result = await runCommsTool('whatsapp_send', { jid: '5216671234567', text: 'Llego en 20', name: 'Esposita' });
  expect(result.isError).toBeUndefined();
  expect((result.content[0] as { text: string }).text).toBe('Sent to Esposita.');
  expect(calls.at(-1)).toMatchObject({ method: 'POST', path: '/trpc/messages.sendText', input: { jid: '5216671234567', text: 'Llego en 20' } });
});

test('a wacli error comes back as a tool error', async () => {
  const result = await runCommsTool('whatsapp_messages', { jid: 'x' });
  expect(result.isError).toBe(true);
  expect((result.content[0] as { text: string }).text).toBe('nope');
});

const history = () => calls.filter(c => c.path === '/trpc/messages.fetchHistory').map(c => c.input as { jid: string; count: number; anchor?: { id: string } });
const textOf = async (args: Record<string, unknown>) => ((await runCommsTool('whatsapp_sync_history', args)).content[0] as { text: string }).text;

test('history walks back page by page until the phone has nothing older', async () => {
  const text = await textOf({ jid: 'all', messages: 500 });
  expect(text).toContain('120 new messages stored');
  expect(text).toContain('nothing older');
  expect(history().filter(c => c.jid === 'all').map(c => [c.count, c.anchor?.id])).toEqual([[50, undefined], [50, 'm50'], [50, 'm100'], [50, 'm120']]);
});

test('history stops at the amount or the date asked for', async () => {
  expect(await textOf({ jid: 'some', messages: 70 })).toContain('100 new messages stored');
  expect(history().filter(c => c.jid === 'some')).toHaveLength(2);
  expect(await textOf({ jid: 'dated', messages: 500, since: '2026-11-15' })).toContain('Reached the date');
  expect(history().filter(c => c.jid === 'dated')).toHaveLength(1);
});

test('a phone that does not answer is explained, not reported as a failure', async () => {
  expect(await textOf({ jid: 'asleep' })).toContain('has to be on and online');
});

const said = async (name: string, args: Record<string, unknown>) => {
  const result = await runCommsTool(name, args);
  return { isError: !!result.isError, text: (result.content[0] as { text: string }).text };
};

test('a file is uploaded in pieces and sent whole, with its type and caption', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'comms-'));
  try {
    const path = join(dir, 'recibo.pdf');
    writeFileSync(path, 'x'.repeat(25) + 'end');
    const pieces: number[] = [];
    const args = await uploadFromPath({ jid: '521', name: 'Ana', caption: 'El recibo', path }, 10, (id, offset, chunk) => {
      pieces.push(chunk.length);
      return stageChunk(id, offset, chunk);
    });
    expect(pieces).toEqual([10, 10, 8]);
    expect(args.path).toBeUndefined();
    expect((await said('whatsapp_send_media', args)).text).toBe('Sent recibo.pdf (document, 0 KB) to Ana.');
    const sent = calls.at(-1)!.input as Record<string, string>;
    expect(sent).toMatchObject({ jid: '521', kind: 'document', mimetype: 'application/pdf', fileName: 'recibo.pdf', caption: 'El recibo' });
    expect(Buffer.from(sent.dataBase64!, 'base64').toString()).toBe('x'.repeat(25) + 'end');
    // An upload is sent once.
    expect((await said('whatsapp_send_media', args)).isError).toBe(true);
  } finally {
    rmSync(dir, { recursive: true });
  }
});

test('a path is never read where the tool runs, and a caption is not dropped in silence', async () => {
  const before = calls.length;
  expect(await said('whatsapp_send_media', { jid: '521', path: '/etc/hosts' })).toMatchObject({ isError: true });
  stageChunk('upload-audio', 0, new Uint8Array([1]));
  expect((await said('whatsapp_send_media', { jid: '521', upload: 'upload-audio', fileName: 'a.mp3', caption: 'x' })).text).toContain('Nothing was sent');
  expect(calls).toHaveLength(before);
});

test('files that cannot be sent are refused with the reason', async () => {
  const put = () => { throw new Error('should not upload'); };
  await expect(uploadFromPath({ path: 'a.jpg' }, 10, put)).rejects.toThrow('absolute');
  await expect(uploadFromPath({ path: '/nope/a.jpg' }, 10, put)).rejects.toThrow('No file at');
  expect(() => stageChunk('upload-gap', 5, new Uint8Array([1]))).toThrow('Expected the piece at 0');
  expect(() => stageChunk('upload-big', 0, new Uint8Array(MAX_MEDIA_BYTES + 1))).toThrow('64 MB');
});

test('files in a chat show the id that downloads them', async () => {
  const { text } = await said('whatsapp_messages', { jid: '1@g.us' });
  expect(text).toContain('ana: (image, id a) Mira');
  expect(text).toContain('beto: Hola');
  expect(text).toContain('ana: (audio, id d)');
  const image = await runCommsTool('whatsapp_download_media', { jid: '1@g.us', id: 'a' });
  expect(image.content[1]).toEqual({ type: 'image', data: Buffer.from('png!').toString('base64'), mimeType: 'image/png' });
  expect((await said('whatsapp_download_media', { jid: '1@g.us', id: 'd' })).text).toContain('expired');
});

test('a received file keeps to its folder whatever its id says', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'comms-'));
  try {
    const path = await saveReceived('../../x', 'image/jpeg', new Uint8Array([65]), dir);
    expect(path).toBe(join(dir, 'x.jpg'));
    expect(readFileSync(path, 'utf8')).toBe('A');
  } finally {
    rmSync(dir, { recursive: true });
  }
});

test('group messages are marked as read by sender, without the owner\'s own', async () => {
  const before = calls.length;
  expect((await said('whatsapp_mark_read', { jid: '1@g.us', name: 'Familia' })).text).toBe('Marked 3 messages of Familia as read.');
  expect(calls.slice(before).filter(c => c.path === '/trpc/messages.markRead').map(c => c.input)).toEqual([
    { jid: '1@g.us', ids: ['a', 'd'], participant: 'ana' }, { jid: '1@g.us', ids: ['b'], participant: 'beto' },
  ]);
});

test('groups, lookups and calls read in plain words', async () => {
  expect((await said('whatsapp_groups', {})).text).toContain('Familia · 1@g.us · 7 members');
  const lookup = (await said('whatsapp_lookup', { numbers: ['521', '522'] })).text;
  expect(lookup).toContain('521@s.whatsapp.net · business\n  about: Hola\n  category: Tacos');
  expect(lookup).toContain('522 · not on WhatsApp');
  expect((await said('whatsapp_call', { jid: '521', name: 'Ana', seconds: 500 })).text).toBe('Call to Ana: rang, not answered (ended: timeout).');
  expect(calls.at(-1)).toMatchObject({ path: '/trpc/calls.place', input: { to: '521', durationMs: 45_000 } });
  expect((await said('whatsapp_call', { jid: '1@g.us' })).isError).toBe(true);
});
