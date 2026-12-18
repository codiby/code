/**
 * Git: a repo's changed files, staging, unstaging and discarding them, branch
 * info, listing and checkout, and creating or removing worktrees. Every git
 * call goes through argv (handlers/git.ts), never a shell.
 */

import { corsHeaders } from '../../config/config';
import { handleGitBranches, handleGitDiscard, handleGitInfo, handleGitModified, handleGitStage } from '../../handlers/git';
import { handleGitCheckout, type CheckoutRequest } from '../../handlers/git-checkout';
import { handleCreateWorktree, handleRemoveWorktree } from '../../handlers/worktree';
import { alias, badBody, createRouter, jsonObject, type Ctx, type Router } from '../router';

/** `files` as a non-empty list of strings, or null. */
const fileList = (files: unknown): string[] | null =>
  Array.isArray(files) && files.length && files.every((f) => typeof f === 'string') ? files : null;

/** Stages `files`, or unstages them when `unstage` is true or the body says `unstage: true`. */
const stage = (unstage: boolean) => async (c: Ctx) => {
  const body = await jsonObject<{ root?: unknown; files?: unknown; unstage?: unknown }>(c);
  const files = fileList(body?.files);
  if (!body || typeof body.root !== 'string' || !body.root || !files) return Response.json({ error: 'root and files required' }, { status: 400, headers: corsHeaders });
  return await handleGitStage(body.root, files, unstage || body.unstage === true);
};

export function createGitRouter(): Router {
  const router = createRouter();

  const changes = async (c: Ctx) => {
    const url = new URL(c.req.url);
    const root = url.searchParams.get('root');
    if (!root) return Response.json({ error: 'root required' }, { status: 400, headers: corsHeaders });
    return await handleGitModified(root, url.searchParams.get('base'));
  };
  router.get('/git/changes', changes);
  alias(router, 'GET /git-modified', 'GET /git/changes', changes);

  // `/git/stage` keeps honouring `unstage: true` for clients of the old path.
  const stageFiles = stage(false);
  router.post('/git/stage', stageFiles);
  alias(router, 'POST /git-stage', 'POST /git/stage', stageFiles);
  router.post('/git/unstage', stage(true));

  const discard = async (c: Ctx) => {
    const body = await jsonObject<{ root?: unknown; files?: unknown }>(c);
    const files = fileList(body?.files);
    if (!body || typeof body.root !== 'string' || !body.root || !files) return Response.json({ error: 'root and files required' }, { status: 400, headers: corsHeaders });
    return await handleGitDiscard(body.root, files);
  };
  router.post('/git/discard', discard);
  alias(router, 'POST /git-discard', 'POST /git/discard', discard);

  const info = async (c: Ctx) => {
    const dirPath = new URL(c.req.url).searchParams.get('path');
    if (!dirPath) return Response.json({ error: 'path required' }, { status: 400, headers: corsHeaders });
    return await handleGitInfo(dirPath);
  };
  router.get('/git/info', info);
  alias(router, 'GET /git-info', 'GET /git/info', info);

  const branches = async (c: Ctx) => {
    const cwd = new URL(c.req.url).searchParams.get('cwd');
    if (!cwd) return Response.json({ error: 'cwd required' }, { status: 400, headers: corsHeaders });
    return await handleGitBranches(cwd);
  };
  router.get('/git/branches', branches);
  alias(router, 'GET /git-branches', 'GET /git/branches', branches);

  const checkout = async (c: Ctx) => {
    const body = await jsonObject<CheckoutRequest & { cwd: string }>(c);
    if (!body) return badBody();
    const { cwd, ...req } = body;
    if (!cwd || !req.branch) return Response.json({ error: 'cwd and branch required' }, { status: 400, headers: corsHeaders });
    return await handleGitCheckout(cwd, req);
  };
  router.post('/git/checkout', checkout);
  alias(router, 'POST /git-checkout', 'POST /git/checkout', checkout);

  // ── Worktrees ────────────────────────────────────────────────────────────
  const createWorktree = (c: Ctx) => handleCreateWorktree(c.req.raw);
  router.post('/git/worktrees', createWorktree);
  alias(router, 'POST /worktree', 'POST /git/worktrees', createWorktree);

  const removeWorktree = (c: Ctx) => handleRemoveWorktree(c.req.raw);
  router.post('/git/worktrees/remove', removeWorktree);
  alias(router, 'POST /worktree/remove', 'POST /git/worktrees/remove', removeWorktree);

  return router;
}
