import { DirectChannel } from '../src/p2p/channel';
import { ChannelDecoder, encodeForChannel, FRAGMENT_CHARS } from '../src/p2p/codec';

// Jest runs on Node; the app's tsconfig has no Node types.
declare const Buffer: { from(v: string, enc: string): { toString(enc: string): string } };
const b64 = (s: string) => Buffer.from(s, 'utf8').toString('base64');

function pair() {
  const sent: any[] = [];
  const decoder = new ChannelDecoder();
  const channel = new DirectChannel(text => {
    const whole = decoder.push(text);
    if (whole !== null) {
      sent.push(JSON.parse(whole));
    }
  });
  const host = (frame: object) => {
    for (const part of encodeForChannel(JSON.stringify(frame))) {
      channel.receive(part);
    }
  };
  return { channel, sent, host };
}

test('a request goes as http.request and its chunks come back as text', async () => {
  const { channel, sent, host } = pair();
  const pending = channel.request('POST', '/sessions/s1/messages?x=1', { 'Content-Type': 'application/json' }, '{"text":"hola"}');
  expect(sent[0]).toMatchObject({ t: 'http.request', method: 'POST', path: '/sessions/s1/messages', query: '?x=1', headers: { 'content-type': 'application/json' } });
  expect(Buffer.from(sent[0].body, 'base64').toString('utf8')).toBe('{"text":"hola"}');
  const id = sent[0].id;
  host({ t: 'http.response', id, status: 200, headers: {} });
  // Pieces each with their own padding, and a multi-byte character across them.
  host({ t: 'http.chunk', id, data: b64('{"ok":'), end: false });
  host({ t: 'http.chunk', id, data: b64('true,"m":"ñ"}'), end: false });
  host({ t: 'http.chunk', id, data: '', end: true });
  await expect(pending).resolves.toEqual({ status: 200, headers: {}, text: '{"ok":true,"m":"ñ"}' });
});

test('big frames travel in fragments both ways', async () => {
  const big = 'x'.repeat(FRAGMENT_CHARS * 2 + 10);
  expect(encodeForChannel(JSON.stringify({ t: 'ws.data', data: big }))).toHaveLength(3);
  const { channel, sent } = pair();
  const socket = channel.openSocket('/ws');
  await new Promise<void>(resolve => setTimeout(() => resolve(), 0));
  socket.send(big);
  expect(sent.find(f => f.t === 'ws.data').data).toBe(big);
});

test('the /ws socket opens, receives and closes like a WebSocket', () => {
  const { channel, sent, host } = pair();
  const socket = channel.openSocket('/ws');
  const got: string[] = [];
  let closed = 0;
  socket.onmessage = e => got.push(e.data);
  socket.onclose = () => closed++;
  const ch = sent[0].ch;
  host({ t: 'ws.data', ch, data: '{"type":"welcome"}', binary: false });
  expect(socket.readyState).toBe(1);
  expect(got).toEqual(['{"type":"welcome"}']);
  host({ t: 'ws.close', ch, code: 1000 });
  expect(closed).toBe(1);
});

test('when the channel closes, pending requests fail so callers fall back to the hub', async () => {
  const { channel } = pair();
  const pending = channel.request('GET', '/sessions', {});
  channel.close();
  await expect(pending).rejects.toThrow('direct channel closed');
  await expect(channel.request('GET', '/x', {})).rejects.toThrow();
});

test('flow control counts UTF-8 bytes, like the host', () => {
  const { utf8Bytes } = jest.requireActual('../src/p2p/channel') as typeof import('../src/p2p/channel');
  expect(utf8Bytes('hola')).toBe(4);
  expect(utf8Bytes('ñandú')).toBe(7);
  expect(utf8Bytes('✅')).toBe(3);
  expect(utf8Bytes('😀')).toBe(4);
  expect(utf8Bytes('ñ'.repeat(10))).toBe(20);
});

test('credit goes back for what the host sent, accents included', () => {
  const { channel, sent, host } = pair();
  channel.openSocket('/ws');
  const ch = sent[0].ch;
  const chunk = '{"t":"x","s":"' + 'ñ'.repeat(30_000) + '"}';
  for (let i = 0; i < 3; i++) {
    host({ t: 'ws.data', ch, data: chunk, binary: false });
  }
  const granted = sent.filter(f => f.t === 'credit').reduce((n, f) => n + f.bytes, 0);
  // 3 × ~60 KB of UTF-8: the host must get back at least the first half window.
  expect(granted).toBeGreaterThanOrEqual(128 * 1024);
});
