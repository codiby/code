/**
 * What each bridge route is for: the docs the OpenAPI generator (api/openapi.ts)
 * joins to the routes registered on the Hono app. Keys are `"METHOD /path"`
 * exactly as the route is registered (`GET /sessions/:id`, `ALL /mcp`). The
 * paths, path parameters and access rules come from the routes themselves.
 *
 * The API's docs live per domain in api/docs/, with zod schemas that both
 * generate the spec and validate requests (api/validate.ts). This file holds
 * the routes with nothing to validate (the docs, the WebSockets)
 * and merges everything. The agent's routes describe themselves (each
 * AgentRoute's `summary` and schemas).
 *
 * route-docs.test.ts fails when a registered route has no entry, or an entry
 * names a route that no longer exists.
 */

import { z } from 'zod';
import type { RouteDoc, RouteDocs } from './openapi';
import { filesDocs } from './docs/files';
import { hostLinkDocs, hubDocs } from './docs/hub';
import { networkDocs } from './docs/network';
import { sessionsDocs } from './docs/sessions';
import { settingsDocs } from './docs/settings';
import { workDocs } from './docs/work';

function ws(summary: string, description: string): RouteDoc {
  return { tags: ['WebSockets'], summary, description, websocket: true };
}

export const apiDescription = [
  'HTTP and WebSocket API of the Codiby Code **bridge**: the Bun server that runs',
  'agent sessions for the native and mobile apps. Generated from the',
  'routes registered on the bridge, so every route here exists.',
  '',
  '### Auth',
  'Each operation states who may call it (`x-codiby-access`):',
  '- **public**: anyone.',
  '- **bridge**: localhost callers need no token; anyone else sends the bridge token',
  '  as `Authorization: Bearer <token>` or `?t=<token>` (WebSockets may also send it',
  '  as the `Sec-WebSocket-Protocol`).',
  '- **owner**: the token or the bridge\'s own UI page; a bare localhost caller is refused.',
  '- **local-ui**: only the bridge\'s own UI page on this machine.',
  '- **loopback**: only a socket from this machine (local or an SSH tunnel).',
  '',
  'The token comes from pairing a phone (Settings → Mobile pairing).',
  '',
  '### Validation',
  'Request query strings and JSON bodies are checked against the schemas shown',
  'here (`x-codiby-validation`). In `warn` mode a mismatch is logged and the',
  'request goes on; in `enforce` mode it gets a 400 with the issues.',
  '',
  '### Streaming',
  'Live session output, interrupts, permission answers and terminal I/O travel',
  'over the `/ws` WebSocket, not REST.',
].join('\n');

export const apiComponents: Record<string, unknown> = {};

const base: RouteDocs = {
  // API docs
  'GET /docs': { tags: ['Docs'], summary: 'Swagger UI for this API' },
  'GET /docs/index.html': { tags: ['Docs'], summary: 'Swagger UI for this API' },
  'GET /docs/openapi.json': { tags: ['Docs'], summary: 'This OpenAPI document, generated from the registered routes' },
  'GET /docs/health': {
    tags: ['Docs'], summary: 'Docs readiness probe',
    response: z.object({ ok: z.boolean(), apiPort: z.number().int() }),
  },
  'GET /docs/:asset': { tags: ['Docs'], summary: 'Swagger UI static asset' },

  // WebSockets
  'GET /ws': ws('Multiplexed frontend WebSocket', [
    'The native and mobile apps\' realtime channel. On connect the bridge sends `welcome`, `preferences` and `sessions` (`?sessions=open`: without the archived ones, then and on every change).',
    'Client → bridge: `subscribe`, `unsubscribe`, `get_sessions`, `get_session_state`, `active_tab_change`, `send_message`,',
    '`interrupt`, `cancel_queued_message`, `permission_response`, `task_stop`, `task_background`, `set_model`, `set_effort`,',
    '`set_permission_mode`, `terminal_attach`, `terminal_input`, `terminal_resize`, `update_ui_state`, `client_capabilities`,',
    '`browser_response`, `remote_forward_response`.',
    'Bridge → client: session output (`partial_text`, `text`, `thinking`, `tool_use`, `tool_result`, `result`, `turn_complete`…),',
    'state (`session_state`, `status`, `todos`, `queue_updated`, `permission_request`…), terminals (`terminal_data`, `terminal_exit`…)',
    'and app events (`inbox_item`, `pr_links`, `remotes`, `keybindings`, `slack_message`, `voice_state`…).',
  ].join(' ')),
  'GET /browser/ws/:sessionId': ws('Legacy per-session event feed', 'One-way feed of a local session\'s events; messages from the client are ignored. 404 when the session does not exist.'),
  'GET /debug/ws/:connectionId{.+}': { ...ws('Chrome DevTools Protocol relay', 'Raw CDP messages to and from a debug target connected with `POST /debug/connect`. 404 when the connection does not exist.'), scope: 'local' },
  'GET /phone/ws': { ...ws('Phone agent: the Android app dials in so agents can read and drive the phone', 'The client sends `hello`, `capabilities` and `result`; the bridge sends `welcome` and `command`.'), scope: 'control' },
  'GET /voice/ws/:sessionId': ws('Voice mode: microphone audio in, spoken replies out', 'Binary audio and `interrupt` / `tts` in; `ready`, `transcript`, `utterance`, `tts_start`, `tts_end`, `barge_in`, `voice_state`, `agent_action`, `pending_send`, `error` out.'),
};

export const routeDocs: RouteDocs = {
  ...base,
  ...sessionsDocs, ...filesDocs, ...workDocs, ...settingsDocs, ...networkDocs, ...hostLinkDocs,
  // The hub's own routes: here so createRouter() validates them; only
  // hub/server.ts registers them (route-docs.test.ts leaves them out).
  ...hubDocs,
};

export { hubDocs };
