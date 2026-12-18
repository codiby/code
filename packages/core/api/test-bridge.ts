/**
 * Boots the real bridge (main.ts: a host, or a hub with `role: 'hub'`) in a throwaway home for tests that need
 * the whole HTTP stack. Nothing touches the user's ~/.codiby.
 */

import { mkdtempSync, readFileSync, rmSync } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';

export interface TestBridge {
  base: string;
  home: string;
  stop(): void;
  /** Stops the process but keeps its home, to start it again with `startTestBridge({ home })`. */
  kill(): Promise<void>;
}

export interface TestBridgeOptions {
  /** `hub` boots the hub process (hub/server.ts) instead of a host bridge. */
  role?: 'hub' | 'host';
  env?: Record<string, string>;
  /** Reuse a home a previous bridge `kill()`ed: same data, same hub link. */
  home?: string;
}

export async function startTestBridge(options: TestBridgeOptions = {}): Promise<TestBridge> {
  const home = options.home ?? mkdtempSync(join(tmpdir(), 'codiby-api-'));
  const portFile = join(home, 'server.port');
  rmSync(portFile, { force: true });
  const env: Record<string, string> = {
    ...process.env as Record<string, string>,
    HOME: home,
    CODIBY_DATA_DIR: join(home, 'data'),
    CODIBY_DATABASE_FILE: join(home, 'data', 'database.sqlite'),
    CLAUDE_UI_PORT: '0',
    CLAUDE_UI_HOST: '127.0.0.1',
    CODIBY_CODE_PORT_FILE: portFile,
    CODIBY_ROLE: options.role ?? 'host',
    ...options.env,
  };
  delete env.NODE_ENV;
  const proc = Bun.spawn(['bun', join(import.meta.dir, '..', 'main.ts'), '--spawned-by=service'], {
    env,
    // CODIBY_TEST_BRIDGE_LOG=1 keeps each bridge's output in <home>/bridge.log.
    stdout: process.env.CODIBY_TEST_BRIDGE_LOG ? Bun.file(join(home, `bridge-${Date.now()}.log`)) : 'ignore',
    stderr: process.env.CODIBY_TEST_BRIDGE_LOG ? Bun.file(join(home, `bridge-err-${Date.now()}.log`)) : 'ignore',
  });
  let base = '';
  for (let i = 0; i < 150 && !base; i++) {
    try { base = `http://127.0.0.1:${readFileSync(portFile, 'utf8').trim()}`; } catch { await Bun.sleep(100); }
  }
  if (!base) { proc.kill(); throw new Error('bridge did not start'); }
  return {
    base,
    home,
    stop() {
      proc.kill();
      if (!process.env.CODIBY_TEST_BRIDGE_LOG) rmSync(home, { recursive: true, force: true });
    },
    async kill() {
      proc.kill();
      await proc.exited;
    },
  };
}
