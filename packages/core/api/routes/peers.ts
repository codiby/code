/**
 * Peers: the bridge-to-bridge protocol between hosts linked to the same hub
 * (docs/hub.md, phase 6): project replication and remote MCP tool calls.
 * Callers reach them through the hub (network/hub-remotes.ts maps their
 * `/peer/*` calls here); SSH pairing is gone.
 */

import { corsHeaders } from '../../config/config';
import { executeLocalMcpTool } from '../../mcp/mcp';
import { getHostIdentity } from '../../network/host-identity';
import { createPeerHandler } from '../../network/peer-protocol';
import { peerReceipts } from '../../network/peers';
import { handlePeerProjects } from '../../projects/sync';
import { createRouter, type Router } from '../router';

export function createPeersRouter(): Router {
  const router = createRouter();

  // Bridge-to-bridge for hosts linked to the same hub (network/hub-remotes.ts):
  // the hub authenticated the caller and this host's permissions apply
  // (scope write); there is no SSH pairing to check.
  router.post('/hub/peer/projects', async (c) => {
    if (!c.get('viaHub')) return Response.json({ error: 'Only through the hub' }, { status: 403, headers: corsHeaders });
    const body = await c.req.raw.json() as { protocolVersion?: number; targetHostId?: string };
    const local = getHostIdentity();
    if (body.protocolVersion !== local.protocolVersion || body.targetHostId !== local.hostId) {
      return Response.json({ error: 'Target host identity mismatch or incompatible protocol' }, { status: 409, headers: corsHeaders });
    }
    return Response.json(handlePeerProjects(body as Parameters<typeof handlePeerProjects>[0]), { headers: corsHeaders });
  });

  router.post('/hub/peer/tools', async (c) => {
    if (!c.get('viaHub')) return Response.json({ error: 'Only through the hub' }, { status: 403, headers: corsHeaders });
    // The peer handler expects a loopback socket; the hub link is in-process.
    return createPeerHandler(getHostIdentity, peerReceipts, executeLocalMcpTool)(c.req.raw, '127.0.0.1');
  });

  return router;
}
