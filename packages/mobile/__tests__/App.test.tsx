import React from 'react';
import ReactTestRenderer, { act } from 'react-test-renderer';
import { BackHandler } from 'react-native';

// La prueba de navegación no necesita motores nativos, red ni disco.
jest.mock('../src/global.css', () => ({}));
jest.mock('../src/themePreference', () => ({
  loadThemePreference: jest.fn(async () => 'system'),
  applyThemePreference: jest.fn(),
  saveThemePreference: jest.fn(async () => undefined),
}));
jest.mock('react-native-gesture-handler', () => ({
  GestureHandlerRootView: require('react-native').View,
}));
jest.mock('react-native-safe-area-context', () => ({
  SafeAreaProvider: require('react-native').View,
}));
jest.mock('react-native-reanimated', () => ({
  __esModule: true,
  default: { View: require('react-native').View },
  Easing: { bezier: () => undefined },
  runOnJS: (fn: unknown) => fn,
  useSharedValue: (value: unknown) => ({ value }),
  useAnimatedStyle: () => ({}),
  withTiming: (value: unknown) => value,
}));
jest.mock('../src/config/ServerConfigContext', () => ({
  ServerConfigProvider: require('react-native').View,
  useRouteFor: () => ({ baseUrl: '', token: '' }),
  useServers: () => ({ hub: { url: 'https://hub.example.com', token: 't', deviceId: 'd', secretKey: 'k' }, isLoaded: true }),
}));
jest.mock('../src/api/homeSnapshot', () => ({
  findKnownSession: () => null,
}));
jest.mock('../src/api/sessions', () => ({
  fetchSessions: async () => [],
}));
jest.mock('../src/api/SocketProvider', () => ({
  SocketProvider: require('react-native').View,
}));
jest.mock('../src/api/useMessageCacheSync', () => ({
  useMessageCacheSync: () => undefined,
}));
jest.mock('../src/lib/seen', () => ({ markSeen: jest.fn() }));
jest.mock('../src/push', () => ({
  PushBridge: () => null,
}));
jest.mock('../src/lib/drafts', () => ({
  loadDrafts: async () => ({}),
  saveDraft: async () => ({}),
}));
jest.mock('../src/screens', () => {
  const R = require('react');
  const { Text } = require('react-native');
  return {
    ChatScreen: () =>
      R.createElement(Text, { testID: 'direct-screen' }, 'Direct chat'),
    HomeScreen: () =>
      R.createElement(
        Text,
        { testID: 'conversations-screen' },
        'Conversaciones',
      ),
    SettingsScreen: () =>
      R.createElement(Text, { testID: 'settings-screen' }, 'Settings'),
  };
});

import App from '../src/App';
import { ChatScreen, HomeScreen } from '../src/screens';

const start = async () => {
  let tree!: ReactTestRenderer.ReactTestRenderer;
  await act(async () => {
    tree = ReactTestRenderer.create(<App />);
  });
  return tree;
};
const home = (tree: ReactTestRenderer.ReactTestRenderer) =>
  tree.root.findByType(HomeScreen).props as {
    onOpenDirect: (text: string) => void;
    onOpenSettings: () => void;
  };

test('abre en los Spaces; Direct recibe lo escrito y vuelve a ellos', async () => {
  const tree = await start();
  expect(tree.root.findByProps({ testID: 'conversations-screen' })).toBeDefined();
  expect(tree.root.findAllByType(ChatScreen)).toHaveLength(0);
  await act(async () => home(tree).onOpenDirect('why is staging slow'));
  expect(tree.root.findByType(ChatScreen).props.initialPrompt).toBe(
    'why is staging slow',
  );
  await act(async () => tree.root.findByType(ChatScreen).props.onBack());
  expect(tree.root.findAllByType(ChatScreen)).toHaveLength(0);
  await act(async () => tree.unmount());
});

test.each(['chat', 'settings'])('Atrás desde %s vuelve a los Spaces', async target => {
  const listener = jest.spyOn(BackHandler, 'addEventListener');
  const tree = await start();
  await act(async () =>
    target === 'chat' ? home(tree).onOpenDirect('') : home(tree).onOpenSettings(),
  );
  const screen = target === 'chat' ? 'direct-screen' : 'settings-screen';
  expect(tree.root.findByProps({ testID: screen })).toBeDefined();
  const back = [...listener.mock.calls]
    .reverse()
    .find(([event]) => event === 'hardwareBackPress')?.[1];
  await act(async () => {
    expect(back!({ type: 'hardwareBackPress', timeStamp: 0 })).toBe(true);
  });
  expect(tree.root.findAllByProps({ testID: screen })).toHaveLength(0);
  expect(tree.root.findByProps({ testID: 'conversations-screen' })).toBeDefined();
  await act(async () => tree.unmount());
  listener.mockRestore();
});
