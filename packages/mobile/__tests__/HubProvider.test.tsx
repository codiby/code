import React from 'react';
import ReactTestRenderer, { act } from 'react-test-renderer';

import { HOSTS_POLL_MS, ServerConfigProvider, useServers, type ServersValue } from '../src/config/ServerConfigContext';
import { saveHubConfig } from '../src/config/hub';

jest.mock('@react-native-async-storage/async-storage', () => ({
  getItem: jest.fn(async () => null),
  setItem: jest.fn(async () => undefined),
  removeItem: jest.fn(async () => undefined),
}));
jest.mock('../src/lib/shareTargets', () => ({ syncShareTargets: jest.fn(async () => undefined) }));

let mockActive = true;
jest.mock('../src/api/useAppActive', () => ({
  ...jest.requireActual('../src/api/useAppActive'),
  useAppActive: () => mockActive,
}));
let mockNetworkListener: ((transport: string) => void) | null = null;
jest.mock('../src/api/network', () => ({
  ...jest.requireActual('../src/api/network'),
  onNetworkChange: (listener: (transport: string) => void) => {
    mockNetworkListener = listener;
    return () => {
      mockNetworkListener = null;
    };
  },
}));

const hosts = [
  { id: 'mac', name: 'mac', status: 'online', version: '1', providers: ['claude'], lastSeenAt: 1 },
  { id: 'win', name: 'win', status: 'offline', version: '1', providers: [], lastSeenAt: 1 },
];

let seen: ServersValue | null = null;
function Watch() {
  seen = useServers();
  return null;
}

const fetchMock = jest.fn(async (_url: string) => ({ ok: true, status: 200, json: async () => ({ hosts }) }));
const realFetch = globalThis.fetch;

beforeEach(async () => {
  mockActive = true;
  fetchMock.mockClear();
  (globalThis as unknown as { fetch: unknown }).fetch = fetchMock;
  await saveHubConfig({ url: 'https://hub.example.com', deviceId: 'd1', token: 'tok', secretKey: 'k' });
});
afterAll(() => {
  globalThis.fetch = realFetch;
});

test('los hosts del hub son los servidores; solo los conectados tienen ruta', async () => {
  let tree!: ReactTestRenderer.ReactTestRenderer;
  await act(async () => {
    tree = ReactTestRenderer.create(<ServerConfigProvider><Watch /></ServerConfigProvider>);
  });
  expect(fetchMock.mock.calls[0]![0]).toBe('https://hub.example.com/hosts');
  expect(seen!.isLoaded).toBe(true);
  expect(seen!.servers.map(s => s.id)).toEqual(['mac', 'win']);
  expect(seen!.routes.mac!.baseUrl).toBe('https://hub.example.com/hosts/mac/api');
  expect(seen!.routes.mac!.token).toBe('tok');
  expect(seen!.routes.win!.baseUrl).toBe('');
  await act(async () => tree.unmount());
});

test('pregunta al hub solo con la app al frente, y otra vez al cambiar de red', async () => {
  jest.useFakeTimers();
  let tree!: ReactTestRenderer.ReactTestRenderer;
  try {
    await act(async () => {
      tree = ReactTestRenderer.create(<ServerConfigProvider><Watch /></ServerConfigProvider>);
    });
    const first = fetchMock.mock.calls.length;
    await act(async () => {
      jest.advanceTimersByTime(HOSTS_POLL_MS);
    });
    expect(fetchMock.mock.calls.length).toBe(first + 1);

    await act(async () => {
      mockNetworkListener?.('cellular');
    });
    expect(fetchMock.mock.calls.length).toBe(first + 2);

    mockActive = false;
    await act(async () => {
      tree.update(<ServerConfigProvider><Watch /></ServerConfigProvider>);
    });
    await act(async () => {
      jest.advanceTimersByTime(HOSTS_POLL_MS * 4);
    });
    expect(fetchMock.mock.calls.length).toBe(first + 2);
    await act(async () => tree.unmount());
  } finally {
    jest.useRealTimers();
  }
});

test('salir del hub olvida los hosts', async () => {
  let tree!: ReactTestRenderer.ReactTestRenderer;
  await act(async () => {
    tree = ReactTestRenderer.create(<ServerConfigProvider><Watch /></ServerConfigProvider>);
  });
  await act(async () => {
    await seen!.signOut();
  });
  expect(seen!.hub).toBeNull();
  expect(seen!.servers).toEqual([]);
  await act(async () => tree.unmount());
});
