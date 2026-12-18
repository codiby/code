/**
 * Remotes: the other bridges this one knows about (SSH hosts and WSL
 * distros). List, add, edit, remove and test them, and list or install WSL
 * distros as remotes. Coordination between hosts goes through the hub (network/hub-remotes.ts).
 */

import {
  handleAddRemote, handleInstallWsl, handleListRemotes, handleListWslDistros,
  handleRemoveRemote, handleTestRemote, handleUpdateRemote,
} from '../../handlers/remotes';
import { alias, createRouter, type Ctx, type Router } from '../router';

/** What this router needs from index.ts. */
export interface RemotesDeps {
  broadcastRemoteList(): void;
  broadcastSessionList(): void;
}

export function createRemotesRouter(deps: RemotesDeps): Router {
  const router = createRouter();

  router.get('/remotes', () => handleListRemotes());
  router.post('/remotes', async (c) => {
    const resp = await handleAddRemote(c.req.raw);
    deps.broadcastRemoteList();
    return resp;
  });

  // Static paths before `/remotes/:id/...`.
  router.get('/remotes/wsl/distros', () => handleListWslDistros());
  router.post('/remotes/wsl/install', async (c) => {
    const resp = await handleInstallWsl(c.req.raw);
    deps.broadcastRemoteList();
    return resp;
  });

  const update = async (c: Ctx) => {
    const resp = await handleUpdateRemote(c.req.param('id')!, c.req.raw);
    deps.broadcastRemoteList();
    return resp;
  };
  router.post('/remotes/:id/update', update);
  alias(router, 'PATCH /remotes/:id', 'POST /remotes/:id/update', update);

  const remove = async (c: Ctx) => {
    const resp = await handleRemoveRemote(c.req.param('id')!);
    deps.broadcastRemoteList();
    deps.broadcastSessionList();
    return resp;
  };
  router.post('/remotes/:id/delete', remove);
  alias(router, 'DELETE /remotes/:id', 'POST /remotes/:id/delete', remove);

  router.post('/remotes/:id/test', (c) => handleTestRemote(c.req.param('id')));

  return router;
}
