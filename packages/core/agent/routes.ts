/**
 * HTTP entry point for `/agent/*`. index.ts mounts `createAgentApi()` before
 * its own bearer-token check; routes marked `public` authenticate themselves
 * (webhook secrets, OAuth state), every other route requires the bridge's
 * normal auth, and
 * `sensitive` ones (owner changes, secrets — every mutation by default) also
 * want the bearer token or the bridge's own UI, not just any localhost caller.
 */

import { and, desc, eq } from 'drizzle-orm';
import { Hono, type Context } from 'hono';
import { z } from 'zod';
import { gate, type BridgeEnv } from '../api/http';
import { withDoc, type HostScope } from '../api/openapi';
import { validateRequest } from '../api/validate';
import { database } from '../database';
import { agentMessages } from '../database/schema';
import { logError } from '../lib/logger';
import { OWNER_READ_VERIFICATION_ERROR, OWNER_VERIFICATION_ERROR } from '../network/local-trust';
import { getSessionState } from '../session/state';
import { agentHostLabel, isAgentEnabled, loadAgentConfig, patchAgentConfig } from './config';
import { HttpError, errorJson, json, readBody } from './http';
import { listChannels } from './outbox';
import { emitAgentConfigChanged, listRoutes, matchRoute, registerRoutes, syncAgentLifecycle } from './registry';
import { applyAgentConfigToSession, getAgentSession, ensureAgentSession, syncAgentSessionName, AGENT_SESSION_ID } from './session';
import type { AgentRequestAuth, AgentRoute } from './types';

/**
 * Paths that are sensitive whichever area registers them and whatever they
 * say: the vault's secrets (even their names map out what the owner has
 * logged into) and a channel's secret.
 */
const ALWAYS_SENSITIVE = [/^\/agent\/secrets(?:\/|$)/, /^\/agent\/channels\/:[^/]+\/secret$/];

/**
 * Reads that hand out the owner's personal data — conversations, the people
 * directory, memories, which channels reach the owner, the activity log and
 * pending approvals. The desktop UI (same-origin page) and token holders keep
 * reading them; an unverified local caller does not.
 */
const SENSITIVE_READS = [
  /^\/agent\/messages$/,
  /^\/agent\/people(?:\/|$)/,
  /^\/agent\/memory(?:\/|$)/,
  /^\/agent\/channels$/,
  /^\/agent\/activity$/,
  /^\/agent\/approvals$/,
];

/** Explicit flag, else every non-public mutation (see AgentRoute.sensitive). */
export function isSensitiveRoute(route: AgentRoute): boolean {
  if (route.public) return false;
  if (ALWAYS_SENSITIVE.some(re => re.test(route.path))) return true;
  if (route.method === 'GET' && SENSITIVE_READS.some(re => re.test(route.path))) return true;
  return route.sensitive ?? route.method !== 'GET';
}

/**
 * What a request through the hub needs (api/openapi.ts `HostScope`). Public
 * routes answer outside services directly and the vault never leaves the
 * host, so both are `local`; the rest follow their method.
 */
export function agentRouteScope(route: AgentRoute): HostScope {
  if (route.scope) return route.scope;
  if (route.public || ALWAYS_SENSITIVE.some(re => re.test(route.path))) return 'local';
  return route.method === 'GET' ? 'read' : 'write';
}

/** The gate in front of one agent route; public routes have none. */
function routeGate(route: AgentRoute) {
  if (route.public) return null;
  const sensitive = isSensitiveRoute(route);
  return gate(
    sensitive ? 'owner' : 'bridge',
    (c) => c.get('authenticated') && (!sensitive || c.get('ownerVerified')),
    // The agent session's own Bash is a localhost caller too: `curl -X PUT
    // localhost:3111/agent/config` must not be how a prompt injection adds an
    // owner, reveals a webhook token or approves its own request.
    (c) => !c.get('authenticated')
      ? new Response('Unauthorized', { status: 401 })
      : errorJson(route.method === 'GET' ? OWNER_READ_VERIFICATION_ERROR : OWNER_VERIFICATION_ERROR, 403),
  );
}

let built: { count: number; api: Hono<BridgeEnv> } | null = null;

/**
 * Every registered agent route as a Hono route, each behind its own gate,
 * plus JSON 404/405 answers for the rest of `/agent/*`. index.ts mounts it
 * before the bridge's token check, so the public routes stay reachable.
 * Rebuilt when a route is registered after the last build (tests do that).
 */
export function createAgentApi(): Hono<BridgeEnv> {
  const routes = listRoutes();
  if (built && built.count === routes.length) return built.api;
  const api = new Hono<BridgeEnv>();
  for (const route of routes) {
    const handler = withDoc(async (c: Context<BridgeEnv>) => {
      const req = c.req.raw;
      try {
        return await route.handler(req, c.req.param() as Record<string, string>, new URL(req.url));
      } catch (err) {
        if (err instanceof HttpError) return errorJson(err.message, err.status);
        logError(`[agent] ${req.method} ${c.req.path} failed: ${err instanceof Error ? err.stack || err.message : err}`);
        // Public routes answer anyone on the internet: keep internals (paths,
        // upstream responses) for the log and the owner's own UI.
        return errorJson(c.get('authenticated') && err instanceof Error ? err.message : 'Internal error', 500);
      }
    }, {
      summary: route.summary, description: route.description, tags: ['Agent'],
      query: route.query, body: route.body, response: route.response, status: route.status, validate: route.validate,
      scope: agentRouteScope(route),
    });
    const chain = [routeGate(route), validateRequest(`${route.method} ${route.path}`, route), handler]
      .filter((h): h is NonNullable<typeof h> => !!h);
    api.on(route.method, route.path, ...(chain as [typeof handler]));
    // Previous paths of this route keep answering, marked deprecated in the spec.
    for (const old of route.aliases ?? []) {
      const [method, path] = old.split(' ') as [string, string];
      const legacy = withDoc((c: Context<BridgeEnv>) => handler(c), {
        summary: `Deprecated: use ${route.method} ${route.path}`,
        description: `Old path of \`${route.method} ${route.path}\`; it answers the same way.`,
        tags: ['Agent'], query: route.query, body: route.body, response: route.response, status: route.status,
        validate: route.validate, deprecated: true, scope: agentRouteScope(route),
      });
      const legacyChain = [routeGate(route), validateRequest(old, route), legacy]
        .filter((h): h is NonNullable<typeof h> => !!h);
      api.on(method, path, ...(legacyChain as [typeof legacy]));
    }
  }
  const fallback = (c: Context<BridgeEnv>) => {
    const match = matchRoute(c.req.method, c.req.path);
    return match && 'methodNotAllowed' in match ? errorJson('Method not allowed', 405) : errorJson('Not found', 404);
  };
  api.all('/agent', fallback);
  api.all('/agent/*', fallback);
  built = { count: routes.length, api };
  return api;
}

/**
 * Answers one `/agent/*` request outside the bridge (tests, in-process
 * callers). `auth` is how the caller is vouched for; a plain boolean means
 * fully trusted or not at all.
 */
export async function handleAgentRoute(req: Request, url: URL, auth: boolean | AgentRequestAuth): Promise<Response | null> {
  if (url.pathname !== '/agent' && !url.pathname.startsWith('/agent/')) return null;
  const { authenticated, ownerVerified } = typeof auth === 'boolean' ? { authenticated: auth, ownerVerified: auth } : auth;
  const app = new Hono<BridgeEnv>();
  app.use('*', async (c, next) => {
    c.set('authenticated', authenticated);
    c.set('ownerVerified', ownerVerified);
    await next();
  });
  app.route('/', createAgentApi());
  return app.fetch(req);
}

function channelSummaries() {
  return listChannels().map(ch => ({
    id: ch.id,
    type: ch.type,
    name: ch.name,
    capabilities: ch.capabilities,
    status: ch.status(),
    ownerPaired: !!ch.ownerAddress(),
  }));
}

const personaSchema = z.object({
  name: z.string(),
  emoji: z.string(),
  language: z.string().describe("BCP-47 tag the agent replies in, or '' to mirror the owner."),
  timezone: z.string().describe('IANA time zone for dates, reminders and quiet hours.'),
  style: z.string().describe('Free-form tone guidance appended to the persona prompt.'),
});
const ownerSchema = z.object({
  name: z.string(),
  telegramChatIds: z.array(z.string()).describe('Telegram chat ids allowed to give orders.'),
  whatsappJids: z.array(z.string()).describe('WhatsApp numbers or JIDs allowed to give orders.'),
  emails: z.array(z.string()),
});
const quietHoursSchema = z.object({
  enabled: z.boolean(),
  start: z.string().describe('Local HH:MM.'),
  end: z.string().describe('Local HH:MM.'),
});
const agentConfigSchema = z.object({
  enabled: z.boolean().describe('Run the agent and its channels on this host.'),
  persona: personaSchema,
  owner: ownerSchema,
  workspaceDir: z.string().describe("The agent session's working directory."),
  quietHours: quietHoursSchema,
  preferredChannel: z.string().nullable().describe('Channel id for proactive messages; null = the one the owner used last.'),
  provider: z.string(),
  model: z.string().nullable(),
});
const agentMessageSchema = z.object({
  id: z.string(),
  direction: z.enum(['in', 'out']),
  channelId: z.string(),
  channelType: z.string(),
  peer: z.string().describe('Channel-native address (chat id, JID…).'),
  peerName: z.string().nullable(),
  trusted: z.boolean(),
  kind: z.string().describe('text, file, approval or voice.'),
  text: z.string(),
  media: z.string().describe('JSON array of { kind, mime, path?, name? }.'),
  externalId: z.string().nullable(),
  status: z.string().describe('in: received, delivered, consumed · out: queued, sent, failed, unconfirmed.'),
  attempts: z.number(),
  error: z.string().nullable(),
  createdAt: z.number(),
  updatedAt: z.number(),
  handledAt: z.number().nullable(),
});

/** The keys PUT /agent/config may change; each one optional. */
const agentConfigPatchSchema = z.object({
  enabled: z.boolean(),
  persona: personaSchema.partial(),
  owner: ownerSchema.partial(),
  workspaceDir: z.string(),
  quietHours: quietHoursSchema.partial(),
  preferredChannel: z.string().nullable(),
  provider: z.string().nullable().describe('A registered provider name.'),
  model: z.string().nullable(),
}).partial();

registerRoutes([
  {
    method: 'GET',
    path: '/agent/status',
    summary: 'Agent status: enabled, session, channels',
    response: z.object({
      enabled: z.boolean(),
      host: z.string(),
      persona: personaSchema,
      session: z.object({
        id: z.string(),
        name: z.string(),
        runtimeStatus: z.enum(['starting', 'running', 'stopped']),
        permissionMode: z.string(),
        isStreaming: z.boolean(),
        pendingApproval: z.object({ requestId: z.string(), toolName: z.string() }).nullable(),
        messageCount: z.number(),
      }).nullable(),
      channels: z.array(z.object({
        id: z.string(),
        type: z.string(),
        name: z.string(),
        capabilities: z.record(z.string(), z.unknown()),
        status: z.object({ connected: z.boolean(), detail: z.string().optional(), lastError: z.string().nullable().optional() }),
        ownerPaired: z.boolean(),
      })),
    }),
    handler: () => {
      const cfg = loadAgentConfig();
      const session = getAgentSession();
      const state = session ? getSessionState(AGENT_SESSION_ID) : null;
      return json({
        enabled: cfg.enabled,
        host: agentHostLabel(),
        persona: cfg.persona,
        session: session ? {
          id: session.id,
          name: session.name,
          runtimeStatus: session.runtimeStatus,
          permissionMode: session.permissionMode,
          isStreaming: !!state?.isStreaming,
          pendingApproval: state?.permRequest ? { requestId: state.permRequest.requestId, toolName: state.permRequest.toolName } : null,
          messageCount: state?.messages.length ?? 0,
        } : null,
        channels: channelSummaries(),
      });
    },
  },
  {
    method: 'GET',
    path: '/agent/config',
    summary: 'Agent configuration',
    response: agentConfigSchema,
    // Who the agent obeys: the owner's Telegram chats, WhatsApp numbers and
    // emails. The app reads it as a same-origin page (Sec-Fetch-Site) or with
    // the token; the agent's own `curl localhost` does not.
    sensitive: true,
    handler: () => json(loadAgentConfig()),
  },
  {
    method: 'POST',
    path: '/agent/config/update',
    aliases: ['PUT /agent/config'],
    summary: 'Update the agent configuration',
    description: 'Partial update: only the keys sent change, and nested objects (persona, owner, quietHours) are merged. Other keys are ignored. Returns the new configuration.',
    body: agentConfigPatchSchema,
    response: agentConfigSchema,
    // Who the agent obeys (owner ids) lives here.
    sensitive: true,
    handler: async (req) => {
      const body = await readBody<Record<string, unknown>>(req);
      if (!body || typeof body !== 'object' || Array.isArray(body)) throw new HttpError(400, 'Body must be a JSON object');
      // Every key is type-checked here, not only by the store's normalizer.
      const checked = agentConfigPatchSchema.safeParse(body);
      if (!checked.success) {
        const issue = checked.error.issues[0]!;
        throw new HttpError(400, `${issue.path.join('.') || 'body'}: ${issue.message}`);
      }
      const before = loadAgentConfig();
      const allowed = ['enabled', 'persona', 'owner', 'workspaceDir', 'quietHours', 'preferredChannel', 'provider', 'model'];
      const patch: Record<string, unknown> = {};
      for (const k of allowed) if (k in body) patch[k] = body[k];
      const next = patchAgentConfig(patch);
      syncAgentSessionName();
      applyAgentConfigToSession(before, next);
      // Queued behind any start or stop still running; it re-reads `enabled`
      // when its turn comes, so a quick on/off leaves the areas off.
      if (before.enabled !== next.enabled) await syncAgentLifecycle(isAgentEnabled, ensureAgentSession);
      emitAgentConfigChanged(next, before);
      return json(next);
    },
  },
  {
    method: 'GET',
    path: '/agent/messages',
    summary: 'Messages the agent received or sent',
    query: z.object({
      limit: z.coerce.number().int().optional().describe('Page size, 1–500 (default 100).'),
      direction: z.enum(['in', 'out']).optional(),
      trusted: z.enum(['true', 'false']).optional().describe('Only messages from (or to) the owner, or only the others.'),
    }),
    response: z.object({ messages: z.array(agentMessageSchema) }),
    handler: (_req, _params, url) => {
      const limit = Math.min(500, Math.max(1, Number(url.searchParams.get('limit')) || 100));
      const direction = url.searchParams.get('direction');
      const trusted = url.searchParams.get('trusted');
      const conds = [];
      if (direction === 'in' || direction === 'out') conds.push(eq(agentMessages.direction, direction));
      if (trusted === 'true' || trusted === 'false') conds.push(eq(agentMessages.trusted, trusted === 'true'));
      const rows = database.select().from(agentMessages)
        .where(conds.length ? and(...conds) : undefined)
        .orderBy(desc(agentMessages.createdAt))
        .limit(limit)
        .all();
      return json({ messages: rows });
    },
  },
  {
    method: 'POST',
    path: '/agent/messages/:id/handled',
    summary: 'Mark a message handled',
    response: z.object({ ok: z.literal(true) }),
    handler: (_req, params) => {
      database.update(agentMessages).set({ handledAt: Date.now(), updatedAt: Date.now() }).where(eq(agentMessages.id, params.id!)).run();
      return json({ ok: true });
    },
  },
]);
