import { expect, test } from 'bun:test';
import { mkdtempSync, rmSync } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import { projectOf, remoteIdentity } from './identity';

test('every way of writing a remote is the same project, without its credentials', () => {
  for (const url of [
    'git@github.com:Codiby/code.git', 'https://github.com/Codiby/code', 'https://user:ghp_secret@github.com/Codiby/code.git/',
    'ssh://git@github.com:22/Codiby/code.git',
  ]) expect(remoteIdentity(url)).toEqual({ key: 'github.com/codiby/code', name: 'Codiby/code' });
  expect(remoteIdentity('git@gitlab.com:group/sub/repo.git')).toEqual({ key: 'gitlab.com/group/sub/repo', name: 'sub/repo' });
  for (const local of ['/srv/git/repo.git', '../repo', 'file:///srv/repo.git', 'C:\\repos\\x']) expect(remoteIdentity(local)).toBeNull();
});

test('a folder answers with its repository, or with nothing outside git', () => {
  const dir = mkdtempSync(join(tmpdir(), 'codiby-identity-'));
  const plain = mkdtempSync(join(tmpdir(), 'codiby-plain-'));
  try {
    Bun.spawnSync(['git', 'init', '-q', dir]);
    Bun.spawnSync(['mkdir', join(dir, 'sub')]);
    expect(projectOf(join(dir, 'sub'))?.key).toStartWith('dir:');
    Bun.spawnSync(['git', '-C', dir, 'remote', 'add', 'origin', 'git@github.com:a/b.git']);
    expect(projectOf(dir)).toEqual({ key: 'github.com/a/b', name: 'a/b' });
    expect(projectOf(plain)).toBeNull();
    expect(projectOf(null)).toBeNull();
  } finally {
    rmSync(dir, { recursive: true, force: true });
    rmSync(plain, { recursive: true, force: true });
  }
});
