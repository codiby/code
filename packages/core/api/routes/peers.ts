/**
 * Peers: the bridge-to-bridge protocol a paired bridge calls. Project
 * replication and remote MCP tool calls. Paths are part of the inter-bridge
 * protocol, so they don't follow the semi-REST renames.
 */

import { corsHeaders } from '../../config/config';
import { executeLocalMcpTool } from '../../mcp/mcp';
import { getHostIdentity } from '../../network/host-identity';
import { pairings } from '../../network/pairings';
import { createPeerHandler } from '../../network/peer-protocol';
import { peerReceipts } from '../../network/peers';
import { handlePeerProjects } from '../../projects/sync';
import { loopbackOnly } from '../access';
import { peerAddress } from '../http';
import { createRouter, type Router } from '../router';

export function createPeersRouter(): Router {
  const router = createRouter();

  // Project replication. Same trust as /peer/tools: a real loopback/SSH
  // connection, a write pairing, and the sender's identity.
  router.post('/peer/projects', loopbackOnly('Peer operations require a local or SSH connection'), async (c) => {
    try {
      const body = await c.req.raw.json() as { protocolVersion?: number; targetHostId?: string; source?: { hostId?: string } };
      pairings.authorizeWrite(c.req.raw, body.source?.hostId);
      const local = getHostIdentity();
      if (body.protocolVersion !== local.protocolVersion || body.targetHostId !== local.hostId) {
        return Response.json({ error: 'Target host identity mismatch or incompatible protocol' }, { status: 409, headers: corsHeaders });
      }
      return Response.json(handlePeerProjects(body as Parameters<typeof handlePeerProjects>[0]), { headers: corsHeaders });
    } catch (error: any) {
      return Response.json({ error: error.message }, { status: 403, headers: corsHeaders });
    }
  });

  // The same two, for a host linked to the same hub (network/hub-remotes.ts):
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

  router.post('/peer/tools', async (c) => {
    const req = c.req.raw;
    try { pairings.authorize(req, await req.clone().json()); }
    catch (error: any) { return Response.json({ error: error.message }, { status: 403, headers: corsHeaders }); }
    return createPeerHandler(getHostIdentity, peerReceipts, executeLocalMcpTool)(req, peerAddress(c));
  });

  return router;
}
