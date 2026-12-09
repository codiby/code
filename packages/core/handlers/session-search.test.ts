import { describe, expect, test } from 'bun:test';
import { collectMatches, matchFromLine, snippetAround } from './session-search';

describe('snippetAround', () => {
  test('centres on the hit and flattens whitespace', () => {
    const text = `${'a'.repeat(100)}\n\nel  Dictado funciona${'b'.repeat(100)}`;
    const s = snippetAround(text, 'dictado', 10)!;
    expect(s).toBe('…aaaaaa el Dictado funcionab…');
  });
  test('no hit, no snippet', () => {
    expect(snippetAround('hola', 'adiós')).toBeNull();
  });
});

describe('matchFromLine', () => {
  test('keeps user and assistant text only', () => {
    expect(matchFromLine(JSON.stringify({ role: 'user', content: 'arregla el sidebar', seq: 4 }), 'SIDEBAR'))
      .toEqual({ role: 'user', snippet: 'arregla el sidebar', seq: 4 });
    expect(matchFromLine(JSON.stringify({ role: 'tool', content: 'sidebar.rs' }), 'sidebar')).toBeNull();
    expect(matchFromLine(JSON.stringify({ role: 'assistant', content: [{ text: 'sidebar' }] }), 'sidebar')).toBeNull();
    expect(matchFromLine('{not json', 'x')).toBeNull();
  });
  test('a hit only inside the JSON envelope is not a match', () => {
    expect(matchFromLine(JSON.stringify({ role: 'user', content: 'hola', origin: 'sidebar' }), 'sidebar')).toBeNull();
  });
});

describe('collectMatches', () => {
  const files = new Map([['/d/a/messages.jsonl', 'a'], ['/d/b/messages.jsonl', 'b']]);
  const line = (role: string, content: string) => JSON.stringify({ role, content });
  test('groups by session in the given order and caps each one', () => {
    const out = [
      `/d/a/messages.jsonl:${line('user', 'bug uno')}`,
      `/d/b/messages.jsonl:${line('assistant', 'bug dos')}`,
      ...[1, 2, 3, 4].map((n) => `/d/b/messages.jsonl:${line('user', `bug ${n}`)}`),
      `/d/zzz/messages.jsonl:${line('user', 'bug fuera')}`,
    ].join('\n');
    const res = collectMatches(out, 'bug', files, ['b', 'a']);
    expect(res.map((r) => r.sessionId)).toEqual(['b', 'a']);
    expect(res[0]!.matches.length).toBe(3);
  });
});
