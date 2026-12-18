import type { ChatMessage } from '../src/api/types';
import { parseQueue } from '../src/api/messages';
import {
  keepPending,
  onPendingSettled,
  pendingOf,
  queueOf,
  rememberPending,
  rememberQueue,
  settlePending,
  withQueue,
  withoutQueued,
} from '../src/lib/pendingMessages';

const msg = (id: string, content: string, timestamp = 1_000_000, role: ChatMessage['role'] = 'user') =>
  ({ id, role, content, timestamp, seq: 0, toolName: null, toolInput: null, images: [], isThinking: false, thinkingRedacted: false }) as ChatMessage;

test('una carga de la red no se traga la burbuja que aún no confirma el bridge', () => {
  const history = [msg('1', 'viejo', 1, 'assistant')];
  const pending = msg('local-9', '¿ya se vuelven venta?');
  expect(keepPending(history, [pending])).toEqual([...history, pending]);
});

test('cuando llega su eco, la optimista se va', () => {
  const pending = msg('local-9', '¿ya se vuelven venta?', 1_000_000);
  const echo = msg('srv-9', '¿ya se vuelven venta?', 1_000_400);
  expect(keepPending([echo], [pending])).toEqual([echo]);
});

test('un mensaje viejo con el mismo texto no cuenta como eco', () => {
  const pending = msg('local-9', 'continue', 10_000_000);
  const old = msg('srv-1', 'continue', 1_000);
  expect(keepPending([old], [pending])).toEqual([old, pending]);
});

test('sin pendientes devuelve la misma lista', () => {
  const next = [msg('1', 'a')];
  expect(keepPending(next, [msg('2', 'b')])).toBe(next);
});

test('salir del chat y volver conserva lo que el bridge aún no devuelve', () => {
  const sent = { ...msg('local-9', 'hola'), sendState: 'sending' as const };
  rememberPending('s:1', [msg('1', 'viejo', 1, 'assistant'), sent]);
  // El envío termina con la pantalla ya cerrada.
  settlePending('s:1', 'local-9', 'failed');
  expect(pendingOf('s:1')).toEqual([{ ...sent, sendState: 'failed' }]);
  expect(pendingOf('s:2')).toEqual([]);

  const heard: unknown[] = [];
  const off = onPendingSettled('s:1', (id, state) => heard.push([id, state]));
  settlePending('s:2', 'local-9', 'failed');
  settlePending('s:1', 'local-9', undefined);
  off();
  settlePending('s:1', 'local-9', 'failed');
  expect(heard).toEqual([['local-9', undefined]]);

  rememberPending('s:1', [msg('srv-9', 'hola')]);
  expect(pendingOf('s:1')).toEqual([]);
});

test('la cola del bridge se ve al final y reemplaza a la burbuja local', () => {
  const queue = parseQueue([
    { id: 'q1', content: 'continue', timestamp: 5 },
    { id: 'q2', content: 'otro', timestamp: 6 },
  ])!;
  expect(queue.map(m => [m.role, m.sendState])).toEqual([
    ['user', 'waiting'],
    ['user', 'waiting'],
  ]);
  // Dos iguales mandados y solo uno en cola: se retira uno.
  const shown = withoutQueued(
    [msg('1', 'continue'), msg('local-1', 'continue'), msg('local-2', 'continue')],
    queue,
  );
  expect(shown.map(m => m.id)).toEqual(['1', 'local-2']);
  expect(withQueue(shown, queue).map(m => m.id)).toEqual(['1', 'local-2', 'q1', 'q2']);
  // Ya entregado con el mismo id: no se repite.
  expect(withQueue([msg('q1', 'continue')], queue).map(m => m.id)).toEqual(['q1', 'q2']);
  expect(parseQueue(undefined)).toBeNull();
});

test('la cola recordada sobrevive al desmontar y se limpia al vaciarse', () => {
  const queue = parseQueue([{ id: 'q1', content: 'en cola', timestamp: 5 }])!;
  rememberQueue('s:1', queue);
  expect(queueOf('s:1')).toEqual(queue);
  expect(queueOf('s:2')).toEqual([]);
  rememberQueue('s:1', []);
  expect(queueOf('s:1')).toEqual([]);
});
