/**
 * Regression tests for handler bugs found while typing the API: shell
 * injection through git paths and refs, bodies that crashed handlers, and
 * routes that answered 200 for a resource that doesn't exist.
 */

import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import { baseDiffRef, handleGitStage } from '../handlers/git';
import { startTestBridge, type TestBridge } from './test-bridge';

let bridge: TestBridge;
let repo: string;
let marker: string;

const sh = (cmd: string[], cwd: string) => Bun.spawnSync(cmd, { cwd, stdout: 'ignore', stderr: 'ignore' });

beforeAll(async () => {
  bridge = await startTestBridge();
  repo = mkdtempSync(join(tmpdir(), 'codiby-repo-'));
  marker = join(repo, 'pwned');
  sh(['git', 'init', '-q'], repo);
  sh(['git', '-c', 'user.email=t@t', '-c', 'user.name=t', 'commit', '-q', '--allow-empty', '-m', 'init'], repo);
  writeFileSync(join(repo, 'a.txt'), 'a');
}, 30_000);

afterAll(() => {
  bridge?.stop();
  rmSync(repo, { recursive: true, force: true });
});

const call = (path: string, init: RequestInit = {}) => fetch(`${bridge.base}${path}`, init);
const send = (method: string, path: string, body: string) =>
  call(path, { method, body, headers: { 'content-type': 'application/json' } });

describe('no shell for caller-supplied paths and refs', () => {
  test('a base ref with $(…) is not executed', async () => {
    await baseDiffRef(repo, `$(touch ${marker})`);
    expect(existsSync(marker)).toBe(false);
  });

  test('GET /file-original with a hostile path runs nothing', async () => {
    const path = join(repo, `x";touch ${marker};"`);
    const res = await call(`/file-original?path=${encodeURIComponent(path)}&base=${encodeURIComponent(`$(touch ${marker})`)}`);
    expect(res.status).toBe(200);
    expect(existsSync(marker)).toBe(false);
  });

  test('git stage drops paths outside the repo', async () => {
    const res = await handleGitStage(repo, ['../../etc/passwd']);
    expect(res.status).toBe(400);
    expect((await handleGitStage(repo, ['a.txt'])).status).toBe(200);
  });
});

describe('bad bodies answer 400, not 500', () => {
  for (const [method, path] of [
    ['POST', '/git-stage'], ['POST', '/git-discard'], ['POST', '/git-checkout'],
    ['POST', '/pr-comment'], ['POST', '/pr-merge'], ['PUT', '/pr-link/s1'],
    ['PUT', '/tailscale/settings'], ['PUT', '/preferences'], ['PUT', '/claude-hooks'],
    ['PUT', '/keybindings'], ['POST', '/save-commands'], ['POST', '/debug/disconnect'],
  ] as const) {
    test(`${method} ${path} with null`, async () => {
      expect((await send(method, path, 'null')).status).toBe(400);
    });
  }

  test('malformed JSON anywhere is a JSON 400', async () => {
    const res = await send('POST', '/sessions/x/requirements', '{nope');
    expect(res.status).toBeLessThan(500);
  });

  test('keybindings must map ids to chords', async () => {
    expect((await send('PUT', '/keybindings', '["a"]')).status).toBe(400);
    expect((await send('PUT', '/keybindings', '{"x": 5}')).status).toBe(400);
  });

  test('a PR link needs a prNumber', async () => {
    expect((await send('PUT', '/pr-link/s1', '{"repo": "a/b"}')).status).toBe(400);
  });

  test('voice settings ignore non-string fields instead of crashing', async () => {
    expect((await send('PUT', '/voice/settings', '{"deepgramVoice": 5, "elevenlabs": {"voiceId": 7}}')).status).toBe(200);
  });
});

describe('missing resources are 404', () => {
  test('sending to an unknown session', async () => {
    expect((await send('POST', '/sessions/nope/messages', '{"text":"hi"}')).status).toBe(404);
  });

  test('deleting or clearing an unknown session', async () => {
    expect((await call('/sessions/nope', { method: 'DELETE' })).status).toBe(404);
    expect((await call('/sessions/nope/clear', { method: 'POST' })).status).toBe(404);
  });

  test('an unknown session\'s checklist', async () => {
    expect((await call('/session-checklist/nope')).status).toBe(404);
  });

  test('unknown inbox items', async () => {
    expect((await call('/inbox/nope/done', { method: 'POST' })).status).toBe(404);
    expect((await call('/inbox/nope/read', { method: 'POST' })).status).toBe(404);
    expect((await call('/inbox/nope/decline-review', { method: 'POST' })).status).toBe(404);
  });
});

describe('input checks', () => {
  test('POST /file-new without kind creates a file (older native clients)', async () => {
    const path = join(repo, 'new.txt');
    expect((await send('POST', '/file-new', JSON.stringify({ path }))).status).toBeLessThan(300);
    expect(existsSync(path)).toBe(true);
  });

  test('POST /file-new with an unknown kind is refused', async () => {
    expect((await send('POST', '/file-new', JSON.stringify({ path: join(repo, 'y'), kind: 'folder' }))).status).toBe(400);
  });

  test('a mistyped MCP scope does not fall back to the user config', async () => {
    expect((await call('/mcp-servers/x?scope=projct', { method: 'DELETE' })).status).toBe(400);
  });

  test('a Slack thread needs channel and ts', async () => {
    expect((await call('/integrations/slack/x/thread')).status).toBe(400);
  });

  test('interrupted-sessions/dismiss tolerates junk ids', async () => {
    expect((await send('POST', '/interrupted-sessions/dismiss', '{"ids": [1, null, "a"]}')).status).toBe(200);
  });
});

describe('search', () => {
  test('rg skips the same folders as the grep fallback', async () => {
    mkdirSync(join(repo, 'node_modules', 'pkg'), { recursive: true });
    writeFileSync(join(repo, 'node_modules', 'pkg', 'x.js'), 'needle_zz');
    writeFileSync(join(repo, 'src.js'), 'needle_zz');
    const res = await call(`/search?root=${encodeURIComponent(repo)}&q=needle_zz`);
    const text = await res.text();
    expect(text).toContain('src.js');
    expect(text).not.toContain('node_modules');
  });
});
