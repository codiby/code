/**
 * Locating Google's Antigravity CLI (`agy`). Codiby does not bundle it: the
 * user installs it with `curl -fsSL https://antigravity.google/cli/install.sh | bash`,
 * which puts it in `~/.local/bin`. A launchd-started bridge may not have that
 * directory on PATH, so the default location is checked explicitly too.
 */
import { existsSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';

export const AGY_INSTALL_COMMAND = 'curl -fsSL https://antigravity.google/cli/install.sh | bash';

export function findAgy(): string | null {
  if (process.env.AGY_BIN) return process.env.AGY_BIN;
  const onPath = Bun.which('agy');
  if (onPath) return onPath;
  for (const candidate of [join(homedir(), '.local', 'bin', 'agy'), '/opt/homebrew/bin/agy', '/usr/local/bin/agy']) {
    if (existsSync(candidate)) return candidate;
  }
  return null;
}

export function requireAgy(): string {
  const bin = findAgy();
  if (!bin) throw new Error(`The Antigravity CLI (agy) is not installed. Install it with: ${AGY_INSTALL_COMMAND}`);
  return bin;
}

/** Thinking levels `agy` encodes as a model-id suffix (`gemini-4-neon-high`). */
export const AGY_EFFORTS = ['low', 'medium', 'high', 'xhigh'] as const;

export type AgyModel = { id: string; label: string; efforts: string[] };

/**
 * Folds `agy models` output (`<id>\t<label>` per line, one line per model and
 * thinking level) into one entry per base model. Exported for tests.
 */
export function parseAgyModels(text: string): AgyModel[] {
  const byId = new Map<string, AgyModel>();
  for (const line of text.split('\n')) {
    const [rawId, rawLabel] = line.split('\t');
    const id = rawId?.trim();
    if (!id || !rawLabel || /\s/.test(id)) continue;
    const suffix = id.match(/-(low|medium|high|xhigh)$/);
    // `gpt-oss-120b-medium` is a single-level model whose id happens to end in
    // a level; it is kept whole when its label carries no "(Level)".
    const leveled = suffix && /\((low|medium|high|xhigh)\)\s*$/i.test(rawLabel.trim());
    const base = leveled ? id.slice(0, -suffix![0].length) : id;
    const label = leveled ? rawLabel.trim().replace(/\s*\([^)]*\)\s*$/, '') : rawLabel.trim();
    const entry = byId.get(base) || { id: base, label, efforts: [] };
    if (leveled && !entry.efforts.includes(suffix![1])) entry.efforts.push(suffix![1]);
    byId.set(base, entry);
  }
  const order = (e: string) => AGY_EFFORTS.indexOf(e as typeof AGY_EFFORTS[number]);
  return [...byId.values()].map(m => ({ ...m, efforts: m.efforts.sort((a, b) => order(a) - order(b)) }));
}
