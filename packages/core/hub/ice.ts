/**
 * ICE servers for direct channels (docs/hub.md, "P2P"): Google's STUN, and
 * the hub's coturn when configured (`CODIBY_TURN_URLS`, comma-separated, and
 * `CODIBY_TURN_SECRET`, coturn's `static-auth-secret`). TURN credentials are
 * coturn's REST-API kind: valid one day, tied to the device.
 */

import { createHmac } from 'crypto';

export interface IceServer {
  urls: string | string[];
  username?: string;
  credential?: string;
}

const TTL_S = 24 * 3600;

export function iceServersFor(deviceId: string, now = Date.now()): IceServer[] {
  const servers: IceServer[] = [{ urls: 'stun:stun.l.google.com:19302' }];
  const urls = (process.env.CODIBY_TURN_URLS ?? '').split(',').map((u) => u.trim()).filter(Boolean);
  const secret = process.env.CODIBY_TURN_SECRET;
  if (urls.length && secret) {
    const username = `${Math.floor(now / 1000) + TTL_S}:${deviceId}`;
    const credential = createHmac('sha1', secret).update(username).digest('base64');
    servers.push({ urls, username, credential });
  }
  return servers;
}
