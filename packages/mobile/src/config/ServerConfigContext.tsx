import AsyncStorage from '@react-native-async-storage/async-storage';
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from 'react';
import { Linking } from 'react-native';

import { syncShareTargets } from '../lib/shareTargets';
import { useAppActive } from '../api/useAppActive';
import { onNetworkChange } from '../api/network';
import { routesFor, type ServerRoutes } from '../api/useServerRoutes';
import { closeAllDirect, closeDirect, directState, ensureDirect, onDirectChange, setDirectHub } from '../p2p/manager';
import {
  clearHubConfig,
  createCode,
  enrollDevice,
  fetchHosts,
  loadHubConfig,
  parseEnrollmentLink,
  removeHost as removeHubHost,
  renameHost as renameHubHost,
  type HubConfig,
} from './hub';
import { serializeServers, serversFromHosts, type ServerEntry } from './servers';

/** Copia de los hosts para el código que corre sin la app (push/hosts.ts). */
export const SERVERS_KEY = 'codiby.servers';
/** Con la app al frente, cada cuánto se vuelve a preguntar al hub. */
export const HOSTS_POLL_MS = 15_000;
/** A host whose direct channel failed is tried again after this long. */
const DIRECT_RETRY_MS = 60_000;

export interface ServersValue {
  /** Los hosts enlazados al hub. */
  readonly servers: ServerEntry[];
  /** Ruta viva de cada host, por id: vacía si está desconectado. */
  readonly routes: ServerRoutes;
  /** false mientras se lee el hub guardado y su primera lista de hosts. */
  readonly isLoaded: boolean;
  /** Vuelve a pedir los hosts al hub ahora mismo. */
  readonly refreshRoutes: () => void;
  /** El hub con el que está enrolado este teléfono; null si ninguno. */
  readonly hub: HubConfig | null;
  /** Por qué falló la última consulta al hub, si falló. */
  readonly hubError: string | null;
  readonly enroll: (input: { url: string; code: string; name: string }) => Promise<void>;
  /** Un enlace `codiby://hub?…` que llegó por intent mientras no hay hub. */
  readonly pendingLink: { url: string; code: string } | null;
  readonly clearPendingLink: () => void;
  readonly signOut: () => Promise<void>;
  readonly createHostCode: () => Promise<{ code: string; expiresAt: number }>;
  readonly renameHost: (id: string, name: string) => Promise<void>;
  readonly removeHost: (id: string) => Promise<void>;
}

const ServersContext = createContext<ServersValue | null>(null);

export function ServerConfigProvider({ children }: { children: ReactNode }) {
  const [hub, setHub] = useState<HubConfig | null>(null);
  const [hubLoaded, setHubLoaded] = useState(false);
  const [servers, setServers] = useState<ServerEntry[]>([]);
  const [hostsLoaded, setHostsLoaded] = useState(false);
  const [hubError, setHubError] = useState<string | null>(null);
  const [pendingLink, setPendingLink] = useState<{ url: string; code: string } | null>(null);
  const active = useAppActive();
  const generation = useRef(0);

  useEffect(() => {
    loadHubConfig()
      .then(setHub)
      .catch(() => setHub(null))
      .finally(() => setHubLoaded(true));
  }, []);

  // El QR del hub, leído con la cámara del sistema, abre la app con su enlace.
  useEffect(() => {
    const take = (url: string | null | undefined) => {
      const link = url ? parseEnrollmentLink(url) : null;
      if (link) {
        setPendingLink(link);
      }
    };
    Linking.getInitialURL().then(take).catch(() => undefined);
    const sub = Linking.addEventListener('url', event => take(event.url));
    return () => sub.remove();
  }, []);

  const refresh = useCallback(async () => {
    if (hub === null) {
      return;
    }
    const mine = ++generation.current;
    try {
      const hosts = await fetchHosts(hub);
      if (mine !== generation.current) {
        return;
      }
      const next = serversFromHosts(hub, hosts);
      setServers(next);
      setHubError(null);
      AsyncStorage.setItem(SERVERS_KEY, serializeServers(next)).catch(() => undefined);
    } catch (error) {
      if (mine === generation.current) {
        // Sin hub no hay ruta a ningún host: se conservan pero desconectados.
        setServers(current => current.map(server => ({ ...server, status: 'offline' as const })));
        setHubError(error instanceof Error ? error.message : 'Could not reach the hub');
      }
    } finally {
      if (mine === generation.current) {
        setHostsLoaded(true);
      }
    }
  }, [hub]);

  useEffect(() => {
    if (hub === null || !active) {
      return;
    }
    refresh();
    const timer = setInterval(refresh, HOSTS_POLL_MS);
    // A new network (wifi ↔ cellular) gets a fresh answer at once.
    const unsubscribe = onNetworkChange(transport => {
      // New network: direct channels may now be possible (or impossible); try again at once.
      lastTry.current.clear();
      if (transport !== 'none') {
        refresh();
      }
    });
    return () => {
      clearInterval(timer);
      unsubscribe();
    };
  }, [hub, active, refresh]);

  // Direct channels (docs/hub.md, "P2P"): tried with every online host while
  // the app is in front; requests fall back to the hub whenever one is down.
  const [directRevision, setDirectRevision] = useState(0);
  useEffect(() => onDirectChange(() => setDirectRevision(v => v + 1)), []);
  const lastTry = useRef(new Map<string, number>());
  useEffect(() => {
    setDirectHub(hub?.url ?? '');
    if (hub === null || !active) {
      closeAllDirect();
      return;
    }
    const now = Date.now();
    for (const server of servers) {
      if (server.status !== 'online') {
        closeDirect(server.id);
        continue;
      }
      const state = directState(server.id);
      if (state === 'direct' || state === 'connecting') {
        continue;
      }
      if (now - (lastTry.current.get(server.id) ?? 0) < DIRECT_RETRY_MS) {
        continue;
      }
      lastTry.current.set(server.id, now);
      ensureDirect(hub, server);
    }
  }, [hub, active, servers, directRevision]);

  const isLoaded = hubLoaded && (hub === null || hostsLoaded);
  const routes = useMemo(
    () => routesFor(servers, !hostsLoaded, id => directState(id) === 'direct'),
    // directRevision: a channel opened or closed.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [servers, hostsLoaded, directRevision],
  );

  useEffect(() => {
    if (isLoaded) {
      syncShareTargets(servers, routes).catch(() => undefined);
    }
  }, [servers, routes, isLoaded]);

  const enroll = useCallback(async (input: { url: string; code: string; name: string }) => {
    const config = await enrollDevice(input);
    setHostsLoaded(false);
    setPendingLink(null);
    setHub(config);
  }, []);

  const signOut = useCallback(async () => {
    await clearHubConfig();
    generation.current++;
    setHub(null);
    setServers([]);
    setHostsLoaded(false);
    await AsyncStorage.removeItem(SERVERS_KEY).catch(() => undefined);
  }, []);

  const createHostCode = useCallback(async () => {
    if (hub === null) {
      throw new Error('Not enrolled with a hub');
    }
    return createCode(hub, 'host');
  }, [hub]);

  const renameHost = useCallback(async (id: string, name: string) => {
    if (hub !== null) {
      await renameHubHost(hub, id, name);
      await refresh();
    }
  }, [hub, refresh]);

  const removeHost = useCallback(async (id: string) => {
    if (hub !== null) {
      await removeHubHost(hub, id);
      await refresh();
    }
  }, [hub, refresh]);

  const refreshRoutes = useCallback(() => {
    refresh();
  }, [refresh]);
  const clearPendingLink = useCallback(() => setPendingLink(null), []);

  const value = useMemo<ServersValue>(
    () => ({
      servers,
      routes,
      isLoaded,
      refreshRoutes,
      hub,
      hubError,
      enroll,
      pendingLink,
      clearPendingLink,
      signOut,
      createHostCode,
      renameHost,
      removeHost,
    }),
    [servers, routes, isLoaded, refreshRoutes, hub, hubError, enroll, pendingLink, clearPendingLink, signOut, createHostCode, renameHost, removeHost],
  );

  return (
    <ServersContext.Provider value={value}>{children}</ServersContext.Provider>
  );
}

export function useServers(): ServersValue {
  const value = useContext(ServersContext);
  if (value === null) {
    throw new Error('useServers requires a <ServerConfigProvider>');
  }
  return value;
}

/**
 * Ruta viva de un host concreto. Es lo que necesita cualquier pantalla que ya
 * sabe con qué sesión trabaja: la sesión trae su `serverId` y de ahí sale a
 * quién hay que pedirle los datos.
 *
 * `baseUrl` vacío significa que ese host está desconectado del hub.
 */
export function useRouteFor(serverId: string): {
  baseUrl: string;
  token: string;
} {
  const { routes } = useServers();
  const route = routes[serverId];
  return { baseUrl: route?.baseUrl ?? '', token: route?.token ?? '' };
}
