/**
 * Signed exec requests on the hub (hub/approvals.ts), behind `deviceOnly`:
 * list them, ask for one (the agent's host_exec does), and approve one with
 * the device's signature or deny it. `GET /hub/device-keys` is public: the
 * public keys hosts may choose to trust.
 */

import { corsHeaders } from '../../config/config';
import { ApprovalError, approveExec, denyExec, listApprovals, requestExec } from '../../hub/approvals';
import { deviceKeys } from '../../hub/store';
import { createRouter, jsonObject, type Ctx, type Router } from '../router';

const json = (body: unknown, status = 200) => Response.json(body, { status, headers: corsHeaders });

function fail(err: unknown): Response {
  if (err instanceof ApprovalError) return json({ error: err.message }, err.status);
  throw err;
}

export function createDeviceKeysRouter(): Router {
  const router = createRouter();
  router.get('/hub/device-keys', () => json({ devices: deviceKeys() }));
  return router;
}

export function createHubApprovalsRouter(): Router {
  const router = createRouter();
  const deviceId = (c: Ctx) => c.get('device')!.id;

  router.get('/approvals', () => json({ approvals: listApprovals() }));

  router.post('/approvals', async (c) => {
    const body = await jsonObject<{ hostId?: string; cmd?: string; cwd?: string | null }>(c);
    if (!body?.hostId || !body.cmd) return json({ error: 'hostId and cmd are required' }, 400);
    try { return json(requestExec({ hostId: body.hostId, cmd: body.cmd, cwd: body.cwd }, `device:${deviceId(c)}`), 201); } catch (err) { return fail(err); }
  });

  router.post('/approvals/:id/approve', async (c) => {
    const body = await jsonObject<{ signature?: string }>(c);
    if (!body?.signature) return json({ error: 'signature is required' }, 400);
    try { return json(approveExec(c.req.param('id'), deviceId(c), body.signature)); } catch (err) { return fail(err); }
  });

  router.post('/approvals/:id/deny', (c) => {
    try { return json(denyExec(c.req.param('id'), deviceId(c))); } catch (err) { return fail(err); }
  });

  return router;
}
