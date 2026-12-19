/**
 * The phone's end of a direct channel (packages/mobile/src/p2p/channel.ts)
 * against this end's flow control: what the host sends has to arrive.
 */

import { expect, test } from 'bun:test';
import { DirectChannel } from '../../mobile/src/p2p/channel';
import { ChannelDecoder, encodeForChannel } from './dc-codec';
import { CREDIT_WINDOW, CreditSender, wsDataFrames, type FrameOf } from './protocol';

/** Flow control of hosts up to 0.31.322: a message over the window waits for all of it. */
class OldSender<T> extends CreditSender<T> {
  private room = CREDIT_WINDOW;
  private waiting: { item: T; bytes: number }[] = [];
  constructor(private readonly out: (item: T) => void) { super(out); }
  override send(item: T, bytes: number): void { this.waiting.push({ item, bytes }); this.drain(); }
  override grant(bytes: number): void { this.room += bytes; this.drain(); }
  private drain(): void {
    while (this.waiting.length) {
      const next = this.waiting[0]!;
      if (next.bytes > this.room && this.room < CREDIT_WINDOW) return;
      this.waiting.shift();
      this.room -= next.bytes;
      this.out(next.item);
    }
  }
}

/** A phone and a host joined by a channel that delivers at once. */
function pair(Sender: typeof CreditSender = CreditSender) {
  const toHost = new ChannelDecoder();
  let sender: CreditSender<FrameOf<'ws.data'>> | null = null;
  let ch = '';
  const phone: DirectChannel = new DirectChannel((text) => {
    const whole = toHost.push(text);
    if (whole === null) return;
    const f = JSON.parse(whole) as { t: string; ch: string; bytes: number };
    if (f.t === 'ws.open') {
      ch = f.ch;
      sender = new Sender<FrameOf<'ws.data'>>((frame) => { for (const part of encodeForChannel(JSON.stringify(frame))) phone.receive(part); });
    } else if (f.t === 'credit') sender!.grant(f.bytes);
  });
  const socket = phone.openSocket('/ws');
  const got: string[] = [];
  socket.onmessage = (e) => got.push(e.data);
  return { got, send: (text: string) => { for (const { frame, bytes } of wsDataFrames(ch, text)) sender!.send(frame, bytes); } };
}

test('a message in several pieces arrives, and so does what follows it', () => {
  const { got, send } = pair();
  const big = JSON.stringify({ type: 'sessions', list: 'sesión ✅ '.repeat(250_000) });
  expect(Buffer.byteLength(big)).toBeGreaterThan(CREDIT_WINDOW * 2);
  send(big);
  send('{"type":"message"}');
  expect(got.length).toBe(2);
  expect(got[0] === big).toBe(true);
  expect(got[1]).toBe('{"type":"message"}');
});

test('many small messages never run out of credit', () => {
  const { got, send } = pair();
  const text = JSON.stringify({ type: 'partial_text', text: 'añadió 😀 '.repeat(2_000) });
  for (let i = 0; i < 400; i++) send(text);
  expect(got.length).toBe(400);
});

test.each([['a current host', CreditSender], ['a host not updated yet', OldSender]])('what %s sends on connect arrives, and so does what follows', (_name, Sender) => {
  const { got, send } = pair(Sender as typeof CreditSender);
  // The greeting is tiny, and the two messages after it are over the window.
  const sent = ['{"type":"welcome"}', 'p'.repeat(280_000), 's'.repeat(970_000), '{"type":"message"}'];
  for (const text of sent) send(text);
  expect(got.map(m => m.length)).toEqual(sent.map(m => m.length));
});
