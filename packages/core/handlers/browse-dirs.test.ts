import { describe, expect, test } from 'bun:test';
import { mkdirSync, mkdtempSync, writeFileSync } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import { gitBranchOf, handleBrowseDirs } from './files';

function tree() {
  const root = mkdtempSync(join(tmpdir(), 'browse-'));
  mkdirSync(join(root, 'repo', '.git'), { recursive: true });
  writeFileSync(join(root, 'repo', '.git', 'HEAD'), 'ref: refs/heads/feat/x\n');
  mkdirSync(join(root, 'wt'));
  writeFileSync(join(root, 'wt', '.git'), `gitdir: ${join(root, 'repo', '.git')}\n`);
  mkdirSync(join(root, 'Beta'));
  mkdirSync(join(root, '.hidden'));
  mkdirSync(join(root, 'node_modules'));
  writeFileSync(join(root, 'file.txt'), 'x');
  return root;
}

describe('browse-dirs', () => {
  test('lists subfolders, hidden last, skips build folders and files, reads branches', async () => {
    const root = tree();
    const body = await handleBrowseDirs(root).json() as { path: string; parent: string; dirs: { name: string; git_branch: string | null }[] };
    expect(body.path).toBe(root);
    expect(body.dirs.map(d => d.name)).toEqual(['Beta', 'repo', 'wt', '.hidden']);
    expect(body.dirs.find(d => d.name === 'repo')?.git_branch).toBe('feat/x');
    expect(body.dirs.find(d => d.name === 'wt')?.git_branch).toBe('feat/x');
    expect(body.dirs.find(d => d.name === 'Beta')?.git_branch).toBeNull();
  });

  test('missing folder reports an error instead of throwing', async () => {
    const body = await handleBrowseDirs('/definitely/not/here').json() as { dirs: unknown[]; error: string };
    expect(body.dirs).toEqual([]);
    expect(body.error).toBe('Folder not found');
  });

  test('detached HEAD shows the short sha', () => {
    const root = mkdtempSync(join(tmpdir(), 'browse-'));
    mkdirSync(join(root, '.git'));
    writeFileSync(join(root, '.git', 'HEAD'), 'abcdef1234567\n');
    expect(gitBranchOf(root)).toBe('abcdef1');
  });
});
