import React from 'react';
import ReactTestRenderer, { act } from 'react-test-renderer';

import { SocketProvider } from '../src/api/SocketProvider';
import { routesFor, type ServerRoutes } from '../src/api/useServerRoutes';
import type { ServerEntry } from '../src/config/servers';

jest.mock('@react-native-async-storage/async-storage', () => ({
  getItem: jest.fn(async () => null),
  setItem: jest.fn(async () => undefined),
}));

jest.mock('../src/api/network', () => ({
  ...jest.requireActual('../src/api/network'),
  currentTransport: jest.fn(async () => 'wifi'),
  onNetworkChange: () => () => undefined,
}));

let mockRoutes: ServerRoutes = {};
jest.mock('../src/config/ServerConfigContext', () => ({
  useServers: () => ({ routes: mockRoutes }),
}));

class FakeSocket {
  static all: FakeSocket[] = [];
  static OPEN = 1;
  readyState = 1;
  closed = false;
  onopen: (() => void) | null = null;
  onmessage: ((e: { data: string }) => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;
  constructor(public url: string) {
    FakeSocket.all.push(this);
  }
  send() {}
  close() {
    this.closed = true;
    this.readyState = 3;
  }
}

const HUB = 'https://hub.example.com';
const host = (id: string, status: ServerEntry['status'] = 'online'): ServerEntry => ({
  id,
  name: id,
  color: 'green',
  status,
  baseUrl: `${HUB}/hosts/${id}/api`,
  token: 'device-token',
  providers: [],
});

const realWebSocket = globalThis.WebSocket;

beforeEach(() => {
  FakeSocket.all = [];
  mockRoutes = {};
  (globalThis as unknown as { WebSocket: unknown }).WebSocket = FakeSocket;
});

afterAll(() => {
  globalThis.WebSocket = realWebSocket;
});

describe('routesFor', () => {
  test('only online hosts get a route, through the hub', () => {
    const routes = routesFor([host('mac'), host('wsl', 'offline'), host('old', 'needs_update')], false);
    expect(routes.mac).toMatchObject({ baseUrl: `${HUB}/hosts/mac/api`, token: 'device-token', path: 'hub' });
    expect(routes.wsl).toMatchObject({ baseUrl: '', path: null, isProbing: false });
    expect(routes.old!.baseUrl).toBe('');
  });

  test('while the first host list loads, offline hosts count as connecting', () => {
    expect(routesFor([host('wsl', 'offline')], true).wsl!.isProbing).toBe(true);
  });
});

describe('SocketProvider wiring stability', () => {
  test('keeps a host\'s socket when another host drops off the hub and comes back', async () => {
    mockRoutes = routesFor([host('mac'), host('wsl26')], false);
    let tree!: ReactTestRenderer.ReactTestRenderer;
    await act(async () => {
      tree = ReactTestRenderer.create(<SocketProvider>{null}</SocketProvider>);
    });

    const macSocket = FakeSocket.all.find(s => s.url.startsWith('wss://hub.example.com/hosts/mac/api/ws'));
    const wslSocket = FakeSocket.all.find(s => s.url.startsWith('wss://hub.example.com/hosts/wsl26/api/ws'));
    expect(macSocket).toBeDefined();
    expect(wslSocket).toBeDefined();
    expect(macSocket!.url).toContain('t=device-token');

    mockRoutes = routesFor([host('mac'), host('wsl26', 'offline')], false);
    await act(async () => {
      tree.update(<SocketProvider>{null}</SocketProvider>);
    });
    expect(wslSocket!.closed).toBe(true);
    expect(macSocket!.closed).toBe(false);

    mockRoutes = routesFor([host('mac'), host('wsl26')], false);
    await act(async () => {
      tree.update(<SocketProvider>{null}</SocketProvider>);
    });
    expect(macSocket!.closed).toBe(false);
    expect(FakeSocket.all.filter(s => s.url.includes('/hosts/mac/'))).toHaveLength(1);
    expect(FakeSocket.all.filter(s => s.url.includes('/hosts/wsl26/'))).toHaveLength(2);

    await act(async () => tree.unmount());
  });

  test('keeps a reconnected socket when another host changes state later', async () => {
    jest.useFakeTimers();
    try {
      mockRoutes = routesFor([host('mac'), host('wsl26')], false);
      let tree!: ReactTestRenderer.ReactTestRenderer;
      await act(async () => {
        tree = ReactTestRenderer.create(<SocketProvider>{null}</SocketProvider>);
      });

      const firstMac = FakeSocket.all.find(s => s.url.includes('/hosts/mac/'))!;
      // Simulate a transient drop on mobile data and its backoff reconnect.
      await act(async () => {
        firstMac.onclose?.();
        jest.advanceTimersByTime(1000);
      });
      const macSockets = FakeSocket.all.filter(s => s.url.includes('/hosts/mac/'));
      expect(macSockets).toHaveLength(2);
      const reconnectedMac = macSockets[1]!;

      // Another host going offline must not tear down the reconnected socket.
      mockRoutes = routesFor([host('mac'), host('wsl26', 'offline')], false);
      await act(async () => {
        tree.update(<SocketProvider>{null}</SocketProvider>);
      });
      expect(reconnectedMac.closed).toBe(false);
      expect(FakeSocket.all.filter(s => s.url.includes('/hosts/mac/'))).toHaveLength(2);

      await act(async () => tree.unmount());
    } finally {
      jest.useRealTimers();
    }
  });
});
