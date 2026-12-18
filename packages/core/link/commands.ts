/**
 * Orders from the hub's queue run once on this host (docs/hub.md, "Offline
 * queue"). Each carries its id in `x-codiby-command-id`; the answer is kept,
 * and a repeated id (the hub retried after the link dropped) gets the same
 * answer without running the order again. The last 500 are kept on disk.
 */

import { existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from 'fs';
import { join } from 'path';
import { CODIBY_DIR } from '../config/config';

export interface CommandAnswer {
  status: number;
  headers: Record<string, string>;
  body: string;
}

const FILE = join(CODIBY_DIR, 'hub-commands.json');
const KEEP = 500;
let cache: Map<string, CommandAnswer> | null = null;

function load(): Map<string, CommandAnswer> {
  if (cache) return cache;
  cache = new Map();
  try {
    if (existsSync(FILE)) for (const [id, answer] of JSON.parse(readFileSync(FILE, 'utf8')) as [string, CommandAnswer][]) cache.set(id, answer);
  } catch {}
  return cache;
}

export function commandAnswer(id: string): CommandAnswer | null {
  return load().get(id) ?? null;
}

export function recordCommand(id: string, answer: CommandAnswer): void {
  const map = load();
  map.set(id, answer);
  while (map.size > KEEP) map.delete(map.keys().next().value!);
  try {
    mkdirSync(CODIBY_DIR, { recursive: true });
    const tmp = `${FILE}.${process.pid}.tmp`;
    writeFileSync(tmp, JSON.stringify([...map]), { mode: 0o600 });
    renameSync(tmp, FILE);
  } catch {}
}
