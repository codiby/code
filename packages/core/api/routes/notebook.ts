/**
 * The session notebook (notebook/store.ts) as the apps see it: read the whole
 * Yjs document to open the tab, send the user's edits as Yjs updates, and undo
 * the agent's last edit. Live changes reach the apps as `notebook_update`
 * frames on the session's WebSocket; the agent edits through its tools
 * (provider/notebook-tools.ts).
 */

import { corsHeaders } from '../../config/config';
import { applyClientUpdate, canUndoAgent, notebookState, undoAgent } from '../../notebook/store';
import { runGit } from '../../handlers/git-checkout';
import { sessions } from '../../session/sessions';
import { createRouter, jsonObject, type Ctx, type Router } from '../router';

const notFound = () => Response.json({ ok: false, error: 'Session not found' }, { status: 404, headers: corsHeaders });

/** `git@github.com:o/r.git`, `ssh://…` or `https://…` as the repo's web page; null for anything but GitHub. */
export function githubWebUrl(remote: string): string | null {
  const m = /^(?:git@|ssh:\/\/git@|https?:\/\/(?:[^@/]+@)?)github\.com[:/]([\w.-]+)\/([\w.-]+?)(?:\.git)?\/?$/.exec(remote.trim());
  return m ? `https://github.com/${m[1]}/${m[2]}` : null;
}

/** Where a bare "#612" in the notebook points: the session folder's GitHub repo. */
async function repoUrlOf(cwd: string | undefined): Promise<string | null> {
  if (!cwd) return null;
  const r = await runGit(['remote', 'get-url', 'origin'], cwd, 3000);
  return r.ok ? githubWebUrl(r.stdout) : null;
}

export function createNotebookRouter(): Router {
  const router = createRouter();

  router.get('/sessions/:id/notebook', async (c: Ctx) => {
    const id = c.req.param('id')!;
    const session = sessions.get(id);
    if (!session) return notFound();
    const repoUrl = await repoUrlOf(session.cwd);
    return Response.json({ ...notebookState(id), canUndoAgent: canUndoAgent(id), repoUrl }, { headers: corsHeaders });
  });

  router.post('/sessions/:id/notebook/update', async (c: Ctx) => {
    const id = c.req.param('id')!;
    if (!sessions.has(id)) return notFound();
    const body = await jsonObject<{ update?: unknown; client?: unknown }>(c);
    if (typeof body?.update !== 'string' || !body.update) {
      return Response.json({ ok: false, error: 'Expected {update: base64 Yjs update, client?: string}' }, { status: 400, headers: corsHeaders });
    }
    const client = typeof body.client === 'string' ? body.client.slice(0, 64) : 'app';
    try {
      applyClientUpdate(id, body.update, client);
    } catch (e) {
      return Response.json({ ok: false, error: `Bad update: ${e instanceof Error ? e.message : String(e)}` }, { status: 400, headers: corsHeaders });
    }
    return Response.json({ ok: true }, { headers: corsHeaders });
  });

  router.post('/sessions/:id/notebook/undo-agent', (c: Ctx) => {
    const id = c.req.param('id')!;
    if (!sessions.has(id)) return notFound();
    const undone = undoAgent(id);
    return Response.json({ ok: true, undone, canUndoAgent: canUndoAgent(id) }, { headers: corsHeaders });
  });

  return router;
}
