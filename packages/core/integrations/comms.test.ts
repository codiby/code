import { afterAll, beforeAll, expect, test } from 'bun:test';
import { localCommsTools, runCommsTool } from './comms';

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

test('WhatsApp tools appear once wacli is configured, Slack only with its token', () => {
  const names = localCommsTools().map(t => t.name);
  expect(names).toContain('whatsapp_send');
  expect(names.some(n => n.startsWith('slack_'))).toBe(!!process.env.CODIBY_SLACK_TOKEN);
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
