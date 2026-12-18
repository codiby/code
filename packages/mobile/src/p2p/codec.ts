/**
 * Link frames over a WebRTC data channel. Same codec as the bridge
 * (packages/core/link/dc-codec.ts): a frame text longer than FRAGMENT_CHARS
 * goes as `\u0001<id>|<index>|<count>|<piece>` messages.
 */

export const FRAGMENT_CHARS = 60_000;
const MARK = '\u0001';
let next = 0;

export function encodeForChannel(text: string): string[] {
  if (text.length <= FRAGMENT_CHARS) {
    return [text];
  }
  const id = (++next).toString(36);
  const count = Math.ceil(text.length / FRAGMENT_CHARS);
  const out: string[] = [];
  for (let i = 0; i < count; i++) {
    out.push(`${MARK}${id}|${i}|${count}|${text.slice(i * FRAGMENT_CHARS, (i + 1) * FRAGMENT_CHARS)}`);
  }
  return out;
}

export class ChannelDecoder {
  private partial = new Map<string, string[]>();

  push(message: string): string | null {
    if (!message.startsWith(MARK)) {
      return message;
    }
    const a = message.indexOf('|');
    const b = message.indexOf('|', a + 1);
    const c = message.indexOf('|', b + 1);
    if (a < 0 || b < 0 || c < 0) {
      return null;
    }
    const id = message.slice(1, a);
    const index = Number(message.slice(a + 1, b));
    const count = Number(message.slice(b + 1, c));
    const parts = this.partial.get(id) ?? new Array<string>(count);
    parts[index] = message.slice(c + 1);
    if (parts.filter(p => p !== undefined).length < count) {
      this.partial.set(id, parts);
      return null;
    }
    this.partial.delete(id);
    return parts.join('');
  }
}

export function sdpFingerprint(sdp: string): string | null {
  const m = sdp.match(/^a=fingerprint:(\S+ \S+)\s*$/m);
  return m ? m[1]!.trim() : null;
}

export function rtcMessage(hostId: string, sid: string, fingerprint: string): string {
  return `codiby-rtc:v1\n${hostId}\n${sid}\n${fingerprint}`;
}
