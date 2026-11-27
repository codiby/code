import { describe, expect, test } from 'bun:test';
import { reconcileQueuedOnUserMessage } from './session-state';
import type { QueuedMessage } from './claude-client';

const q = (id: string, content: string): QueuedMessage => ({
  id,
  content,
  timestamp: 1000,
});

describe('reconcileQueuedOnUserMessage', () => {
  test('removes optimistic entry matching by id when server dispatches immediately without queue_updated', () => {
    const queued = [q('m1', 'hey, aun no puedes lanzar el 2?'), q('m2', 'despues checa logs')];
    const next = reconcileQueuedOnUserMessage(queued, {
      id: 'm1',
      role: 'user',
      content: 'hey, aun no puedes lanzar el 2?',
    });
    expect(next.map((item) => item.id)).toEqual(['m2']);
  });

  test('falls back to oldest content match when an older/remote bridge mints a fresh UUID', () => {
    const queued = [q('client-uuid', 'hey, aun no puedes lanzar el 2?')];
    const next = reconcileQueuedOnUserMessage(queued, {
      id: 'server-uuid',
      role: 'user',
      content: 'hey, aun no puedes lanzar el 2?',
    });
    expect(next).toEqual([]);
  });

  test('matches direct-chat echoed text stripped of routing inventory', () => {
    const queued = [q('client-uuid', 'hola')];
    const next = reconcileQueuedOnUserMessage(
      queued,
      { id: 'server-uuid', role: 'user', content: 'hola\n\n[routing inventory]' },
      'hola',
    );
    expect(next).toEqual([]);
  });

  test('removes only the first matching FIFO entry when identical text is queued twice', () => {
    const queued = [q('c1', 'continue'), q('c2', 'continue')];
    const next = reconcileQueuedOnUserMessage(queued, {
      id: 'server-uuid',
      role: 'user',
      content: 'continue',
    });
    expect(next.map((item) => item.id)).toEqual(['c2']);
  });

  test('leaves queue untouched (same reference) for non-user messages or unmatched echoes', () => {
    const queued = [q('m1', 'follow up')];
    expect(
      reconcileQueuedOnUserMessage(queued, { id: 'm1', role: 'assistant', content: 'follow up' }),
    ).toBe(queued);
    expect(
      reconcileQueuedOnUserMessage(queued, { id: 'other', role: 'user', content: 'different' }),
    ).toBe(queued);
    const empty: QueuedMessage[] = [];
    expect(
      reconcileQueuedOnUserMessage(empty, { id: 'm1', role: 'user', content: 'hi' }),
    ).toBe(empty);
  });
});
