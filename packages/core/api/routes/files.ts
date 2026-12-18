/**
 * Files: reading, writing, creating, renaming, deleting and revealing paths on
 * this machine, the file tree and fuzzy-picker index, content search, a
 * file's git blob for diffs, and the folder picker (`/folders*`). On remote
 * sessions these requests reach the remote bridge through the `?remoteId=`
 * tunnel, so the same routes act on the remote filesystem.
 */

import { readFileSync, statSync, writeFileSync } from 'fs';
import { homedir } from 'os';
import { dirname, extname } from 'path';
import { corsHeaders } from '../../config/config';
import {
  handleBrowseDirs, handleCreateDir, handleCreateFile, handleDeletePath, handleFileIndex,
  handleListDirs, handleListFiles, handleRenamePath, handleRevealInFinder,
} from '../../handlers/files';
import { baseDiffRef, git } from '../../handlers/git';
import { handleSearch } from '../../handlers/search';
import { alias, createRouter, jsonObject, type Ctx, type Router } from '../router';

// Reading a huge file into a JS string (and later JSON.stringify-ing the
// response) can blow past Blink's partition allocator and SIGTRAP-crash the
// renderer — this isn't a V8 heap OOM (it stays small), it's a native abort.
// Cap it here so a growing log/output file an editor tab is watching can't
// take the whole window down.
const FILE_CONTENT_MAX_BYTES = 10 * 1024 * 1024;
const FILE_RAW_MAX_BYTES = 50 * 1024 * 1024;

// Best-effort content-types for `/files/raw`. Used by the image preview tab,
// which needs binary (png/jpg/gif/…) that `/files/content` would corrupt by
// decoding as utf-8.
const RAW_MIME: Record<string, string> = {
  '.png': 'image/png', '.jpg': 'image/jpeg', '.jpeg': 'image/jpeg',
  '.gif': 'image/gif', '.webp': 'image/webp', '.bmp': 'image/bmp',
  '.ico': 'image/x-icon', '.avif': 'image/avif', '.svg': 'image/svg+xml',
};

export function createFilesRouter(): Router {
  const router = createRouter();

  // ── Folders ──────────────────────────────────────────────────────────────
  // The new-session folder picker: one folder's subfolders, with git branches.
  const browseFolders = (c: Ctx) => handleBrowseDirs(new URL(c.req.url).searchParams.get('path'));
  router.get('/folders', browseFolders);
  alias(router, 'GET /browse-dirs', 'GET /folders', browseFolders);

  const userHome = () => Response.json({ home: homedir() }, { headers: corsHeaders });
  router.get('/folders/home', userHome);
  alias(router, 'GET /user-home', 'GET /folders/home', userHome);

  // ── Files ────────────────────────────────────────────────────────────────
  // Directory autocomplete.
  const complete = (c: Ctx) => {
    const prefix = new URL(c.req.url).searchParams.get('prefix') || '/';
    return handleListDirs(prefix);
  };
  router.get('/files/complete', complete);
  alias(router, 'GET /ls', 'GET /files/complete', complete);

  router.get('/files', (c) => {
    const dirPath = new URL(c.req.url).searchParams.get('path') || '/';
    return handleListFiles(dirPath);
  });

  const fileIndex = (c: Ctx) => {
    const root = new URL(c.req.url).searchParams.get('root');
    if (!root) return Response.json({ error: 'root required' }, { status: 400, headers: corsHeaders });
    return handleFileIndex(root);
  };
  router.get('/files/index', fileIndex);
  alias(router, 'GET /file-index', 'GET /files/index', fileIndex);

  const readContent = (c: Ctx) => {
    const filePath = new URL(c.req.url).searchParams.get('path');
    if (!filePath) return Response.json({ error: 'path required' }, { status: 400, headers: corsHeaders });
    try {
      const { size } = statSync(filePath);
      if (size > FILE_CONTENT_MAX_BYTES) {
        return Response.json(
          { error: `File too large to open (${(size / 1048576).toFixed(1)}MB > ${FILE_CONTENT_MAX_BYTES / 1048576}MB limit)`, size, tooLarge: true },
          { status: 413, headers: corsHeaders },
        );
      }
      const content = readFileSync(filePath, 'utf-8');
      return Response.json({ path: filePath, content }, { headers: corsHeaders });
    } catch {
      return Response.json({ error: 'Cannot read file' }, { status: 404, headers: corsHeaders });
    }
  };
  router.get('/files/content', readContent);
  alias(router, 'GET /file-content', 'GET /files/content', readContent);

  // A file's raw bytes with a best-effort content-type.
  const readRaw = (c: Ctx) => {
    const filePath = new URL(c.req.url).searchParams.get('path');
    if (!filePath) return Response.json({ error: 'path required' }, { status: 400, headers: corsHeaders });
    try {
      const { size } = statSync(filePath);
      if (size > FILE_RAW_MAX_BYTES) {
        return Response.json(
          { error: `File too large to open (${(size / 1048576).toFixed(1)}MB > ${FILE_RAW_MAX_BYTES / 1048576}MB limit)`, size, tooLarge: true },
          { status: 413, headers: corsHeaders },
        );
      }
      const bytes = readFileSync(filePath);
      const mime = RAW_MIME[extname(filePath).toLowerCase()] || 'application/octet-stream';
      return new Response(bytes, { headers: { ...corsHeaders, 'content-type': mime } });
    } catch {
      return Response.json({ error: 'Cannot read file' }, { status: 404, headers: corsHeaders });
    }
  };
  router.get('/files/raw', readRaw);
  alias(router, 'GET /file-raw', 'GET /files/raw', readRaw);

  const writeContent = async (c: Ctx) => {
    try {
      const body = await c.req.raw.json() as { path: string; content: string };
      if (!body.path) return Response.json({ error: 'path required' }, { status: 400, headers: corsHeaders });
      writeFileSync(body.path, body.content, 'utf-8');
      return Response.json({ ok: true }, { headers: corsHeaders });
    } catch (e: any) {
      return Response.json({ error: e.message }, { status: 500, headers: corsHeaders });
    }
  };
  router.post('/files/write', writeContent);
  alias(router, 'PUT /file-content', 'POST /files/write', writeContent);

  // Write a file's raw bytes — the binary counterpart to `/files/write`.
  // Used by the file-explorer "Upload" action; on remote sessions the request
  // is proxied over the SSH tunnel by the `?remoteId=` catchall, so the bytes
  // land on the remote filesystem.
  const writeRaw = async (c: Ctx) => {
    const filePath = new URL(c.req.url).searchParams.get('path');
    if (!filePath) return Response.json({ error: 'path required' }, { status: 400, headers: corsHeaders });
    try {
      const bytes = Buffer.from(await c.req.raw.arrayBuffer());
      writeFileSync(filePath, bytes);
      return Response.json({ ok: true, path: filePath }, { headers: corsHeaders });
    } catch (e: any) {
      return Response.json({ error: e.message }, { status: 500, headers: corsHeaders });
    }
  };
  router.post('/files/write-raw', writeRaw);
  alias(router, 'PUT /file-raw', 'POST /files/write-raw', writeRaw);

  const deletePath = (c: Ctx) => {
    const filePath = new URL(c.req.url).searchParams.get('path');
    if (!filePath) return Response.json({ error: 'path required' }, { status: 400, headers: corsHeaders });
    return handleDeletePath(filePath);
  };
  router.post('/files/delete', deletePath);
  alias(router, 'DELETE /file-content', 'POST /files/delete', deletePath);

  const renamePath = async (c: Ctx) => {
    try {
      const body = await c.req.raw.json() as { from: string; to: string };
      if (!body.from || !body.to) return Response.json({ error: 'from and to required' }, { status: 400, headers: corsHeaders });
      return handleRenamePath(body.from, body.to);
    } catch (e: any) {
      return Response.json({ error: e.message }, { status: 500, headers: corsHeaders });
    }
  };
  router.post('/files/rename', renamePath);
  alias(router, 'POST /file-rename', 'POST /files/rename', renamePath);

  const createPath = async (c: Ctx) => {
    try {
      const body = await jsonObject<{ path?: string; kind?: string }>(c);
      if (!body?.path) return Response.json({ error: 'path required' }, { status: 400, headers: corsHeaders });
      // Older clients (the native app's "new file") send only the path: a file.
      const kind = body.kind ?? 'file';
      if (kind !== 'file' && kind !== 'dir') return Response.json({ error: 'kind must be "file" or "dir"' }, { status: 400, headers: corsHeaders });
      return kind === 'dir' ? handleCreateDir(body.path) : handleCreateFile(body.path);
    } catch (e: any) {
      return Response.json({ error: e.message }, { status: 500, headers: corsHeaders });
    }
  };
  router.post('/files', createPath);
  alias(router, 'POST /file-new', 'POST /files', createPath);

  const reveal = async (c: Ctx) => {
    try {
      const body = await c.req.raw.json() as { path: string };
      if (!body.path) return Response.json({ error: 'path required' }, { status: 400, headers: corsHeaders });
      return handleRevealInFinder(body.path);
    } catch (e: any) {
      return Response.json({ error: e.message }, { status: 500, headers: corsHeaders });
    }
  };
  router.post('/files/reveal', reveal);
  alias(router, 'POST /file-reveal', 'POST /files/reveal', reveal);

  // A file's git blob at HEAD, for diffs.
  const original = async (c: Ctx) => {
    const url = new URL(c.req.url);
    const filePath = url.searchParams.get('path');
    if (!filePath) return Response.json({ error: 'path required' }, { status: 400, headers: corsHeaders });
    // When `base` is given, diff against the merge-base of that branch and HEAD;
    // otherwise against the working tree's HEAD.
    const base = url.searchParams.get('base');
    try {
      const cwd = dirname(filePath);
      // argv, not a shell: `path` and `base` come from the caller.
      const relPath = (await git(['ls-files', '--full-name', '--', filePath], cwd)).trim();
      if (!relPath) return Response.json({ path: filePath, content: '' }, { headers: corsHeaders });
      let ref = 'HEAD';
      if (base) ref = (await baseDiffRef(cwd, base)) || 'HEAD';
      const content = await git(['show', `${ref}:${relPath}`], cwd, 15000);
      return Response.json({ path: filePath, content }, { headers: corsHeaders });
    } catch {
      return Response.json({ path: filePath, content: '' }, { headers: corsHeaders });
    }
  };
  router.get('/files/original', original);
  alias(router, 'GET /file-original', 'GET /files/original', original);

  // ── Search ───────────────────────────────────────────────────────────────
  const search = (c: Ctx) => {
    const url = new URL(c.req.url);
    const root = url.searchParams.get('root');
    const query = url.searchParams.get('q') || '';
    const caseParam = url.searchParams.get('case');
    const caseMode = caseParam === 'sensitive' || caseParam === 'insensitive' ? caseParam : 'smart';
    const ignoreParam = url.searchParams.get('ignore') || '';
    const ignoreGlobs = ignoreParam
      .split(',')
      .map(s => s.trim())
      .filter(Boolean)
      .slice(0, 32);
    if (!root || !query) return Response.json({ results: [] }, { headers: corsHeaders });
    return handleSearch(root, query, caseMode, ignoreGlobs);
  };
  router.get('/files/search', search);
  alias(router, 'GET /search', 'GET /files/search', search);

  return router;
}
