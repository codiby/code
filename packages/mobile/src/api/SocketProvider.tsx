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
import { OPEN_SESSIONS_QUERY, toSocketUrl } from './client';
import { onNetworkChange } from './network';
import { useAppActive } from './useAppActive';
import { closeAllDirect, directFor } from '../p2p/manager';
import { useServers } from '../config/ServerConfigContext';

export type SocketStatus = 'connecting' | 'open' | 'closed';

/** Trama sintética que el proveedor inyecta al reconectar. */
export const RECONNECTED = '__reconnected';

export type Frame = Record<string, unknown>;

/** Recibe todas las tramas de un servidor; cada consumidor filtra lo suyo. */
export type FrameListener = (serverId: string, frame: Frame) => void;

export interface SocketApi {
  /** Idempotente. La suscripción se recuerda y se repite al reconectar. */
  readonly subscribe: (
    serverId: string,
    sessionId: string,
    resend?: boolean,
    /**
     * Pide el historial en la respuesta. Por defecto no: el bridge contesta a
     * cada `subscribe` con hasta 200 mensajes, y el Home suscribe todas las
     * sesiones activas — eran megas por el Funnel en cada arranque.
     */
    full?: boolean,
  ) => void;
  readonly addListener: (listener: FrameListener) => () => void;
  readonly send: (serverId: string, payload: unknown) => boolean;
  readonly statusOf: (serverId: string) => SocketStatus;
  /** Suscrita y con el socket abierto: lo que enciende el indicador. */
  readonly isLive: (serverId: string, sessionId: string) => boolean;
  /** Cambia cuando alguna suscripción o estado cambia, para repintar. */
  readonly revision: number;
}

const SocketContext = createContext<SocketApi | null>(null);

const MAX_BACKOFF_MS = 15_000;

/**
 * Suscripción sin historial: el `session_state` trae estado, permiso pendiente
 * y total de mensajes, pero no los mensajes ni los parciales. Es lo único que
 * necesita el Home para el punto de «en vivo».
 */
function liteSubscribe(sessionId: string): string {
  return JSON.stringify({ type: 'subscribe', sessionId, state: false });
}

/**
 * Un socket por servidor, vivo mientras la app lo esté.
 *
 * Antes había dos y uno era efímero: el Home mantenía el suyo y cada chat abría
 * el propio, lo saludaba y lo tiraba al salir. Entrar a una conversación
 * costaba un apretón de manos entero antes de recibir nada, y salir tiraba
 * suscripciones que en un minuto harían falta otra vez.
 *
 * Ahora la conexión es del servidor, no de la pantalla, y las suscripciones se
 * acumulan a medida que abres sesiones. Volver a un chat ya no conecta nada.
 */
export function SocketProvider({ children }: { children: ReactNode }) {
  const { routes } = useServers();
  // En segundo plano no hay sockets: Phone access mantiene vivo el proceso y,
  // con ellos abiertos, la app seguía bajando las respuestas de todas las
  // sesiones con la pantalla apagada.
  const active = useAppActive();

  const sockets = useRef(new Map<string, WebSocket>());
  const timers = useRef(new Map<string, ReturnType<typeof setTimeout>>());
  const attempts = useRef(new Map<string, number>());
  /** serverId → `${baseUrl}|${token}` currently wired on that socket. */
  const wiredKeys = useRef(new Map<string, string>());
  const latestTargets = useRef(
    new Map<string, { readonly baseUrl: string; readonly token: string; readonly path: string }>(),
  );
  /** Incremented whenever the provider suspends or unmounts to ignore stale callbacks. */
  const lifecycleEpoch = useRef(0);
  const networkDown = useRef(false);
  /** serverId → sesiones que hay que (re)suscribir en cuanto abra. */
  const subscriptions = useRef(new Map<string, Set<string>>());
  const listeners = useRef(new Set<FrameListener>());
  const statuses = useRef(new Map<string, SocketStatus>());
  const [revision, setRevision] = useState(0);

  const bump = useCallback(() => setRevision(value => value + 1), []);

  const setStatus = useCallback(
    (serverId: string, status: SocketStatus) => {
      statuses.current.set(serverId, status);
      bump();
    },
    [bump],
  );

  const drop = useCallback((serverId: string) => {
    const timer = timers.current.get(serverId);
    if (timer !== undefined) {
      clearTimeout(timer);
      timers.current.delete(serverId);
    }
    const socket = sockets.current.get(serverId);
    if (socket !== undefined) {
      socket.onopen = null;
      socket.onmessage = null;
      socket.onclose = null;
      socket.onerror = null;
      socket.close();
      sockets.current.delete(serverId);
    }
    wiredKeys.current.delete(serverId);
    statuses.current.delete(serverId);
  }, []);

  const connect = useCallback(
    (serverId: string, baseUrl: string, token: string, epoch: number, path = '') => {
      if (epoch !== lifecycleEpoch.current) {
        return;
      }
      const key = `${baseUrl}|${token}|${path}`;
      wiredKeys.current.set(serverId, key);
      // Over the host's direct channel when it is up, else through the hub.
      const direct = directFor(baseUrl);
      const socket = direct !== null
        ? (direct.openSocket('/ws', OPEN_SESSIONS_QUERY) as unknown as WebSocket)
        : new WebSocket(toSocketUrl(baseUrl, token));
      sockets.current.set(serverId, socket);
      setStatus(serverId, 'connecting');

      socket.onopen = () => {
        if (epoch !== lifecycleEpoch.current || sockets.current.get(serverId) !== socket) {
          return;
        }
        attempts.current.set(serverId, 0);
        setStatus(serverId, 'open');
        // Se repiten TODAS las suscripciones acumuladas: el bridge las guarda
        // por conexión, así que una reconexión las pierde todas.
        for (const sessionId of subscriptions.current.get(serverId) ?? []) {
          socket.send(liteSubscribe(sessionId));
        }
        for (const listener of listeners.current) {
          listener(serverId, { type: RECONNECTED });
        }
      };

      socket.onmessage = event => {
        if (typeof event.data !== 'string') {
          return;
        }
        let payload: unknown;
        try {
          payload = JSON.parse(event.data);
        } catch {
          return;
        }
        if (typeof payload !== 'object' || payload === null) {
          return;
        }
        for (const listener of listeners.current) {
          listener(serverId, payload as Frame);
        }
      };

      socket.onclose = () => {
        if (epoch !== lifecycleEpoch.current || sockets.current.get(serverId) !== socket) {
          return;
        }
        setStatus(serverId, 'closed');
        const attempt = attempts.current.get(serverId) ?? 0;
        attempts.current.set(serverId, attempt + 1);
        timers.current.set(
          serverId,
          setTimeout(
            () => connect(serverId, baseUrl, token, epoch, path),
            Math.min(1000 * 2 ** attempt, MAX_BACKOFF_MS),
          ),
        );
      };
      socket.onerror = () => socket.close();
    },
    [setStatus],
  );

  // Las rutas cambian de identidad en cada render del proveedor; solo su
  // contenido debe provocar reconexión.
  // The path is part of the key: a direct channel opening (or dropping)
  // rewires that host's socket onto it (or back onto the hub).
  const wiring = Object.values(routes)
    .filter(route => route.baseUrl.length > 0)
    .map(route => `${route.server.id}|${route.baseUrl}|${route.token}|${route.path ?? ''}`)
    .sort()
    .join(';');

  // Lifecycle effect: only tears down all sockets on background / unmount, and
  // listens for OS network changes while active.
  useEffect(() => {
    const openSockets = sockets.current;
    const openTimers = timers.current;
    const openAttempts = attempts.current;
    const openWired = wiredKeys.current;
    if (!active) {
      return;
    }
    const epoch = ++lifecycleEpoch.current;
    networkDown.current = false;

    // Al cambiar de red los sockets viajan por la anterior y pueden tardar en
    // darse cuenta de que murieron: se abren de nuevo al momento. Si además
    // cambia la ruta (local ↔ remota), el sondeo la corrige y el efecto de
    // reconciliación reconecta solo ese host.
    const offNetwork = onNetworkChange(transport => {
      if (epoch !== lifecycleEpoch.current) {
        return;
      }
      networkDown.current = transport === 'none';
      // Direct channels ran over the old network: drop them before rewiring,
      // or the sockets would reconnect onto a dead path. They are retried.
      closeAllDirect();
      for (const [serverId, target] of latestTargets.current) {
        drop(serverId);
        openAttempts.set(serverId, 0);
        if (transport !== 'none') {
          connect(serverId, target.baseUrl, target.token, epoch, target.path);
        }
      }
    });

    // Pasar a segundo plano desmonta todo aquí (`active` cambia) y volver lo
    // abre de cero, con los intentos en cero y las suscripciones repetidas en
    // el `onopen`. Eso también cubre lo que antes resolvía un reinicio al
    // volver: Android deja sockets medio abiertos al bloquear la pantalla.
    return () => {
      lifecycleEpoch.current += 1;
      offNetwork();
      const ids = new Set([
        ...openSockets.keys(),
        ...openTimers.keys(),
        ...openWired.keys(),
      ]);
      for (const serverId of ids) {
        drop(serverId);
        openAttempts.set(serverId, 0);
      }
    };
  }, [active, drop, connect]);

  // Reconciliation effect: only touches hosts whose route or token changed, so
  // another host going online/offline never drops stable sockets.
  useEffect(() => {
    if (!active) {
      return;
    }
    const epoch = lifecycleEpoch.current;
    const targets = new Map(
      wiring
        .split(';')
        .filter(chunk => chunk.length > 0)
        .map(chunk => {
          const [id, baseUrl, token, path] = chunk.split('|');
          return [id ?? '', { baseUrl: baseUrl ?? '', token: token ?? '', path: path ?? '' }] as const;
        }),
    );
    latestTargets.current = targets;

    const existingIds = new Set([
      ...sockets.current.keys(),
      ...timers.current.keys(),
      ...wiredKeys.current.keys(),
    ]);
    for (const serverId of existingIds) {
      const target = targets.get(serverId);
      const nextKey = target ? `${target.baseUrl}|${target.token}|${target.path}` : undefined;
      if (nextKey === undefined || wiredKeys.current.get(serverId) !== nextKey) {
        drop(serverId);
        attempts.current.set(serverId, 0);
      }
    }

    if (networkDown.current) {
      return;
    }

    for (const [serverId, target] of targets) {
      const nextKey = `${target.baseUrl}|${target.token}|${target.path}`;
      if (wiredKeys.current.get(serverId) !== nextKey) {
        connect(serverId, target.baseUrl, target.token, epoch, target.path);
      }
    }
  }, [wiring, active, drop, connect]);

  const subscribe = useCallback(
    /**
     * `resend` repite la trama aunque la sesión ya estuviera suscrita.
     *
     * El bridge contesta a cada `subscribe` con un `session_state`, y ahí es
     * donde viaja el permiso pendiente. Como el Home suscribe todo para el
     * indicador de «en vivo», al abrir un chat la suscripción ya existía y el
     * atajo de aquí se comía la respuesta: una petición de permiso levantada
     * antes de entrar quedaba invisible, y el chat no la enseñaba nunca.
     */
    (serverId: string, sessionId: string, resend = false, full = false) => {
      let owned = subscriptions.current.get(serverId);
      if (owned === undefined) {
        owned = new Set();
        subscriptions.current.set(serverId, owned);
      }
      const isNew = !owned.has(sessionId);
      if (!isNew && !resend) {
        return;
      }
      owned.add(sessionId);
      const socket = sockets.current.get(serverId);
      if (socket !== undefined && socket.readyState === WebSocket.OPEN) {
        socket.send(
          full
            ? JSON.stringify({ type: 'subscribe', sessionId })
            : liteSubscribe(sessionId),
        );
      }
      // Solo cuando la suscripción es nueva. Un reenvío no cambia quién está
      // en vivo, y avisar igualmente recreaba el valor del contexto, que
      // relanzaba el efecto que llama aquí: bucle infinito y la app caída.
      if (isNew) {
        bump();
      }
    },
    [bump],
  );

  const addListener = useCallback((listener: FrameListener) => {
    listeners.current.add(listener);
    return () => {
      listeners.current.delete(listener);
    };
  }, []);

  const send = useCallback((serverId: string, payload: unknown) => {
    const socket = sockets.current.get(serverId);
    if (socket === undefined || socket.readyState !== WebSocket.OPEN) {
      return false;
    }
    socket.send(JSON.stringify(payload));
    return true;
  }, []);

  const statusOf = useCallback(
    (serverId: string) => statuses.current.get(serverId) ?? 'closed',
    [],
  );

  const isLive = useCallback(
    (serverId: string, sessionId: string) =>
      statuses.current.get(serverId) === 'open' &&
      (subscriptions.current.get(serverId)?.has(sessionId) ?? false),
    [],
  );

  const value = useMemo<SocketApi>(
    () => ({ subscribe, addListener, send, statusOf, isLive, revision }),
    [subscribe, addListener, send, statusOf, isLive, revision],
  );

  return <SocketContext.Provider value={value}>{children}</SocketContext.Provider>;
}

export function useSockets(): SocketApi {
  const value = useContext(SocketContext);
  if (value === null) {
    throw new Error('useSockets requires a <SocketProvider>');
  }
  return value;
}
