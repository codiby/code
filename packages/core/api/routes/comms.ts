/**
 * WhatsApp tools kept on this bridge (integrations/comms.ts): the
 * hub's agent bridge serves them, and the owner's hosts reach them through
 * the hub (`/hosts/:agent/api/comms/*`, mcp/hub-comms.ts) as if they were
 * their own MCP tools.
 */

import { corsHeaders } from '../../config/config';
import { COMMS_READ_TOOLS, fetchReceived, isCommsToolName, localCommsTools, runCommsTool, wacliConfigured } from '../../integrations/comms';
import { stageChunk } from '../../integrations/comms-media';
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
  // Files, for whatsapp_send_media and whatsapp_download_media.
  router.post('/comms/media', async (c) => {
    if (!wacliConfigured()) return Response.json({ error: 'WhatsApp is not set up on this bridge' }, { status: 404, headers: corsHeaders });
    try {
      const chunk = new Uint8Array(await c.req.raw.arrayBuffer());
      const received = stageChunk(c.req.query('upload') ?? '', Number(c.req.query('offset') ?? 0), chunk);
      return Response.json({ received }, { headers: corsHeaders });
    } catch (error) {
      return Response.json({ error: error instanceof Error ? error.message : String(error) }, { status: 400, headers: corsHeaders });
    }
  });
  router.get('/comms/media', async (c) => {
    const jid = c.req.query('jid');
    const id = c.req.query('id');
    if (!jid || !id) return Response.json({ error: 'jid and id are required' }, { status: 400, headers: corsHeaders });
    const file = await fetchReceived({ jid, id, account: c.req.query('account') });
    if (!file.ok) return Response.json({ error: file.reason }, { status: 404, headers: corsHeaders });
    return new Response(file.data as Uint8Array<ArrayBuffer>, { headers: { ...corsHeaders, 'content-type': file.mime } });
  });
  return router;
}
