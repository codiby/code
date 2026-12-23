import { speakable } from '../src/voice/speakable';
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

test('a reply is read aloud without its markdown', () => {
  expect(speakable('## Listo\n\n- Puse **una alarma** a las `7:00`\n- Ver [la sesión](codiby-session:abc)\n\n```js\nx()\n```')).toBe(
    'Listo. Puse una alarma a las 7:00. Ver la sesión.',
  );
});

test('WhatsApp reads in plain words too', () => {
  expect(describeToolUse('mcp__codiby-code__whatsapp_sync_history', { jid: '521' })).toBe('Bringing older WhatsApp messages');
  expect(describeToolUse('mcp__codiby-code__whatsapp_send', { name: 'Esposita' })).toBe('Messaging Esposita on WhatsApp');
  expect(describeApproval('mcp__codiby-code__whatsapp_send_media', { name: 'Esposita', jid: '521', path: '/tmp/a.jpg', caption: 'Mira' })).toEqual({
    title: 'Send a file on WhatsApp to Esposita?', detail: '/tmp/a.jpg\nMira',
  });
  expect(describeApproval('mcp__codiby-code__whatsapp_send', { name: 'Esposita', jid: '521', text: 'Llego en 20' })).toEqual({
    title: 'Send a WhatsApp message to Esposita?',
    detail: 'Llego en 20',
  });
});

test('memory reads in plain words', () => {
  expect(describeToolUse('mcp__codiby-code__memory_search', { query: 'x' })).toBe('Checking memory');
  expect(describeApproval('mcp__codiby-code__memory_delete', { id: 'm1', what: 'Deploys are manual' })).toEqual({ title: 'Forget this?', detail: 'Deploys are manual' });
});
