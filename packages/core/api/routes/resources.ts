/**
 * Session resources: everything a session accumulates that isn't chat —
 * photos, mockups, snippets, uploaded files — stored under
 * ~/.codiby/sessions/<id>/{images,mockups,…}/. List, read, upload, update
 * and delete them.
 */

import { corsHeaders } from '../../config/config';
import {
  createResource, handleDeleteResource, handleGetResource, handleGetResourceRaw, handleListResources, handleUpdateResource,
} from '../../handlers/resources';
import { alias, createRouter, type Ctx, type Router } from '../router';

export function createResourcesRouter(): Router {
  const router = createRouter();

  router.get('/sessions/:id/resources', (c) => {
    const kind = new URL(c.req.url).searchParams.get('kind');
    return handleListResources(c.req.param('id'), kind);
  });
  router.get('/sessions/:id/resources/:rid', (c) => handleGetResource(c.req.param('id'), c.req.param('rid')));
  router.get('/sessions/:id/resources/:rid/raw', (c) => handleGetResourceRaw(c.req.param('id'), c.req.param('rid')));

  router.post('/sessions/:id/resources', async (c) => {
    const sid = c.req.param('id');
    const ct = c.req.raw.headers.get('content-type') || '';
    // Multipart: real binary file upload from a file picker.
    if (ct.includes('multipart/form-data')) {
      try {
        const form = await c.req.raw.formData();
        const file = form.get('file');
        if (!(file instanceof File)) return Response.json({ error: 'file field required' }, { status: 400, headers: corsHeaders });
        const bytes = new Uint8Array(await file.arrayBuffer());
        return createResource(sid, {
          bytes,
          name: (form.get('name') as string) || file.name,
          kind: (form.get('kind') as string) || undefined,
          mime: (form.get('mime') as string) || file.type || undefined,
        });
      } catch (e: any) {
        return Response.json({ error: e.message }, { status: 500, headers: corsHeaders });
      }
    }
    // JSON: base64 `data` (photos) or text `content` (mockups/snippets).
    let body: any = {};
    try { body = await c.req.raw.json(); } catch {}
    return createResource(sid, body);
  });

  const update = async (c: Ctx) => {
    let body: any = {};
    try { body = await c.req.raw.json(); } catch {}
    return handleUpdateResource(c.req.param('id')!, c.req.param('rid')!, body);
  };
  router.post('/sessions/:id/resources/:rid/update', update);
  alias(router, 'PATCH /sessions/:id/resources/:rid', 'POST /sessions/:id/resources/:rid/update', update);

  const remove = (c: Ctx) => handleDeleteResource(c.req.param('id')!, c.req.param('rid')!);
  router.post('/sessions/:id/resources/:rid/delete', remove);
  alias(router, 'DELETE /sessions/:id/resources/:rid', 'POST /sessions/:id/resources/:rid/delete', remove);

  return router;
}
