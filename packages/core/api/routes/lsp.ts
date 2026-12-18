/**
 * LSP: the language servers the bridge can run, and the WebSocket that
 * bridges an editor tab's LSP JSON-RPC to one (handlers/lsp.ts).
 */

import { corsHeaders } from '../../config/config';
import { supportedLanguages } from '../../handlers/lsp';
import { upgradeWebSocket } from '../http';
import { createRouter, type Router } from '../router';

export function createLspRouter(): Router {
  const router = createRouter();

  router.get('/lsp/languages', () => Response.json(supportedLanguages(), { headers: corsHeaders }));

  // Language server proxy.
  router.get('/lsp/ws/:sessionId/:languageId', (c) => upgradeWebSocket(c, {
    type: 'lsp', sessionId: c.req.param('sessionId'), languageId: c.req.param('languageId'),
  }));

  return router;
}
