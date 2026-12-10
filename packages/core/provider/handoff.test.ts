import { describe, expect, test } from 'bun:test';
import { buildHandoffPrompt } from './handoff';

const m = (role: string, content: unknown, extra: object = {}) => ({ role, content, ...extra });

describe('buildHandoffPrompt', () => {
  test('keeps user and assistant text in order and skips the rest', () => {
    const out = buildHandoffPrompt([
      m('user', 'arregla el sidebar'),
      m('assistant', 'pensando…', { isThinking: true }),
      m('tool', 'sidebar.rs'),
      m('system', 'Modelo cambiado'),
      m('assistant', 'Listo, ordené por actividad.'),
      m('assistant', [{ type: 'text', text: 'x' }]),
    ], 'claude')!;
    expect(out).toContain('moved to you from another agent with claude');
    expect(out.indexOf('arregla el sidebar')).toBeLessThan(out.indexOf('Listo, ordené'));
    expect(out).not.toContain('pensando');
    expect(out).not.toContain('sidebar.rs');
    expect(out).not.toContain('Modelo cambiado');
  });

  test('keeps the newest messages within the budget and says how many it dropped', () => {
    const msgs = Array.from({ length: 10 }, (_, i) => m(i % 2 ? 'assistant' : 'user', `mensaje ${i} ${'x'.repeat(80)}`));
    const out = buildHandoffPrompt(msgs, null, 400)!;
    expect(out).toContain('mensaje 9');
    expect(out).not.toContain('mensaje 0 ');
    expect(out).toMatch(/\(\d+ earlier messages are not shown\.\)/);
  });

  test('nothing to hand over', () => {
    expect(buildHandoffPrompt([m('system', 'hola')], 'codex')).toBeNull();
  });
});
