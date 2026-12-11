/** Codex app-server JSONL transport. Keeps the return channel open for approvals. */
import { spawn, type ChildProcessWithoutNullStreams } from 'node:child_process';
import { createInterface } from 'node:readline';
import { existsSync, readFileSync, readdirSync, realpathSync } from 'node:fs';
import { createRequire } from 'node:module';
import { homedir } from 'node:os';
import { dirname, join, delimiter } from 'node:path';

export type CodexModel = { id: string; model: string; displayName: string; hidden?: boolean; isDefault: boolean; supportedReasoningEfforts: { reasoningEffort: string; description: string }[] };
export type CodexHandlers = {
  notification(method: string, params: any): void;
  request(method: string, params: any): Promise<unknown>;
  exit(error: Error): void;
};
export type CodexRequestOptions = {
  /** Default 30 s. */
  timeoutMs?: number;
  /** Default true: a timeout means the runtime is wedged, so it is killed. */
  fatal?: boolean;
};
export interface CodexConnection {
  ready: Promise<void>;
  request<T = any>(method: string, params: object, options?: CodexRequestOptions): Promise<T>;
  close(): Promise<void>;
}
export type CodexConnect = (handlers: CodexHandlers) => CodexConnection;

const BINARY = process.platform === 'win32' ? 'codex.exe' : 'codex';
const TARGETS: Record<string, string> = { 'darwin-arm64': 'aarch64-apple-darwin', 'darwin-x64': 'x86_64-apple-darwin', 'linux-arm64': 'aarch64-unknown-linux-musl', 'linux-x64': 'x86_64-unknown-linux-musl', 'win32-arm64': 'aarch64-pc-windows-msvc', 'win32-x64': 'x86_64-pc-windows-msvc' };

/** A Codex native runtime: `bin/codex`, `codex-path/` and `codex-package.json`. */
export type CodexRoot = { root: string; version: string };

/** `1.2.10` > `1.2.9`; pre-release tails (`-darwin-arm64`, `-alpha.1`) ignored. */
export function compareVersions(a: string, b: string): number {
  const parts = (v: string) => v.split('-')[0]!.split('.').map(n => parseInt(n, 10) || 0);
  const [x, y] = [parts(a), parts(b)];
  for (let i = 0; i < Math.max(x.length, y.length); i++) {
    const d = (x[i] ?? 0) - (y[i] ?? 0);
    if (d !== 0) return d;
  }
  return 0;
}

/** The newest of `roots`; the first listed wins a tie (the bundled one). */
export function newestRoot(roots: CodexRoot[]): CodexRoot | null {
  return roots.reduce<CodexRoot | null>((best, r) => (!best || compareVersions(r.version, best.version) > 0 ? r : best), null);
}

function readRoot(root: string): CodexRoot | null {
  if (!existsSync(join(root, 'bin', BINARY))) return null;
  try {
    const meta = JSON.parse(readFileSync(join(root, 'codex-package.json'), 'utf-8')) as { version?: string };
    return meta.version ? { root, version: meta.version } : null;
  } catch {
    return null;
  }
}

/** The native runtime behind an npm/bun install of `@openai/codex`, from the
 *  `codex` launcher on disk. Its own `bin/codex.js` needs node, which an app
 *  opened from the Finder doesn't have on PATH, so go to the binary. */
function rootFromLauncher(launcher: string): string | null {
  try {
    const script = realpathSync(launcher);
    const pkgDir = dirname(dirname(script));
    const pkg = createRequire(join(pkgDir, 'package.json')).resolve(`@openai/codex-${process.platform}-${process.arch}/package.json`);
    return join(dirname(pkg), 'vendor', TARGETS[`${process.platform}-${process.arch}`]!);
  } catch {
    return null;
  }
}

/** Codex installs the user maintains: PATH plus the usual global bin dirs,
 *  which a Finder-launched app's PATH lacks. */
function userLaunchers(home = homedir()): string[] {
  const dirs = [
    ...(process.env.PATH || '').split(delimiter),
    join(home, '.bun', 'bin'),
    join(home, '.local', 'bin'),
    join(home, '.npm-global', 'bin'),
    '/opt/homebrew/bin',
    '/usr/local/bin',
  ];
  try {
    const nvm = join(home, '.nvm', 'versions', 'node');
    for (const v of readdirSync(nvm)) dirs.push(join(nvm, v, 'bin'));
  } catch {}
  return [...new Set(dirs.filter(Boolean).map(d => join(d, BINARY)))].filter(p => existsSync(p));
}

function bundledRoot(): string | null {
  const packaged = join(import.meta.dir, 'codex-runtime');
  if (existsSync(join(packaged, 'bin', BINARY))) return packaged;
  // Development: the SDK's pinned optional native package.
  try {
    const sdkRequire = createRequire(import.meta.resolve('@openai/codex-sdk'));
    const cliRequire = createRequire(sdkRequire.resolve('@openai/codex/package.json'));
    const pkg = cliRequire.resolve(`@openai/codex-${process.platform}-${process.arch}/package.json`);
    return join(dirname(pkg), 'vendor', TARGETS[`${process.platform}-${process.arch}`]!);
  } catch {
    return null;
  }
}

let resolved: { executable: string; env: NodeJS.ProcessEnv; version: string | null } | null = null;

/** Forget the chosen runtime so the next spawn looks again (`/restart`,
 *  after the user updated their Codex CLI). */
export function forgetCodexRuntime(): void {
  resolved = null;
}

/**
 * The Codex to run: the newest of the runtime shipped with the app and the
 * ones the user installed. Models come from whichever runs, so a pinned
 * bundle alone would never show the models a newer CLI already offers.
 */
export function codexRuntime(): { executable: string; env: NodeJS.ProcessEnv } {
  if (process.env.CODEX_BIN) return { executable: process.env.CODEX_BIN, env: process.env };
  if (resolved) return resolved;
  const roots: CodexRoot[] = [];
  const bundled = bundledRoot();
  const b = bundled ? readRoot(bundled) : null;
  if (b) roots.push(b);
  for (const launcher of userLaunchers()) {
    const root = rootFromLauncher(launcher);
    const r = root ? readRoot(root) : null;
    if (r && !roots.some(x => x.root === r.root)) roots.push(r);
  }
  const best = newestRoot(roots);
  if (best) {
    resolved = {
      executable: join(best.root, 'bin', BINARY),
      env: { ...process.env, PATH: `${join(best.root, 'codex-path')}${delimiter}${process.env.PATH || ''}` },
      version: best.version,
    };
    return resolved;
  }
  // A native-binary install (Homebrew cask, manual download) on PATH.
  const executable = Bun.which(BINARY);
  if (executable) return { executable, env: process.env };
  throw new Error('Codex runtime is missing. Reinstall Codiby Code or install the Codex CLI.');
}

/** Version of the runtime `codexRuntime()` picked, for logs and the UI. */
export function codexRuntimeVersion(): string | null {
  codexRuntime();
  return resolved?.version ?? null;
}

export class CodexAppServer implements CodexConnection {
  readonly ready: Promise<void>;
  private child: ChildProcessWithoutNullStreams;
  private closed = false;
  private sequence = 0;
  private stderr = '';
  private pending = new Map<number, { resolve(value: any): void; reject(error: Error): void; timer: ReturnType<typeof setTimeout> }>();

  constructor(private handlers: CodexHandlers) {
    const runtime = codexRuntime();
    this.child = spawn(runtime.executable, ['app-server', '--listen', 'stdio://'], { env: runtime.env, stdio: ['pipe', 'pipe', 'pipe'] });
    this.child.stderr.on('data', data => { this.stderr = (this.stderr + data.toString()).slice(-8000); });
    this.child.on('error', error => this.fail(error));
    this.child.stdin.on('error', error => this.fail(error));
    this.child.on('exit', (code, signal) => this.fail(new Error(`Codex app-server exited (${signal || code}). ${this.stderr.trim()}`)));
    const lines = createInterface({ input: this.child.stdout });
    lines.on('line', line => {
      try { this.receive(JSON.parse(line)); }
      catch (error) { this.fail(error instanceof Error ? error : new Error(String(error))); }
    });
    this.ready = this.request('initialize', { clientInfo: { name: 'codiby_code', title: 'Codiby Code', version: '0.29.0' }, capabilities: { experimentalApi: true } })
      .then(() => { this.write({ method: 'initialized', params: {} }); });
    // A caller may attach after spawn; process errors must never become
    // unhandled rejections while the lifecycle is wiring the session.
    void this.ready.catch(() => {});
  }

  request<T = any>(method: string, params: object, options: CodexRequestOptions = {}): Promise<T> {
    if (this.closed) return Promise.reject(new Error('Codex connection is closed'));
    const { timeoutMs = 30000, fatal = true } = options;
    return new Promise((resolve, reject) => {
      const id = ++this.sequence;
      const timer = setTimeout(() => {
        this.pending.delete(id);
        const error = new Error(`Codex did not respond to ${method} within ${Math.round(timeoutMs / 1000)} seconds`);
        reject(error);
        // A late answer to a non-fatal request is dropped by `receive`; the
        // runtime itself stays up.
        if (fatal) this.fail(error);
      }, timeoutMs);
      this.pending.set(id, { resolve, reject, timer });
      this.write({ id, method, params });
    });
  }

  private write(message: object) {
    if (!this.closed) this.child.stdin.write(JSON.stringify(message) + '\n', error => { if (error) this.fail(error); });
  }

  private receive(message: any) {
    if (this.closed) return;
    if (typeof message.method === 'string') {
      if (message.id !== undefined) {
        // Do not block stdout while a person is considering an approval.
        void this.handlers.request(message.method, message.params || {}).then(
          result => this.write({ id: message.id, result }),
          error => this.write({ id: message.id, error: { code: -32601, message: String(error) } }),
        );
      } else this.handlers.notification(message.method, message.params || {});
      return;
    }
    const pending = this.pending.get(message.id);
    if (!pending) return;
    clearTimeout(pending.timer);
    this.pending.delete(message.id);
    if (message.error) pending.reject(new Error(message.error.message || JSON.stringify(message.error)));
    else pending.resolve(message.result);
  }

  private fail(error: Error) {
    if (this.closed) return;
    void this.close();
    this.handlers.exit(error);
  }

  async close() {
    if (this.closed) return;
    this.closed = true;
    for (const pending of this.pending.values()) { clearTimeout(pending.timer); pending.reject(new Error('Codex connection closed')); }
    this.pending.clear();
    this.child.stdin.end();
    if (this.child.exitCode !== null || this.child.signalCode !== null) return;
    this.child.kill('SIGTERM');
    await new Promise<void>(resolve => {
      const timer = setTimeout(() => { this.child.kill('SIGKILL'); resolve(); }, 1500);
      this.child.once('exit', () => { clearTimeout(timer); resolve(); });
    });
  }
}

export async function listCodexModels(connection: CodexConnection): Promise<CodexModel[]> {
  await connection.ready;
  const models: CodexModel[] = [];
  let cursor: string | null = null;
  do {
    const result: { data: CodexModel[]; nextCursor: string | null } = await connection.request('model/list', { limit: 100, includeHidden: false, cursor });
    models.push(...result.data.filter(model => !model.hidden));
    cursor = result.nextCursor;
  } while (cursor);
  return models;
}
