import React from 'react';
import ReactTestRenderer, { act } from 'react-test-renderer';

import { SocketProvider } from '../src/api/SocketProvider';
import {
  useServerRoutes,
  type ServerRoutes,
} from '../src/api/useServerRoutes';
import type { ServerEntry } from '../src/config/servers';

jest.mock('@react-native-async-storage/async-storage', () => ({
  getItem: jest.fn(async () => null),
  setItem: jest.fn(async () => undefined),
}));

const mockEvictIdleConnections = jest.fn(async () => undefined);
let mockTransport = 'cellular';
jest.mock('../src/api/network', () => ({
  ...jest.requireActual('../src/api/network'),
  currentTransport: jest.fn(async () => mockTransport),
  onNetworkChange: () => () => undefined,
  evictIdleConnections: () => mockEvictIdleConnections(),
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

const macServer: ServerEntry = {
  id: 'mac',
  name: 'mac',
  localUrl: 'http://192.168.3.161:3111',
  remoteUrl: 'https://bridge.codiby.dev',
  token: 'tok-mac',
  color: 'green',
  mode: 'remote',
};

const ryzenServer: ServerEntry = {
  id: 'ryzen',
  name: 'Ryzen9',
  localUrl: 'http://192.168.3.121:3111',
  remoteUrl: 'https://ryzen.example.ts.net',
  token: 'tok-ryzen',
  color: 'violet',
  mode: 'remote',
};

const wslServer: ServerEntry = {
  id: 'wsl26',
  name: 'wsl26',
  localUrl: 'http://192.168.3.122:3111',
  remoteUrl: 'https://w9.example.ts.net',
  token: 'tok-wsl',
  color: 'blue',
  mode: 'remote',
};

const realWebSocket = globalThis.WebSocket;
const realFetch = globalThis.fetch;

beforeEach(() => {
  FakeSocket.all = [];
  mockRoutes = {};
  mockTransport = 'cellular';
  mockEvictIdleConnections.mockClear();
  (globalThis as unknown as { WebSocket: unknown }).WebSocket = FakeSocket;
});

afterAll(() => {
  globalThis.WebSocket = realWebSocket;
  globalThis.fetch = realFetch;
});

describe('useServerRoutes resilience', () => {
  test('updates an online host without waiting for offline hosts to time out', async () => {
    jest.useFakeTimers();
    let latest: ServerRoutes = {};
    const fetchMock = jest.fn((url: string, init?: { signal?: AbortSignal }) => {
      if (url.startsWith('https://bridge.codiby.dev')) {
        return Promise.resolve({ ok: true });
      }
      // Offline host hangs until aborted by timeout.
      return new Promise((_resolve, reject) => {
        init?.signal?.addEventListener('abort', () => reject(new Error('aborted')));
      });
    });
    (globalThis as unknown as { fetch: unknown }).fetch = fetchMock;

    function Probe({ servers }: { servers: ServerEntry[] }) {
      const { routes } = useServerRoutes(servers, true);
      latest = routes;
      return null;
    }

    const servers = [macServer, ryzenServer];
    let tree!: ReactTestRenderer.ReactTestRenderer;
    try {
      await act(async () => {
        tree = ReactTestRenderer.create(<Probe servers={servers} />);
        // Let microtasks settle without advancing the 6s timeout.
        await Promise.resolve();
        await Promise.resolve();
        await Promise.resolve();
      });

      // mac answered immediately: it must already be marked Online (not probing)
      // even though ryzen is still hanging until timeout.
      expect(latest.mac?.baseUrl).toBe('https://bridge.codiby.dev');
      expect(latest.mac?.isProbing).toBe(false);
      expect(latest.mac?.latencyMs).not.toBeNull();
      expect(latest.ryzen?.isProbing).toBe(true);

      await act(async () => tree.unmount());
    } finally {
      jest.useRealTimers();
    }
  });

  test('evicts idle connections and retries once when a remote health probe fails', async () => {
    let attempts = 0;
    let latest: ServerRoutes = {};
    const fetchMock = jest.fn(async () => {
      attempts += 1;
      if (attempts === 1) {
        throw new Error('stale pooled HTTP/2 connection timed out');
      }
      return { ok: true };
    });
    (globalThis as unknown as { fetch: unknown }).fetch = fetchMock;

    function Probe({ servers }: { servers: ServerEntry[] }) {
      const { routes } = useServerRoutes(servers, true);
      latest = routes;
      return null;
    }

    const servers = [macServer];
    let tree!: ReactTestRenderer.ReactTestRenderer;
    await act(async () => {
      tree = ReactTestRenderer.create(<Probe servers={servers} />);
    });

    expect(mockEvictIdleConnections).toHaveBeenCalledTimes(1);
    expect(attempts).toBe(2);
    expect(latest.mac?.baseUrl).toBe('https://bridge.codiby.dev');
    expect(latest.mac?.isProbing).toBe(false);

    await act(async () => tree.unmount());
  });
});

describe('SocketProvider wiring stability', () => {
  test('preserves stable host sockets when another host joins, leaves, or changes route', async () => {
    mockRoutes = {
      mac: {
        server: macServer,
        baseUrl: macServer.remoteUrl,
        token: macServer.token,
        path: 'remote',
        latencyMs: 280,
        isProbing: false,
      },
      wsl26: {
        server: wslServer,
        baseUrl: wslServer.remoteUrl,
        token: wslServer.token,
        path: 'remote',
        latencyMs: 250,
        isProbing: false,
      },
    };

    let tree!: ReactTestRenderer.ReactTestRenderer;
    await act(async () => {
      tree = ReactTestRenderer.create(<SocketProvider>{null}</SocketProvider>);
    });

    const macSocket = FakeSocket.all.find(s => s.url.startsWith('wss://bridge.codiby.dev'));
    const wslSocket = FakeSocket.all.find(s => s.url.startsWith('wss://w9.example.ts.net'));
    expect(macSocket).toBeDefined();
    expect(wslSocket).toBeDefined();

    // wsl26 drops offline: mac's socket must stay open and untouched.
    mockRoutes = {
      mac: mockRoutes.mac!,
      wsl26: { ...mockRoutes.wsl26!, baseUrl: '', path: null, latencyMs: null },
    };
    await act(async () => {
      tree.update(<SocketProvider>{null}</SocketProvider>);
    });

    expect(wslSocket!.closed).toBe(true);
    expect(macSocket!.closed).toBe(false);
    expect(FakeSocket.all.filter(s => s.url.startsWith('wss://bridge.codiby.dev'))).toHaveLength(1);

    // wsl26 comes back online on its local route: mac still untouched, wsl26 opens local socket.
    mockRoutes = {
      mac: mockRoutes.mac!,
      wsl26: {
        server: wslServer,
        baseUrl: wslServer.localUrl,
        token: wslServer.token,
        path: 'local',
        latencyMs: 12,
        isProbing: false,
      },
    };
    await act(async () => {
      tree.update(<SocketProvider>{null}</SocketProvider>);
    });

    expect(macSocket!.closed).toBe(false);
    expect(FakeSocket.all.filter(s => s.url.startsWith('wss://bridge.codiby.dev'))).toHaveLength(1);
    expect(FakeSocket.all.some(s => s.url.startsWith('ws://192.168.3.122:3111'))).toBe(true);

    // mac switches from remote to local: old mac socket closes, new local mac socket opens, wsl26 stays untouched.
    const wslLocalSocket = FakeSocket.all.find(s => s.url.startsWith('ws://192.168.3.122:3111'))!;
    mockRoutes = {
      mac: {
        server: macServer,
        baseUrl: macServer.localUrl,
        token: macServer.token,
        path: 'local',
        latencyMs: 10,
        isProbing: false,
      },
      wsl26: mockRoutes.wsl26!,
    };
    await act(async () => {
      tree.update(<SocketProvider>{null}</SocketProvider>);
    });

    expect(macSocket!.closed).toBe(true);
    expect(FakeSocket.all.some(s => s.url.startsWith('ws://192.168.3.161:3111'))).toBe(true);
    expect(wslLocalSocket.closed).toBe(false);

    await act(async () => tree.unmount());
  });
});
