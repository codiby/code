/**
 * MCP: CRUD over the MCP server entries in the agents' configs, and the
 * bridge's own MCP server (Streamable HTTP transport) at `/mcp`.
 */

import { corsHeaders } from '../../config/config';
import { handleAddMcpServer, handleListMcpServers, handleRemoveMcpServer } from '../../handlers/mcp-servers';
import { handleMcpRequest } from '../../mcp/mcp';
import { alias, createRouter, type Ctx, type Router } from '../router';

export function createMcpRouter(): Router {
  const router = createRouter();

  router.get('/mcp-servers', (c) => handleListMcpServers(new URL(c.req.url).searchParams.get('cwd')));
  router.post('/mcp-servers', (c) => handleAddMcpServer(c.req.raw));
  const remove = (c: Ctx) => {
    const url = new URL(c.req.url);
    const name = c.req.param('name')!; // Hono already URL-decodes path params.
    // A mistyped scope must not fall through to deleting from the user config.
    const scopeParam = url.searchParams.get('scope') ?? 'user';
    if (scopeParam !== 'user' && scopeParam !== 'project') return Response.json({ error: 'scope must be "user" or "project"' }, { status: 400, headers: corsHeaders });
    const scope = scopeParam;
    return handleRemoveMcpServer(name, scope, url.searchParams.get('cwd'));
  };
  router.post('/mcp-servers/:name/delete', remove);
  alias(router, 'DELETE /mcp-servers/:name', 'POST /mcp-servers/:name/delete', remove);

  // The bridge's own MCP server (Streamable HTTP transport) — all methods.
  router.all('/mcp', (c) => handleMcpRequest(c.req.raw));

  return router;
}
