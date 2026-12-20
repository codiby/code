import { afterEach, expect, test } from 'bun:test';
import { markUserMessage, sessions, sessionToJSON } from './sessions';
import type { Session } from '../types';

const ID = 'last-sent-test';
afterEach(() => { sessions.delete(ID); });

test('keeps the time and the start of the last message the user sent', () => {
  sessions.set(ID, { id: ID, name: 'x', cwd: '/tmp', createdAt: 1, updatedAt: 1, lastUserMessageAt: 0, status: 'open', provider: 'codex' } as unknown as Session);
  expect(sessionToJSON(sessions.get(ID)!, 1)).toMatchObject({ last_sent_at: 1, last_sent_text: null });

  markUserMessage(ID, 20, `  fix the export ${'x'.repeat(1200)}`);
  const sent = sessionToJSON(sessions.get(ID)!, 1);
  expect(sent.last_sent_at).toBe(20);
  expect(sent.last_sent_text).toStartWith('fix the export');
  expect(sent.last_sent_text!.length).toBe(900);

  // Replayed history is older than what is already known.
  markUserMessage(ID, 10, 'an old one');
  expect(sessionToJSON(sessions.get(ID)!, 1).last_sent_text).toStartWith('fix the export');
});
