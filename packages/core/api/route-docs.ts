/**
 * What each bridge route is for: the docs the OpenAPI generator (api/openapi.ts)
 * joins to the routes registered on the Hono app. Keys are `"METHOD /path"`
 * exactly as the route is registered (`GET /sessions/:id`, `ALL /mcp`). The
 * paths, path parameters and access rules come from the routes themselves;
 * only the prose and the body shapes live here. The agent's routes describe
 * themselves (`summary` on each AgentRoute).
 *
 * route-docs.test.ts fails when a registered route has no entry here, or an
 * entry names a route that no longer exists.
 */

import type { RouteDoc, RouteDocs } from './openapi';

function doc(tag: string, summary: string, extra: Partial<RouteDoc> = {}): RouteDoc {
  return { tags: [tag], summary, ...extra };
}

function query(name: string, description: string, required = false, type = 'string') {
  return { name, in: 'query', required, schema: { type }, description };
}

function json(schema: Record<string, unknown>, description = 'OK') {
  return { description, content: { 'application/json': { schema } } };
}

function body(schema: Record<string, unknown>, required = true) {
  return { required, content: { 'application/json': { schema } } };
}

function ws(summary: string, description?: string, parameters?: Record<string, unknown>[]): RouteDoc {
  return {
    tags: ['WebSockets'], summary, websocket: true,
    ...(description ? { description } : {}),
    ...(parameters ? { parameters } : {}),
  };
}

const memoryParams = [
  query('scope', 'global or project.'),
  query('provider', 'Which agent the file belongs to (claude, codex…).'),
  query('slug', 'Project slug, for project memories.'),
  query('name', 'Memory file name.'),
];

export const apiDescription = [
  'HTTP and WebSocket API of the Codiby Code **bridge**: the Bun server that runs',
  'agent sessions and serves the desktop and mobile UIs. Generated from the',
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
  '### Streaming',
  'Live session output, interrupts, permission answers and terminal I/O travel',
  'over the `/ws` WebSocket, not REST.',
].join('\n');

export const apiComponents: Record<string, unknown> = {
  schemas: {
    Error: { type: 'object', properties: { error: { type: 'string' } }, required: ['error'] },
    RequirementCheck: {
      oneOf: [
        {
          type: 'object',
          required: ['type', 'command'],
          properties: {
            type: { const: 'command' },
            command: {
              type: 'string',
              description: 'Run via `bash -lc` in the session cwd. Exit 0 passes.',
            },
            timeoutMs: { type: 'integer', default: 120000 },
          },
        },
        {
          type: 'object',
          required: ['type', 'prompt', 'image'],
          properties: {
            type: { const: 'visual' },
            prompt: {
              type: 'string',
              description: 'What the judge model must verify in the screenshot.',
            },
            image: {
              type: 'string',
              description: 'Absolute path to a PNG/JPEG, or base64 data. Kept as the reference design.',
            },
            capture: {
              type: 'object',
              description: 'When set, a fresh screenshot is taken on every run and graded against the reference.',
              properties: { browser: { type: 'string' }, url: { type: 'string', format: 'uri' } },
            },
          },
        },
      ],
    },
    RequirementsCreate: {
      type: 'object',
      required: ['requirements'],
      properties: {
        requirements: {
          type: 'array',
          minItems: 1,
          items: {
            type: 'object',
            required: ['title', 'check'],
            properties: {
              title: { type: 'string' },
              check: { $ref: '#/components/schemas/RequirementCheck' },
            },
          },
        },
      },
    },
    PortForward: {
      type: 'object',
      properties: {
        localPort: {
          type: ['integer', 'null'],
          description: 'null → pick a free port at open time',
        },
        remotePort: { type: 'integer' },
        label: { type: 'string' },
      },
      required: ['remotePort'],
    },
    Session: {
      type: 'object',
      description: 'Session as serialized by the bridge (snake_case wire format).',
      properties: {
        id: { type: 'string' },
        name: { type: 'string' },
        cwd: { type: 'string' },
        created_at: { type: 'integer', description: 'epoch ms' },
        updated_at: { type: 'integer', description: 'epoch ms' },
        status: { type: 'string', enum: ['open', 'archived'] },
        runtime_status: { type: 'string', enum: ['starting', 'running', 'stopped'] },
        ready: { type: 'boolean' },
        claude_session_id: { type: ['string', 'null'] },
        ws_url: { type: 'string', description: 'Legacy per-session browser WS URL' },
        saved_commands: { type: 'array', items: { type: 'string' } },
        model: { type: ['string', 'null'] },
        permission_mode: { type: 'string', default: 'default' },
        provider: { type: 'string', default: 'claude' },
        remoteColor: { type: ['string', 'null'] },
        remoteName: { type: ['string', 'null'] },
      },
    },
    Automation: {
      type: 'object',
      properties: {
        id: { type: 'string' },
        name: { type: 'string' },
        description: { type: ['string', 'null'] },
        cronExpression: { type: 'string' },
        timezone: { type: 'string' },
        enabled: { type: 'boolean' },
        prompt: { type: 'string' },
        cwd: { type: 'string' },
        provider: { type: 'string' },
        model: { type: ['string', 'null'] },
        permissionMode: { type: 'string' },
        effort: { type: ['string', 'null'] },
        concurrencyPolicy: { type: 'string', enum: ['skip'] },
        maxRuntimeMs: { type: ['integer', 'null'] },
        nextRunAt: { type: ['integer', 'null'] },
        createdAt: { type: 'integer' },
        updatedAt: { type: 'integer' },
      },
    },
    Board: {
      type: 'object',
      properties: {
        id: { type: 'string', description: '`brd_…`' },
        name: { type: 'string' },
        description: { type: ['string', 'null'] },
        workflowMode: {
          type: 'string',
          enum: ['free', 'strict'],
          description: '`strict` only allows moves listed in the board transitions.',
        },
        createdAt: { type: 'integer' },
        updatedAt: { type: 'integer' },
      },
    },
    BoardStatus: {
      type: 'object',
      properties: {
        id: { type: 'string', description: '`bst_…`' },
        boardId: { type: 'string' },
        name: { type: 'string', description: 'Unique per board, case-insensitive.' },
        color: { type: 'string', description: '#rrggbb' },
        category: { type: 'string', enum: ['todo', 'in_progress', 'done'] },
        position: { type: 'integer' },
        isInitial: {
          type: 'boolean',
          description: 'Exactly one per board; where sessions land when they join.',
        },
        wipLimit: { type: ['integer', 'null'] },
      },
    },
    BoardTransition: {
      type: 'object',
      properties: {
        id: { type: 'string', description: '`btr_…`' },
        boardId: { type: 'string' },
        fromStatusId: { type: ['string', 'null'], description: 'null = from any status' },
        toStatusId: { type: 'string' },
        name: { type: ['string', 'null'] },
      },
    },
    BoardSession: {
      type: 'object',
      properties: {
        sessionId: { type: 'string', description: 'A session sits on at most one board.' },
        boardId: { type: 'string' },
        statusId: { type: 'string' },
        position: { type: 'number', description: 'Fractional order within the column.' },
        addedAt: { type: 'integer' },
        updatedAt: { type: 'integer' },
      },
    },
    AutomationRun: {
      type: 'object',
      properties: {
        id: { type: 'string' },
        automationId: { type: 'string' },
        sessionId: { type: ['string', 'null'] },
        trigger: { type: 'string', enum: ['scheduled', 'manual'] },
        status: {
          type: 'string',
          enum: ['scheduled', 'running', 'succeeded', 'failed', 'timed_out', 'cancelled', 'skipped'],
        },
        scheduledFor: { type: ['integer', 'null'] },
        resultText: { type: ['string', 'null'] },
        error: { type: ['string', 'null'] },
        createdAt: { type: 'integer' },
      },
    },
    Remote: {
      type: 'object',
      properties: {
        id: { type: 'string', description: 'rmt_<uuid>' },
        name: { type: 'string' },
        alias: { type: 'string', description: 'Host alias in ~/.ssh/config' },
        bunPort: { type: 'integer', default: 3111 },
        color: { type: 'string' },
        createdAt: { type: 'integer' },
      },
    },
  },
};

// ── Carried over from the hand-written spec ──────────────────────────────────

const carried: RouteDocs = {
  'GET /automations': {
    summary: 'List automations',
    tags: ['Automations'],
    responses: { '200': { description: 'Automation list' } },
  },
  'POST /automations': {
    summary: 'Create an automation',
    tags: ['Automations'],
    requestBody: {
      required: true,
      content: { 'application/json': { schema: { $ref: '#/components/schemas/Automation' } } },
    },
    responses: {
      '201': { description: 'Created' },
      '400': {
        description: 'Invalid schedule or input',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /automations/:id': {
    summary: 'Get an automation',
    tags: ['Automations'],
    responses: {
      '200': { description: 'Automation' },
      '404': {
        description: 'Not found',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'PATCH /automations/:id': {
    summary: 'Update and reschedule an automation',
    tags: ['Automations'],
    responses: {
      '200': { description: 'Updated' },
      '400': {
        description: 'Invalid input',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
      '404': {
        description: 'Not found',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'DELETE /automations/:id': {
    summary: 'Soft-delete an automation',
    tags: ['Automations'],
    responses: {
      '200': {
        description: 'Success',
        content: {
          'application/json': {
            schema: { type: 'object', properties: { ok: { type: 'boolean' } } },
          },
        },
      },
      '404': {
        description: 'Not found',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'POST /automations/:id/run': {
    summary: 'Trigger an automation manually',
    tags: ['Automations'],
    responses: {
      '202': { description: 'Run started' },
      '409': {
        description: 'Another run is active',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /automations/:id/runs': {
    summary: 'List automation runs',
    tags: ['Automations'],
    parameters: [
      { name: 'limit', in: 'query', schema: { type: 'integer', default: 50, maximum: 100 } },
      { name: 'before', in: 'query', schema: { type: 'integer' } },
      { name: 'status', in: 'query', schema: { type: 'string' } },
    ],
    responses: { '200': { description: 'Paginated run list' } },
  },
  'GET /automations/:id/runs/:runId': {
    summary: 'Get a run',
    tags: ['Automations'],
    responses: {
      '200': { description: 'Run details' },
      '404': {
        description: 'Not found',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'POST /automations/:id/runs/:runId/cancel': {
    summary: 'Cancel an active run',
    tags: ['Automations'],
    responses: {
      '200': {
        description: 'Success',
        content: {
          'application/json': {
            schema: { type: 'object', properties: { ok: { type: 'boolean' } } },
          },
        },
      },
      '404': {
        description: 'Active run not found',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /automations/:id/runs/:runId/result': {
    summary: 'Get a run result and usage',
    tags: ['Automations'],
    responses: {
      '200': { description: 'Run result' },
      '404': {
        description: 'Not found',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /boards': {
    summary: 'List boards',
    tags: ['Boards'],
    responses: { '200': { description: 'Board list' } },
  },
  'POST /boards': {
    summary: 'Create a board',
    description: 'Without `statuses`, the board starts with To Do / In Progress / Done. The first status is initial unless another sets `isInitial`.',
    tags: ['Boards'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            required: ['name'],
            properties: {
              name: { type: 'string' },
              description: { type: ['string', 'null'] },
              workflowMode: { type: 'string', enum: ['free', 'strict'], default: 'free' },
              statuses: { type: 'array', items: { $ref: '#/components/schemas/BoardStatus' } },
            },
          },
        },
      },
    },
    responses: {
      '201': { description: 'Created' },
      '400': {
        description: 'Invalid input',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /boards/:id': {
    summary: 'Get a board with its statuses, transitions and sessions',
    tags: ['Boards'],
    responses: {
      '200': { description: 'Board detail' },
      '404': {
        description: 'Not found',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'PATCH /boards/:id': {
    summary: 'Rename a board or change its workflow mode',
    tags: ['Boards'],
    responses: {
      '200': { description: 'Updated' },
      '400': {
        description: 'Invalid input',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
      '404': {
        description: 'Not found',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'DELETE /boards/:id': {
    summary: 'Soft-delete a board and free its sessions',
    tags: ['Boards'],
    responses: {
      '200': {
        description: 'Success',
        content: {
          'application/json': {
            schema: { type: 'object', properties: { ok: { type: 'boolean' } } },
          },
        },
      },
      '404': {
        description: 'Not found',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'POST /boards/:id/sessions': {
    summary: 'Put a session on the board',
    description: 'Lands on the initial status unless `statusId`/`status` says otherwise. A session already on another board is moved; the response carries `movedFromBoardId`.',
    tags: ['Boards'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            required: ['sessionId'],
            properties: {
              sessionId: { type: 'string' },
              statusId: { type: 'string' },
              status: { type: 'string', description: 'Status name, case-insensitive' },
              position: { type: 'number' },
              actor: { type: 'string', enum: ['user', 'agent', 'automation'], default: 'user' },
            },
          },
        },
      },
    },
    responses: {
      '201': { description: '`{ placement, overWipLimit, movedFromBoardId }`' },
      '404': {
        description: 'Board, session or status not found',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
      '409': {
        description: 'Already on this board, or blocked by the workflow',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'DELETE /boards/:id/sessions/:sessionId': {
    summary: 'Take a session off the board',
    tags: ['Boards'],
    responses: {
      '200': {
        description: 'Success',
        content: {
          'application/json': {
            schema: { type: 'object', properties: { ok: { type: 'boolean' } } },
          },
        },
      },
      '404': {
        description: 'Session is not on this board',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'POST /boards/:id/sessions/:sessionId/move': {
    summary: 'Move a session to another status or position',
    tags: ['Boards'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: {
              statusId: { type: 'string' },
              status: { type: 'string', description: 'Status name, case-insensitive' },
              position: { type: 'number' },
              actor: { type: 'string', enum: ['user', 'agent', 'automation'], default: 'user' },
            },
          },
        },
      },
    },
    responses: {
      '200': { description: '`{ placement, overWipLimit }`' },
      '409': {
        description: 'No transition allows this move',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'POST /boards/:id/statuses': {
    summary: 'Add a status (column) at the end',
    tags: ['Boards'],
    requestBody: {
      required: true,
      content: { 'application/json': { schema: { $ref: '#/components/schemas/BoardStatus' } } },
    },
    responses: {
      '201': { description: 'Created' },
      '409': {
        description: 'Duplicate name',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'PATCH /boards/:id/statuses/:statusId': {
    summary: 'Update a status; `isInitial: true` takes the flag from the current initial',
    tags: ['Boards'],
    responses: {
      '200': { description: 'Updated' },
      '400': {
        description: 'Invalid input',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
      '409': {
        description: 'Duplicate name',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'DELETE /boards/:id/statuses/:statusId': {
    summary: 'Delete a status',
    tags: ['Boards'],
    parameters: [
      {
        name: 'reassignTo',
        in: 'query',
        schema: { type: 'string' },
        description: 'Required when sessions sit in the status.',
      },
    ],
    responses: {
      '200': {
        description: 'Success',
        content: {
          'application/json': {
            schema: { type: 'object', properties: { ok: { type: 'boolean' } } },
          },
        },
      },
      '409': {
        description: 'Status has sessions, or is the last one',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'PUT /boards/:id/statuses/order': {
    summary: 'Reorder statuses',
    tags: ['Boards'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: { statusIds: { type: 'array', items: { type: 'string' } } },
            required: ['statusIds'],
          },
        },
      },
    },
    responses: {
      '200': { description: 'Statuses in their new order' },
      '400': {
        description: 'statusIds must list every status once',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'POST /boards/:id/transitions': {
    summary: 'Allow a move between two statuses (strict boards)',
    tags: ['Boards'],
    requestBody: {
      required: true,
      content: { 'application/json': { schema: { $ref: '#/components/schemas/BoardTransition' } } },
    },
    responses: {
      '201': { description: 'Created' },
      '409': {
        description: 'Transition already exists',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'DELETE /boards/:id/transitions/:transitionId': {
    summary: 'Remove a transition',
    tags: ['Boards'],
    responses: {
      '200': {
        description: 'Success',
        content: {
          'application/json': {
            schema: { type: 'object', properties: { ok: { type: 'boolean' } } },
          },
        },
      },
      '404': {
        description: 'Not found',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /browser/ws/:sessionId': {
    summary: 'Legacy per-session browser WebSocket (upgrade)',
    description: 'Kept for backwards compatibility; remote sessions are proxied to the remote bridge. WebSocket upgrade only.',
    tags: ['WebSockets'],
    responses: { '101': { description: 'Switching Protocols (WebSocket)' } },
  },
  'GET /claude-hooks': {
    summary: 'Read Claude hooks (global or project settings.json)',
    tags: ['Preferences'],
    parameters: [
      {
        name: 'scope',
        in: 'query',
        required: false,
        schema: { type: 'string', enum: ['global', 'project'], default: 'global' },
      },
      { name: 'cwd', in: 'query', required: false, schema: { type: 'string' } },
    ],
    responses: {
      '200': { description: 'OK' },
      '400': {
        description: 'read failed',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'PUT /claude-hooks': {
    summary: 'Write Claude hooks',
    tags: ['Preferences'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: {
              scope: { type: 'string', enum: ['global', 'project'] },
              cwd: { type: 'string' },
              hooks: { type: 'object', additionalProperties: true },
            },
          },
        },
      },
    },
    responses: {
      '200': { description: 'OK' },
      '400': {
        description: 'write failed',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /debug/:sessionId': {
    summary: 'Diagnostic snapshot of a session\'s runtime state',
    tags: ['Debug'],
    responses: {
      '200': { description: 'OK' },
      '404': {
        description: 'not found',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'POST /debug/connect': {
    summary: 'Connect to a CDP target',
    tags: ['Debug'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: {
              host: { type: 'string', default: '127.0.0.1' },
              port: { type: 'integer', default: 9229 },
              targetId: { type: 'string' },
            },
          },
        },
      },
    },
    responses: {
      '200': {
        description: 'OK',
        content: {
          'application/json': {
            schema: {
              type: 'object',
              properties: {
                connectionId: { type: 'string' },
                host: { type: 'string' },
                port: { type: 'integer' },
                targetId: { type: 'string' },
              },
            },
          },
        },
      },
      '502': {
        description: 'Failed to connect',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'POST /debug/disconnect': {
    summary: 'Disconnect a CDP connection',
    tags: ['Debug'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: { connectionId: { type: 'string' } },
            required: ['connectionId'],
          },
        },
      },
    },
    responses: {
      '200': {
        description: 'Success',
        content: {
          'application/json': {
            schema: { type: 'object', properties: { ok: { type: 'boolean' } } },
          },
        },
      },
    },
  },
  'GET /debug/targets': {
    summary: 'Discover CDP targets on a host:port',
    tags: ['Debug'],
    parameters: [
      {
        name: 'host',
        in: 'query',
        required: false,
        schema: { type: 'string', default: '127.0.0.1' },
      },
      { name: 'port', in: 'query', required: false, schema: { type: 'integer', default: 9229 } },
    ],
    responses: { '200': { description: 'OK' } },
  },
  'GET /debug/ws/:connectionId{.+}': {
    summary: 'Chrome DevTools Protocol WebSocket (upgrade)',
    description: 'Forwards CDP messages to/from a connected debug target. WebSocket upgrade only.',
    tags: ['WebSockets'],
    responses: { '101': { description: 'Switching Protocols (WebSocket)' } },
  },
  'GET /deepgram/settings': {
    summary: 'Get Deepgram transcription settings',
    description: 'The API key is write-only: the response says whether one is saved (`configured`), never the key.',
    tags: ['Integrations'],
    responses: {
      '200': {
        description: 'OK',
        content: {
          'application/json': {
            schema: {
              type: 'object',
              properties: {
                configured: { type: 'boolean', description: 'An API key is saved' },
                model: { type: 'string', example: 'nova-3' },
                language: { type: 'string', example: 'multi' },
              },
              required: ['configured', 'model', 'language'],
            },
          },
        },
      },
    },
  },
  'PUT /deepgram/settings': {
    summary: 'Update Deepgram settings',
    description: 'A non-empty `apiKey` replaces the saved key; an empty or missing one keeps it; `clearApiKey: true` (or `apiKey: null`) removes it. A missing `model`/`language` keeps the saved value.',
    tags: ['Integrations'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: {
              apiKey: {
                type: 'string',
                nullable: true,
                description: 'New key; empty keeps the current one, null removes it',
              },
              clearApiKey: { type: 'boolean', description: 'Remove the saved key' },
              model: { type: 'string', default: 'nova-3' },
              language: { type: 'string', default: 'multi' },
            },
          },
        },
      },
    },
    responses: {
      '200': {
        description: 'OK',
        content: {
          'application/json': {
            schema: {
              type: 'object',
              properties: { ok: { type: 'boolean' }, configured: { type: 'boolean' } },
              required: ['ok', 'configured'],
            },
          },
        },
      },
    },
  },
  'POST /deepgram/transcribe': {
    summary: 'Transcribe a one-shot audio blob',
    description: 'POST raw audio bytes; returns the joined transcript.',
    tags: ['Integrations'],
    requestBody: {
      required: true,
      content: { 'application/octet-stream': { schema: { type: 'string', format: 'binary' } } },
    },
    responses: {
      '200': {
        description: 'OK',
        content: {
          'application/json': {
            schema: {
              type: 'object',
              properties: {
                transcript: { type: 'string' },
                detectedLanguage: { type: 'string' },
                durationSec: { type: 'number' },
              },
            },
          },
        },
      },
      '400': { description: 'empty audio body' },
      '500': { description: 'transcription failed' },
    },
  },
  'GET /file-content': {
    summary: 'Read a file',
    tags: ['Files'],
    parameters: [{ name: 'path', in: 'query', required: true, schema: { type: 'string' } }],
    responses: {
      '200': {
        description: 'OK',
        content: {
          'application/json': {
            schema: {
              type: 'object',
              properties: { path: { type: 'string' }, content: { type: 'string' } },
            },
          },
        },
      },
      '404': {
        description: 'Cannot read file',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'PUT /file-content': {
    summary: 'Write a file',
    tags: ['Files'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: { path: { type: 'string' }, content: { type: 'string' } },
            required: ['path', 'content'],
          },
        },
      },
    },
    responses: {
      '200': {
        description: 'Success',
        content: {
          'application/json': {
            schema: { type: 'object', properties: { ok: { type: 'boolean' } } },
          },
        },
      },
      '400': {
        description: 'path required',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
      '500': {
        description: 'write failed',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'DELETE /file-content': {
    summary: 'Delete a file or directory',
    tags: ['Files'],
    parameters: [{ name: 'path', in: 'query', required: true, schema: { type: 'string' } }],
    responses: {
      '200': { description: 'OK' },
      '400': {
        description: 'path required',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /file-index': {
    summary: 'Build a flat file index for a repo root (for fuzzy file picker)',
    tags: ['Files'],
    parameters: [{ name: 'root', in: 'query', required: true, schema: { type: 'string' } }],
    responses: {
      '200': { description: 'OK' },
      '400': {
        description: 'root required',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'POST /file-new': {
    summary: 'Create a file or directory',
    tags: ['Files'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: {
              path: { type: 'string' },
              kind: { type: 'string', enum: ['file', 'dir'] },
            },
            required: ['path', 'kind'],
          },
        },
      },
    },
    responses: {
      '200': { description: 'OK' },
      '400': {
        description: 'path and kind required',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /file-original': {
    summary: 'Git blob of a file at HEAD (or merge-base of `base`)',
    description: 'Used to compute diffs. Returns empty content when the file is untracked.',
    tags: ['Files'],
    parameters: [
      { name: 'path', in: 'query', required: true, schema: { type: 'string' } },
      {
        name: 'base',
        in: 'query',
        required: false,
        schema: { type: 'string' },
        description: 'Branch to diff against (merge-base vs HEAD)',
      },
    ],
    responses: {
      '200': {
        description: 'OK',
        content: {
          'application/json': {
            schema: {
              type: 'object',
              properties: { path: { type: 'string' }, content: { type: 'string' } },
            },
          },
        },
      },
    },
  },
  'POST /file-rename': {
    summary: 'Rename / move a path',
    tags: ['Files'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: { from: { type: 'string' }, to: { type: 'string' } },
            required: ['from', 'to'],
          },
        },
      },
    },
    responses: {
      '200': { description: 'OK' },
      '400': {
        description: 'from and to required',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'POST /file-reveal': {
    summary: 'Reveal a path in the OS file manager (Finder)',
    tags: ['Files'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: { type: 'object', properties: { path: { type: 'string' } }, required: ['path'] },
        },
      },
    },
    responses: {
      '200': { description: 'OK' },
      '400': {
        description: 'path required',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /files': {
    summary: 'List files in a directory',
    tags: ['Files'],
    parameters: [
      { name: 'path', in: 'query', required: false, schema: { type: 'string', default: '/' } },
    ],
    responses: { '200': { description: 'OK' } },
  },
  'GET /gh-prs': {
    summary: 'List GitHub PRs (via `gh`) for a repo',
    tags: ['Git'],
    parameters: [
      { name: 'cwd', in: 'query', required: true, schema: { type: 'string' } },
      { name: 'session', in: 'query', required: false, schema: { type: 'string' } },
    ],
    responses: {
      '200': { description: 'OK' },
      '400': {
        description: 'cwd required',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /git-branches': {
    summary: 'List branches for a repo',
    tags: ['Git'],
    parameters: [{ name: 'cwd', in: 'query', required: true, schema: { type: 'string' } }],
    responses: {
      '200': { description: 'OK' },
      '400': {
        description: 'cwd required',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'POST /git-checkout': {
    summary: 'Checkout a branch',
    tags: ['Git'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: { cwd: { type: 'string' }, branch: { type: 'string' } },
            required: ['cwd', 'branch'],
          },
        },
      },
    },
    responses: {
      '200': { description: 'OK' },
      '400': {
        description: 'cwd and branch required',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'POST /git-discard': {
    summary: 'Discard working-tree changes (restore tracked files, delete untracked ones)',
    tags: ['Git'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: {
              root: { type: 'string' },
              files: { type: 'array', items: { type: 'string' } },
            },
            required: ['root', 'files'],
          },
        },
      },
    },
    responses: {
      '200': {
        description: 'Success',
        content: {
          'application/json': {
            schema: { type: 'object', properties: { ok: { type: 'boolean' } } },
          },
        },
      },
      '400': {
        description: 'root and files required',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
      '500': {
        description: 'git failed',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /git-info': {
    summary: 'Git info for a directory (branch, ahead/behind, dirty)',
    tags: ['Git'],
    parameters: [{ name: 'path', in: 'query', required: true, schema: { type: 'string' } }],
    responses: {
      '200': { description: 'OK' },
      '400': {
        description: 'path required',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /git-modified': {
    summary: 'List modified files for a repo root',
    tags: ['Git'],
    parameters: [
      { name: 'root', in: 'query', required: true, schema: { type: 'string' } },
      { name: 'base', in: 'query', required: false, schema: { type: 'string' } },
    ],
    responses: {
      '200': { description: 'OK' },
      '400': {
        description: 'root required',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'POST /git-stage': {
    summary: 'Stage / unstage files',
    tags: ['Git'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: {
              root: { type: 'string' },
              files: { type: 'array', items: { type: 'string' } },
              unstage: { type: 'boolean' },
            },
            required: ['root', 'files'],
          },
        },
      },
    },
    responses: {
      '200': {
        description: 'Success',
        content: {
          'application/json': {
            schema: { type: 'object', properties: { ok: { type: 'boolean' } } },
          },
        },
      },
      '400': {
        description: 'root and files required',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
      '500': {
        description: 'git failed',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /health': {
    summary: 'Liveness probe',
    description: 'Always public (no auth). Returns session count.',
    tags: ['Health'],
    responses: {
      '200': {
        description: 'OK',
        content: {
          'application/json': {
            schema: {
              type: 'object',
              properties: { status: { type: 'string' }, sessions: { type: 'integer' } },
            },
          },
        },
      },
    },
  },
  'GET /ls': {
    summary: 'List directories under a prefix',
    tags: ['Files'],
    parameters: [
      { name: 'prefix', in: 'query', required: false, schema: { type: 'string', default: '/' } },
    ],
    responses: { '200': { description: 'OK' } },
  },
  'GET /lsp/languages': {
    summary: 'Supported language servers',
    tags: ['LSP'],
    responses: { '200': { description: 'OK' } },
  },
  'GET /lsp/ws/:sessionId/:languageId': {
    summary: 'Language Server Protocol WebSocket (upgrade)',
    description: 'Bidirectional LSP JSON-RPC bridged to a language server. WebSocket upgrade only.',
    tags: ['WebSockets'],
    responses: { '101': { description: 'Switching Protocols (WebSocket)' } },
  },
  'GET /mcp-servers': {
    summary: 'List configured MCP servers',
    tags: ['MCP'],
    parameters: [
      {
        name: 'cwd',
        in: 'query',
        required: false,
        schema: { type: 'string' },
        description: 'Include project-scoped servers from <cwd>/.mcp.json',
      },
    ],
    responses: { '200': { description: 'OK' } },
  },
  'POST /mcp-servers': {
    summary: 'Add an MCP server',
    tags: ['MCP'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: {
              name: { type: 'string' },
              scope: { type: 'string', enum: ['user', 'project'] },
              cwd: { type: 'string' },
              config: { type: 'object', additionalProperties: true },
            },
          },
        },
      },
    },
    responses: { '200': { description: 'OK' } },
  },
  'DELETE /mcp-servers/:name': {
    summary: 'Remove an MCP server',
    tags: ['MCP'],
    parameters: [
      {
        name: 'scope',
        in: 'query',
        required: false,
        schema: { type: 'string', enum: ['user', 'project'], default: 'user' },
      },
      { name: 'cwd', in: 'query', required: false, schema: { type: 'string' } },
    ],
    responses: { '200': { description: 'OK' } },
  },
  'POST /mobile/notify-test': {
    summary: 'Send a test push notification',
    tags: ['Mobile'],
    responses: { '200': { description: 'OK' } },
  },
  'GET /mobile/pair': {
    summary: 'Get the pairing token + QR (desktop UI only)',
    description: 'Restricted to a page of the bridge\'s own UI on this machine (loopback Host, peer and Origin, or `Sec-Fetch-Site: same-origin`), so only the desktop user can read the token — not a CLI or the agent\'s own shell on localhost.',
    tags: ['Mobile'],
    responses: {
      '200': { description: 'OK' },
      '403': { description: 'Forbidden (not the desktop UI)' },
    },
  },
  'POST /mobile/pair/regenerate': {
    summary: 'Rotate the pairing token (desktop UI only)',
    description: 'Same restriction as GET /mobile/pair. Kicks all authenticated WebSockets so they reconnect with the new token.',
    tags: ['Mobile'],
    responses: {
      '200': { description: 'OK' },
      '403': { description: 'Forbidden (not the desktop UI)' },
    },
  },
  'GET /plugins': {
    summary: 'List sideloaded plugin manifests',
    description: 'Plugin-registered routes live under `/plugins/<id>/…` and are dispatched dynamically.',
    tags: ['Plugins'],
    responses: { '200': { description: 'OK' } },
  },
  'GET /pr-detail': {
    summary: 'PR detail via `gh pr view`',
    tags: ['Git'],
    parameters: [
      { name: 'number', in: 'query', required: true, schema: { type: 'string' } },
      { name: 'cwd', in: 'query', required: false, schema: { type: 'string' } },
    ],
    responses: {
      '200': { description: 'OK' },
      '400': {
        description: 'missing number',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
      '502': {
        description: 'gh failed',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /pr-link/:sessionId': {
    summary: 'List the PRs linked to a session',
    tags: ['PR Links'],
    responses: { '200': { description: 'OK' } },
  },
  'PUT /pr-link/:sessionId': {
    summary: 'Link a PR to a session (upsert), or replace the whole list with { links: [...] }',
    tags: ['PR Links'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: {
              prNumber: { type: 'integer' },
              title: { type: 'string' },
              url: { type: 'string' },
              headRefName: { type: 'string' },
              state: { type: 'string' },
              repo: { type: 'string' },
              cwd: { type: 'string' },
              links: { type: 'array', items: { type: 'object' } },
            },
          },
        },
      },
    },
    responses: {
      '200': {
        description: 'Success',
        content: {
          'application/json': {
            schema: { type: 'object', properties: { ok: { type: 'boolean' } } },
          },
        },
      },
    },
  },
  'DELETE /pr-link/:sessionId': {
    summary: 'Unlink one PR from a session, or all of them when prNumber is omitted',
    tags: ['PR Links'],
    parameters: [
      {
        name: 'prNumber',
        in: 'query',
        required: false,
        schema: { type: 'integer' },
        description: 'Unlink just this PR; omit to unlink every PR on the session',
      },
      {
        name: 'repo',
        in: 'query',
        required: false,
        schema: { type: 'string' },
        description: '"owner/name" — disambiguates when a session spans two repositories',
      },
    ],
    responses: {
      '200': {
        description: 'Success',
        content: {
          'application/json': {
            schema: { type: 'object', properties: { ok: { type: 'boolean' } } },
          },
        },
      },
    },
  },
  'GET /pr-links': {
    summary: 'All persisted PR links, keyed by session id (each value is a list)',
    tags: ['PR Links'],
    responses: { '200': { description: 'OK' } },
  },
  'GET /preferences': {
    summary: 'Get UI preferences',
    tags: ['Preferences'],
    responses: { '200': { description: 'OK' } },
  },
  'PUT /preferences': {
    summary: 'Update UI preferences (partial merge)',
    tags: ['Preferences'],
    requestBody: {
      required: true,
      content: { 'application/json': { schema: { type: 'object', additionalProperties: true } } },
    },
    responses: {
      '200': {
        description: 'Success',
        content: {
          'application/json': {
            schema: { type: 'object', properties: { ok: { type: 'boolean' } } },
          },
        },
      },
    },
  },
  'GET /providers/claude/info': {
    summary: 'Claude provider info (binary path, version)',
    tags: ['Providers'],
    responses: { '200': { description: 'OK' } },
  },
  'GET /providers/opencode/info': {
    summary: 'OpenCode provider info',
    tags: ['Providers'],
    responses: { '200': { description: 'OK' } },
  },
  'GET /remotes': {
    summary: 'List configured remotes',
    tags: ['Remotes'],
    responses: {
      '200': {
        description: 'OK',
        content: {
          'application/json': {
            schema: { type: 'array', items: { $ref: '#/components/schemas/Remote' } },
          },
        },
      },
    },
  },
  'POST /remotes': {
    summary: 'Add a remote',
    tags: ['Remotes'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: {
              name: { type: 'string' },
              alias: { type: 'string' },
              bunPort: { type: 'integer' },
              color: { type: 'string' },
            },
            required: ['name', 'alias'],
          },
        },
      },
    },
    responses: {
      '200': {
        description: 'Created remote',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Remote' } } },
      },
    },
  },
  'PATCH /remotes/:id': {
    summary: 'Update a remote',
    tags: ['Remotes'],
    requestBody: {
      required: true,
      content: { 'application/json': { schema: { $ref: '#/components/schemas/Remote' } } },
    },
    responses: { '200': { description: 'OK' } },
  },
  'DELETE /remotes/:id': {
    summary: 'Remove a remote',
    tags: ['Remotes'],
    responses: { '200': { description: 'OK' } },
  },
  'POST /remotes/:id/test': {
    summary: 'Test SSH connectivity to a remote',
    tags: ['Remotes'],
    responses: { '200': { description: 'OK' } },
  },
  'POST /save-commands': {
    summary: 'Persist a session\'s saved command list',
    tags: ['Sessions'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: {
              sessionId: { type: 'string' },
              commands: { type: 'array', items: { type: 'string' } },
            },
            required: ['sessionId'],
          },
        },
      },
    },
    responses: {
      '200': {
        description: 'Success',
        content: {
          'application/json': {
            schema: { type: 'object', properties: { ok: { type: 'boolean' } } },
          },
        },
      },
      '400': {
        description: 'sessionId required',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
      '404': {
        description: 'not found',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /search': {
    summary: 'ripgrep content search',
    tags: ['Search'],
    parameters: [
      { name: 'root', in: 'query', required: true, schema: { type: 'string' } },
      { name: 'q', in: 'query', required: true, schema: { type: 'string' } },
      {
        name: 'case',
        in: 'query',
        required: false,
        schema: { type: 'string', enum: ['smart', 'sensitive', 'insensitive'], default: 'smart' },
      },
      {
        name: 'ignore',
        in: 'query',
        required: false,
        schema: { type: 'string' },
        description: 'Comma-separated ignore globs (max 32)',
      },
    ],
    responses: {
      '200': {
        description: 'OK',
        content: {
          'application/json': {
            schema: {
              type: 'object',
              properties: { results: { type: 'array', items: { type: 'object' } } },
            },
          },
        },
      },
    },
  },
  'GET /sessions': {
    summary: 'List all sessions (local + cached remote)',
    tags: ['Sessions'],
    responses: {
      '200': {
        description: 'Session list',
        content: {
          'application/json': {
            schema: { type: 'array', items: { $ref: '#/components/schemas/Session' } },
          },
        },
      },
    },
  },
  'POST /sessions': {
    summary: 'Create a session',
    description: '`?focus=1` tells clients to switch to the new tab.',
    tags: ['Sessions'],
    parameters: [
      { name: 'focus', in: 'query', required: false, schema: { type: 'string', enum: ['1'] } },
    ],
    requestBody: {
      required: false,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: {
              cwd: { type: 'string', description: 'Working directory (defaults to bridge CWD)' },
              name: { type: 'string' },
              model: { type: ['string', 'null'] },
              provider: { type: 'string', description: 'claude | codex | opencode …' },
              permissionMode: { type: 'string', default: 'default' },
              group_cwd: { type: 'string', description: 'Worktree spawn hint for auto-grouping' },
            },
          },
        },
      },
    },
    responses: {
      '200': {
        description: 'Created session',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Session' } } },
      },
      '404': {
        description: 'Remote not found',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'PATCH /sessions/:id': {
    summary: 'Rename / update a session',
    description: 'Partial update — only the supplied fields change. `status` is the reversible UI lifecycle: `archived` hides the tab (nothing is deleted), `open` restores it. Use DELETE for the irreversible path. Also reachable over MCP as `ui_update_session` / `ui_archive_session` / `ui_unarchive_session`.',
    tags: ['Sessions'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: {
              name: { type: 'string', description: 'New session name shown in the tab bar' },
              status: {
                type: 'string',
                enum: ['open', 'archived'],
                description: 'UI lifecycle: archived hides the tab (reversible)',
              },
              permissionMode: {
                type: 'string',
                description: 'default | acceptEdits | plan | bypassPermissions',
              },
            },
          },
        },
      },
    },
    responses: {
      '200': {
        description: 'Updated session',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Session' } } },
      },
    },
  },
  'DELETE /sessions/:id': {
    summary: 'Delete a session permanently',
    description: 'Irreversible — drops the session record, stops its provider, and purges its stored resources. To merely hide a tab, PATCH `status: "archived"` instead. `?purge=1` also deletes on-disk history + UI state (conversation unrecoverable). `?worktree=1` removes the git worktree when cwd looks like one (uncommitted work is lost). The main session cannot be deleted (403). Also reachable over MCP as `ui_delete_session`.',
    tags: ['Sessions'],
    parameters: [
      { name: 'purge', in: 'query', required: false, schema: { type: 'string', enum: ['1'] } },
      { name: 'worktree', in: 'query', required: false, schema: { type: 'string', enum: ['1'] } },
    ],
    responses: {
      '200': {
        description: 'Success',
        content: {
          'application/json': {
            schema: { type: 'object', properties: { ok: { type: 'boolean' } } },
          },
        },
      },
      '403': {
        description: 'Cannot delete main session',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
      '404': {
        description: 'Session not found',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /sessions/:id/board': {
    summary: 'Board, status and move history of a session',
    tags: ['Boards'],
    responses: {
      '200': { description: '`{ placement, board, status, events }`, or `{ placement: null }`' },
    },
  },
  'POST /sessions/:id/board/status': {
    summary: 'Set the status of a session by session id (for external pollers)',
    description: 'Idempotent: posting the status the session already has returns `changed: false` and records no history. Strict boards still enforce their transitions. `boardId` is only used to put a session that is on no board yet onto one.',
    tags: ['Boards'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: {
              status: { type: 'string', description: 'Status name, case-insensitive' },
              statusId: { type: 'string' },
              boardId: {
                type: 'string',
                description: 'Board to add the session to when it is on none',
              },
              actor: {
                type: 'string',
                enum: ['user', 'agent', 'automation'],
                default: 'automation',
              },
            },
          },
        },
      },
    },
    responses: {
      '200': { description: '`{ placement, changed, added: false, overWipLimit }`' },
      '201': {
        description: 'Session joined `boardId`: `{ placement, changed: true, added: true, overWipLimit }`',
      },
      '400': {
        description: 'Missing status',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
      '404': {
        description: 'Session or status not found, or session on no board and no boardId',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
      '409': {
        description: 'Blocked by the workflow, or session is on another board',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'POST /sessions/:id/clear': {
    summary: 'Clear the conversation',
    tags: ['Sessions'],
    responses: { '200': { description: 'OK' } },
  },
  'POST /sessions/:id/messages': {
    summary: 'Send a user message (HTTP equivalent of the `send_message` WS event)',
    tags: ['Sessions'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: {
              text: { type: 'string' },
              images: {
                type: 'array',
                items: {
                  type: 'object',
                  properties: {
                    media_type: { type: 'string' },
                    data: { type: 'string', description: 'base64' },
                  },
                },
              },
            },
            required: ['text'],
          },
        },
      },
    },
    responses: {
      '200': { description: 'OK' },
      '400': {
        description: 'text required',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /sessions/:id/notes': {
    summary: 'Read persistent notes for a session',
    tags: ['Sessions'],
    responses: {
      '200': { description: 'Notes content, revision and updatedAt' },
      '404': { description: 'Session not found' },
    },
  },
  'PUT /sessions/:id/notes': {
    summary: 'Save notes using their last-read revision',
    tags: ['Sessions'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            required: ['content', 'revision'],
            properties: {
              content: { type: 'string', maxLength: 100000 },
              revision: { type: 'integer', minimum: 0 },
            },
          },
        },
      },
    },
    responses: {
      '200': { description: 'Saved notes with incremented revision' },
      '400': { description: 'Invalid notes' },
      '404': { description: 'Session not found' },
      '409': { description: 'Notes changed since the supplied revision; reload before retrying' },
    },
  },
  'POST /sessions/:id/proposals/:pid/approve': {
    summary: 'Approve a proposal and apply it',
    tags: ['Requirements'],
    responses: {
      '200': { description: 'Requirements snapshot' },
      '409': {
        description: 'Already resolved',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'POST /sessions/:id/proposals/:pid/reject': {
    summary: 'Reject a proposal',
    tags: ['Requirements'],
    responses: {
      '200': { description: 'Requirements snapshot' },
      '409': {
        description: 'Already resolved',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /sessions/:id/requirements': {
    summary: 'Target, requirements, pending proposals and progress',
    tags: ['Requirements'],
    responses: {
      '200': { description: 'Requirements snapshot' },
      '404': {
        description: 'Session not found',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'POST /sessions/:id/requirements': {
    summary: 'Add requirements as the user',
    tags: ['Requirements'],
    requestBody: {
      required: true,
      content: {
        'application/json': { schema: { $ref: '#/components/schemas/RequirementsCreate' } },
      },
    },
    responses: {
      '201': { description: 'Requirements snapshot' },
      '400': {
        description: 'Invalid input',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'PATCH /sessions/:id/requirements/:rid': {
    summary: 'Approve, unlock, waive or edit a requirement',
    description: 'Send `{ action: "lock" | "unlock" | "waive", reason? }` for a lifecycle change, or a `{ title?, check? }` patch to edit it.',
    tags: ['Requirements'],
    responses: {
      '200': { description: 'Requirements snapshot' },
      '409': {
        description: 'Requirement is tampered',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'DELETE /sessions/:id/requirements/:rid': {
    summary: 'Delete a requirement (user only)',
    tags: ['Requirements'],
    responses: {
      '200': { description: 'Requirements snapshot' },
      '404': {
        description: 'Not found',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'POST /sessions/:id/requirements/:rid/proposals': {
    summary: 'Queue a change proposal',
    tags: ['Requirements'],
    responses: {
      '201': { description: 'Proposal' },
      '400': {
        description: 'Invalid input',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /sessions/:id/requirements/events': {
    summary: 'Append-only audit trail',
    tags: ['Requirements'],
    parameters: [{ name: 'limit', in: 'query', schema: { type: 'integer', default: 200 } }],
    responses: { '200': { description: 'Events, newest first' } },
  },
  'POST /sessions/:id/requirements/run': {
    summary: 'Run the checks server-side',
    description: 'Commands run via `bash -lc` in the session cwd; visual checks are graded by a separate judge model. Outcomes are written by the runner and signed — nothing else can set a requirement to passing.',
    tags: ['Requirements'],
    requestBody: {
      required: false,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: { ids: { type: 'array', items: { type: 'string' } } },
          },
        },
      },
    },
    responses: {
      '200': { description: 'Run summary + snapshot' },
      '404': {
        description: 'Session not found',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'PUT /sessions/:id/requirements/target': {
    summary: 'Set the session Target',
    tags: ['Requirements'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            required: ['target'],
            properties: { target: { type: 'string' } },
          },
        },
      },
    },
    responses: {
      '200': { description: 'Requirements snapshot' },
      '400': {
        description: 'Invalid input',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'POST /sessions/:id/restart': {
    summary: 'Restart provider preserving history',
    tags: ['Sessions'],
    responses: { '200': { description: 'OK' } },
  },
  'POST /sessions/:id/resume': {
    summary: 'Resume a stopped session',
    tags: ['Sessions'],
    responses: { '200': { description: 'OK' } },
  },
  'POST /sessions/:id/stop': {
    summary: 'Stop the underlying provider process',
    tags: ['Sessions'],
    responses: { '200': { description: 'OK' } },
  },
  'GET /sessions/:id/terminals': {
    summary: 'List a session\'s terminals',
    tags: ['Terminals'],
    responses: {
      '200': {
        description: 'OK',
        content: {
          'application/json': {
            schema: {
              type: 'object',
              properties: { terminals: { type: 'array', items: { type: 'object' } } },
            },
          },
        },
      },
    },
  },
  'POST /sessions/:id/terminals': {
    summary: 'Create a terminal (broadcasts terminal_created)',
    tags: ['Terminals'],
    requestBody: {
      required: false,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: {
              command: { type: 'string' },
              cwd: { type: 'string' },
              cols: { type: 'integer' },
              rows: { type: 'integer' },
              terminalName: { type: 'string' },
            },
          },
        },
      },
    },
    responses: {
      '200': { description: 'OK' },
      '500': {
        description: 'spawn failed',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /sessions/:id/terminals/:procId': {
    summary: 'Read one terminal (append ?output=1 for the buffer)',
    tags: ['Terminals'],
    parameters: [{ name: 'output', in: 'query', required: false, schema: { type: 'string' } }],
    responses: {
      '200': { description: 'OK' },
      '404': {
        description: 'not found',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'DELETE /sessions/:id/terminals/:procId': {
    summary: 'Kill a terminal (broadcasts terminal_removed)',
    tags: ['Terminals'],
    responses: {
      '200': { description: 'OK' },
      '404': {
        description: 'not found',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /tailscale/settings': {
    summary: 'Get Tailscale Funnel status',
    tags: ['Integrations'],
    responses: { '200': { description: 'OK' } },
  },
  'PUT /tailscale/settings': {
    summary: 'Enable / disable Tailscale Funnel',
    tags: ['Integrations'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: { type: 'object', properties: { funnelEnabled: { type: 'boolean' } } },
        },
      },
    },
    responses: {
      '200': { description: 'OK' },
      '400': {
        description: 'funnel toggle failed',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /telegram/settings': {
    summary: 'Get Telegram bot settings',
    description: 'Legacy view of the first Telegram channel of the Codiby Agent. The bot token is write-only: `botToken` is always empty and `hasToken` says whether one is stored.',
    tags: ['Integrations'],
    responses: {
      '200': {
        description: 'OK',
        content: {
          'application/json': {
            schema: {
              type: 'object',
              properties: {
                botToken: {
                  type: 'string',
                  enum: [''],
                  description: 'Always empty — the token is never read back',
                },
                hasToken: { type: 'boolean', description: 'A bot token is stored for the channel' },
                chatId: {
                  type: 'string',
                  description: 'First paired owner chat (legacy field); empty when none',
                },
                chatIds: {
                  type: 'array',
                  items: { type: 'string' },
                  description: 'Every Telegram chat id the agent takes orders from',
                },
                running: { type: 'boolean' },
                botUsername: {
                  type: 'string',
                  nullable: true,
                  description: 'The bot\'s @username once it has connected',
                },
                channelId: {
                  type: 'string',
                  nullable: true,
                  description: 'Agent channel id backing these settings; null before one exists',
                },
                agentEnabled: {
                  type: 'boolean',
                  description: 'The Codiby Agent is enabled on this host',
                },
              },
              required: [
                'botToken',
                'hasToken',
                'chatId',
                'chatIds',
                'running',
                'botUsername',
                'channelId',
                'agentEnabled',
              ],
            },
          },
        },
      },
    },
  },
  'PUT /telegram/settings': {
    summary: 'Update Telegram bot settings (restarts the bot)',
    description: 'Owner change: needs the bearer token or the bridge\'s own UI; a bare localhost caller gets 403. An empty `botToken` keeps the stored one.',
    tags: ['Integrations'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: {
              botToken: {
                type: 'string',
                description: 'New token from @BotFather; empty keeps the current one',
              },
              clearToken: {
                type: 'boolean',
                description: 'Remove the stored token (ignored when botToken is set)',
              },
              chatId: { type: 'string', description: 'Chat id to add to the owner chats' },
            },
          },
        },
      },
    },
    responses: {
      '200': {
        description: 'Saved',
        content: {
          'application/json': {
            schema: {
              type: 'object',
              properties: { ok: { type: 'boolean' }, running: { type: 'boolean' } },
              required: ['ok', 'running'],
            },
          },
        },
      },
      '400': {
        description: 'Invalid token or chat id',
        content: {
          'application/json': {
            schema: {
              type: 'object',
              properties: {
                ok: { type: 'boolean' },
                running: { type: 'boolean' },
                error: { type: 'string' },
              },
            },
          },
        },
      },
      '403': {
        description: 'Not the bridge token nor the bridge UI',
        content: { 'application/json': { schema: { $ref: '#/components/schemas/Error' } } },
      },
    },
  },
  'GET /terminal-shells': {
    summary: 'Host platform and the Windows terminal shells installed (empty off Windows)',
    tags: ['Preferences'],
    responses: { '200': { description: 'OK' } },
  },
  'POST /ui-log': {
    summary: 'Append a line to the bridge log from the UI',
    tags: ['Health'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: { type: 'object', properties: { msg: { type: 'string' } }, required: ['msg'] },
        },
      },
    },
    responses: {
      '200': {
        description: 'Success',
        content: {
          'application/json': {
            schema: { type: 'object', properties: { ok: { type: 'boolean' } } },
          },
        },
      },
    },
  },
  'GET /user-home': {
    summary: 'Current user\'s home directory',
    tags: ['Files'],
    responses: {
      '200': {
        description: 'OK',
        content: {
          'application/json': {
            schema: { type: 'object', properties: { home: { type: 'string' } } },
          },
        },
      },
    },
  },
  'GET /voice/settings': {
    summary: 'Get voice mode settings',
    description: 'Spoken-reply provider, voice, speed and pacing. The ElevenLabs API key is write-only: `elevenlabs.configured` says whether one is saved.',
    tags: ['Integrations'],
    responses: {
      '200': {
        description: 'OK',
        content: {
          'application/json': {
            schema: {
              type: 'object',
              properties: {
                ttsProvider: { type: 'string', enum: ['deepgram', 'elevenlabs'] },
                ttsSpeed: { type: 'number' },
                deepgramVoice: { type: 'string' },
                sendAfterMs: { type: 'integer' },
                fastAgent: { type: 'boolean' },
                elevenlabs: {
                  type: 'object',
                  properties: {
                    configured: { type: 'boolean', description: 'An ElevenLabs API key is saved' },
                    voiceId: { type: 'string' },
                    modelId: { type: 'string' },
                  },
                },
                speedRange: {
                  type: 'object',
                  additionalProperties: {
                    type: 'object',
                    properties: { min: { type: 'number' }, max: { type: 'number' } },
                  },
                },
              },
            },
          },
        },
      },
    },
  },
  'PUT /voice/settings': {
    summary: 'Update voice mode settings',
    description: 'Partial update. `elevenlabs.apiKey` follows the Deepgram key rules: non-empty replaces, empty or missing keeps, `elevenlabs.clearApiKey: true` (or `apiKey: null`) removes.',
    tags: ['Integrations'],
    requestBody: {
      required: true,
      content: { 'application/json': { schema: { type: 'object', additionalProperties: true } } },
    },
    responses: {
      '200': {
        description: 'Success',
        content: {
          'application/json': {
            schema: { type: 'object', properties: { ok: { type: 'boolean' } } },
          },
        },
      },
    },
  },
  'POST /worktree': {
    summary: 'Create a git worktree',
    tags: ['Worktree'],
    requestBody: {
      required: true,
      content: {
        'application/json': {
          schema: {
            type: 'object',
            properties: { repoPath: { type: 'string' }, branch: { type: 'string' } },
          },
        },
      },
    },
    responses: { '200': { description: 'OK' } },
  },
  'GET /ws': {
    summary: 'Multiplexed frontend WebSocket (upgrade)',
    description: 'Primary realtime channel. On connect the server pushes `welcome`, `preferences`, then `sessions`. Client sends events like `active_tab_change`, `send_message`, `subscribe`. **Not a REST endpoint** — perform a WebSocket upgrade to `ws(s)://host/ws`.',
    tags: ['WebSockets'],
    responses: { '101': { description: 'Switching Protocols (WebSocket)' } },
  },
};

// ── Written for routes the old hand-made spec never covered ─────────────────

const ui = (summary: string): RouteDoc => doc('UI', summary);

const written: RouteDocs = {
  // UI shell and assets (public; the UI authenticates its own API calls)
  'GET /': ui('Desktop UI shell'),
  'GET /index.html': ui('Desktop UI shell'),
  'GET /m': ui('Mobile UI shell'),
  'GET /m/': ui('Mobile UI shell'),
  'GET /m/index.html': ui('Mobile UI shell'),
  'GET /manifest.webmanifest': ui('PWA manifest'),
  'GET /favicon.svg': ui('Favicon (SVG)'),
  'GET /favicon.ico': ui('Favicon (ICO)'),
  'GET /sw.js': ui('PWA service worker'),
  'GET /brand/*': ui('Brand images'),
  'GET /assets/*': ui('Hashed UI bundles (cached as immutable)'),
  'GET /runtime/*': ui('Shared React runtime for the importmap (host and plugins)'),
  'GET /fonts.css': ui('@font-face rules for the self-hosted typefaces'),
  'GET /fonts/*': ui('Self-hosted font files'),

  // API docs
  'GET /docs': doc('Docs', 'Swagger UI for this API'),
  'GET /docs/index.html': doc('Docs', 'Swagger UI for this API'),
  'GET /docs/openapi.json': doc('Docs', 'This OpenAPI document, generated from the registered routes'),
  'GET /docs/health': doc('Docs', 'Docs readiness probe', { responses: { 200: json({ type: 'object', properties: { ok: { type: 'boolean' }, apiPort: { type: 'integer' } } }) } }),
  'GET /docs/:asset': doc('Docs', 'Swagger UI static asset'),

  // Host
  'GET /host': doc('System', 'Host identity, app version and whether the bridge can update itself'),
  'POST /self-update': doc('System', 'Update this bridge to the latest release and restart it'),
  'POST /stats/overview': doc('System', 'Usage statistics for a set of sessions', {
    requestBody: body({ type: 'object', properties: { sessionIds: { type: 'array', items: { type: 'string' } }, days: { type: 'integer' } } }),
  }),

  // MCP + plugins
  'ALL /mcp': doc('MCP', 'The `codiby-code` MCP server (Streamable HTTP)', {
    description: 'Agent sessions reach it at `http://localhost:<port>/mcp` with an `x-session-id` header that binds the calling session; a request for another session\'s MCP session gets 409.',
    parameters: [{ name: 'x-session-id', in: 'header', required: false, schema: { type: 'string' }, description: 'The calling Codiby session.' }],
  }),
  'ALL /plugins/*': doc('Plugins', 'A plugin\'s own routes and static files (`/plugins/<id>/…`)', {
    description: 'Routes are registered at runtime by each plugin in `~/.codiby/plugins/<id>`, so they are not listed here. `/plugins/<id>/static/<file>` serves the plugin\'s files.',
  }),

  // Sessions
  'GET /sessions/search': doc('Sessions', 'Search session transcripts', { parameters: [query('q', 'Text to find.'), query('status', 'Only sessions with this status.')] }),
  'GET /sessions/auto-group': doc('Sessions', 'Preview grouping loose sessions into tab groups'),
  'POST /sessions/auto-group': doc('Sessions', 'Group loose sessions into tab groups', {
    requestBody: body({ type: 'object', properties: { dryRun: { type: 'boolean' }, remote: { type: 'array', items: { type: 'object', properties: { id: { type: 'string' }, cwd: { type: 'string' } } } } } }, false),
  }),
  'POST /sessions/:id/branch': doc('Sessions', 'Fork a session into a new one with the same history'),
  'POST /sessions/:id/provider': doc('Sessions', 'Move a session to another provider, keeping its history', {
    requestBody: body({ type: 'object', required: ['provider'], properties: { provider: { type: 'string', description: 'claude, codex, opencode, antigravity…' } } }),
  }),
  'GET /sessions/:id/suggestions': doc('Sessions', 'Suggested next prompts for a session'),
  'GET /sessions/:id/messages': doc('Sessions', 'Message history, paginated by sequence number', {
    parameters: [
      query('before_seq', 'Return messages before this sequence number.', true, 'integer'),
      query('after_seq', 'Return messages after this sequence number instead.', false, 'integer'),
      query('limit', 'Page size, 1–500 (default 200).', false, 'integer'),
    ],
  }),
  'GET /sessions/:id/tasks/:taskId/messages': doc('Sessions', 'Messages of one task (sub-agent run) in a session'),
  'GET /sessions/:id/tasks/:taskId/agents': doc('Sessions', 'Sub-agents started by a task'),
  'GET /sessions/:id/tasks/:taskId/agents/:agentId/messages': doc('Sessions', 'One sub-agent\'s conversation'),
  'GET /interrupted-sessions': doc('Sessions', 'Sessions whose turn a restart cut off'),
  'POST /interrupted-sessions/resume': doc('Sessions', 'Resume interrupted sessions', { requestBody: body({ type: 'object', properties: { ids: { type: 'array', items: { type: 'string' } } } }) }),
  'POST /interrupted-sessions/dismiss': doc('Sessions', 'Dismiss interrupted sessions (all when `ids` is omitted)', { requestBody: body({ type: 'object', properties: { ids: { type: 'array', items: { type: 'string' } } } }, false) }),
  'GET /codex/threads': doc('Sessions', 'Codex CLI threads that can be imported', { parameters: [query('limit', 'At most this many (default 50, max 200).', false, 'integer')] }),
  'POST /codex/threads/:id/import': doc('Sessions', 'Import a Codex CLI thread as a session'),
  'GET /mobile/home': doc('Mobile', 'Snapshot for the mobile Home screen (gzip, ETag)'),
  'GET /session-checklist/:sessionId': doc('Sessions', 'A session\'s checklist'),
  'POST /session-checklist/:sessionId': doc('Sessions', 'Edit a session\'s checklist from the UI'),

  // Session resources
  'GET /sessions/:id/resources': doc('Resources', 'Files and images attached to a session', { parameters: [query('kind', 'Only resources of this kind.')] }),
  'POST /sessions/:id/resources': doc('Resources', 'Attach a resource (JSON or multipart file upload)'),
  'GET /sessions/:id/resources/:rid': doc('Resources', 'One resource\'s metadata'),
  'GET /sessions/:id/resources/:rid/raw': doc('Resources', 'One resource\'s content'),
  'PATCH /sessions/:id/resources/:rid': doc('Resources', 'Rename or update a resource'),
  'DELETE /sessions/:id/resources/:rid': doc('Resources', 'Delete a resource'),

  // Published ports
  'GET /sessions/:id/published-ports': doc('Network', 'Ports a session publishes'),
  'POST /sessions/:id/published-ports': doc('Network', 'Publish one of a session\'s ports'),
  'DELETE /sessions/:id/published-ports/:publicPort': doc('Network', 'Stop publishing a port'),

  // Providers
  'GET /providers/codex/info': doc('Providers', 'Codex CLI version and models'),
  'GET /providers/antigravity/info': doc('Providers', 'Antigravity CLI info', { parameters: [query('refresh', '`1` to skip the cache.')] }),
  'GET /providers/claude/version': doc('Providers', 'Installed and latest Claude Code version'),
  'POST /providers/claude/update': doc('Providers', 'Update Claude Code'),
  'GET /providers/claude/auth': doc('Providers', 'Claude Code login status'),
  'GET /providers/claude/login': doc('Providers', 'State of the Claude login flow'),
  'POST /providers/claude/login': doc('Providers', 'Start the Claude login flow', { requestBody: body({ type: 'object', properties: { method: { type: 'string', enum: ['claudeai', 'console'] } } }, false) }),
  'POST /providers/claude/login/code': doc('Providers', 'Submit the Claude login code', { requestBody: body({ type: 'object', required: ['code'], properties: { code: { type: 'string' } } }) }),
  'DELETE /providers/claude/login': doc('Providers', 'Cancel the Claude login flow'),
  'POST /providers/claude/logout': doc('Providers', 'Log Claude Code out'),
  'GET /providers/antigravity/login': doc('Providers', 'State of the Antigravity login flow'),
  'POST /providers/antigravity/login': doc('Providers', 'Start the Antigravity login flow'),
  'POST /providers/antigravity/login/code': doc('Providers', 'Submit the Antigravity login code', { requestBody: body({ type: 'object', required: ['code'], properties: { code: { type: 'string' } } }) }),
  'DELETE /providers/antigravity/login': doc('Providers', 'Cancel the Antigravity login flow'),
  'POST /providers/antigravity/logout': doc('Providers', 'Log Antigravity out'),
  'GET /providers/usage': doc('Providers', 'Plan usage and limits per provider', { parameters: [query('refresh', '`1` to skip the cache.')] }),

  // Files
  'GET /browse-dirs': doc('Files', 'Folder picker: subfolders of a path, with git branches', { parameters: [query('path', 'Folder to list (default: home).')] }),
  'GET /file-raw': doc('Files', 'A file\'s raw bytes', { parameters: [query('path', 'Absolute path.', true)] }),
  'PUT /file-raw': doc('Files', 'Overwrite a file with the raw request body', { parameters: [query('path', 'Absolute path.', true)] }),
  'POST /snippet': doc('Files', 'Save pasted text as a file in the session', {
    requestBody: body({ type: 'object', required: ['sessionId', 'content'], properties: { sessionId: { type: 'string' }, content: { type: 'string' }, ext: { type: 'string' } } }),
  }),

  // Git / PRs / worktrees
  'GET /pr-diff': doc('Git', 'A pull request\'s diff', { parameters: [query('number', 'PR number.', true), query('cwd', 'Repository folder.')] }),
  'GET /pr-review-threads': doc('Git', 'A pull request\'s review threads', { parameters: [query('number', 'PR number.', true), query('cwd', 'Repository folder.')] }),
  'POST /pr-comment': doc('Git', 'Comment on a pull request'),
  'POST /pr-merge': doc('Git', 'Merge a pull request'),
  'POST /worktree/remove': doc('Worktree', 'Remove a git worktree'),

  // Inbox
  'GET /inbox': doc('Inbox', 'Open inbox items (review requests, PR activity, Slack)'),
  'POST /inbox/:id/done': doc('Inbox', 'Mark an item done'),
  'POST /inbox/:id/read': doc('Inbox', 'Mark an item read'),
  'POST /inbox/:id/session': doc('Inbox', 'Link an item to a session', { requestBody: body({ type: 'object', required: ['sessionId'], properties: { sessionId: { type: 'string' } } }) }),
  'POST /inbox/:id/decline-review': doc('Inbox', 'Decline a review request (removes you as reviewer on GitHub)'),
  'POST /inbox/refresh': doc('Inbox', 'Poll GitHub for pull request activity now'),

  // Slack
  'GET /integrations/slack': doc('Integrations', 'Slack connections and the app manifest to create one'),
  'PUT /integrations/slack/:id': doc('Integrations', 'Connect a Slack workspace', { requestBody: body({ type: 'object', properties: { appToken: { type: 'string' }, userToken: { type: 'string' } } }) }),
  'DELETE /integrations/slack/:id': doc('Integrations', 'Disconnect a Slack workspace'),
  'POST /integrations/slack/:id/move': doc('Integrations', 'Move a Slack connection', { requestBody: body({ type: 'object', required: ['to'], properties: { to: { type: 'string' } } }) }),
  'GET /integrations/slack/:id/thread': doc('Integrations', 'Messages of a Slack thread', { parameters: [query('channel', 'Channel id.', true), query('ts', 'Message timestamp.', true), query('threadTs', 'Thread timestamp, when the message is a reply.'), query('limit', 'At most this many.', false, 'integer')] }),
  'POST /integrations/slack/:id/reply': doc('Integrations', 'Post a Slack message or thread reply', {
    requestBody: body({ type: 'object', required: ['channel', 'text'], properties: { channel: { type: 'string' }, threadTs: { type: ['string', 'null'] }, text: { type: 'string' }, itemId: { type: 'string' } } }),
  }),
  'POST /integrations/slack/:id/react': doc('Integrations', 'Add or remove a Slack reaction', {
    requestBody: body({ type: 'object', required: ['channel', 'ts', 'name'], properties: { channel: { type: 'string' }, ts: { type: 'string' }, name: { type: 'string' }, remove: { type: 'boolean' } } }),
  }),
  'POST /integrations/slack/:id/dm': doc('Integrations', 'Open a Slack direct message', { requestBody: body({ type: 'object', required: ['user'], properties: { user: { type: 'string' } } }) }),
  'GET /integrations/slack-emoji': doc('Integrations', 'Search emoji by name', { parameters: [query('q', 'Name to search.')] }),
  'GET /deepgram/voices': doc('Integrations', 'Deepgram Aura voices'),
  'GET /elevenlabs/voices': doc('Integrations', 'ElevenLabs voices'),

  // Preferences, skills, memory
  'GET /keybindings': doc('Preferences', 'Keybinding overrides'),
  'PUT /keybindings': doc('Preferences', 'Replace the keybinding overrides (command id → chord, or null to unbind)'),
  'GET /skills': doc('Skills', 'Skills available to agents', { parameters: [query('scope', 'user or project.'), query('root', 'Project folder, for project skills.')] }),
  'POST /skills': doc('Skills', 'Create a skill'),
  'GET /skills/:id': doc('Skills', 'One skill'),
  'PUT /skills/:id': doc('Skills', 'Update a skill'),
  'DELETE /skills/:id': doc('Skills', 'Delete a skill'),
  'GET /memory': doc('Memory', 'Agents\' memory files on this host (global instructions and saved memories)'),
  'GET /memory/file': doc('Memory', 'Read one memory file', { parameters: memoryParams }),
  'PUT /memory/file': doc('Memory', 'Write one memory file', { parameters: memoryParams }),
  'DELETE /memory/file': doc('Memory', 'Delete one memory file', { parameters: memoryParams }),
  'PUT /memory/settings': doc('Memory', 'Memory settings'),

  // Remotes, pairing, peers, tunnels
  'GET /remotes/wsl/distros': doc('Remotes', 'WSL distros on this Windows host'),
  'POST /remotes/wsl/install': doc('Remotes', 'Install the bridge in a WSL distro and add it as a remote'),
  'POST /remotes/:id/pair': doc('Pairing', 'Pair with a remote bridge (this side starts it)'),
  'GET /pairings': doc('Pairing', 'Bridges paired with this one, and the default permissions'),
  'DELETE /pairings/:id{[a-f0-9-]+}': doc('Pairing', 'Unpair a bridge'),
  'POST /peer/pair/:step{prepare|configure|commit|cancel}': doc('Pairing', 'Incoming pairing from another bridge, one step at a time', {
    parameters: [{ name: 'step', in: 'path', required: true, schema: { type: 'string', enum: ['prepare', 'configure', 'commit', 'cancel'] } }],
    description: 'JSON body of at most 16 KB.',
  }),
  'POST /peer/projects': doc('Peers', 'Receive projects replicated from a paired bridge (needs a write pairing)'),
  'POST /peer/tools': doc('Peers', 'Run an MCP tool for a paired bridge (cross-host `ui_*` tools)'),
  'GET /remote-tunnels/events': doc('Tunnels', 'Server-sent events: tunnel status changes', {
    responses: { 200: { description: 'text/event-stream of `{ remoteId, status, lastError, port }`' } },
  }),
  'POST /remote-tunnels/:rid/acquire': doc('Tunnels', 'Open (or reuse) the SSH tunnel to a remote', { responses: { 200: json({ type: 'object', properties: { port: { type: 'integer' } } }) } }),
  'POST /remote-tunnels/:rid/release': doc('Tunnels', 'Release a reference to the tunnel'),
  'GET /remote-tunnels/:rid/status': doc('Tunnels', 'Tunnel status and last error'),
  'POST /remote-tunnels/:rid/disconnect': doc('Tunnels', 'Close the tunnel'),
  'POST /remote-tunnels/:rid/probe': doc('Tunnels', 'Check the remote bridge\'s health through the tunnel'),
  'GET /remote-tunnels/:rid/forwards': doc('Tunnels', 'Active port forwards'),
  'POST /remote-tunnels/:rid/forwards': doc('Tunnels', 'Forward a remote port to this host', {
    requestBody: body({ type: 'object', required: ['remotePort'], properties: { remotePort: { type: 'integer' }, localPort: { type: 'integer' }, label: { type: 'string' } } }),
  }),
  'DELETE /remote-tunnels/:rid/forwards': doc('Tunnels', 'Remove a port forward', {
    parameters: [query('localPort', 'Local port.', true, 'integer'), query('remotePort', 'Remote port.', true, 'integer')],
  }),

  // Automations
  'POST /automations/:id/webhook': doc('Automations', 'Run an automation from a webhook (the body is passed to the run)'),

  // WebSockets
  'GET /phone/ws': ws('Phone agent: the Android app dials in so agents can read and drive the phone', 'Client sends `hello`, `capabilities`, `result`; the bridge sends `welcome` and `command`.'),
  'GET /voice/ws/:sessionId': ws('Voice mode: microphone audio in, spoken replies out', 'Binary audio and `interrupt` / `tts` in; `ready`, `transcript`, `utterance`, `tts_start`, `tts_end`, `barge_in`, `voice_state`, `agent_action`, `pending_send`, `error` out.'),
  'GET /dictation/ws': ws('Composer dictation: PCM16 audio in, live transcript out', undefined, [query('sample_rate', 'Sample rate of the PCM16 audio.', false, 'integer')]),
};

export const routeDocs: RouteDocs = { ...carried, ...written };
