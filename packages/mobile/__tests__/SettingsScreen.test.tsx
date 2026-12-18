import React from 'react';
import { Alert } from 'react-native';
import ReactTestRenderer, { act } from 'react-test-renderer';
import { SettingsScreen } from '../src/screens/SettingsScreen';
import { HostCard } from '../src/components/HostCard';
import { RenameHostSheet } from '../src/screens/RenameHostSheet';
import type { ServerEntry } from '../src/config/servers';
import { saveThemePreference } from '../src/themePreference';

const mockServer: ServerEntry = {
  id: 'studio',
  name: 'Mac Studio',
  color: 'green',
  status: 'online',
  baseUrl: 'https://hub.example.com/hosts/studio/api',
  token: 'device-token',
  providers: [],
};
const mockRename = jest.fn();
const mockRemove = jest.fn();
const mockCode = jest.fn();
const mockSignOut = jest.fn();
jest.mock('../src/config/ServerConfigContext', () => ({
  useServers: () => ({
    servers: [mockServer],
    hub: { url: 'https://hub.example.com', token: 'device-token', deviceId: 'd1', secretKey: 'k' },
    hubError: null,
    refreshRoutes: jest.fn(),
    createHostCode: mockCode,
    renameHost: mockRename,
    removeHost: mockRemove,
    signOut: mockSignOut,
    routes: {
      studio: { server: mockServer, baseUrl: mockServer.baseUrl, token: 'device-token', path: 'hub', latencyMs: null, isProbing: false },
    },
  }),
}));
jest.mock('../src/themePreference', () => ({
  loadThemePreference: jest.fn(async () => 'system'),
  applyThemePreference: jest.fn(),
  saveThemePreference: jest.fn(async () => undefined),
}));
jest.mock('react-native-safe-area-context', () => ({
  useSafeAreaInsets: () => ({ top: 0, bottom: 0 }),
}));
jest.mock('@react-native-clipboard/clipboard', () => ({ setString: jest.fn() }));
jest.mock('../src/components/VoiceSection', () => ({ VoiceSection: () => null }));
jest.mock('../src/components/PhoneToolsSection', () => ({ PhoneToolsSection: () => null }));
jest.mock('../src/components/AssistLockSetting', () => ({ AssistLockSetting: () => null }));

beforeEach(() => {
  jest.clearAllMocks();
  mockRename.mockResolvedValue(undefined);
  mockRemove.mockResolvedValue(undefined);
});

function texts(tree: ReactTestRenderer.ReactTestRenderer): string {
  return tree.root
    .findAll(n => typeof n.props.children === 'string')
    .map(n => n.props.children as string)
    .join('\n');
}

test('añadir un host muestra el código y el comando para codiby --setup', async () => {
  mockCode.mockResolvedValue({ code: 'ABCD-EFGH', expiresAt: Date.now() + 600_000 });
  let tree!: ReactTestRenderer.ReactTestRenderer;
  await act(async () => {
    tree = ReactTestRenderer.create(<SettingsScreen />);
  });
  const add = tree.root.find(n => n.props.accessibilityLabel === 'Add host' && !!n.props.onPress);
  await act(async () => {
    await add.props.onPress();
  });
  expect(mockCode).toHaveBeenCalledTimes(1);
  expect(texts(tree)).toContain('ABCD-EFGH');
  expect(texts(tree)).toContain('codiby --setup --role host --hub https://hub.example.com --code ABCD-EFGH');
  await act(async () => tree.unmount());
});

test('renombrar un host pasa por el hub', async () => {
  const alert = jest.spyOn(Alert, 'alert').mockImplementation((_title, _msg, buttons) => {
    buttons?.find(b => b.text === 'Rename')?.onPress?.();
  });
  let tree!: ReactTestRenderer.ReactTestRenderer;
  await act(async () => {
    tree = ReactTestRenderer.create(<SettingsScreen />);
  });
  expect(tree.root.findByType(RenameHostSheet).props.server).toBeNull();
  await act(async () => {
    tree.root.findByType(HostCard).props.onPress();
  });
  const sheet = () => tree.root.findByType(RenameHostSheet);
  expect(sheet().props.server).toEqual(mockServer);
  await act(async () => {
    await sheet().props.onSave('Studio');
  });
  expect(mockRename).toHaveBeenCalledWith('studio', 'Studio');
  expect(sheet().props.server).toBeNull();
  alert.mockRestore();
  await act(async () => tree.unmount());
});

test('el selector de apariencia guarda el tema elegido', async () => {
  let tree!: ReactTestRenderer.ReactTestRenderer;
  await act(async () => {
    tree = ReactTestRenderer.create(<SettingsScreen />);
  });
  const option = (label: string) =>
    tree.root.find(
      n => n.props.accessibilityLabel === `${label} theme` && !!n.props.onPress,
    );
  expect(option('System').props.accessibilityState).toEqual({ selected: true });
  await act(async () => {
    option('Dark').props.onPress();
  });
  expect(saveThemePreference).toHaveBeenCalledWith('dark');
  expect(option('Dark').props.accessibilityState).toEqual({ selected: true });
  await act(async () => {
    tree.unmount();
  });
});
