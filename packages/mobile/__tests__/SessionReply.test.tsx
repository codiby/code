import React from 'react';
import ReactTestRenderer, { act } from 'react-test-renderer';
import { SessionChatScreen } from '../src/screens/SessionChatScreen';
import { Composer, MessageBubble } from '../src/components/Chat';
import { fetchNewerMessages, sendMessage } from '../src/api/messages';
import { readMessages } from '../src/api/messageStore';
import { rememberPending, rememberQueue } from '../src/lib/pendingMessages';
import type { ChatMessage, SessionSummary } from '../src/api/types';
import { readReplies, replyFromMessage } from '../src/lib/messageReply';

jest.mock('react-native-reanimated', () => ({
  __esModule: true,
  default: { View: require('react-native').View },
  useAnimatedStyle: () => ({}),
}));
jest.mock('../src/lib/useKeyboardHeight', () => ({
  useKeyboardHeight: () => ({ value: 0 }),
}));
jest.mock('react-native-safe-area-context', () => ({
  useSafeAreaInsets: () => ({ top: 0, bottom: 0 }),
}));
jest.mock('../src/config/ServerConfigContext', () => ({
  useRouteFor: () => ({ baseUrl: 'http://host', token: 'token' }),
  useServers: () => ({ servers: [] }),
}));
let mockHandlers: { onStatus: (status: string) => void };
jest.mock('../src/api/useSessionSocket', () => ({
  useSessionSocket: (...args: unknown[]) => {
    mockHandlers = args.find(
      arg => typeof (arg as { onStatus?: unknown } | null)?.onStatus === 'function',
    ) as typeof mockHandlers;
    return { status: 'open', isLive: true };
  },
}));
const mockSocketSend = jest.fn((..._args: unknown[]) => true);
jest.mock('../src/api/SocketProvider', () => ({
  RECONNECTED: '__reconnected',
  useSockets: () => ({ send: mockSocketSend, addListener: () => () => {} }),
}));
// No notebook in these sessions: the chat renders as before, with no button.
jest.mock('../src/api/notebook', () => ({
  fetchNotebook: async () => ({ blocks: [], canUndoAgent: false, repoUrl: null }),
  undoAgentNotebookEdit: async () => {},
}));
jest.mock('../src/api/messages', () => ({
  fetchNewerMessages: jest.fn(),
  sendMessage: jest.fn(),
}));
jest.mock('../src/api/messageStore', () => ({
  readMessages: jest.fn(),
  whenHydrated: async () => {},
  subscribeMessages: () => () => {},
  lastSeqOf: () => 1,
  mergeNewer: (current: unknown) => current,
}));
jest.mock('@react-native-async-storage/async-storage', () => ({
  getItem: jest.fn(() => Promise.resolve(null)),
  setItem: jest.fn(() => Promise.resolve()),
  removeItem: jest.fn(() => Promise.resolve()),
}));
jest.mock('../src/api/sessions', () => ({
  createSession: jest.fn(),
}));
jest.mock('../src/components/Chat', () => ({
  Composer: jest.fn(() => null),
  MessageBubble: jest.fn(() => null),
  ChatHeader: () => null,
  SessionControls: () => null,
  SuggestionRow: () => null,
  StreamingPreview: () => null,
  NewSessionCard: () => null,
}));

const message: ChatMessage = {
  id: 'original',
  role: 'assistant',
  content: '¿Qué archivo quieres cambiar?',
  images: [],
  seq: 1,
  timestamp: 1,
  toolName: null,
  toolInput: null,
  isThinking: false,
  thinkingRedacted: false,
};
const session = {
  id: 's1',
  key: 'host:s1',
  serverId: 'host',
  name: 'Prueba',
  folder: 'app',
} as SessionSummary;

beforeEach(() => {
  jest.clearAllMocks();
  // Lo pendiente sobrevive a la pantalla: cada prueba empieza sin nada.
  rememberPending(session.key, []);
  rememberQueue(session.key, []);
  (readMessages as jest.Mock).mockReturnValue({
    messages: [message],
    hasMore: false,
  });
  (fetchNewerMessages as jest.Mock).mockResolvedValue({
    messages: [],
    gap: false,
  });
  (sendMessage as jest.Mock).mockResolvedValue(undefined);
});

test.each([false, true])(
  'responde con cita en chat normal/directo (%s) y reintenta sin duplicarla',
  async direct => {
    let tree!: ReactTestRenderer.ReactTestRenderer;
    await act(async () => {
      tree = ReactTestRenderer.create(
        <SessionChatScreen
          session={session}
          onClose={() => {}}
          directChat={
            direct
              ? { header: null, renderDestination: () => null }
              : undefined
          }
        />,
      );
    });
    const composer = () => tree.root.findByType(Composer);
    const bubbles = () => tree.root.findAllByType(MessageBubble);
    await act(async () => bubbles()[0]!.props.onReply(message));
    expect(composer().props.replies).toEqual([replyFromMessage(message)]);
    (sendMessage as jest.Mock).mockRejectedValueOnce(new Error('Sin conexión'));
    await act(async () => composer().props.onSend('Este archivo', []));
    const sent = (sendMessage as jest.Mock).mock.calls[0]![3];
    expect(readReplies(sent)).toEqual({
      text: 'Este archivo',
      replies: [replyFromMessage(message)],
    });
    expect(composer().props.replies).toEqual([]);
    const failed = bubbles().find(b => b.props.message.sendState === 'failed')!;
    expect(failed).toBeDefined();
    // Retrying an earlier message must leave a newly selected response alone.
    await act(async () => bubbles()[0]!.props.onReply(message));
    await act(async () => failed.props.onRetry(failed.props.message));
    expect((sendMessage as jest.Mock).mock.calls[1]![3]).toBe(sent);
    expect(composer().props.replies).toEqual([replyFromMessage(message)]);
    await act(async () => composer().props.onChangeReplies(() => []));
    expect(composer().props.replies).toEqual([]);
    await act(async () => tree.unmount());
  },
);

test('el encargo del chat directo se envía una sola vez y su burbuja no se pierde', async () => {
  let tree!: ReactTestRenderer.ReactTestRenderer;
  const handoff = { text: 'Mi petición', images: [], note: 'Moved here from Direct chat' };
  await act(async () => {
    tree = ReactTestRenderer.create(
      <SessionChatScreen session={session} onClose={() => {}} handoff={handoff} />,
    );
  });
  expect(sendMessage).toHaveBeenCalledTimes(1);
  expect(sendMessage).toHaveBeenCalledWith('http://host', 's1', 'token', 'Mi petición', []);
  const bubbles = () => tree.root.findAllByType(MessageBubble).map(b => b.props.message.content);
  // La lista está invertida: la petición (lo más nuevo) va primero, abajo en
  // pantalla, y la historia precargada sigue ahí después de sincronizar.
  expect(bubbles()).toEqual(['Mi petición', message.content]);
  // Repintar con el mismo encargo no lo vuelve a mandar.
  await act(async () => {
    tree.update(<SessionChatScreen session={session} onClose={() => {}} handoff={handoff} />);
  });
  expect(sendMessage).toHaveBeenCalledTimes(1);
  expect(tree.root.findByProps({ children: 'Moved here from Direct chat' })).toBeDefined();
  await act(async () => tree.unmount());
});

test('salir del chat y volver a entrar conserva el mensaje mandado', async () => {
  const open = async () => {
    let tree!: ReactTestRenderer.ReactTestRenderer;
    await act(async () => {
      tree = ReactTestRenderer.create(<SessionChatScreen session={session} onClose={() => {}} />);
    });
    return tree;
  };
  const first = await open();
  await act(async () => first.root.findByType(Composer).props.onSend('sigue con eso', []));
  await act(async () => first.unmount());
  const second = await open();
  const shown = second.root.findAllByType(MessageBubble).map(b => b.props.message.content);
  expect(shown).toEqual(['sigue con eso', message.content]);
  await act(async () => second.unmount());
});

test('a message accepted by the hub for an offline host shows as queued', async () => {
  (sendMessage as jest.Mock).mockResolvedValueOnce({ queued: true });
  let tree!: ReactTestRenderer.ReactTestRenderer;
  await act(async () => {
    tree = ReactTestRenderer.create(<SessionChatScreen session={session} onClose={() => {}} />);
  });
  await act(async () => tree.root.findByType(Composer).props.onSend('para cuando vuelva', []));
  const queued = tree.root.findAllByType(MessageBubble).find(b => b.props.message.sendState === 'queued');
  expect(queued?.props.message.content).toBe('para cuando vuelva');
  await act(async () => tree.unmount());
});

test('reentrar al chat muestra de inmediato la cola recordada sin duplicar la burbuja local', async () => {
  const queuedMsg: ChatMessage = {
    ...message,
    id: 'q1',
    role: 'user',
    content: 'sigue con eso',
    seq: 0,
    sendState: 'waiting',
  };
  rememberPending(session.key, [
    { ...queuedMsg, id: 'local-1', sendState: undefined },
  ]);
  rememberQueue(session.key, [queuedMsg]);

  let tree!: ReactTestRenderer.ReactTestRenderer;
  await act(async () => {
    tree = ReactTestRenderer.create(<SessionChatScreen session={session} onClose={() => {}} />);
  });
  const shown = tree.root.findAllByType(MessageBubble).map(b => [
    b.props.message.id,
    b.props.message.content,
    b.props.message.sendState,
  ]);
  expect(shown).toEqual([
    ['q1', 'sigue con eso', 'waiting'],
    ['original', message.content, undefined],
  ]);
  await act(async () => tree.unmount());
});

test('the agent can be stopped only while it works', async () => {
  let tree!: ReactTestRenderer.ReactTestRenderer;
  await act(async () => {
    tree = ReactTestRenderer.create(<SessionChatScreen session={session} onClose={() => {}} />);
  });
  const stop = () => tree.root.findByType(Composer).props.onStop;
  expect(stop()).toBeUndefined();
  await act(async () => mockHandlers.onStatus('streaming'));
  await act(async () => stop()());
  expect(mockSocketSend).toHaveBeenCalledWith('host', { type: 'interrupt', sessionId: 's1' });
  await act(async () => mockHandlers.onStatus('interrupted'));
  expect(stop()).toBeUndefined();
  await act(async () => tree.unmount());
});
