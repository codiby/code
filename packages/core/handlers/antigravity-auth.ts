/**
 * Antigravity (`agy`) status, model catalogue and sign-in, driven from the app.
 *
 * `agy` keeps its Google credentials in the OS keychain. Codiby never sees a
 * token; it only runs the CLI:
 *
 *   - Status + models: `agy models` lists one line per model and thinking
 *     level, and fails when nobody is signed in. One call answers both.
 *   - Sign-in: `agy acp --login` prints a Google authorize URL and reads the
 *     authorization code from stdin, then exits. The redirect goes to
 *     antigravity.google, which shows the code, so the same flow works for a
 *     bridge on this machine, a remote host, or a phone.
 *   - Sign-out: the ACP server's `logout` method (advertised as
 *     `agentCapabilities.auth.logout`).
 *
 *   - `GET    /providers/antigravity/info`        → `getAntigravityInfo()`
 *   - `GET    /providers/antigravity/login`       → `getAntigravityLoginFlow()`
 *   - `POST   /providers/antigravity/login`       → `startAntigravityLogin()`
 *   - `POST   /providers/antigravity/login/code`  → `submitAntigravityLoginCode()`
 *   - `DELETE /providers/antigravity/login`       → `cancelAntigravityLogin()`
 *   - `POST   /providers/antigravity/logout`      → `antigravityLogout()`
 */
import { randomUUID } from 'node:crypto';
import { homedir } from 'node:os';
import type { Subprocess } from 'bun';
import { AGY_INSTALL_COMMAND, findAgy, parseAgyModels, type AgyModel } from '../provider/antigravity-runtime';
import { AcpError, AcpProcess } from '../provider/acp';
import { log, logError } from '../lib/logger';

const FLOW_TTL_MS = 15 * 60 * 1000;
const FINISHED_TTL_MS = 2 * 60 * 1000;
/** `agy models` asks Google for the catalogue; a hung network must not hang the UI. */
const MODELS_TIMEOUT_MS = 30_000;

export type AntigravityInfo = {
  /** `agy` was found on this host. */
  installed: boolean;
  /** Installed and signed in: sessions can start. */
  available: boolean;
  loggedIn: boolean;
  version: string | null;
  models: AgyModel[];
  installCommand: string;
  error?: string;
};

export type AntigravityLoginFlow = {
  id: string;
  state: 'pending' | 'done' | 'error' | 'cancelled';
  /** Google authorize page. Its redirect shows the code to paste back. */
  url: string;
  error: string | null;
  startedAt: number;
};

async function run(args: string[], timeoutMs: number): Promise<{ code: number; stdout: string; stderr: string }> {
  const bin = findAgy();
  if (!bin) return { code: 127, stdout: '', stderr: 'agy not installed' };
  const proc = Bun.spawn([bin, ...args], { stdin: 'ignore', stdout: 'pipe', stderr: 'pipe', cwd: homedir(), env: process.env });
  const timer = setTimeout(() => { try { proc.kill(); } catch {} }, timeoutMs);
  try {
    const [stdout, stderr, code] = await Promise.all([new Response(proc.stdout).text(), new Response(proc.stderr).text(), proc.exited]);
    return { code, stdout, stderr };
  } finally {
    clearTimeout(timer);
  }
}

let cached: { info: AntigravityInfo; expires: number } | null = null;
let inflight: Promise<AntigravityInfo> | null = null;

export function invalidateAntigravityInfo() {
  cached = null;
}

export async function getAntigravityInfo(refresh = false): Promise<AntigravityInfo> {
  if (!refresh && cached && cached.expires > Date.now()) return cached.info;
  if (inflight) return inflight;
  inflight = (async (): Promise<AntigravityInfo> => {
    const base = { installCommand: AGY_INSTALL_COMMAND };
    if (!findAgy()) return { ...base, installed: false, available: false, loggedIn: false, version: null, models: [] };
    const [versionRun, modelsRun] = await Promise.all([run(['--version'], 10_000), run(['models'], MODELS_TIMEOUT_MS)]);
    const version = versionRun.code === 0 ? versionRun.stdout.trim() || null : null;
    const models = modelsRun.code === 0 ? parseAgyModels(modelsRun.stdout) : [];
    if (models.length) return { ...base, installed: true, available: true, loggedIn: true, version, models };
    const output = `${modelsRun.stderr}\n${modelsRun.stdout}`.trim();
    const signedOut = /auth|sign.?in|log.?in|credential/i.test(output);
    return {
      ...base, installed: true, available: false, loggedIn: false, version, models: [],
      error: signedOut ? 'Not signed in' : (output.split('\n').filter(Boolean).pop() || `agy models exited with ${modelsRun.code}`),
    };
  })();
  try {
    const info = await inflight;
    cached = { info, expires: Date.now() + (info.available ? 60_000 : 5_000) };
    return info;
  } finally {
    inflight = null;
  }
}

// ---------------------------------------------------------------------------
// Sign-in

type Active = {
  flow: AntigravityLoginFlow;
  proc: Subprocess<'pipe', 'pipe', 'pipe'>;
  output: string;
  timer: ReturnType<typeof setTimeout>;
  exited: Promise<number>;
};

let active: Active | null = null;
let starting: Promise<AntigravityLoginFlow> | null = null;

const snapshot = () => (active ? { ...active.flow } : null);

function finish(entry: Active, patch: Partial<AntigravityLoginFlow>) {
  if (entry.flow.state !== 'pending') return;
  Object.assign(entry.flow, patch);
  clearTimeout(entry.timer);
  try { entry.proc.kill(); } catch {}
  entry.timer = setTimeout(() => { if (active === entry) active = null; }, FINISHED_TTL_MS);
}

/** First Google authorize URL in the CLI's output. Exported for tests. */
export function authorizeUrlOf(text: string): string | null {
  return text.match(/https:\/\/accounts\.google\.com\/\S+/)?.[0] ?? null;
}

/**
 * What the user pasted: the bare code, or the whole URL of the page they
 * landed on (`…/oauth-callback?code=…`). `agy` accepts both; this only trims
 * and rejects the obviously empty. Exported for tests.
 */
export function normalizeLoginCode(input: string): string | null {
  const text = input.trim();
  if (!text || /\s/.test(text)) return null;
  return text;
}

export function getAntigravityLoginFlow(): AntigravityLoginFlow | null {
  return snapshot();
}

export function startAntigravityLogin(): Promise<AntigravityLoginFlow> {
  if (starting) return starting;
  starting = (async () => {
    if (active) { finish(active, { state: 'cancelled' }); active = null; }
    const bin = findAgy();
    if (!bin) throw new Error(`The Antigravity CLI (agy) is not installed. Install it with: ${AGY_INSTALL_COMMAND}`);
    // `BROWSER` pointed at a no-op so the CLI never pops a browser on the
    // bridge host — the UI opens the URL wherever the user actually is.
    const proc = Bun.spawn([bin, 'acp', '--login'], { stdin: 'pipe', stdout: 'pipe', stderr: 'pipe', cwd: homedir(), env: { ...process.env, BROWSER: 'true' } });
    const entry: Active = {
      flow: { id: randomUUID(), state: 'pending', url: '', error: null, startedAt: Date.now() },
      proc,
      output: '',
      exited: proc.exited,
      timer: setTimeout(() => { if (active === entry) finish(entry, { state: 'error', error: 'Sign-in timed out.' }); }, FLOW_TTL_MS),
    };
    const gotUrl = Promise.withResolvers<string>();
    const decoder = new TextDecoder();
    const pump = async (stream: ReadableStream<Uint8Array>) => {
      const reader = stream.getReader();
      for (;;) {
        const { value, done } = await reader.read();
        if (done) return;
        entry.output = (entry.output + decoder.decode(value, { stream: true })).slice(-8000);
        const url = authorizeUrlOf(entry.output);
        if (url) gotUrl.resolve(url);
      }
    };
    void pump(proc.stdout).catch(() => {});
    void pump(proc.stderr).catch(() => {});

    void entry.exited.then(code => {
      if (entry.flow.state !== 'pending') return;
      invalidateAntigravityInfo();
      if (code === 0 && entry.flow.url) {
        log(`[antigravity-auth] login flow ${entry.flow.id} completed`);
        finish(entry, { state: 'done' });
      } else {
        const detail = entry.output.split('\n').map(l => l.trim()).filter(l => l && !l.includes('accounts.google.com')).pop();
        logError(`[antigravity-auth] login flow ${entry.flow.id} exited with ${code}: ${detail || ''}`);
        finish(entry, { state: 'error', error: detail || `agy exited with ${code}` });
      }
      gotUrl.reject(new Error(entry.flow.error || 'agy exited before printing a sign-in link'));
    });

    try {
      entry.flow.url = await Promise.race([
        gotUrl.promise,
        Bun.sleep(20_000).then(() => { throw new Error('agy did not print a sign-in link'); }),
      ]);
    } catch (error) {
      finish(entry, { state: 'error', error: error instanceof Error ? error.message : String(error) });
      throw error;
    }
    active = entry;
    log(`[antigravity-auth] login flow ${entry.flow.id} started`);
    return { ...entry.flow };
  })().finally(() => { starting = null; });
  return starting;
}

/** Feeds the authorization code to the waiting `agy acp --login` and waits for it to exit. */
export async function submitAntigravityLoginCode(input: string): Promise<AntigravityLoginFlow> {
  const entry = active;
  if (!entry || entry.flow.state !== 'pending') throw new Error('No sign-in in progress.');
  const code = normalizeLoginCode(input);
  if (!code) throw new Error('Paste the authorization code shown after signing in.');
  entry.proc.stdin.write(`${code}\n`);
  entry.proc.stdin.flush();
  // Exchanging the code is one HTTPS round trip; give it room but not forever.
  await Promise.race([entry.exited, Bun.sleep(30_000)]);
  if (entry.flow.state === 'pending') finish(entry, { state: 'error', error: 'Antigravity did not confirm the sign-in. Start again.' });
  return { ...entry.flow };
}

export function cancelAntigravityLogin(): AntigravityLoginFlow | null {
  if (active) finish(active, { state: 'cancelled' });
  return snapshot();
}

export async function antigravityLogout(): Promise<{ ok: boolean; output: string; info: AntigravityInfo }> {
  cancelAntigravityLogin();
  const bin = findAgy();
  if (!bin) return { ok: false, output: 'agy not installed', info: await getAntigravityInfo(true) };
  const rpc = new AcpProcess(bin, ['acp'], { notification() {}, async request(method) { throw new Error(`Unexpected request: ${method}`); }, exit() {} }, { cwd: homedir(), label: 'agy acp' });
  let ok = false;
  let output = '';
  try {
    await rpc.request('initialize', { protocolVersion: 1, clientCapabilities: {}, clientInfo: { name: 'codiby_code', version: '1' } });
    try {
      await rpc.request('logout', {});
      ok = true;
    } catch (error) {
      // Method name differs across ACP drafts.
      if (!(error instanceof AcpError) || error.code !== -32601) throw error;
      await rpc.request('auth/logout', {});
      ok = true;
    }
  } catch (error) {
    output = error instanceof Error ? error.message : String(error);
    logError('[antigravity-auth] logout failed:', error);
  } finally {
    await rpc.close();
  }
  invalidateAntigravityInfo();
  return { ok, output, info: await getAntigravityInfo(true) };
}
