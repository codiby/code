import AsyncStorage from '@react-native-async-storage/async-storage';
import { useCallback, useEffect, useRef, useState } from 'react';

import type { RoutePath, ServerEntry } from '../config/servers';
import {
  currentTransport,
  evictIdleConnections,
  isPrivateUrl,
  onNetworkChange,
  type Transport,
} from './network';
import { useAppActive } from './useAppActive';

/** Por dónde entró cada servidor la última vez, para no empezar a ciegas. */
const LAST_ROUTES_KEY = 'codiby.last-routes';

/**
 * Cuánto se espera a la local antes de rendirse.
 *
 * Medido contra el sistema real: la LAN contesta en ~12 ms y el Funnel en
 * ~670 ms. 1,5 s deja margen de sobra para una red local lenta sin que la
 * pantalla se sienta colgada.
 */
const LOCAL_TIMEOUT_MS = 1_500;

/**
 * Per-attempt timeout for the remote route.
 *
 * A healthy Cloudflare / Funnel `/health` answers in ~150–400 ms; 3.5 s gives
 * plenty of slack on slow cellular while still leaving room to evict a stale
 * pooled HTTP/2 socket and retry once within ~7 s total.
 */
const REMOTE_TIMEOUT_MS = 3_500;

/**
 * Cada cuánto se reintenta la local cuando ya se cayó al respaldo. Solo con la
 * app al frente: en segundo plano nadie mira la ruta, y cada sonda despierta
 * el radio.
 */
export const RECHECK_MS = 30_000;

export interface ServerRoute {
  readonly server: ServerEntry;
  /** URL que hay que usar; vacía si no responde ninguna. */
  readonly baseUrl: string;
  readonly token: string;
  /** `null` mientras se prueba o si ninguna ruta contestó. */
  readonly path: RoutePath | null;
  readonly latencyMs: number | null;
  readonly isProbing: boolean;
}

export type ServerRoutes = Readonly<Record<string, ServerRoute>>;

/**
 * `/health` es pública, así que sirve de sonda sin arrastrar el token ni las
 * 607 sesiones de `/sessions` solo para saber si la máquina está viva.
 */
async function probe(
  url: string,
  timeoutMs: number,
  outerSignal?: AbortSignal,
): Promise<number | null> {
  if (url.length === 0 || outerSignal?.aborted) {
    return null;
  }
  const controller = new AbortController();
  const onOuterAbort = () => controller.abort();
  outerSignal?.addEventListener('abort', onOuterAbort, { once: true });
  const timer = setTimeout(() => controller.abort(), timeoutMs);
  const started = Date.now();
  try {
    const response = await fetch(`${url}/health`, {
      method: 'GET',
      signal: controller.signal,
    });
    return response.ok ? Date.now() - started : null;
  } catch {
    return null;
  } finally {
    clearTimeout(timer);
    outerSignal?.removeEventListener('abort', onOuterAbort);
  }
}

/**
 * Probes a remote URL, evicting idle pooled sockets and retrying once if the
 * first attempt fails. This recovers from a silently blackholed HTTP/2
 * connection on cellular NAT instead of dropping the host to Offline.
 */
async function probeRemote(
  url: string,
  timeoutMs: number,
  outerSignal?: AbortSignal,
  shouldRetry: () => boolean = () => true,
): Promise<number | null> {
  if (url.length === 0 || outerSignal?.aborted) {
    return null;
  }
  const first = await probe(url, timeoutMs, outerSignal);
  if (first !== null || outerSignal?.aborted || !shouldRetry()) {
    return first;
  }
  await evictIdleConnections();
  if (outerSignal?.aborted || !shouldRetry()) {
    return null;
  }
  return probe(url, timeoutMs, outerSignal);
}

async function resolve(
  server: ServerEntry,
  transport: Transport = 'unknown',
  outerSignal?: AbortSignal,
): Promise<{ baseUrl: string; path: RoutePath | null; latencyMs: number | null }> {
  const local = server.localUrl;
  const remote = server.remoteUrl;

  // Con datos móviles una IP de la LAN no contesta: esperar su 1,5 s solo
  // retrasaba el respaldo. Si no hay respaldo, se prueba igual.
  if (server.mode === 'auto' && transport === 'cellular' && isPrivateUrl(local) && remote.length > 0) {
    const ms = await probeRemote(remote, REMOTE_TIMEOUT_MS, outerSignal);
    return { baseUrl: ms === null ? '' : remote, path: ms === null ? null : 'remote', latencyMs: ms };
  }

  if (server.mode === 'local') {
    const ms = await probe(local, LOCAL_TIMEOUT_MS, outerSignal);
    return { baseUrl: ms === null ? '' : local, path: ms === null ? null : 'local', latencyMs: ms };
  }
  if (server.mode === 'remote') {
    const ms = await probeRemote(remote, REMOTE_TIMEOUT_MS, outerSignal);
    return { baseUrl: ms === null ? '' : remote, path: ms === null ? null : 'remote', latencyMs: ms };
  }

  // Las dos salen a la vez. En cadena, una local muerta costaba su 1,5 s
  // completo ANTES de empezar siquiera a preguntar por el respaldo: hasta 7,5 s
  // mirando una pantalla vacía. En paralelo el total es el del más lento de los
  // dos, no la suma.
  let localWon = false;
  const localPromise = probe(local, LOCAL_TIMEOUT_MS, outerSignal);
  const remotePromise = probeRemote(
    remote,
    REMOTE_TIMEOUT_MS,
    outerSignal,
    () => !localWon,
  );

  // Se espera a la local antes de mirar la otra, pero ambas ya están en vuelo:
  // cuando la local falla, la respuesta del respaldo suele estar lista.
  const localMs = await localPromise;
  if (localMs !== null) {
    localWon = true;
    return { baseUrl: local, path: 'local', latencyMs: localMs };
  }
  const remoteMs = await remotePromise;
  if (remoteMs !== null) {
    return { baseUrl: remote, path: 'remote', latencyMs: remoteMs };
  }
  return { baseUrl: '', path: null, latencyMs: null };
}

/**
 * Resuelve por qué ruta se entra a cada servidor y lo mantiene al día.
 *
 * En `auto` se reintenta la local cada 30 s aunque el respaldo funcione: si no,
 * llegar a casa te dejaría gastando datos móviles el resto del día.
 */
export function useServerRoutes(
  servers: ServerEntry[],
  enabled: boolean,
): { routes: ServerRoutes; refresh: () => void } {
  const [routes, setRoutes] = useState<ServerRoutes>({});
  const [nonce, setNonce] = useState(0);

  const refresh = useCallback(() => setNonce(value => value + 1), []);

  // La firma resume lo que obliga a volver a sondear. El token no entra: no
  // cambia si la máquina responde, y meterlo forzaría un sondeo por tecla
  // mientras lo pegas en Ajustes.
  const signature = servers
    .map(s => `${s.id}|${s.localUrl}|${s.remoteUrl}|${s.mode}`)
    .join(';');

  const serversRef = useRef(servers);
  serversRef.current = servers;
  // Al volver al frente el efecto corre de nuevo y sondea enseguida: la red
  // pudo cambiar mientras la app estaba cerrada.
  const active = useAppActive();

  useEffect(() => {
    if (!enabled || !active) {
      return;
    }
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout> | null = null;
    let runController: AbortController | null = null;
    // Un sondeo empezado en la red anterior puede terminar después del nuevo:
    // solo cuenta el último que se lanzó.
    let generation = 0;

    /**
     * Arranca con la ruta que funcionó la última vez, sin esperar a la sonda.
     *
     * Sondear cuesta un viaje de ida y vuelta antes de poder pedir la primera
     * sesión, y en el caso normal —misma red que la última vez— ese viaje solo
     * confirma lo que ya sabíamos. Se apuesta por lo recordado y se deja que la
     * sonda corrija en segundo plano si la apuesta era mala.
     */
    const optimistic = async () => {
      let remembered: Record<string, RoutePath> = {};
      try {
        const raw = await AsyncStorage.getItem(LAST_ROUTES_KEY);
        const parsed: unknown = raw === null ? null : JSON.parse(raw);
        if (typeof parsed === 'object' && parsed !== null) {
          remembered = parsed as Record<string, RoutePath>;
        }
      } catch {
        // Sin memoria se sondea a ciegas, como antes.
      }
      if (cancelled) {
        return;
      }
      setRoutes(previous => {
        const next: Record<string, ServerRoute> = { ...previous };
        for (const server of serversRef.current) {
          const existing = next[server.id];
          if (existing?.baseUrl || existing?.isProbing === false) {
            continue;
          }
          const path = server.mode === 'auto' ? remembered[server.id] : server.mode;
          const url = path === 'remote' ? server.remoteUrl : server.localUrl;
          if (path === undefined || url.length === 0) {
            continue;
          }
          next[server.id] = {
            server,
            baseUrl: url,
            token: server.token,
            path,
            latencyMs: null,
            isProbing: true,
          };
        }
        return next;
      });
    };

    const run = async () => {
      const mine = ++generation;
      runController?.abort();
      const controller = new AbortController();
      runController = controller;
      const current = serversRef.current;

      setRoutes(previous => {
        const next: Record<string, ServerRoute> = {};
        for (const server of current) {
          const before = previous[server.id];
          next[server.id] = {
            server,
            baseUrl: before?.baseUrl ?? '',
            token: server.token,
            path: before?.path ?? null,
            latencyMs: before?.latencyMs ?? null,
            isProbing: true,
          };
        }
        return next;
      });

      // Each host publishes its own result as soon as it answers so an offline
      // peer waiting out its timeout never holds back healthy hosts.
      const transport = await currentTransport();
      if (cancelled || mine !== generation) {
        return;
      }
      const results = await Promise.all(
        current.map(async server => {
          const resolved = await resolve(server, transport, controller.signal);
          if (!cancelled && mine === generation) {
            setRoutes(previous => ({
              ...previous,
              [server.id]: {
                server,
                baseUrl: resolved.baseUrl,
                token: server.token,
                path: resolved.path,
                latencyMs: resolved.latencyMs,
                isProbing: false,
              },
            }));
          }
          return { server, ...resolved };
        }),
      );
      if (cancelled || mine !== generation) {
        return;
      }

      // Se guarda la ruta ganadora para que el próximo arranque no empiece a
      // ciegas. Solo las que respondieron: recordar un fallo no sirve de nada.
      const won: Record<string, RoutePath> = {};
      for (const item of results) {
        if (item.path !== null) {
          won[item.server.id] = item.path;
        }
      }
      AsyncStorage.setItem(LAST_ROUTES_KEY, JSON.stringify(won)).catch(() => {
        // Perder la memoria solo cuesta una sonda en el próximo arranque.
      });

      timer = setTimeout(run, RECHECK_MS);
    };

    // Cambiar de red (Wi-Fi ↔ datos) es justo cuando la ruta deja de servir:
    // se vuelve a sondear al momento en vez de esperar los 30 s.
    const offNetwork = onNetworkChange(() => {
      if (cancelled) {
        return;
      }
      if (timer !== null) {
        clearTimeout(timer);
        timer = null;
      }
      run();
    });

    // La apuesta primero y la sonda a la vez: no se espera a la una para la
    // otra, así que la lista puede empezar a cargarse en el primer milisegundo.
    optimistic();
    run();
    return () => {
      cancelled = true;
      runController?.abort();
      offNetwork();
      if (timer !== null) {
        clearTimeout(timer);
      }
    };
  }, [signature, enabled, nonce, active]);

  return { routes, refresh };
}
