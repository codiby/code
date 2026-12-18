/**
 * Pairing: the trust between two bridges. List pairings, pair with a remote,
 * answer a remote's pairing steps, and unpair. Enrollment changes trust and
 * configuration, so everything but the list needs a real loopback/SSH
 * connection, not merely a localhost Host header or a mobile bearer token.
 */

import { corsHeaders } from '../../config/config';
import { pairingDefaults, pairings } from '../../network/pairings';
import { loopbackOnly } from '../access';
import { alias, createRouter, type Ctx, type Router } from '../router';

/** Pairing bodies are small JSON objects; anything else is refused before parsing. */
async function readPairingBody(req: Request): Promise<{ body: unknown } | { error: Response }> {
  if (!req.headers.get('content-type')?.startsWith('application/json')) return { error: new Response('JSON POST required', { status: 405 }) };
  const raw = await req.text();
  if (raw.length > 16_384) return { error: new Response('Pairing request too large', { status: 413 }) };
  return { body: JSON.parse(raw) };
}

export function createPairingRouter(): Router {
  const router = createRouter();
  const pairingGate = loopbackOnly('Pairing requires a local or SSH connection');

  router.get('/pairings', () => Response.json({ pairings: pairings.list(), defaults: pairingDefaults() }, { headers: corsHeaders }));

  router.post('/remotes/:id/pair', pairingGate, async (c) => {
    try {
      const read = await readPairingBody(c.req.raw);
      if ('error' in read) return read.error;
      return Response.json(await pairings.pair(c.req.param('id'), read.body as any), { headers: corsHeaders });
    } catch (error: any) { return Response.json({ error: error.message }, { status: 400, headers: corsHeaders }); }
  });

  router.post('/peer/pair/:step{prepare|configure|commit|cancel}', pairingGate, async (c) => {
    try {
      const read = await readPairingBody(c.req.raw);
      if ('error' in read) return read.error;
      return Response.json(await pairings.receive(c.req.param('step') as any, read.body as any), { headers: corsHeaders });
    } catch (error: any) { return Response.json({ error: error.message }, { status: 400, headers: corsHeaders }); }
  });

  const unpair = async (c: Ctx) => {
    try { return Response.json(await pairings.unpair(c.req.param('id')!), { headers: corsHeaders }); }
    catch (error: any) { return Response.json({ error: error.message }, { status: 400, headers: corsHeaders }); }
  };
  router.post('/pairings/:id{[a-f0-9-]+}/unpair', pairingGate, unpair);
  alias(router, 'DELETE /pairings/:id{[a-f0-9-]+}', 'POST /pairings/:id{[a-f0-9-]+}/unpair', pairingGate, unpair);

  return router;
}
