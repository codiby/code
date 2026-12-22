import { expect, test } from 'bun:test';
import { githubWebUrl } from './notebook';

test('githubWebUrl reads every form of a GitHub remote', () => {
  for (const r of ['git@github.com:o/r.git', 'https://github.com/o/r', 'https://tok@github.com/o/r.git\n', 'ssh://git@github.com/o/r.git']) {
    expect(githubWebUrl(r)).toBe('https://github.com/o/r');
  }
  expect(githubWebUrl('git@gitlab.com:o/r.git')).toBeNull();
});
