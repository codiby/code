/**
 * WhatsApp and Slack tools kept on this bridge (integrations/comms.ts): the
 * hub's agent bridge serves them, and the owner's hosts reach them through
 * the hub (`/hosts/:agent/api/comms/*`, mcp/hub-comms.ts) as if they were
 * their own MCP tools.
 */

import { corsHeaders } from '../../config/config';
import { COMMS_READ_TOOLS, isCommsToolName, localCommsTools, runCommsTool } from '../../integrations/comms';
import { createRouter, type Router } from '../router';

export function createCommsRouter(): Router {
  const router = createRouter();
  router.get('/comms/tools', () =>
    Response.json({ tools: localCommsTools(), reads: [...COMMS_READ_TOOLS] }, { headers: corsHeaders }));
  router.post('/comms/call', async (c) => {
    const body = (await c.req.json().catch(() => null)) as { name?: unknown; args?: unknown } | null;
    const name = typeof body?.name === 'string' ? body.name : '';
    if (!isCommsToolName(name) || !localCommsTools().some(t => t.name === name)) {
      return Response.json({ error: `No tool ${name || '(none)'} on this bridge` }, { status: 404, headers: corsHeaders });
    }
    const args = body?.args && typeof body.args === 'object' ? (body.args as Record<string, unknown>) : {};
    return Response.json(await runCommsTool(name, args), { headers: corsHeaders });
  });
  return router;
}
