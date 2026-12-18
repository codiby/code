import { expect, test } from 'bun:test';
import { summarizeSessions } from './events';

test('the hub gets open sessions only, with the summary fields', () => {
  const out = summarizeSessions([
    { id: 'a', name: 'open one', status: 'open', cwd: '/x', ws_url: 'ws://secret', additional_directories: [] },
    { id: 'b', name: 'old', status: 'archived' },
  ]);
  expect(out).toEqual([{ id: 'a', name: 'open one', status: 'open', cwd: '/x' }]);
});
