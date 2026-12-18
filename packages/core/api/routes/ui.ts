/**
 * The desktop and mobile UI: the HTML shells and the files built into dist/.
 *
 * `createPublicUiRouter` serves what loads before the UI can attach the
 * token (shells, manifest, service worker, favicons, hashed bundles, the
 * importmap's React runtime); index.ts mounts it before the auth gate.
 * `createUiRouter` serves the self-hosted fonts, behind the gate.
 */

import { existsSync } from 'fs';
import { dirname, join } from 'path';
import { corsHeaders } from '../../config/config';
import { createRouter, type Ctx, type Router } from '../router';

// Serve built static files (desktop + mobile UI) from `dist/`. Produced by
// `bun build` via `scripts/build.ts`. We probe a few common locations so
// this works from source (`bun run server/index.ts`), from a bundled
// `server.js` next to `dist/` (the ~/.codiby service install).
const DIST_CANDIDATES = (() => {
  const candidates: string[] = [];
  try {
    const scriptDir = dirname(process.argv[1] || '');
    if (scriptDir) {
      candidates.push(join(scriptDir, 'dist'));        // bundled alongside server.js
      candidates.push(join(scriptDir, '..', 'dist'));  // server in /server, dist in /
    }
  } catch {}
  // Source tree
  try {
    const here = dirname(new URL(import.meta.url).pathname);
    candidates.push(join(here, '..', '..', '..', '..', 'dist')); // packages/core/api/routes → repo root
  } catch {}
  candidates.push(join(process.cwd(), 'dist'));
  return candidates;
})();

function findDist(): string | null {
  for (const p of DIST_CANDIDATES) {
    try { if (existsSync(p)) return p; } catch {}
  }
  return null;
}

const STATIC_MIME: Record<string, string> = {
  '.html': 'text/html; charset=utf-8',
  '.js':   'application/javascript; charset=utf-8',
  '.mjs':  'application/javascript; charset=utf-8',
  '.css':  'text/css; charset=utf-8',
  '.svg':  'image/svg+xml',
  '.png':  'image/png',
  '.jpg':  'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.ico':  'image/x-icon',
  '.json': 'application/json; charset=utf-8',
  '.webmanifest': 'application/manifest+json; charset=utf-8',
  '.woff':  'font/woff',
  '.woff2': 'font/woff2',
  '.map':   'application/json',
};

export async function serveStaticFromDist(pathname: string): Promise<Response | null> {
  const dist = findDist();
  if (!dist) return null;
  // Map URL → file
  let rel: string;
  if (pathname === '/' || pathname === '/index.html') rel = 'index.html';
  else if (pathname === '/m' || pathname === '/m/' || pathname === '/m/index.html') rel = 'm/index.html';
  else rel = pathname.replace(/^\//, '');
  const filePath = join(dist, rel);
  // Prevent directory traversal
  if (!filePath.startsWith(dist)) return null;
  try {
    if (!existsSync(filePath)) return null;
    const ext = filePath.slice(filePath.lastIndexOf('.')).toLowerCase();
    const mime = STATIC_MIME[ext] || 'application/octet-stream';
    const file = Bun.file(filePath);
    return new Response(file, {
      headers: {
        'Content-Type': mime,
        'Cache-Control': pathname.startsWith('/assets/') ? 'public, max-age=31536000, immutable' : 'no-cache',
        ...corsHeaders,
      },
    });
  } catch {
    return null;
  }
}

/** The desktop and mobile shells: a 503 with a hint when the UI isn't built. */
const UI_SHELLS = new Set(['/', '/index.html', '/m', '/m/', '/m/index.html']);

/** Serves a file from dist/ for the requested path, or a 404. */
async function serveUi(c: Ctx): Promise<Response> {
  const resp = await serveStaticFromDist(c.req.path);
  if (resp) return resp;
  if (UI_SHELLS.has(c.req.path) && c.req.path !== '/m/index.html') {
    return new Response(
      'UI not built. Run `bun run build-server` first.',
      { status: 503, headers: { 'Content-Type': 'text/plain', ...corsHeaders } },
    );
  }
  return c.notFound();
}

export function createPublicUiRouter(): Router {
  const router = createRouter();
  for (const path of [
    ...UI_SHELLS, '/manifest.webmanifest', '/favicon.svg', '/favicon.ico', '/sw.js',
    '/brand/*', '/assets/*', '/runtime/*',
  ]) {
    router.get(path, serveUi);
  }
  return router;
}

export function createUiRouter(): Router {
  const router = createRouter();
  // Self-hosted typefaces: `fonts.css` holds the @font-face rules and
  // `/fonts/*` the woff2 files, copied verbatim from public/ into dist/.
  router.get('/fonts.css', serveUi);
  router.get('/fonts/*', serveUi);
  return router;
}
