import { NativeModules } from 'react-native';
import type { HomeSnapshot } from '../api/homeSnapshot';
import type { ServerRoutes } from '../api/useServerRoutes';
import type { ServerEntry } from '../config/servers';

/** Configuración mínima que usa el selector nativo, incluso con la app cerrada. */
export function shareTargetsConfig(
  servers: readonly ServerEntry[],
  routes: ServerRoutes = {},
): string {
  return JSON.stringify({
    version: 1,
    // Through the hub: one address per host. Offline hosts stay listed;
    // the native picker reports the error when the hub answers 503.
    servers: servers.flatMap(server => {
      const url = (routes[server.id]?.baseUrl || server.baseUrl).trim().replace(/\/+$/, '');
      return /^https?:\/\/[^/]+/.test(url)
        ? [{ id: server.id, name: server.name, color: server.color, token: server.token.trim(), urls: [url] }]
        : [];
    }),
  });
}

export async function syncShareTargets(
  servers: readonly ServerEntry[],
  routes: ServerRoutes = {},
): Promise<void> {
  const native = NativeModules.ShareTargets as
    | { configure: (config: string) => Promise<void> }
    | undefined;
  await native?.configure(shareTargetsConfig(servers, routes));
}

/** La misma foto del inicio; solo metadatos de chats activos, sin conversaciones. */
export function shareSessionsSnapshot(snapshot: HomeSnapshot): string {
  const pinned = new Set(snapshot.pinnedIds);
  return JSON.stringify(
    snapshot.sessions
      .filter(session => session.isOpen)
      .map(session => ({
        id: session.id,
        serverId: session.serverId,
        name: session.name,
        provider: session.provider,
        runtime_status: session.isRunning ? 'running' : 'idle',
        cwd: session.cwd,
        updated_at: session.updatedAt,
        pinned: pinned.has(session.key),
        pinOrder: snapshot.pinnedIds.indexOf(session.key),
        preview: snapshot.previews[session.key]?.text.slice(0, 160) ?? '',
      })),
  );
}

export async function syncShareSessions(snapshot: HomeSnapshot): Promise<void> {
  await NativeModules.ShareTargets?.cacheSessions?.(
    shareSessionsSnapshot(snapshot),
  );
}
