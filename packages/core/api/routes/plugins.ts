/**
 * Plugins: sideloaded plugins (`~/.codiby/plugins/<id>/`). The manifest list
 * for the frontend loader, and the routes and static assets each plugin
 * registers.
 */

import { corsHeaders } from '../../config/config';
import * as pluginHost from '../../plugin-host/index';
import { createRouter, type Router } from '../router';

export function createPluginsRouter(): Router {
  const router = createRouter();

  router.get('/plugins', () => new Response(JSON.stringify(pluginHost.getPluginListEntries()), {
    headers: { 'Content-Type': 'application/json', ...corsHeaders },
  }));
  router.all('/plugins/*', async (c) => {
    const resp = await pluginHost.dispatch(c.req.raw, new URL(c.req.url));
    return resp ?? c.notFound();
  });

  return router;
}
