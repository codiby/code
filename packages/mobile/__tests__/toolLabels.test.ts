import { describeApproval, describeToolUse } from '../src/assist/toolLabels';

test('a tool call reads as what the agent is doing', () => {
  expect(describeToolUse('mcp__codiby-code__host_sessions', { host: 'Mac' })).toBe("Looking at Mac's sessions");
  expect(describeToolUse('mcp__codiby-code__hosts_list', {})).toBe('Checking your machines');
  expect(describeToolUse('WebSearch', { query: 'clima' })).toBe('Searching the web for "clima"');
  expect(describeToolUse('mcp__other__thing', null)).toBe('Working on it');
});

test('an approval asks in plain words, with the message as detail', () => {
  expect(
    describeApproval('mcp__codiby-code__host_session_spawn', { host: 'Mac', cwd: '/code', message: 'Revisa git' }),
  ).toEqual({ title: 'Start a session on Mac?', detail: 'Revisa git' });
  expect(describeApproval('mcp__codiby-code__host_session_send', { host: 'w9', text: 'sigue' })).toEqual({
    title: 'Send a message to a session on w9?',
    detail: 'sigue',
  });
});
