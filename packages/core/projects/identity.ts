/**
 * Which project a folder belongs to, the same on every machine: its git
 * remote (`github.com/owner/repo`), whatever the clone's path, protocol or
 * worktree. A repository without a remote is its own project on this machine
 * only, and a folder outside git belongs to none.
 */

import { hostname } from 'os';
import { basename } from 'path';

export interface ProjectIdentity {
  /** `github.com/codiby/code`, or `dir:<machine>:<path>` without a remote. */
  key: string;
  /** `codiby/code`. */
  name: string;
}

/** `git@github.com:Owner/Repo.git`, `https://user:token@github.com/Owner/Repo` → the same identity; null for a local path. */
export function remoteIdentity(url: string): ProjectIdentity | null {
  const trimmed = url.trim();
  const match = /^[a-z][a-z0-9+.-]*:\/\/(?:[^@/]*@)?([^/:]+)(?::\d+)?\/(.+)$/i.exec(trimmed)
    ?? /^(?:[^@/\s]+@)?([^/:\s]{2,}):(?!\/\/)(.+)$/.exec(trimmed);
  if (!match || /^file:/i.test(trimmed)) return null;
  const path = match[2]!.replace(/[?#].*$/, '').replace(/^\/+|\/+$/g, '').replace(/\.git$/i, '');
  if (!path) return null;
  return { key: `${match[1]}/${path}`.toLowerCase(), name: path.split('/').slice(-2).join('/') };
}

const TTL_MS = 5 * 60_000;
const cache = new Map<string, { at: number; project: ProjectIdentity | null }>();

function git(cwd: string, ...args: string[]): string {
  try {
    const out = Bun.spawnSync(['git', '-C', cwd, ...args], { stdout: 'pipe', stderr: 'ignore', timeout: 2_000 });
    return out.exitCode === 0 ? out.stdout.toString().trim() : '';
  } catch {
    return '';
  }
}

export function projectOf(cwd: string | null | undefined): ProjectIdentity | null {
  if (!cwd) return null;
  const hit = cache.get(cwd);
  if (hit && Date.now() - hit.at < TTL_MS) return hit.project;
  const remote = git(cwd, 'config', '--get', 'remote.origin.url');
  let project = remote ? remoteIdentity(remote) : null;
  if (!project) {
    const top = git(cwd, 'rev-parse', '--show-toplevel');
    if (top) project = { key: `dir:${hostname()}:${top}`.toLowerCase(), name: basename(top) };
  }
  cache.set(cwd, { at: Date.now(), project });
  return project;
}
