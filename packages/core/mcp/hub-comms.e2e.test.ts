/**
 * WhatsApp files between a computer and the hub, end to end: a hub, its agent
 * bridge with a fake wacli, and a linked computer that sends and gets a file
 * larger than one request of the hub link.
 */

import { afterAll, beforeAll, expect, test } from 'bun:test';
import { mkdirSync, readFileSync, writeFileSync } from 'fs';
import { join } from 'path';
import { startTestBridge, type TestBridge } from '../api/test-bridge';

const file = Buffer.alloc(1_300_000, 0).map((_, i) => i % 251);
let sent: Record<string, string> | null = null;
let wacli: ReturnType<typeof Bun.serve>;
let hub: TestBridge;
let agent: TestBridge;
let mac: TestBridge;

const json = (token?: string) => ({ 'content-type': 'application/json', ...(token ? { authorization: `Bearer ${token}` } : {}) });
const post = async (url: string, body: unknown, token?: string) =>
  (await fetch(url, { method: 'POST', headers: json(token), body: JSON.stringify(body) })).json() as Promise<any>;

beforeAll(async () => {
  wacli = Bun.serve({
    port: 0,
    async fetch(req) {
      if (new URL(req.url).pathname === '/media') return new Response(file, { headers: { 'content-type': 'video/mp4' } });
      sent = await req.json() as Record<string, string>;
      return Response.json({ result: { data: { id: 'M1' } } });
    },
  });
  [hub, agent, mac] = await Promise.all([
    startTestBridge({ role: 'hub' }),
    startTestBridge({ env: { CODIBY_HUB_AGENT: '1', CODIBY_WACLI_URL: `http://127.0.0.1:${wacli.port}`, CODIBY_WACLI_TOKEN: 'secret' } }),
    startTestBridge(),
  ]);
  const boot = await post(`${hub.base}/hub/bootstrap`, {});
  const { token } = await post(`${hub.base}/hub/devices/enroll`, { code: boot.code, name: 'Pixel', kind: 'android' });
  for (const [host, name] of [[agent, 'agent'], [mac, 'mac']] as const) {
    const { code } = await post(`${hub.base}/hub/codes`, { kind: 'host' }, token);
    const own = readFileSync(join(host.home, 'data', 'ui-mobile-token'), 'utf8').trim();
    await post(`${host.base}/hub/link`, { hubUrl: hub.base, code, name }, own);
  }
  const device = join(mac.home, 'data', 'hub-desktop.json');
  for (let i = 0; i < 100; i++) {
    const { hosts } = await (await fetch(`${hub.base}/hosts`, { headers: json(token) })).json() as any;
    if (hosts.length === 2 && hosts.every((h: any) => h.status === 'online') && await Bun.file(device).exists()) return;
    await Bun.sleep(100);
  }
  throw new Error('the hosts never came online');
}, 60_000);

afterAll(() => { mac?.stop(); agent?.stop(); hub?.stop(); wacli?.stop(true); });

/** Calls the tool as the computer's bridge does, with that computer's data. */
async function call(name: string, args: Record<string, unknown>): Promise<string> {
  const script = `
    const { callCommsTool } = await import(${JSON.stringify(join(import.meta.dir, 'hub-comms.ts'))});
    const result = await callCommsTool(${JSON.stringify(name)}, ${JSON.stringify(args)});
    console.log('RESULT ' + result.content[0].text);
    process.exit(0);`;
  const env: Record<string, string> = {
    ...process.env as Record<string, string>, HOME: mac.home,
    CODIBY_DATA_DIR: join(mac.home, 'data'), CODIBY_DATABASE_FILE: join(mac.home, 'data', 'database.sqlite'),
  };
  delete env.NODE_ENV;
  const proc = Bun.spawn(['bun', '-e', script], { env, stdout: 'pipe', stderr: 'pipe' });
  const [out, err] = await Promise.all([new Response(proc.stdout).text(), new Response(proc.stderr).text()]);
  const result = /RESULT ([\s\S]*)/.exec(out)?.[1];
  if (!result) throw new Error(err || out);
  return result.trim();
}

test('a file larger than one hub request arrives whole', async () => {
  const dir = join(mac.home, 'files');
  mkdirSync(dir);
  writeFileSync(join(dir, 'clip.mp4'), file);
  expect(await call('whatsapp_send_media', { jid: '521', name: 'Ana', path: join(dir, 'clip.mp4'), caption: 'Mira' })).toBe('Sent clip.mp4 (video, 1270 KB) to Ana.');
  expect(sent).toMatchObject({ jid: '521', kind: 'video', mimetype: 'video/mp4', fileName: 'clip.mp4', caption: 'Mira' });
  expect(Buffer.from(sent!.dataBase64!, 'base64').equals(file)).toBe(true);
}, 30_000);

test('a received file is saved on the computer that asked', async () => {
  const text = await call('whatsapp_download_media', { jid: '521', id: '3EB0' });
  const path = join(mac.home, 'data', 'whatsapp-media', '3EB0.mp4');
  expect(text).toContain(`Saved to ${path} (video/mp4, 1270 KB)`);
  expect(readFileSync(path).equals(file)).toBe(true);
}, 30_000);
