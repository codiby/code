/**
 * Swagger UI API docs.
 *
 * Mounted on the bridge itself as a Hono sub-app under `/docs`, so the docs are
 * served from the same port as the API (default 3111). index.ts mounts it with
 * `app.route('/docs', createDocsApp(() => server.port, () => app))`.
 *
 * The spec is generated from the bridge's own Hono app (api/openapi.ts): its
 * routes, their gates and their docs (api/route-docs.ts, and the agent's
 * routes describe themselves). It is built on the first request and cached.
 *
 * Routes (relative to the mount base):
 *   GET  /              → Swagger UI (HTML shell, assets from swagger-ui-dist)
 *   GET  /openapi.json  → the spec, with servers[0].url pinned to the live bridge
 *   GET  /health        → { ok: true, apiPort }  (readiness probe for curl)
 *   GET  /<asset>       → swagger-ui-dist static files (offline, no CDN)
 *
 * Asset resolution (dev + packaged):
 *   1. process.env.CODIBY_SWAGGER_DIST  — the bundled `swagger-ui-dist` next to
 *      the sidecar (packaged build).
 *   2. require('swagger-ui-dist').getAbsoluteFSPath()  — dev, via node_modules.
 */

import { join, normalize } from 'path';
import { existsSync } from 'fs';
import { createRequire } from 'module';
import { Hono } from 'hono';
import { log, logError } from '../lib/logger';
import { generateOpenApi } from './openapi';
import { apiComponents, apiDescription, routeDocs } from './route-docs';
import { APP_VERSION } from '../config/version';

const require = createRequire(import.meta.url);

/** Locate the swagger-ui-dist asset directory, or null if unavailable. */
function resolveDistDir(): string | null {
  const fromEnv = process.env.CODIBY_SWAGGER_DIST;
  if (fromEnv && existsSync(join(fromEnv, 'swagger-ui-bundle.js'))) return fromEnv;
  try {
    const dir = require('swagger-ui-dist').getAbsoluteFSPath() as string;
    if (existsSync(join(dir, 'swagger-ui-bundle.js'))) return dir;
  } catch {
    // not installed / bundled — handled by caller
  }
  return null;
}

/**
 * Minimal HTML shell that boots Swagger UI against `<base>/openapi.json`. Uses
 * absolute URLs prefixed with the mount base so it works whether the page is
 * loaded at `/docs` or `/docs/`.
 */
function indexHtml(base: string): string {
  return `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>Codiby Code — API Docs</title>
  <link rel="stylesheet" href="${base}/swagger-ui.css" />
  <link rel="icon" type="image/png" href="${base}/favicon-32x32.png" sizes="32x32" />
  <style>
    body { margin: 0; background: #fafafa; }
    .topbar { display: none; }
  </style>
</head>
<body>
  <div id="swagger-ui"></div>
  <script src="${base}/swagger-ui-bundle.js" charset="UTF-8"></script>
  <script src="${base}/swagger-ui-standalone-preset.js" charset="UTF-8"></script>
  <script>
    window.ui = SwaggerUIBundle({
      url: '${base}/openapi.json',
      dom_id: '#swagger-ui',
      deepLinking: true,
      presets: [SwaggerUIBundle.presets.apis, SwaggerUIStandalonePreset],
      layout: 'StandaloneLayout',
      tryItOutEnabled: true,
    });
  </script>
</body>
</html>`;
}

/** Strip the leading slash and guard against path traversal. */
function safeAssetName(pathname: string): string | null {
  const rel = pathname.replace(/^\/+/, '');
  if (!rel) return null;
  const norm = normalize(rel);
  if (norm.startsWith('..') || norm.includes('/../') || norm.includes('\0')) return null;
  return norm;
}

/**
 * Build the docs sub-app. `getApiPort` is read per request so the spec's
 * `servers[0].url` always points at the live bridge port (which may differ from
 * the configured one when PORT=0). `getApp` returns the bridge's Hono app,
 * whose routes the spec describes; it is read on the first request, once
 * every route is registered.
 *
 * Tolerant: missing swagger-ui-dist assets only disable the UI; the spec and
 * `/openapi.json` still serve.
 */
export function createDocsApp(getApiPort: () => number, getApp: () => Hono<any>, base = '/docs'): Hono<any> {
  const distDir = resolveDistDir();
  if (!distDir) {
    logError('[swagger] swagger-ui-dist assets not found; docs UI unavailable (spec still served)');
  }

  let spec: Record<string, unknown> | null = null;
  const specFor = (apiPort: number) => {
    if (!spec) {
      const generated = generateOpenApi(getApp(), {
        docs: routeDocs,
        components: apiComponents,
        info: { title: 'Codiby Code — Bridge API', version: APP_VERSION, description: apiDescription },
      });
      if (generated.undocumented.length) log(`[swagger] routes without docs: ${generated.undocumented.join(', ')}`);
      if (generated.stale.length) log(`[swagger] docs without a route: ${generated.stale.join(', ')}`);
      spec = generated.spec;
    }
    return JSON.stringify({ ...spec, servers: [{ url: `http://localhost:${apiPort}`, description: 'Local bridge' }] });
  };

  const app = new Hono();

  app.get('/', (c) => c.html(indexHtml(base)));
  app.get('/index.html', (c) => c.html(indexHtml(base)));
  app.get('/openapi.json', () =>
    new Response(specFor(getApiPort()), { headers: { 'Content-Type': 'application/json' } }));
  app.get('/health', () => Response.json({ ok: true, apiPort: getApiPort() }));

  // Static swagger-ui-dist asset (flat files, no subdirectories).
  app.get('/:asset', async (c) => {
    if (!distDir) return new Response('Not found', { status: 404 });
    const asset = safeAssetName(c.req.param('asset'));
    if (asset) {
      const file = Bun.file(join(distDir, asset));
      if (await file.exists()) return new Response(file);
    }
    return new Response('Not found', { status: 404 });
  });

  return app;
}
