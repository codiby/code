import { describe, expect, test } from 'bun:test';
import { compareVersions, newestRoot } from './codex-app-server';

describe('compareVersions', () => {
  test('compares numerically, not as text', () => {
    expect(compareVersions('0.177.1', '0.162.1')).toBeGreaterThan(0);
    expect(compareVersions('0.9.0', '0.10.0')).toBeLessThan(0);
    expect(compareVersions('1.2', '1.2.0')).toBe(0);
  });
  test('ignores platform and pre-release tails', () => {
    expect(compareVersions('0.177.1-darwin-arm64', '0.177.1')).toBe(0);
  });
});

describe('newestRoot', () => {
  test('picks the highest version, the first listed on a tie', () => {
    const bundled = { root: '/app/codex-runtime', version: '0.162.1' };
    const user = { root: '/home/.bun/codex', version: '0.177.1' };
    expect(newestRoot([bundled, user])).toBe(user);
    expect(newestRoot([bundled, { root: '/other', version: '0.162.1' }])).toBe(bundled);
    expect(newestRoot([])).toBeNull();
  });
});
