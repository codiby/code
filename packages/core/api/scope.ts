/**
 * Host permissions for requests that arrive through the hub (docs/hub.md).
 *
 * Every route has a scope (api/openapi.ts `routeScope`); the host grants the
 * hub a set of permissions. A request from the hub runs only when the route
 * it reaches needs a scope the host grants. The scopes come from the same
 * route list and docs that build the OpenAPI spec, so a new route is covered
 * without a list to keep in step.
 */

import type { Hono } from 'hono';
import { listEndpoints, patternRegex, type HostScope, type RouteDocs } from './openapi';

/** What a host lets the hub do. `exec` stays off until signed approvals (phase 4). */
export interface HostPermissions {
  read: boolean;
  write: boolean;
  control: boolean;
  exec: boolean;
  terminals?: boolean;
}

export const DEFAULT_HOST_PERMISSIONS: HostPermissions = { read: true, write: true, control: true, exec: false, terminals: true };

/** Whether `permissions` cover a route that needs `scope`. `local` never is. */
export function hostAllows(permissions: HostPermissions, scope: HostScope): boolean {
  if (scope === 'local') return false;
  if (scope === 'terminals') return permissions.terminals !== false;
  return permissions[scope] === true;
}

export type ScopeLookup = (method: string, path: string) => HostScope | null;

/**
 * A lookup from a request's method and path to the scope of the route that
 * answers it, or null when no route does. Routes are tried in registration
 * order, like Hono does; an `ALL` route matches any method.
 */
export function scopeLookup(app: Hono<any>, docs: RouteDocs = {}): ScopeLookup {
  const table = listEndpoints(app, docs).map((ep) => ({
    method: ep.method,
    re: patternRegex(ep.path),
    scope: ep.scope,
  }));
  return (method, path) => {
    const m = method === 'HEAD' ? 'GET' : method;
    for (const row of table) {
      if (row.method !== 'ALL' && row.method !== m) continue;
      if (row.re.test(path)) return row.scope;
    }
    return null;
  };
}
