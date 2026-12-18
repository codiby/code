/**
 * The phone's end of a direct channel (packages/mobile/src/p2p/channel.ts)
 * against this end's flow control: what the host sends has to arrive.
 */

import { expect, test } from 'bun:test';
import { DirectChannel } from '../../mobile/src/p2p/channel';
import { ChannelDecoder, encodeForChannel } from './dc-codec';
import { CREDIT_WINDOW, CreditSender, wsDataFrames, type FrameOf } from './protocol';

/** A phone and a host joined by a channel that delivers at once. */
function pair() {
  const toHost = new ChannelDecoder();
  let sender: CreditSender<FrameOf<'ws.data'>> | null = null;
  let ch = '';
  const phone: DirectChannel = new DirectChannel((text) => {
    const whole = toHost.push(text);
    if (whole === null) return;
    const f = JSON.parse(whole) as { t: string; ch: string; bytes: number };
    if (f.t === 'ws.open') {
      ch = f.ch;
      sender = new CreditSender((frame) => { for (const part of encodeForChannel(JSON.stringify(frame))) phone.receive(part); });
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
