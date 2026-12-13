/**
 * Agent Client Protocol (ACP) transport: JSON-RPC 2.0 over a child process's
 * stdin/stdout, one message per line. Both sides send requests — the client
 * prompts, the agent asks for permission — so the return channel stays open
 * for the life of the process.
 *
 * Provider-neutral on purpose: Antigravity's `agy acp` is the first user, but
 * any ACP agent speaks the same wire format.
 */
import { spawn, type ChildProcessWithoutNullStreams } from 'node:child_process';
import { createInterface } from 'node:readline';

export type AcpHandlers = {
  notification(method: string, params: any): void;
  request(method: string, params: any): Promise<unknown>;
  exit(error: Error): void;
};

export type AcpRequestOptions = {
  /** Default 30 s. `0` waits forever (a prompt turn lasts as long as it lasts). */
  timeoutMs?: number;
};

/** A JSON-RPC error answer, with the agent's code kept for callers to branch on. */
export class AcpError extends Error {
  constructor(message: string, readonly code: number | null, readonly data?: unknown) { super(message); }
}

/** ACP's "Authentication required" error code. */
export const ACP_AUTH_REQUIRED = -32000;

export interface AcpConnection {
  request<T = any>(method: string, params: object, options?: AcpRequestOptions): Promise<T>;
  notify(method: string, params: object): void;
  close(): Promise<void>;
}

export type AcpConnect = (handlers: AcpHandlers) => AcpConnection;

export class AcpProcess implements AcpConnection {
  private child: ChildProcessWithoutNullStreams;
  private closed = false;
  private sequence = 0;
  private stderr = '';
  private pending = new Map<number, { resolve(value: any): void; reject(error: Error): void; timer: ReturnType<typeof setTimeout> | null }>();

  constructor(command: string, args: string[], private handlers: AcpHandlers, options: { cwd?: string; env?: NodeJS.ProcessEnv; label?: string } = {}) {
    const label = options.label || command;
    this.child = spawn(command, args, { cwd: options.cwd, env: options.env || process.env, stdio: ['pipe', 'pipe', 'pipe'] });
    this.child.stderr.on('data', data => { this.stderr = (this.stderr + data.toString()).slice(-8000); });
    this.child.on('error', error => this.fail(error));
    this.child.stdin.on('error', error => this.fail(error));
    this.child.on('exit', (code, signal) => this.fail(new Error(`${label} exited (${signal || code}). ${this.stderr.trim()}`.trim())));
    const lines = createInterface({ input: this.child.stdout });
    lines.on('line', line => {
      if (!line.trim()) return;
      let message: any;
      // A stray non-JSON line (a log the agent printed to stdout) is not fatal.
      try { message = JSON.parse(line); } catch { return; }
      this.receive(message);
    });
  }

  request<T = any>(method: string, params: object, options: AcpRequestOptions = {}): Promise<T> {
    if (this.closed) return Promise.reject(new Error('ACP connection is closed'));
    const { timeoutMs = 30_000 } = options;
    return new Promise((resolve, reject) => {
      const id = ++this.sequence;
      const timer = timeoutMs > 0 ? setTimeout(() => {
        this.pending.delete(id);
        reject(new Error(`Agent did not respond to ${method} within ${Math.round(timeoutMs / 1000)} seconds`));
      }, timeoutMs) : null;
      this.pending.set(id, { resolve, reject, timer });
      this.write({ jsonrpc: '2.0', id, method, params });
    });
  }

  notify(method: string, params: object) {
    this.write({ jsonrpc: '2.0', method, params });
  }

  private write(message: object) {
    if (!this.closed) this.child.stdin.write(JSON.stringify(message) + '\n', error => { if (error) this.fail(error); });
  }

  private receive(message: any) {
    if (this.closed) return;
    if (typeof message.method === 'string') {
      if (message.id !== undefined && message.id !== null) {
        // Never block stdout while a person is considering a permission prompt.
        void this.handlers.request(message.method, message.params || {}).then(
          result => this.write({ jsonrpc: '2.0', id: message.id, result: result ?? null }),
          error => this.write({ jsonrpc: '2.0', id: message.id, error: { code: -32603, message: error instanceof Error ? error.message : String(error) } }),
        );
      } else this.handlers.notification(message.method, message.params || {});
      return;
    }
    const pending = this.pending.get(message.id);
    if (!pending) return;
    if (pending.timer) clearTimeout(pending.timer);
    this.pending.delete(message.id);
    if (message.error) pending.reject(new AcpError(message.error.message || JSON.stringify(message.error), typeof message.error.code === 'number' ? message.error.code : null, message.error.data));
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
    for (const pending of this.pending.values()) {
      if (pending.timer) clearTimeout(pending.timer);
      pending.reject(new Error('ACP connection closed'));
    }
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
