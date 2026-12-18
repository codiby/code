import { hostBaseUrl, type HostStatus, type HubConfig, type HubHost } from './hub';

/**
 * Por dónde se llega a un host. Desde que todo pasa por el hub (docs/hub.md)
 * hay una sola ruta; el tipo queda para las pantallas que pintan el punto.
 */
export type RoutePath = 'hub' | 'direct';

/**
 * Un host enlazado al hub. Los da `GET /hosts` del hub; ya no se configuran a
 * mano en la app.
 */
export interface ServerEntry {
  /** El `hostId` que el hub le asignó. */
  readonly id: string;
  readonly name: string;
  /** Nombre de color de la paleta, para la etiqueta de cada fila. */
  readonly color: ServerColor;
  readonly status: HostStatus;
  /** `<hub>/hosts/<id>/api`: la API del host a través del hub. */
  readonly baseUrl: string;
  /** Token del dispositivo en el hub; vale para todos los hosts. */
  readonly token: string;
  /** Agentes que el host ofrece (`codiby --setup`); vacío si no lo dijo. */
  readonly providers: readonly string[];
  /** Llave del host, para comprobar su firma en el canal directo. */
  readonly publicKey?: string;
  /** El bridge del agente en el hub: ahí corre el chat directo. */
  readonly agent?: boolean;
}

export const SERVER_COLORS = [
  'green',
  'violet',
  'amber',
  'blue',
  'pink',
  'cyan',
] as const;

export type ServerColor = (typeof SERVER_COLORS)[number];

/** Mismos tonos que usa el escritorio para los remotes. */
export const SERVER_HEX: Record<ServerColor, string> = {
  green: '#15803d',
  violet: '#7c3aed',
  amber: '#b45309',
  blue: '#1d4ed8',
  pink: '#be185d',
  cyan: '#0e7490',
};

export function colorHex(color: string): string {
  return SERVER_HEX[color as ServerColor] ?? SERVER_HEX.green;
}

/**
 * Punto de estado de una ruta. Van como constantes y no como objeto en el JSX
 * porque un literal ahí dentro se recrea en cada render y además dispara
 * `react-native/no-inline-styles`.
 */
export const ROUTE_DOT = {
  local: { backgroundColor: '#10b981' },
  remote: { backgroundColor: '#f59e0b' },
  down: { backgroundColor: '#f43f5e' },
} as const;

export type RouteDotKey = keyof typeof ROUTE_DOT;

/** Traduce el estado de un host a la clave del punto y a su etiqueta. */
export function routeState(
  hasUrl: boolean,
  _path: RoutePath | null,
  isProbing: boolean,
  status?: HostStatus,
): { readonly dot: RouteDotKey; readonly label: string } {
  if (status === 'needs_update') {
    return { dot: 'remote', label: 'update' };
  }
  if (!hasUrl) {
    return { dot: 'down', label: isProbing ? 'connecting' : 'offline' };
  }
  return { dot: 'local', label: _path === 'direct' ? 'direct' : 'online' };
}

/** Para la línea de resumen: `ryzen9…ts.net:10000` en vez de la URL entera. */
export function shortUrl(url: string): string {
  const withoutScheme = url.replace(/^https?:\/\//, '');
  return withoutScheme.length > 30
    ? `${withoutScheme.slice(0, 14)}…${withoutScheme.slice(-14)}`
    : withoutScheme;
}

/** Color estable por host: el mismo id siempre cae en el mismo tono. */
export function colorFor(id: string): ServerColor {
  let hash = 0;
  for (let i = 0; i < id.length; i++) {
    // eslint-disable-next-line no-bitwise -- keep the hash a 32-bit integer
    hash = (hash * 31 + id.charCodeAt(i)) | 0;
  }
  return SERVER_COLORS[Math.abs(hash) % SERVER_COLORS.length]!;
}

/** Los hosts del hub como servidores de la app, por nombre. */
export function serversFromHosts(hub: Pick<HubConfig, 'url' | 'token'>, hosts: readonly HubHost[]): ServerEntry[] {
  return [...hosts]
    .sort((a, b) => a.name.localeCompare(b.name))
    .map(host => ({
      id: host.id,
      name: host.name,
      color: colorFor(host.id),
      status: host.status,
      baseUrl: hostBaseUrl(hub.url, host.id),
      token: hub.token,
      providers: host.providers,
      publicKey: host.publicKey,
      agent: host.agent,
    }));
}

function parseServer(value: unknown): ServerEntry | null {
  if (typeof value !== 'object' || value === null) {
    return null;
  }
  const raw = value as Record<string, unknown>;
  if (typeof raw.id !== 'string' || raw.id.length === 0 || typeof raw.baseUrl !== 'string') {
    return null;
  }
  const color = typeof raw.color === 'string' ? raw.color : '';
  const status = raw.status === 'online' || raw.status === 'needs_update' ? raw.status : 'offline';
  return {
    id: raw.id,
    name: typeof raw.name === 'string' ? raw.name : '',
    color: (SERVER_COLORS as readonly string[]).includes(color) ? (color as ServerColor) : colorFor(raw.id),
    status,
    baseUrl: raw.baseUrl,
    token: typeof raw.token === 'string' ? raw.token : '',
    providers: Array.isArray(raw.providers) ? raw.providers.filter((p): p is string => typeof p === 'string') : [],
  };
}

/**
 * La copia de los hosts que se guarda para quien corre sin la app abierta
 * (las respuestas desde una notificación). Se guarda sin token: ese vive en el
 * Keychain.
 */
export function parseServers(raw: string | null): ServerEntry[] | null {
  if (raw === null) {
    return null;
  }
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) {
      return null;
    }
    return parsed.map(parseServer).filter((item): item is ServerEntry => item !== null);
  } catch {
    return null;
  }
}

export function serializeServers(servers: readonly ServerEntry[]): string {
  return JSON.stringify(servers.map(server => ({ ...server, token: '' })));
}
