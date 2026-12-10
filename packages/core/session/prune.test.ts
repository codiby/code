import { expect, test } from 'bun:test';
import { sessions, pruneEmptySessions, PRUNE_GRACE_MS } from './sessions';
import { appendMessage } from './storage';
import type { Session } from '../types';

function put(id: string, createdAt: number, updatedAt = createdAt) {
  sessions.set(id, { id, name: id, cwd: '/tmp', createdAt, updatedAt, remoteId: null, browserWs: new Set() } as unknown as Session);
}

test('pruning keeps a just-created empty session and drops old empty ones', () => {
  const now = 10 * PRUNE_GRACE_MS;
  put('prune-fresh', now - 5_000);
  put('prune-old', now - 2 * PRUNE_GRACE_MS);
  put('prune-old-but-touched', now - 2 * PRUNE_GRACE_MS, now - 60_000);
  put('prune-old-with-log', now - 2 * PRUNE_GRACE_MS);
  appendMessage('prune-old-with-log', { id: 'm', role: 'user', content: 'hola', timestamp: 0 });

  pruneEmptySessions(now);

  expect(sessions.has('prune-fresh')).toBe(true);
  expect(sessions.has('prune-old-but-touched')).toBe(true);
  expect(sessions.has('prune-old-with-log')).toBe(true);
  expect(sessions.has('prune-old')).toBe(false);
  for (const id of ['prune-fresh', 'prune-old-but-touched', 'prune-old-with-log']) sessions.delete(id);
});
