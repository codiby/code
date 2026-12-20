import React from 'react';
import { Alert, FlatList } from 'react-native';
import ReactTestRenderer, { act } from 'react-test-renderer';

import { fetchHome } from '../src/api/home';
import { setSessionStatus } from '../src/api/sessions';
import type { SessionSummary } from '../src/api/types';
import { GestureDetector } from 'react-native-gesture-handler';

import { SearchResults, SpacePage } from '../src/components/Spaces';
import { HomeScreen } from '../src/screens/HomeScreen';

jest.mock('react-native-reanimated', () => {
  const { View, ScrollView } = require('react-native');
  return {
    __esModule: true,
    default: { View, ScrollView },
    Easing: { bezier: () => undefined, out: () => undefined, cubic: undefined },
    FadeIn: { duration: () => undefined },
    FadeInDown: { duration: () => undefined },
    FadeOutDown: { duration: () => undefined },
    interpolateColor: () => '#000000',
    useAnimatedRef: () => ({ current: null }),
    useAnimatedScrollHandler: () => undefined,
    useAnimatedStyle: () => ({}),
    runOnJS: (fn: unknown) => fn,
    useSharedValue: (value: unknown) =>
      require('react').useRef({ value }).current,
    withTiming: (value: unknown) => value,
  };
});
jest.mock('react-native-gesture-handler', () => {
  const chain = () => {
    const handlers: Record<string, unknown> = {};
    const gesture: Record<string, unknown> = { handlers };
    for (const name of ['enabled', 'activeOffsetY', 'failOffsetX']) {
      gesture[name] = () => gesture;
    }
    for (const name of ['onBegin', 'onUpdate', 'onEnd', 'onFinalize']) {
      gesture[name] = (fn: unknown) => {
        handlers[name] = fn;
        return gesture;
      };
    }
    return gesture;
  };
  return {
    Gesture: { Pan: chain, Native: chain, Simultaneous: (first: unknown) => first },
    GestureDetector: ({ children }: { children: unknown }) => children,
  };
});
jest.mock('../src/lib/useKeyboardHeight', () => ({
  useKeyboardHeight: () => ({ value: 0 }),
}));
jest.mock('react-native-safe-area-context', () => ({
  useSafeAreaInsets: () => ({ top: 0, bottom: 0 }),
}));
jest.mock('@react-native-async-storage/async-storage', () => ({
  getItem: jest.fn(async () => null),
  setItem: jest.fn(async () => undefined),
  removeItem: jest.fn(async () => undefined),
}));
jest.mock('../src/config/ServerConfigContext', () => {
  const servers = [{ id: 'mac', name: 'MacBook', color: 'green' }];
  const routes = {
    mac: {
      server: servers[0],
      baseUrl: 'http://mac',
      token: 't',
      isProbing: false,
    },
  };
  const value = { servers, routes, isLoaded: true, refreshRoutes: jest.fn() };
  return { useServers: () => value };
});
jest.mock('../src/api/home', () => ({
  fetchHome: jest.fn(),
  fetchArchived: jest.fn(async () => []),
  invalidateHome: jest.fn(),
}));
jest.mock('../src/api/homeSnapshot', () => ({
  loadHomeSnapshot: jest.fn(async () => null),
  peekHomeSnapshot: () => null,
  saveHomeSnapshot: jest.fn(),
}));
jest.mock('../src/api/sessions', () => ({
  ...jest.requireActual('../src/api/sessions'),
  setSessionStatus: jest.fn(async () => undefined),
}));
jest.mock('../src/api/useLiveSessions', () => {
  const live = { 'mac:blocked': { pendingTool: 'Bash', isStreaming: true } };
  return {
    useLiveSessions: (
      _targets: unknown,
      _enabled: boolean,
      _changed: unknown,
      onList: (serverId: string, list: unknown[]) => void,
    ) => {
      mockPushList = onList;
      return live;
    },
  };
});
jest.mock('../src/api/usePrefetchChats', () => ({
  usePrefetchChats: () => undefined,
}));
jest.mock('../src/api/useSessionPreviews', () => {
  const none = {};
  return { useSessionPreviews: () => none };
});
jest.mock('../src/screens/MoveToGroupSheet', () => ({ MoveToGroupSheet: () => null }));
jest.mock('../src/screens/ServerSheet', () => ({ ServerSheet: () => null }));

/** What the bridge sends when its list changes. */
let mockPushList: (serverId: string, list: unknown[]) => void;

const HOUR = 3_600_000;
const session = (
  id: string,
  cwd: string,
  hoursAgo: number,
  lastSentText: string,
): SessionSummary => ({
  id,
  key: `mac:${id}`,
  serverId: 'mac',
  name: id,
  cwd,
  folder: 'x',
  updatedAt: Date.now() - hoursAgo * HOUR,
  lastSentAt: Date.now() - hoursAgo * HOUR,
  lastSentText,
  isOpen: true,
  isRunning: false,
  provider: 'claude',
});

const project = (id: string, path: string) => ({
  id,
  name: id,
  color: 'green',
  folders: [{ path, hostId: 'host_mac' }],
  updatedAt: 1,
});

let tree: ReactTestRenderer.ReactTestRenderer;
const props = {
  onOpenSession: jest.fn(),
  onOpenDirect: jest.fn(),
  onOpenAgent: jest.fn(),
  onOpenSettings: jest.fn(),
};

beforeEach(async () => {
  jest.clearAllMocks();
  (fetchHome as jest.Mock).mockResolvedValue({
    sessions: [
      session('older', '/up', 6, 'the older one'),
      session('latest', '/code', 1, 'make it compact'),
      session('blocked', '/up', 3, 'run the migration'),
    ],
    archivedCount: 0,
    hostId: 'host_mac',
    preferences: {
      projects: [project('utilityprofit', '/up'), project('codiby', '/code')],
      groups: [],
      groupBySession: {},
      pinnedIds: [],
      pinnedGroupIds: [],
    },
  });
  await act(async () => {
    tree = ReactTestRenderer.create(<HomeScreen {...props} drafts={{}} />);
  });
});
afterEach(async () => act(async () => tree.unmount()));

/** Every accessible control, in screen order. */
const labels = (role: string) =>
  tree.root
    .findAll(
      node =>
        node.props.accessibilityRole === role &&
        typeof node.props.onPress === 'function',
      { deep: false },
    )
    .map(node => node.props.accessibilityLabel as string | undefined);
const press = (label: string) =>
  act(async () =>
    tree.root
      .findAll(
        node =>
          node.props.accessibilityLabel === label &&
          typeof node.props.onPress === 'function',
      )[0]!
      .props.onPress(),
  );
const texts = () =>
  tree.root
    .findAll(node => typeof node.props.children === 'string')
    .map(node => node.props.children as string);

test('opens on the Inbox: what waits, then where you last wrote, with your words', async () => {
  expect(labels('tab')).toEqual([
    'Inbox, needs you',
    'codiby',
    'utilityprofit, needs you',
  ]);
  // The Inbox page is the first one; the neighbour is already drawn after it.
  expect(
    labels('button')
      .filter(label => label?.startsWith('Session '))
      .slice(0, 3),
  ).toEqual(['Session blocked, needs permission', 'Session latest', 'Session older']);
  expect(texts()).toEqual(
    expect.arrayContaining([
      'Needs permission · Bash',
      'You: make it compact',
      'You: the older one',
    ]),
  );
  await press('Session latest');
  expect(props.onOpenSession).toHaveBeenCalledWith(
    expect.objectContaining({ key: 'mac:latest' }),
  );
});

test('Clear archives only what is idle in that Space, and Undo restores it', async () => {
  await press('utilityprofit, needs you');
  await press('Archive 1 idle session');
  expect(setSessionStatus).toHaveBeenCalledTimes(1);
  expect(setSessionStatus).toHaveBeenLastCalledWith('http://mac', 't', 'older', 'archived');
  expect(texts()).toContain('Archived 1 idle session');
  const undo = tree.root.findAll(
    node =>
      typeof node.props.onPress === 'function' &&
      node.findAll(child => child.props.children === 'Undo').length > 0 &&
      node.props.accessibilityRole === 'button',
  );
  await act(async () => undo[undo.length - 1]!.props.onPress());
  expect(setSessionStatus).toHaveBeenLastCalledWith('http://mac', 't', 'older', 'open');
});

test('a cleared session shows again if it reopens elsewhere', async () => {
  const raw = (status: string) => [
    { id: 'older', name: 'older', cwd: '/up', updated_at: 1, last_sent_at: 1, status },
  ];
  const shown = () => labels('button').includes('Session older');
  await press('utilityprofit, needs you');
  await press('Archive 1 idle session');
  expect(shown()).toBe(false);
  await act(async () => mockPushList('mac', raw('archived')));
  await act(async () => mockPushList('mac', raw('open')));
  expect(shown()).toBe(true);
});

test('a failed Clear puts the sessions back and says so', async () => {
  const alert = jest.spyOn(Alert, 'alert').mockImplementation(() => undefined);
  (setSessionStatus as jest.Mock).mockRejectedValueOnce(new Error('offline'));
  await press('utilityprofit, needs you');
  await press('Archive 1 idle session');
  expect(alert).toHaveBeenCalledWith(
    'Some sessions were not archived',
    expect.stringContaining('1 of 1'),
  );
  expect(labels('button')).toContain('Session older');
  alert.mockRestore();
});

/** Pulls the first list down by `distance` and lets go. */
const pullDown = (distance: number, from = 0) =>
  act(async () => {
    const page = tree.root.findAllByType(SpacePage)[0]!;
    page.findByType(FlatList).props.onScroll({
      nativeEvent: { contentOffset: { y: from } },
    });
    const { handlers } = page.findByType(GestureDetector as never).props
      .gesture as { handlers: Record<string, (event?: unknown) => void> };
    handlers.onBegin!();
    handlers.onUpdate!({ translationY: distance });
    handlers.onEnd!();
    handlers.onFinalize!();
  });

test('pulling the list down opens the search with the field focused', async () => {
  const field = () =>
    tree.root.findAll(
      node =>
        node.props.accessibilityLabel === 'Jump or run' && node.props.autoFocus,
    );
  const loads = (fetchHome as jest.Mock).mock.calls.length;
  await pullDown(30);
  expect(field()).toHaveLength(0);
  // In the middle of the list the same drag is just scrolling up.
  await pullDown(200, 300);
  expect(field()).toHaveLength(0);
  await pullDown(200);
  expect(field().length).toBeGreaterThan(0);
  // Same screen: the Spaces stay, and only the chats give way.
  expect(labels('tab')).toHaveLength(3);
  const results = tree.root.findByType(SearchResults);
  expect(results.props.sessions).toHaveLength(0);
  expect(results.findByProps({ accessibilityLabel: 'Ask the hub' })).toBeDefined();
  // It searches; it does not reload anything.
  expect(fetchHome).toHaveBeenCalledTimes(loads);
  await press('Close search');
  expect(field()).toHaveLength(0);
});

test('only the hub starts sessions: its button is the one way in', async () => {
  expect(labels('button')).not.toContain('New session');
  await press('Chat with the hub');
  expect(props.onOpenDirect).toHaveBeenCalledWith('');
});

test('the bar finds sessions, goes to a Space, and hands anything else to the hub', async () => {
  const type = (text: string) =>
    act(async () =>
      tree.root
        .findAll(
          node =>
            node.props.accessibilityLabel === 'Jump or run' &&
            typeof node.props.onChangeText === 'function',
        )[0]!
        .props.onChangeText(text),
    );
  await pullDown(200);
  await type('latest');
  expect(tree.root.findByType(SearchResults).props.sessions).toEqual([
    expect.objectContaining({ key: 'mac:latest' }),
  ]);
  await type('codi');
  expect(labels('button')).toContain('Go to codiby');
  await type('why is staging slow');
  await press('Ask the hub: why is staging slow');
  expect(props.onOpenDirect).toHaveBeenCalledWith('why is staging slow');
});

test('tapping the open Space shows its colours', async () => {
  await press('codiby');
  await press('codiby');
  expect(labels('button')).toEqual(expect.arrayContaining(['Emerald', 'Slate']));
});
