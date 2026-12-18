import { afterAll, describe, expect, test } from 'bun:test';
import type { FcmClient, FcmMessage } from '../agent/push/fcm';
import { generateKeyPair } from '../link/keys';
import { _setPushForTest, payloadFor, pushToHubDevices } from './push';
import { enrollDevice, enrollHost, pushTargets, setDevicePushToken } from './store';

const perms = { read: true, write: true, control: true, exec: false };
const sa = { projectId: 'codiby-test', clientEmail: 'x@codiby-test.iam.gserviceaccount.com', privateKey: 'k', privateKeyId: null };

afterAll(() => _setPushForTest(null, undefined));

describe('hub push', () => {
  const host = enrollHost({ name: 'mac', publicKey: generateKeyPair().publicKey, permissions: perms });
  const ev = (type: string, data: unknown) => ({ type, hostId: host.id, data, at: Date.now() });

  test('a permission request becomes an approval push naming the host', () => {
    const p = payloadFor(ev('approval.requested', { requestId: 'r1', sessionId: 's1', sessionName: 'api', toolName: 'Bash', title: 'bun test', summary: '' }));
    expect(p).toMatchObject({ type: 'approval', requestId: 'r1', sessionId: 's1', sessionName: 'api · mac', toolName: 'Bash' });
  });

  test('its answer clears it; an unknown answer pushes nothing', () => {
    expect(payloadFor(ev('approval.resolved', { requestId: 'r1', allow: true, via: 'desktop' }))).toMatchObject({ type: 'approval_resolved', requestId: 'r1', allow: true, sessionId: 's1' });
    expect(payloadFor(ev('approval.resolved', { requestId: 'nope', allow: true, via: 'desktop' }))).toBeNull();
  });

  test('a finished turn is a quiet note; the session list is not pushed', () => {
    expect(payloadFor(ev('turn.complete', { sessionId: 's1', sessionName: 'api', preview: 'Listo' }))).toMatchObject({ type: 'notify', priority: 'low', text: 'Listo' });
    expect(payloadFor(ev('turn.complete', { sessionId: 's1', preview: '' }))).toBeNull();
    expect(payloadFor(ev('sessions', []))).toBeNull();
  });

  test('pushes reach every device with a token, with host = hostId; rejected tokens are dropped', async () => {
    const a = enrollDevice({ name: 'Pixel', kind: 'android' });
    const b = enrollDevice({ name: 'Tablet', kind: 'android' });
    setDevicePushToken(a.device.id, 'tok-a', 'android');
    setDevicePushToken(b.device.id, 'tok-b', 'android');
    const sent: FcmMessage[] = [];
    const fake: FcmClient = {
      reset() {},
      async send(_sa, m) {
        sent.push(m);
        return m.token === 'tok-b'
          ? { ok: false, kind: 'token', status: 404, errorCode: 'UNREGISTERED', message: 'gone' }
          : { ok: true, messageId: '1' };
      },
    };
    _setPushForTest(fake, sa);
    const result = await pushToHubDevices({ type: 'notify', title: 't', text: 'hola', priority: 'normal', sessionId: 's', sessionName: 'n', quiet: false }, host.id);
    expect(result).toEqual({ sent: 1, failed: 1 });
    expect(sent.every((m) => m.data.host === host.id)).toBe(true);
    expect(pushTargets().map((t) => t.token)).toEqual(['tok-a']);
  });

  test('without a Firebase key nothing is sent', async () => {
    _setPushForTest(null, null);
    expect(await pushToHubDevices({ type: 'notify', title: 't', text: 'x', priority: 'low', sessionId: 's', sessionName: 'n', quiet: false }, host.id)).toEqual({ sent: 0, failed: 0 });
  });
});
