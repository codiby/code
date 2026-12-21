/**
 * End-to-end tests for hub-backed remote shell/exec, `cp` (`scp`), and `sync`
 * (`rsync`) across a real hub + linked host bridge.
 */

import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, unlinkSync, writeFileSync } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import { startTestBridge, type TestBridge } from '../api/test-bridge';
import { generateKeyPair } from '../link/keys';
import {
  parseEndpoint,
  remoteCopy,
  remoteSync,
  resolveHost,
  runRemoteExec,
  type HubAccess,
} from './remote-cli';
import { matchExclude, sha256File } from './remote-xfer';

let hub: TestBridge;
let host: TestBridge;
let hostId = '';
let access: HubAccess;
let p2pAccess: HubAccess;
let workDir: string;

const localCode = async (kind: string) =>
  ((await (await fetch(`${hub.base}/hub/local/codes`, {
    method: 'POST',
    body: JSON.stringify({ kind }),
    headers: { 'content-type': 'application/json' },
  })).json()) as { code: string }).code;

async function hostPost(path: string, body: unknown) {
  const token = readFileSync(join(host.home, 'data', 'ui-mobile-token'), 'utf8').trim();
  return fetch(`${host.base}${path}`, {
    method: 'POST',
    headers: { authorization: `Bearer ${token}`, 'content-type': 'application/json' },
    body: JSON.stringify(body),
  });
}

beforeAll(async () => {
  workDir = mkdtempSync(join(tmpdir(), 'codiby-remote-cli-'));
  [hub, host] = await Promise.all([startTestBridge({ role: 'hub' }), startTestBridge()]);
  const devCode = await localCode('device');
  const dev = (await (await fetch(`${hub.base}/hub/devices/enroll`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ code: devCode, name: 'TestCLI', kind: 'native' }),
  })).json()) as { token: string };
  access = { hubUrl: hub.base, token: dev.token };

  // A second desktop CLI device with an Ed25519 keypair, enrolled before the host
  // links so the host trusts it for direct P2P WebRTC channels.
  const cliKey = generateKeyPair();
  const p2pDev = (await (await fetch(`${hub.base}/hub/devices/enroll`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ code: await localCode('device'), name: 'TestP2PCLI', kind: 'native', publicKey: cliKey.publicKey }),
  })).json()) as { token: string; deviceId: string };
  p2pAccess = {
    hubUrl: hub.base,
    token: p2pDev.token,
    deviceId: p2pDev.deviceId,
    publicKey: cliKey.publicKey,
    privateKeyPem: cliKey.privateKeyPem,
  };

  const linkRes = await hostPost('/hub/link', { hubUrl: hub.base, code: await localCode('host'), name: 'Ryzen9' });
  hostId = ((await linkRes.json()) as { hostId: string }).hostId;

  // Wait until the host shows up online on the hub.
  const until = Date.now() + 15_000;
  for (;;) {
    const h = await resolveHost(access, 'ryzen').catch(() => null);
    if (h?.status === 'online') break;
    if (Date.now() > until) throw new Error('timed out waiting for host online');
    await Bun.sleep(100);
  }
}, 45_000);

afterAll(() => {
  host?.stop();
  hub?.stop();
  rmSync(workDir, { recursive: true, force: true });
});

describe('endpoint parsing & exclude matching', () => {
  test('parses local, remote, and Windows drive paths', () => {
    expect(parseEndpoint('ryzen:~/src/app')).toEqual({ kind: 'remote', host: 'ryzen', path: '~/src/app' });
    expect(parseEndpoint('ryzen:')).toEqual({ kind: 'remote', host: 'ryzen', path: '~' });
    expect(parseEndpoint('./foo/bar')).toEqual({ kind: 'local', path: './foo/bar' });
    expect(parseEndpoint('/tmp/a:b')).toEqual({ kind: 'local', path: '/tmp/a:b' });
    expect(parseEndpoint('C:\\Users\\me\\file.txt')).toEqual({ kind: 'local', path: 'C:\\Users\\me\\file.txt' });
  });

  test('matches rsync-style exclude patterns', () => {
    expect(matchExclude('node_modules/pkg/index.js', ['node_modules'])).toBe(true);
    expect(matchExclude('src/debug.log', ['*.log'])).toBe(true);
    expect(matchExclude('src/app.ts', ['node_modules', '*.log'])).toBe(false);
    expect(matchExclude('a/b/c.txt', ['a/*/c.txt'])).toBe(true);
  });
});

describe('remote shell & exec over hub', () => {
  test('resolves host by unique case-insensitive prefix', async () => {
    const h = await resolveHost(access, 'ryzen');
    expect(h.id).toBe(hostId);
    expect(h.name).toBe('Ryzen9');
  });

  test('runs a piped command with separate stdout, stderr, stdin, and exit code', async () => {
    const res = await runRemoteExec(access, hostId, 'cat; echo err-line >&2; exit 7', {
      cwd: workDir,
      stdin: 'hello-from-stdin\n',
    });
    expect(res.stdout).toBe('hello-from-stdin\n');
    expect(res.stderr).toBe('err-line\n');
    expect(res.exitCode).toBe(7);
  });

  test('respects host control permission', async () => {
    expect((await hostPost('/hub/permissions/update', { control: false })).status).toBe(200);
    try {
      await expect(runRemoteExec(access, hostId, 'echo nope')).rejects.toThrow(/control|refused/i);
    } finally {
      expect((await hostPost('/hub/permissions/update', { control: true })).status).toBe(200);
    }
  });
});

describe('remote cp (scp) & sync (rsync) over hub', () => {
  test('pushes and pulls a large binary file (> CREDIT_WINDOW) byte-for-byte', async () => {
    const srcFile = join(workDir, 'big-src.bin');
    const remoteFile = join(workDir, 'big-remote.bin');
    const pulledFile = join(workDir, 'big-pulled.bin');
    const payload = Buffer.alloc(380_000);
    for (let i = 0; i < payload.length; i++) payload[i] = (i * 31) & 0xff;
    writeFileSync(srcFile, payload);

    const push = await remoteCopy(access, srcFile, `ryzen:${remoteFile}`);
    expect(push.files).toBe(1);
    expect(push.bytes).toBe(payload.length);
    expect(sha256File(remoteFile)).toBe(sha256File(srcFile));

    const pull = await remoteCopy(access, `ryzen:${remoteFile}`, pulledFile);
    expect(pull.files).toBe(1);
    expect(pull.bytes).toBe(payload.length);
    expect(sha256File(pulledFile)).toBe(sha256File(srcFile));
  });

  test('supports recursive directory copy (-r)', async () => {
    const srcDir = join(workDir, 'cp-src');
    const dstDir = join(workDir, 'cp-dst');
    mkdirSync(join(srcDir, 'nested'), { recursive: true });
    writeFileSync(join(srcDir, 'a.txt'), 'alpha');
    writeFileSync(join(srcDir, 'nested', 'b.txt'), 'beta');

    const stats = await remoteCopy(access, srcDir, `ryzen:${dstDir}`, { recursive: true });
    expect(stats.files).toBe(2);
    expect(readFileSync(join(dstDir, 'a.txt'), 'utf8')).toBe('alpha');
    expect(readFileSync(join(dstDir, 'nested', 'b.txt'), 'utf8')).toBe('beta');
  });

  test('syncs incrementally with SHA-256 skip, excludes, dry-run, and --delete', async () => {
    const srcDir = join(workDir, 'sync-src');
    const dstDir = join(workDir, 'sync-dst');
    mkdirSync(join(srcDir, 'sub'), { recursive: true });
    mkdirSync(join(srcDir, 'node_modules', 'pkg'), { recursive: true });
    writeFileSync(join(srcDir, 'keep.txt'), 'v1');
    writeFileSync(join(srcDir, 'sub', 'item.txt'), 'one');
    writeFileSync(join(srcDir, 'debug.log'), 'ignored');
    writeFileSync(join(srcDir, 'node_modules', 'pkg', 'x.js'), 'ignored');

    // 1. Initial sync excludes node_modules and *.log.
    const first = await remoteSync(access, srcDir, `ryzen:${dstDir}`, {
      excludes: ['node_modules', '*.log'],
    });
    expect(first).toMatchObject({ created: 2, updated: 0, deleted: 0, unchanged: 0 });
    expect(existsSync(join(dstDir, 'keep.txt'))).toBe(true);
    expect(existsSync(join(dstDir, 'sub', 'item.txt'))).toBe(true);
    expect(existsSync(join(dstDir, 'debug.log'))).toBe(false);
    expect(existsSync(join(dstDir, 'node_modules'))).toBe(false);

    // 2. Second sync with no changes transfers 0 bytes.
    const second = await remoteSync(access, srcDir, `ryzen:${dstDir}`, {
      excludes: ['node_modules', '*.log'],
    });
    expect(second).toEqual({ created: 0, updated: 0, deleted: 0, unchanged: 2, bytes: 0, via: 'hub' });

    // 3. Modify one file, add one file, delete one file.
    writeFileSync(join(srcDir, 'keep.txt'), 'v2-changed');
    writeFileSync(join(srcDir, 'added.txt'), 'brand-new');
    unlinkSync(join(srcDir, 'sub', 'item.txt'));

    // Dry-run previews changes without mutating dstDir.
    const dry = await remoteSync(access, srcDir, `ryzen:${dstDir}`, {
      excludes: ['node_modules', '*.log'],
      deleteExtra: true,
      dryRun: true,
    });
    expect(dry).toMatchObject({ created: 1, updated: 1, deleted: 1, unchanged: 0 });
    expect(readFileSync(join(dstDir, 'keep.txt'), 'utf8')).toBe('v1');
    expect(existsSync(join(dstDir, 'sub', 'item.txt'))).toBe(true);

    // Real sync applies the delta + deletion.
    const third = await remoteSync(access, srcDir, `ryzen:${dstDir}`, {
      excludes: ['node_modules', '*.log'],
      deleteExtra: true,
    });
    expect(third).toMatchObject({ created: 1, updated: 1, deleted: 1, unchanged: 0 });
    expect(readFileSync(join(dstDir, 'keep.txt'), 'utf8')).toBe('v2-changed');
    expect(readFileSync(join(dstDir, 'added.txt'), 'utf8')).toBe('brand-new');
    expect(existsSync(join(dstDir, 'sub', 'item.txt'))).toBe(false);

    // 4. Pull sync (remote -> local).
    const pulledDir = join(workDir, 'sync-pulled');
    const pulled = await remoteSync(access, `ryzen:${dstDir}`, pulledDir);
    expect(pulled).toMatchObject({ created: 2, updated: 0, deleted: 0, unchanged: 0 });
    expect(readFileSync(join(pulledDir, 'keep.txt'), 'utf8')).toBe('v2-changed');
  });

  test('enforces host write permission on push while still allowing pull', async () => {
    const src = join(workDir, 'ro-test.txt');
    const dst = join(workDir, 'ro-dst.txt');
    const pulled = join(workDir, 'ro-pulled.txt');
    writeFileSync(src, 'readonly-check');

    expect((await hostPost('/hub/permissions/update', { write: false })).status).toBe(200);
    try {
      await expect(remoteCopy(access, src, `ryzen:${dst}`)).rejects.toThrow(/write/i);
      const ok = await remoteCopy(access, `ryzen:${src}`, pulled);
      expect(ok.files).toBe(1);
      expect(readFileSync(pulled, 'utf8')).toBe('readonly-check');
    } finally {
      expect((await hostPost('/hub/permissions/update', { write: true })).status).toBe(200);
    }
  });
});

describe('direct P2P upgrade for CLI exec, cp, and sync', () => {
  test('exec, large binary cp, and sync run directly over P2P when trusted, and respect --relay', async () => {
    const execRes = await runRemoteExec(p2pAccess, hostId, 'echo direct-p2p-ok');
    expect(execRes.exitCode).toBe(0);
    expect(execRes.stdout.trim()).toBe('direct-p2p-ok');
    expect(execRes.via).toBe('p2p');

    const relayRes = await runRemoteExec(p2pAccess, hostId, 'echo via-hub-ok', { preferP2P: false });
    expect(relayRes.exitCode).toBe(0);
    expect(relayRes.stdout.trim()).toBe('via-hub-ok');
    expect(relayRes.via).toBe('hub');

    const srcFile = join(workDir, 'p2p-big.bin');
    const remoteFile = join(workDir, 'p2p-big-remote.bin');
    const pulledFile = join(workDir, 'p2p-big-pulled.bin');
    const payload = Buffer.alloc(320_000);
    for (let i = 0; i < payload.length; i++) payload[i] = (i * 17 + 3) & 0xff;
    writeFileSync(srcFile, payload);

    const push = await remoteCopy(p2pAccess, srcFile, `ryzen:${remoteFile}`);
    expect(push.via).toBe('p2p');
    expect(push.bytes).toBe(payload.length);
    expect(sha256File(remoteFile)).toBe(sha256File(srcFile));

    const pull = await remoteCopy(p2pAccess, `ryzen:${remoteFile}`, pulledFile);
    expect(pull.via).toBe('p2p');
    expect(pull.bytes).toBe(payload.length);
    expect(sha256File(pulledFile)).toBe(sha256File(srcFile));

    const syncSrc = join(workDir, 'p2p-sync-src');
    const syncDst = join(workDir, 'p2p-sync-dst');
    mkdirSync(syncSrc, { recursive: true });
    writeFileSync(join(syncSrc, 'hello.txt'), 'p2p-sync-content');
    const syncStats = await remoteSync(p2pAccess, syncSrc, `ryzen:${syncDst}`);
    expect(syncStats.via).toBe('p2p');
    expect(syncStats.created).toBe(1);
    expect(readFileSync(join(syncDst, 'hello.txt'), 'utf8')).toBe('p2p-sync-content');
  }, 30_000);
});
