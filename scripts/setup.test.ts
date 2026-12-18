import { describe, expect, test } from 'bun:test';
import { FlagError, missingFlags, parseFlags } from './setup';

describe('codiby --setup flags', () => {
  test('parse an unattended host install', () => {
    const flags = parseFlags(['--yes', '--role', 'host', '--providers', 'claude,codex', '--hub', 'https://hub.example.com/', '--code=ABCD-EFGH', '--permissions', 'read,write']);
    expect(flags).toMatchObject({
      yes: true, role: 'host', providers: ['claude', 'codex'], hub: 'https://hub.example.com', code: 'ABCD-EFGH',
      permissions: { read: true, write: true, control: false, exec: false },
    });
  });

  test('refuse unknown values and options', () => {
    expect(() => parseFlags(['--role', 'server'])).toThrow(FlagError);
    expect(() => parseFlags(['--providers', 'claude,gpt'])).toThrow(FlagError);
    expect(() => parseFlags(['--permissions', 'read,root'])).toThrow(FlagError);
    expect(parseFlags(['--permissions', 'read,exec']).permissions).toMatchObject({ read: true, exec: true });
    expect(() => parseFlags(['--hub'])).toThrow(FlagError);
    expect(() => parseFlags(['--nope'])).toThrow(FlagError);
  });

  test('--providers none enables no agent', () => {
    expect(parseFlags(['--providers', 'none']).providers).toEqual([]);
  });

  test('an unattended run names what it lacks', () => {
    expect(missingFlags(parseFlags([]), 'host')).toEqual(['--role host|hub']);
    expect(missingFlags(parseFlags(['--role', 'host', '--hub', 'https://h']), 'host')).toEqual(['--code']);
    expect(missingFlags(parseFlags(['--role', 'hub']), 'hub')).toEqual([]);
  });
});
