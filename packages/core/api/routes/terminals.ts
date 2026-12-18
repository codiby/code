/**
 * Terminals: the PTYs docked under a session (list, open, read with
 * scrollback, kill), plus the shells a terminal can start on Windows.
 */

import { corsHeaders } from '../../config/config';
import { createTerminal, getTerminal, getTerminalOutput, listTerminals, removeTerminal } from '../../handlers/terminals';
import { listWindowsShells } from '../../process/shells';
import { sessions } from '../../session/sessions';
import { alias, createRouter, type Ctx, type Router } from '../router';

export function createTerminalsRouter(): Router {
  const router = createRouter();

  // Terminal shell (Windows only; macOS/Linux use $SHELL).
  router.get('/terminal-shells', () => Response.json({
    platform: process.platform,
    shells: process.platform === 'win32' ? listWindowsShells() : [],
  }, { headers: corsHeaders }));

  // List every terminal for a session. The UI fetches this as soon as it
  // subscribes so open terminals repopulate the dock on (re)connect.
  router.get('/sessions/:id/terminals', (c) => {
    return Response.json({ terminals: listTerminals(c.req.param('id')) }, { headers: corsHeaders });
  });

  // Create a terminal. Spawns the PTY, then broadcasts `terminal_created` — the
  // UI adds the tab only when that broadcast arrives (never optimistically).
  router.post('/sessions/:id/terminals', async (c) => {
    const sessionId = c.req.param('id');
    let body: { command?: string; cwd?: string; cols?: number; rows?: number; label?: string; terminalName?: string } = {};
    try { body = await c.req.raw.json() as typeof body; } catch {}

    const session = sessions.get(sessionId);
    const cwd = body.cwd || session?.cwd || process.env.HOME || '/';

    const result = createTerminal({
      sessionId,
      cwd,
      cols: body.cols,
      rows: body.rows,
      command: body.command,
      label: body.label,
      terminalName: body.terminalName,
    });
    if (!result.ok) {
      return Response.json({ error: result.error }, { status: 500, headers: corsHeaders });
    }
    return Response.json({ terminal: result.info }, { headers: corsHeaders });
  });

  // Read one terminal. `?output=1` also returns the buffered scrollback.
  router.get('/sessions/:id/terminals/:procId', (c) => {
    const sessionId = c.req.param('id');
    const procId = c.req.param('procId');
    const info = getTerminal(sessionId, procId);
    if (!info) return Response.json({ error: 'not found' }, { status: 404, headers: corsHeaders });
    const wantOutput = new URL(c.req.url).searchParams.get('output') === '1';
    const output = wantOutput ? getTerminalOutput(sessionId, procId) : undefined;
    return Response.json({ terminal: info, output }, { headers: corsHeaders });
  });

  // Kill a terminal. Close === kill; broadcasts `terminal_removed`.
  const kill = (c: Ctx) => {
    const removed = removeTerminal(c.req.param('id')!, c.req.param('procId')!);
    if (!removed) return Response.json({ error: 'not found' }, { status: 404, headers: corsHeaders });
    return Response.json({ ok: true }, { headers: corsHeaders });
  };
  router.post('/sessions/:id/terminals/:procId/kill', kill);
  alias(router, 'DELETE /sessions/:id/terminals/:procId', 'POST /sessions/:id/terminals/:procId/kill', kill);

  return router;
}
