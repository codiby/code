/**
 * Pull requests: listing a repo's GitHub PRs, one PR's detail, diff and review
 * threads, commenting and merging (all through `gh`), and the PRs linked to
 * each session (`/pr-links`, `/sessions/:id/pr-links*`).
 */

import { corsHeaders, CWD } from '../../config/config';
import { handleGhPrs } from '../../handlers/git';
import { handlePrComment, handlePrDetail, handlePrDiff, handlePrMerge, handlePrReviewThreads } from '../../handlers/pr';
import { refreshChecklistSignals } from '../../session/checklist-store';
import { addPRLink, getPRLinks, loadPRLinks, removePRLink, setPRLinks, type PRLink } from '../../session/storage';
import { alias, badBody, createRouter, jsonObject, type Ctx, type Router } from '../router';

/** What the PR routes need from index.ts. */
export interface PrsDeps {
  /** Sends the full PR-link map to every connected frontend. */
  broadcastPrLinks(): void;
}

export function createPrsRouter(deps: PrsDeps): Router {
  const router = createRouter();

  const listPrs = async (c: Ctx) => {
    const url = new URL(c.req.url);
    const cwd = url.searchParams.get('cwd');
    const sessionName = url.searchParams.get('session') || '';
    if (!cwd) return Response.json({ error: 'cwd required' }, { status: 400, headers: corsHeaders });
    return await handleGhPrs(cwd, sessionName);
  };
  router.get('/prs', listPrs);
  alias(router, 'GET /gh-prs', 'GET /prs', listPrs);

  // The PR panel's routes all live in handlers/pr.ts, which spawns `gh` with an
  // argv array rather than through a shell — comment bodies and merge subjects
  // are free-text and must never reach `sh -c`.
  // The new routes carry the PR number in the path; the old ones in `?number=`
  // (reads) or the body's `number` (writes).
  const cwdOf = (c: Ctx) => new URL(c.req.url).searchParams.get('cwd') || CWD;
  const numberQuery = (c: Ctx) => new URL(c.req.url).searchParams.get('number');

  router.get('/prs/:number', (c) => handlePrDetail(c.req.param('number'), cwdOf(c)));
  alias(router, 'GET /pr-detail', 'GET /prs/:number', (c: Ctx) => handlePrDetail(numberQuery(c), cwdOf(c)));

  router.get('/prs/:number/diff', (c) => handlePrDiff(c.req.param('number'), cwdOf(c)));
  alias(router, 'GET /pr-diff', 'GET /prs/:number/diff', (c: Ctx) => handlePrDiff(numberQuery(c), cwdOf(c)));

  router.get('/prs/:number/review-threads', (c) => handlePrReviewThreads(c.req.param('number'), cwdOf(c)));
  alias(router, 'GET /pr-review-threads', 'GET /prs/:number/review-threads', (c: Ctx) => handlePrReviewThreads(numberQuery(c), cwdOf(c)));

  router.post('/prs/:number/comment', async (c) => {
    const body = await jsonObject(c);
    return body ? handlePrComment({ ...body, number: c.req.param('number') }) : badBody();
  });
  alias(router, 'POST /pr-comment', 'POST /prs/:number/comment', async (c: Ctx) => {
    const body = await jsonObject(c);
    return body ? handlePrComment(body as Parameters<typeof handlePrComment>[0]) : badBody();
  });

  router.post('/prs/:number/merge', async (c) => {
    const body = await jsonObject(c);
    return body ? handlePrMerge({ ...body, number: c.req.param('number') }) : badBody();
  });
  alias(router, 'POST /pr-merge', 'POST /prs/:number/merge', async (c: Ctx) => {
    const body = await jsonObject(c);
    return body ? handlePrMerge(body as Parameters<typeof handlePrMerge>[0]) : badBody();
  });

  // ── PR links ─────────────────────────────────────────────────────────────
  // A session holds a *list* of PRs, not one: work that spans two repos produces
  // two pull requests and both belong on the same tab. Writes broadcast so the
  // badge repaints when the agent links a PR through `ui_link_pr` rather than the
  // user picking one from the dropdown.
  router.get('/pr-links', () => Response.json(loadPRLinks(), { headers: corsHeaders }));

  const sessionLinks = (c: Ctx) => Response.json({ links: getPRLinks(c.req.param('id')!) }, { headers: corsHeaders });
  router.get('/sessions/:id/pr-links', sessionLinks);
  alias(router, 'GET /pr-link/:id', 'GET /sessions/:id/pr-links', sessionLinks);

  const updateLinks = async (c: Ctx) => {
    const sessionId = c.req.param('id')!;
    const body = await jsonObject<PRLink | { links: PRLink[] }>(c);
    if (!body) return badBody();
    const isLink = (l: unknown) => !!l && typeof l === 'object' && Number.isInteger((l as PRLink).prNumber) && (l as PRLink).prNumber > 0;
    const list = (body as { links?: unknown }).links;
    if (Array.isArray(list) ? !list.every(isLink) : !isLink(body)) {
      return Response.json({ error: 'Each link needs a positive integer prNumber' }, { status: 400, headers: corsHeaders });
    }
    // `{ links: [...] }` replaces the list wholesale; a bare link is an upsert.
    const links = Array.isArray((body as { links?: PRLink[] }).links)
      ? setPRLinks(sessionId, (body as { links: PRLink[] }).links)
      : addPRLink(sessionId, body as PRLink);
    deps.broadcastPrLinks();
    // A linked PR may tick the checklist's PR/CI/review/merge steps.
    void refreshChecklistSignals(sessionId);
    return Response.json({ ok: true, links }, { headers: corsHeaders });
  };
  router.post('/sessions/:id/pr-links/update', updateLinks);
  alias(router, 'PUT /pr-link/:id', 'POST /sessions/:id/pr-links/update', updateLinks);

  const removeLinks = (c: Ctx) => {
    const url = new URL(c.req.url);
    const sessionId = c.req.param('id')!;
    const prNumber = parseInt(url.searchParams.get('prNumber') || '', 10);
    const links = Number.isFinite(prNumber)
      ? removePRLink(sessionId, { prNumber, repo: url.searchParams.get('repo') || undefined })
      : removePRLink(sessionId);
    deps.broadcastPrLinks();
    return Response.json({ ok: true, links }, { headers: corsHeaders });
  };
  router.post('/sessions/:id/pr-links/remove', removeLinks);
  alias(router, 'DELETE /pr-link/:id', 'POST /sessions/:id/pr-links/remove', removeLinks);

  return router;
}
