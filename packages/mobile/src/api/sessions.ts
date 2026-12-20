import { ServerError, requestJson } from './client';
import type { HealthResponse, SessionSummary } from './types';
import { ownText } from '../lib/ownText';

function asRecord(value: unknown): Record<string, unknown> | null {
  return typeof value === 'object' && value !== null
    ? (value as Record<string, unknown>)
    : null;
}

function basename(path: string): string {
  const segments = path.split('/').filter(segment => segment.length > 0);
  return segments[segments.length - 1] ?? path;
}

function toSessionSummary(
  value: unknown,
  serverId: string,
): SessionSummary | null {
  const raw = asRecord(value);
  if (raw === null) {
    return null;
  }

  const { id, name, cwd, updated_at: updatedAt } = raw;
  if (typeof id !== 'string' || typeof name !== 'string') {
    return null;
  }

  const cwdText = typeof cwd === 'string' ? cwd : '';
  const updated = typeof updatedAt === 'number' ? updatedAt : 0;

  return {
    id,
    serverId,
    key: `${serverId}:${id}`,
    name,
    cwd: cwdText,
    folder: basename(cwdText),
    updatedAt: updated,
    lastSentAt:
      typeof raw.last_sent_at === 'number' ? raw.last_sent_at : updated,
    lastSentText:
      typeof raw.last_sent_text === 'string'
        ? ownText(raw.last_sent_text)
        : null,
    isOpen: raw.status === 'open',
    isRunning: raw.runtime_status === 'running',
    provider: typeof raw.provider === 'string' ? raw.provider : null,
    model: typeof raw.model === 'string' ? raw.model : null,
    defaultModel:
      typeof raw.provider_default_model === 'string'
        ? raw.provider_default_model
        : null,
    permissionMode:
      typeof raw.permission_mode === 'string' ? raw.permission_mode : null,
    disposableTtlMs:
      typeof raw.disposable_ttl_ms === 'number' ? raw.disposable_ttl_ms : null,
  };
}

export function fetchHealth(baseUrl: string): Promise<HealthResponse> {
  return requestJson(baseUrl, '/health', body => {
    const raw = asRecord(body);
    if (
      raw === null ||
      typeof raw.status !== 'string' ||
      typeof raw.sessions !== 'number'
    ) {
      throw new ServerError('Unexpected response from /health');
    }
    return { status: raw.status, sessions: raw.sessions };
  });
}

/** Lo que hay que decidir para abrir una sesión. */
export interface NewSession {
  readonly cwd: string;
  /** Vacío deja que el bridge la numere («Session 12»). */
  readonly name: string;
  readonly provider: string;
  /** `null` = el modelo por defecto del proveedor. */
  readonly model: string | null;
  /** El bridge archiva la sesión después de este tiempo sin actividad. */
  readonly disposableTtlMs?: number;
}

/**
 * Abre una sesión en esa máquina y devuelve la fila ya lista para la lista.
 *
 * El bridge arranca el proveedor de forma síncrona, así que un 503 aquí
 * significa que el CLI no existe o no pudo lanzarse — no un fallo de red.
 */
export function createSession(
  baseUrl: string,
  token: string,
  serverId: string,
  draft: NewSession,
): Promise<SessionSummary> {
  return requestJson(
    baseUrl,
    '/sessions',
    body => {
      const session = toSessionSummary(body, serverId);
      if (session === null) {
        throw new ServerError('The server did not return the created session');
      }
      return session;
    },
    token,
    {
      method: 'POST',
      // Crear arranca el proceso del proveedor; con 8 s un host ocupado daba
      // la creación por fallida aunque la sesión sí quedaba creada (en blanco).
      timeoutMs: 30_000,
      body: {
        cwd: draft.cwd,
        // Campos vacíos fuera: el bridge distingue ausente de cadena vacía y
        // mandar `name: ''` le quitaría su propio nombre por defecto.
        ...(draft.name.length > 0 ? { name: draft.name } : {}),
        provider: draft.provider,
        ...(draft.model !== null ? { model: draft.model } : {}),
        ...(draft.disposableTtlMs !== undefined
          ? { disposable_ttl_ms: draft.disposableTtlMs }
          : {}),
      },
    },
  );
}

export function renameSession(
  baseUrl: string,
  token: string,
  sessionId: string,
  name: string,
): Promise<void> {
  return requestJson(
    baseUrl,
    `/sessions/${encodeURIComponent(sessionId)}/update`,
    () => undefined,
    token,
    { method: 'POST', body: { name } },
  );
}

/**
 * «Conservar» una desechable: deja de expirar, sale de la carpeta de
 * desechables y queda como cualquier otra sesión, con su nombre definitivo.
 */
export function keepSession(
  baseUrl: string,
  token: string,
  sessionId: string,
  name: string,
): Promise<void> {
  return requestJson(
    baseUrl,
    `/sessions/${encodeURIComponent(sessionId)}/update`,
    () => undefined,
    token,
    { method: 'POST', body: { disposable: false, name } },
  );
}

/**
 * Archivar es reversible: solo cambia `status`. El mismo endpoint sirve para
 * desarchivar pasando `'open'`.
 */
export function setSessionStatus(
  baseUrl: string,
  token: string,
  sessionId: string,
  status: 'open' | 'archived',
): Promise<void> {
  return requestJson(
    baseUrl,
    `/sessions/${encodeURIComponent(sessionId)}/update`,
    () => undefined,
    token,
    { method: 'POST', body: { status } },
  );
}

/**
 * Borra la sesión del bridge. Sin `?purge=1`, el historial en disco se
 * conserva — se elige a propósito el menos destructivo de los dos.
 */
export function deleteSession(
  baseUrl: string,
  token: string,
  sessionId: string,
): Promise<void> {
  return requestJson(
    baseUrl,
    `/sessions/${encodeURIComponent(sessionId)}/delete`,
    () => undefined,
    token,
    { method: 'POST' },
  );
}

/**
 * Las sesiones activas por actividad reciente, como un chat; las archivadas
 * solo si se piden. Un bridge que no conoce el filtro las manda todas: por eso
 * se aplica también aquí.
 */
export function fetchSessions(
  baseUrl: string,
  token: string,
  serverId: string,
  status: 'open' | 'archived' | 'all' = 'open',
): Promise<SessionSummary[]> {
  return requestJson(
    baseUrl,
    status === 'all' ? '/sessions' : `/sessions?status=${status}`,
    body =>
      parseSessionList(body, serverId).filter(
        session => status === 'all' || session.isOpen === (status === 'open'),
      ),
    token,
  );
}

/** Una sesión por su id: primero entre las activas, luego entre las archivadas. */
export async function fetchSession(
  baseUrl: string,
  token: string,
  serverId: string,
  sessionId: string,
): Promise<SessionSummary | null> {
  for (const status of ['open', 'archived'] as const) {
    const list = await fetchSessions(baseUrl, token, serverId, status);
    const found = list.find(session => session.id === sessionId);
    if (found !== undefined) {
      return found;
    }
  }
  return null;
}

/** La lista de `/sessions` o la de `/mobile/home`, que traen la misma forma. */
export function parseSessionList(
  body: unknown,
  serverId: string,
): SessionSummary[] {
  if (!Array.isArray(body)) {
    throw new ServerError('Unexpected response from /sessions');
  }
  // Una sesión malformada se descarta sin tumbar la lista entera.
  return body
    .map(item => toSessionSummary(item, serverId))
    .filter((session): session is SessionSummary => session !== null)
    .sort((a, b) => b.updatedAt - a.updatedAt);
}

export interface ServerFetch {
  readonly id: string;
  readonly baseUrl: string;
  readonly token: string;
}

export interface MergedSessions {
  readonly sessions: SessionSummary[];
  /** Ids de los servidores que no contestaron, para poder avisarlo. */
  readonly failed: string[];
}

/**
 * Pide a todos los servidores a la vez y funde el resultado en una sola lista
 * ordenada por actividad.
 *
 * Un servidor caído no puede tumbar la pantalla entera: cada petición se
 * resuelve por separado y las que fallen solo aportan su id a `failed`.
 */
export async function fetchAllSessions(
  targets: ServerFetch[],
  /** Quién trae la lista de una máquina; el Home usa `/mobile/home`. */
  fetchOne: (
    baseUrl: string,
    token: string,
    serverId: string,
  ) => Promise<SessionSummary[]> = fetchSessions,
): Promise<MergedSessions> {
  const results = await Promise.all(
    targets.map(async target => {
      if (target.baseUrl.length === 0) {
        return { id: target.id, sessions: null };
      }
      try {
        return {
          id: target.id,
          sessions: await fetchOne(target.baseUrl, target.token, target.id),
        };
      } catch {
        return { id: target.id, sessions: null };
      }
    }),
  );

  const sessions: SessionSummary[] = [];
  const failed: string[] = [];
  for (const result of results) {
    if (result.sessions === null) {
      failed.push(result.id);
    } else {
      sessions.push(...result.sessions);
    }
  }
  sessions.sort((a, b) => b.updatedAt - a.updatedAt);
  return { sessions, failed };
}
