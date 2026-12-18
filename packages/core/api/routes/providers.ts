/**
 * Providers: what each agent CLI on this host reports (install, version,
 * models), the in-app sign-in flows for Claude Code and Antigravity, and the
 * plan usage of every signed-in provider.
 */

import { corsHeaders } from '../../config/config';
import {
  antigravityLogout,
  cancelAntigravityLogin,
  getAntigravityInfo,
  getAntigravityLoginFlow,
  startAntigravityLogin,
  submitAntigravityLoginCode,
} from '../../handlers/antigravity-auth';
import {
  cancelClaudeLogin,
  claudeLogout,
  getClaudeAuthStatus,
  getClaudeLoginFlow,
  startClaudeLogin,
  submitClaudeLoginCode,
  type ClaudeLoginMethod,
} from '../../handlers/claude-auth';
import { getClaudeInfo } from '../../handlers/claude-info';
import { getClaudeVersionStatus, runClaudeUpdate } from '../../handlers/claude-update';
import { getCodexInfo } from '../../handlers/codex-info';
import { getOpencodeInfo } from '../../handlers/opencode-info';
import { getUsageSnapshot } from '../../handlers/usage';
import { alias, createRouter, type Router } from '../router';

export function createProvidersRouter(): Router {
  const router = createRouter();

  router.get('/providers/codex/info', async () => Response.json(await getCodexInfo(), { headers: corsHeaders }));

  router.get('/providers/opencode/info', async () => {
    const info = await getOpencodeInfo();
    return Response.json(info, { headers: corsHeaders });
  });

  router.get('/providers/claude/info', () => {
    return Response.json(getClaudeInfo(), { headers: corsHeaders });
  });

  router.get('/providers/claude/version', async () => {
    return Response.json(await getClaudeVersionStatus(), { headers: corsHeaders });
  });

  router.post('/providers/claude/update', async () => {
    return Response.json(await runClaudeUpdate(), { headers: corsHeaders });
  });

  // In-app `/login` for the Claude Code CLI on this host. See handlers/claude-auth.ts.
  router.get('/providers/claude/auth', async () => {
    return Response.json(await getClaudeAuthStatus(), { headers: corsHeaders });
  });

  router.get('/providers/claude/login', () => {
    return Response.json(getClaudeLoginFlow(), { headers: corsHeaders });
  });

  router.post('/providers/claude/login', async (c) => {
    const body = await c.req.json().catch(() => ({})) as { method?: string };
    const method: ClaudeLoginMethod = body.method === 'console' ? 'console' : 'claudeai';
    try {
      return Response.json(await startClaudeLogin(method), { headers: corsHeaders });
    } catch (err) {
      return Response.json({ error: err instanceof Error ? err.message : String(err) }, { status: 500, headers: corsHeaders });
    }
  });

  router.post('/providers/claude/login/code', async (c) => {
    const body = await c.req.json().catch(() => ({})) as { code?: string };
    try {
      return Response.json(await submitClaudeLoginCode(String(body.code ?? '')), { headers: corsHeaders });
    } catch (err) {
      return Response.json({ error: err instanceof Error ? err.message : String(err) }, { status: 400, headers: corsHeaders });
    }
  });

  const cancelClaude = () => Response.json(cancelClaudeLogin(), { headers: corsHeaders });
  router.post('/providers/claude/login/cancel', cancelClaude);
  alias(router, 'DELETE /providers/claude/login', 'POST /providers/claude/login/cancel', cancelClaude);

  router.post('/providers/claude/logout', async () => {
    return Response.json(await claudeLogout(), { headers: corsHeaders });
  });

  // Antigravity (`agy`): status + models, and in-app sign-in. See handlers/antigravity-auth.ts.
  router.get('/providers/antigravity/info', async (c) => {
    const refresh = new URL(c.req.url).searchParams.get('refresh') === '1';
    return Response.json(await getAntigravityInfo(refresh), { headers: corsHeaders });
  });

  router.get('/providers/antigravity/login', () => {
    return Response.json(getAntigravityLoginFlow(), { headers: corsHeaders });
  });

  router.post('/providers/antigravity/login', async () => {
    try {
      return Response.json(await startAntigravityLogin(), { headers: corsHeaders });
    } catch (err) {
      return Response.json({ error: err instanceof Error ? err.message : String(err) }, { status: 500, headers: corsHeaders });
    }
  });

  router.post('/providers/antigravity/login/code', async (c) => {
    const body = await c.req.json().catch(() => ({})) as { code?: string };
    try {
      return Response.json(await submitAntigravityLoginCode(String(body.code ?? '')), { headers: corsHeaders });
    } catch (err) {
      return Response.json({ error: err instanceof Error ? err.message : String(err) }, { status: 400, headers: corsHeaders });
    }
  });

  const cancelAntigravity = () => Response.json(cancelAntigravityLogin(), { headers: corsHeaders });
  router.post('/providers/antigravity/login/cancel', cancelAntigravity);
  alias(router, 'DELETE /providers/antigravity/login', 'POST /providers/antigravity/login/cancel', cancelAntigravity);

  router.post('/providers/antigravity/logout', async () => {
    return Response.json(await antigravityLogout(), { headers: corsHeaders });
  });

  // Plan usage for every signed-in provider. `?refresh=1` skips the TTL cache
  // so the popover's manual refresh button reports live numbers.
  router.get('/providers/usage', async (c) => {
    const refresh = new URL(c.req.url).searchParams.get('refresh') === '1';
    return Response.json(await getUsageSnapshot(refresh), { headers: corsHeaders });
  });

  return router;
}
