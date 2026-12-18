import { ed25519 } from '@noble/curves/ed25519.js';

// Jest runs on Node; the app's tsconfig has no Node types.
declare const Buffer: { from(v: unknown, enc?: string): Uint8Array & { toString(enc: string): string } };
declare const TextEncoder: { new (): { encode(s: string): Uint8Array } };

import {
  base64url,
  enrollDevice,
  generateDeviceKey,
  loadHubConfig,
  normalizeCode,
  normalizeHubUrl,
  parseEnrollmentLink,
  setupCommand,
} from '../src/config/hub';

const fromBase64url = (value: string) => Uint8Array.from(Buffer.from(value, 'base64url'));

describe('enlace del QR', () => {
  test('lee el enlace que imprime el hub', () => {
    expect(parseEnrollmentLink('codiby://hub?url=https%3A%2F%2Fhub.example.com&code=ABCD-EFGH')).toEqual({
      url: 'https://hub.example.com',
      code: 'ABCD-EFGH',
    });
  });

  test('rechaza lo que no es un código del hub', () => {
    expect(parseEnrollmentLink('https://example.com')).toBeNull();
    expect(parseEnrollmentLink('codiby://hub?url=https%3A%2F%2Fh.com&code=ABC')).toBeNull();
    expect(parseEnrollmentLink('WIFI:S:casa;;')).toBeNull();
  });

  test('normaliza el código y la dirección tecleados', () => {
    expect(normalizeCode('abcd efgh')).toBe('ABCD-EFGH');
    expect(normalizeCode('abc')).toBeNull();
    expect(normalizeHubUrl('hub.example.com/')).toBe('https://hub.example.com');
    expect(normalizeHubUrl('http://10.0.2.2:3111')).toBe('http://10.0.2.2:3111');
  });

  test('el comando para enlazar un host', () => {
    expect(setupCommand('https://hub.example.com', 'ABCD-EFGH')).toBe(
      'codiby --setup --role host --hub https://hub.example.com --code ABCD-EFGH',
    );
  });
});

describe('llave del dispositivo', () => {
  test('base64url sin relleno, como el bridge', () => {
    for (const len of [0, 1, 2, 3, 31, 32, 64]) {
      const bytes = Uint8Array.from({ length: len }, (_, i) => (i * 37 + 11) & 255);
      expect(base64url(bytes)).toBe(Buffer.from(bytes).toString('base64url'));
    }
  });

  test('se genera aquí y firma lo que la llave pública verifica', () => {
    const key = generateDeviceKey();
    expect(fromBase64url(key.publicKey)).toHaveLength(32);
    const message = new TextEncoder().encode('host|cmd|cwd');
    const signature = ed25519.sign(message, fromBase64url(key.secretKey));
    expect(ed25519.verify(signature, message, fromBase64url(key.publicKey))).toBe(true);
  });
});

describe('enrolamiento', () => {
  const realFetch = globalThis.fetch;
  afterEach(() => {
    globalThis.fetch = realFetch;
  });

  test('manda solo la llave pública y guarda el token en el Keychain', async () => {
    const fetchMock = jest.fn(async () => ({
      ok: true,
      status: 200,
      json: async () => ({ deviceId: 'd1', token: 'tok' }),
    }));
    (globalThis as unknown as { fetch: unknown }).fetch = fetchMock;
    const config = await enrollDevice({ url: 'https://hub.example.com', code: 'ABCD-EFGH', name: 'Pixel' });
    const [url, init] = fetchMock.mock.calls[0] as unknown as [string, { body: string }];
    expect(url).toBe('https://hub.example.com/hub/devices/enroll');
    const sent = JSON.parse(init.body);
    expect(sent).toMatchObject({ code: 'ABCD-EFGH', name: 'Pixel', kind: 'android' });
    expect(sent.publicKey).toBeDefined();
    expect(JSON.stringify(sent)).not.toContain(config.secretKey);
    expect(await loadHubConfig()).toEqual(config);
  });

  test('un código usado se explica', async () => {
    (globalThis as unknown as { fetch: unknown }).fetch = jest.fn(async () => ({ ok: false, status: 403, json: async () => ({}) }));
    await expect(enrollDevice({ url: 'https://hub.example.com', code: 'ABCD-EFGH', name: 'Pixel' })).rejects.toThrow(
      'invalid, used or expired',
    );
  });
});

describe('exec firmado', () => {
  const { execMessage, signExec, fromBase64url: decode } = jest.requireActual('../src/config/hub') as typeof import('../src/config/hub');
  const approval = { id: 'a1', hostId: 'h1', hostName: 'Mac', cmd: 'echo «hola» && ls\nwc', cwd: '/srv', status: 'pending' as const, createdAt: 1, expiresAt: 1_800_000_000_000, nonce: 'n-1' };

  test('el mensaje es el mismo texto que firma y verifica el bridge', () => {
    expect(execMessage(approval)).toBe('codiby-exec:v1\nh1\n/srv\n1800000000000\nn-1\necho «hola» && ls\nwc');
  });

  test('la firma con la llave del teléfono se verifica con su llave pública', () => {
    const key = generateDeviceKey();
    const sig = signExec(key.secretKey, approval);
    const msg = Uint8Array.from(Buffer.from(execMessage(approval), 'utf8'));
    expect(ed25519.verify(decode(sig), msg, decode(key.publicKey))).toBe(true);
    expect(ed25519.verify(decode(sig), Uint8Array.from(Buffer.from(execMessage({ ...approval, cmd: 'rm -rf /' }), 'utf8')), decode(key.publicKey))).toBe(false);
  });

  test('fromBase64url deshace base64url', () => {
    const bytes = Uint8Array.from({ length: 33 }, (_, i) => (i * 13) & 255);
    expect(Array.from(decode(base64url(bytes)))).toEqual(Array.from(bytes));
  });
});
