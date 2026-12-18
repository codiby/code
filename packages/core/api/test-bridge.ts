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
}

export interface TestBridgeOptions {
  /** `hub` boots the hub process (hub/server.ts) instead of a host bridge. */
  role?: 'hub' | 'host';
  env?: Record<string, string>;
}

export async function startTestBridge(options: TestBridgeOptions = {}): Promise<TestBridge> {
  const home = mkdtempSync(join(tmpdir(), 'codiby-api-'));
  const portFile = join(home, 'server.port');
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
  const proc = Bun.spawn(['bun', join(import.meta.dir, '..', 'main.ts'), '--spawned-by=service'], { env, stdout: 'ignore', stderr: 'ignore' });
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
      rmSync(home, { recursive: true, force: true });
    },
  };
}
