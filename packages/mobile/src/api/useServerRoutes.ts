/**
 * La ruta viva de cada host. Desde el hub (docs/hub.md) ya no hay sondeo
 * local/remoto: un host en línea se alcanza por `<hub>/hosts/<id>/api`, y uno
 * desconectado no tiene ruta (`baseUrl` vacío) hasta que vuelva.
 */

import type { RoutePath, ServerEntry } from '../config/servers';

export interface ServerRoute {
  readonly server: ServerEntry;
  /** URL que hay que usar; vacía si el host está desconectado. */
  readonly baseUrl: string;
  readonly token: string;
  /** `null` si el host no está en línea. */
  readonly path: RoutePath | null;
  readonly latencyMs: number | null;
  readonly isProbing: boolean;
}

export type ServerRoutes = Readonly<Record<string, ServerRoute>>;

/**
 * Rutas a partir de los hosts: solo los que están en línea tienen URL. Con un
 * canal directo abierto (p2p/manager.ts) la ruta dice `direct`: la URL es la
 * misma y la capa de red decide por dónde va.
 */
export function routesFor(
  servers: readonly ServerEntry[],
  isLoading: boolean,
  isDirect: (hostId: string) => boolean = () => false,
): ServerRoutes {
  const routes: Record<string, ServerRoute> = {};
  for (const server of servers) {
    const online = server.status === 'online';
    routes[server.id] = {
      server,
      baseUrl: online ? server.baseUrl : '',
      token: server.token,
      path: online ? (isDirect(server.id) ? 'direct' : 'hub') : null,
      latencyMs: null,
      isProbing: isLoading && !online,
    };
  }
  return routes;
}
