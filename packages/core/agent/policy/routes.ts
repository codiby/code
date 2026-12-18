/**
 * HTTP routes for rules, activity, approvals and policy settings. All of
 * them sit behind the bridge's normal auth (none is public).
 */

import { z } from 'zod';
import { HttpError, json, readBody } from '../http';
import { registerRoutes } from '../registry';
import { AGENT_SESSION_ID } from '../session';
import type { AgentRoute } from '../types';
import { ACTIVITY_DECISIONS, listActivity } from './activity';
import {
  answerPendingApproval,
  createAlwaysAllowRule,
  getPendingApproval,
  listPendingApprovals,
  type PendingApproval,
} from './approvals';
import { RULE_CATEGORIES } from './classify';
import { evaluateToolCall } from './evaluate';
import {
  createRule,
  deleteRule,
  ensureDefaultRules,
  listRules,
  resetDefaultRules,
  RULE_ACTIONS,
  updateRule,
  type Rule,
  type RuleInput,
} from './rules';
import { loadPolicySettings, patchPolicySettings } from './settings';

function isRecord(v: unknown): v is Record<string, unknown> {
  return !!v && typeof v === 'object' && !Array.isArray(v);
}

function rulesPayload(): { rules: Rule[]; categories: typeof RULE_CATEGORIES; actions: typeof RULE_ACTIONS } {
  return { rules: listRules(), categories: RULE_CATEGORIES, actions: RULE_ACTIONS };
}

function seedQuietly() {
  try { ensureDefaultRules(); } catch { /* listRules falls back to the in-code defaults */ }
}

function approvalView(a: PendingApproval) {
  return {
    requestId: a.requestId,
    code: a.code,
    toolName: a.toolName,
    title: a.title,
    summary: a.summary,
    category: a.category,
    qualifier: a.qualifier ?? null,
    target: a.target ?? null,
    sessionId: a.sessionId,
    sessionName: a.sessionName,
    createdAt: a.createdAt,
    expiresAt: a.expiresAt,
    canAlwaysAllow: a.pinnable && a.sessionId === AGENT_SESSION_ID && a.toolName !== 'AskUserQuestion' && a.toolName !== 'ExitPlanMode',
  };
}

function ruleInputFrom(body: Record<string, unknown>): RuleInput {
  const { toolGlob, pattern, category, action, note, priority, enabled } = body;
  return { toolGlob, pattern, category, action, note, priority, enabled };
}

function numberParam(url: URL, name: string): number | undefined {
  const raw = url.searchParams.get(name);
  if (raw === null || raw === '') return undefined;
  const n = Number(raw);
  if (!Number.isFinite(n) || n < 0) throw new HttpError(400, `${name} must be a non-negative number`);
  return n;
}

const ruleSchema = z.object({
  id: z.string(),
  priority: z.number().describe('Lower wins. Defaults sit at 1000+, user rules at 100.'),
  toolGlob: z.string().describe('Tool names or globs, comma-separated ("Bash", "gmail_*").'),
  pattern: z.string().nullable().describe("Regex tested against the tool's summarised input."),
  category: z.string().nullable(),
  action: z.enum(['allow', 'ask', 'deny']),
  note: z.string().nullable(),
  source: z.string().describe('default, user or always_allow.'),
  enabled: z.boolean(),
  guardrail: z.boolean(),
  createdAt: z.number(),
  updatedAt: z.number(),
});

const rulesPayloadSchema = z.object({
  rules: z.array(ruleSchema),
  categories: z.array(z.object({ value: z.string(), label: z.string() })),
  actions: z.array(z.enum(['allow', 'ask', 'deny'])),
});

const ruleInputSchema = z.object({
  toolGlob: z.string().nullable().optional().describe('Default "*".'),
  pattern: z.string().nullable().optional(),
  category: z.string().nullable().optional().describe('One of the categories GET /agent/rules lists.'),
  action: z.enum(['allow', 'ask', 'deny']),
  note: z.string().nullable().optional(),
  priority: z.union([z.number(), z.string()]).nullable().optional().describe('Whole number 0–999 (default 100).'),
  enabled: z.boolean().optional(),
});

const policySettingsSchema = z.object({
  approvalsForAllSessions: z.boolean().describe("Fan approvals of every session, not only the agent's, out to the owner's channels."),
  approvalTimeoutMinutes: z.number().describe('Agent-session approvals auto-deny after this long.'),
  activityRetentionDays: z.number(),
});

export const policyRoutes: AgentRoute[] = [
  {
    method: 'GET',
    path: '/agent/rules',
    summary: 'Permission rules for the agent\'s tools',
    response: rulesPayloadSchema,
    handler: () => {
      seedQuietly();
      return json(rulesPayload());
    },
  },
  {
    method: 'POST',
    path: '/agent/rules',
    summary: 'Add a rule',
    body: ruleInputSchema,
    response: ruleSchema,
    handler: async (req) => {
      const body = await readBody(req);
      if (!isRecord(body)) throw new HttpError(400, 'Body must be a JSON object');
      return json(createRule(ruleInputFrom(body)), 201);
    },
  },
  {
    method: 'POST',
    path: '/agent/rules/reset-defaults',
    summary: 'Restore the default rules',
    response: rulesPayloadSchema,
    handler: () => {
      resetDefaultRules();
      return json(rulesPayload());
    },
  },
  {
    method: 'POST',
    path: '/agent/rules/test',
    summary: 'Test which rule decides a tool call',
    body: z.object({
      toolName: z.string(),
      input: z.record(z.string(), z.unknown()).optional().describe('The tool input to classify (default {}).'),
    }),
    response: z.object({
      action: z.enum(['allow', 'ask', 'deny']).nullable().describe('Null for tools that always go to the owner.'),
      reason: z.string(),
      rule: ruleSchema.nullable(),
      category: z.string(),
      qualifier: z.string().nullable(),
      summary: z.string(),
      target: z.string().nullable(),
      reasons: z.array(z.string()),
    }),
    handler: async (req) => {
      const body = await readBody(req);
      const toolName = isRecord(body) ? body.toolName : undefined;
      if (typeof toolName !== 'string' || !toolName.trim() || toolName.length > 200) throw new HttpError(400, 'toolName is required');
      const input = isRecord(body) ? body.input ?? {} : {};
      if (!isRecord(input)) throw new HttpError(400, 'input must be a JSON object');
      const { cls, match } = evaluateToolCall(toolName.trim(), input);
      return json({
        action: match?.action ?? null,
        reason: match ? match.reason : 'Always goes to the owner — never decided by rules',
        rule: match?.rule ?? null,
        category: cls.category,
        qualifier: cls.qualifier ?? null,
        summary: cls.summary,
        target: cls.target ?? null,
        reasons: cls.reasons,
      });
    },
  },
  {
    method: 'POST',
    path: '/agent/rules/:id/update',
    aliases: ['PATCH /agent/rules/:id'],
    summary: 'Edit a rule',
    body: ruleInputSchema.partial(),
    response: ruleSchema,
    handler: async (req, params) => {
      const body = await readBody(req);
      if (!isRecord(body)) throw new HttpError(400, 'Body must be a JSON object');
      seedQuietly();
      return json(updateRule(params.id!, ruleInputFrom(body)));
    },
  },
  {
    method: 'POST',
    path: '/agent/rules/:id/delete',
    aliases: ['DELETE /agent/rules/:id'],
    summary: 'Delete a rule',
    response: z.object({ ok: z.literal(true) }),
    handler: (_req, params) => {
      deleteRule(params.id!);
      return json({ ok: true });
    },
  },
  {
    method: 'GET',
    path: '/agent/activity',
    summary: 'Log of the agent\'s tool calls and decisions',
    query: z.object({
      limit: z.coerce.number().min(0).optional().describe('1–500 (default 100).'),
      before: z.coerce.number().min(0).optional().describe('Only rows created before this epoch-ms time (pagination).'),
      category: z.string().optional().describe('A category, or category:qualifier.'),
      decision: z.enum(['auto_allowed', 'asked', 'approved', 'denied', 'blocked', 'expired']).or(z.literal('')).optional(),
    }),
    response: z.object({
      items: z.array(z.object({
        id: z.string(),
        sessionId: z.string(),
        requestId: z.string().nullable(),
        toolName: z.string(),
        category: z.string(),
        summary: z.string(),
        input: z.string().describe('Truncated JSON of the tool input.'),
        decision: z.string(),
        decidedVia: z.string().nullable(),
        ruleId: z.string().nullable(),
        reason: z.string().nullable(),
        createdAt: z.number(),
        decidedAt: z.number().nullable(),
      })),
    }),
    handler: (_req, _params, url) => {
      const decision = url.searchParams.get('decision') || undefined;
      if (decision && !(ACTIVITY_DECISIONS as readonly string[]).includes(decision)) throw new HttpError(400, `decision must be one of ${ACTIVITY_DECISIONS.join(', ')}`);
      const category = url.searchParams.get('category') || undefined;
      if (category && !/^[a-z_]{1,40}(:[a-z_]{1,40})?$/.test(category)) throw new HttpError(400, 'Invalid category');
      const items = listActivity({ limit: numberParam(url, 'limit'), before: numberParam(url, 'before'), category, decision });
      return json({ items });
    },
  },
  {
    method: 'GET',
    path: '/agent/approvals',
    summary: 'Pending approval requests',
    response: z.object({
      approvals: z.array(z.object({
        requestId: z.string(),
        code: z.string().describe('Short code for channels without buttons.'),
        toolName: z.string(),
        title: z.string(),
        summary: z.string(),
        category: z.string(),
        qualifier: z.string().nullable(),
        target: z.string().nullable(),
        sessionId: z.string(),
        sessionName: z.string(),
        createdAt: z.number(),
        expiresAt: z.number().describe('0 = waits until answered.'),
        canAlwaysAllow: z.boolean(),
      })),
    }),
    handler: () => json({ approvals: listPendingApprovals().map(approvalView) }),
  },
  {
    method: 'POST',
    path: '/agent/approvals/:requestId',
    summary: 'Approve or deny a request',
    body: z.object({
      allow: z.boolean(),
      via: z.enum(['app', 'push']).optional().describe('Default app.'),
      always: z.boolean().optional().describe('With allow: also add an allow rule for this exact call.'),
    }),
    response: z.object({ ok: z.literal(true), ruleId: z.string().nullable() }),
    handler: async (req, params) => {
      const body = await readBody(req);
      if (!isRecord(body) || typeof body.allow !== 'boolean') throw new HttpError(400, 'allow (true/false) is required');
      const via = body.via === undefined ? 'app' : body.via;
      if (via !== 'app' && via !== 'push') throw new HttpError(400, "via must be 'app' or 'push'");
      const always = body.always === true;
      const entry = getPendingApproval(params.requestId!);
      if (always && body.allow && entry && !approvalView(entry).canAlwaysAllow) {
        throw new HttpError(400, entry.pinnable
          ? "Always allow only applies to the agent's own tool calls"
          : 'This call contains a secret or is too long to pin to a rule — approve it once instead');
      }
      const res = await answerPendingApproval({ requestId: params.requestId!, allow: body.allow, via });
      if (!res.ok) {
        // 409 only for a request that existed and is settled: a second phone, a
        // late tap. An id this bridge never saw (or forgot across a restart) is 404.
        const status = res.reason === 'question' || res.reason === 'invalid' ? 400 : res.reason === 'answered' ? 409 : 404;
        throw new HttpError(status, res.error ?? 'Approval not found');
      }
      // Only after the answer landed, so a stale request never leaves a rule behind.
      const rule = always && body.allow && entry ? createAlwaysAllowRule(entry) : null;
      return json({ ok: true, ruleId: rule?.id ?? null });
    },
  },
  {
    method: 'GET',
    path: '/agent/policy',
    summary: 'Policy settings',
    response: policySettingsSchema,
    handler: () => json(loadPolicySettings()),
  },
  {
    method: 'POST',
    path: '/agent/policy/update',
    aliases: ['PUT /agent/policy'],
    summary: 'Update policy settings',
    description: 'Partial update; returns the new settings.',
    body: policySettingsSchema.partial(),
    response: policySettingsSchema,
    handler: async (req) => {
      const body = await readBody(req);
      if (!isRecord(body)) throw new HttpError(400, 'Body must be a JSON object');
      if ('approvalsForAllSessions' in body && typeof body.approvalsForAllSessions !== 'boolean') throw new HttpError(400, 'approvalsForAllSessions must be true or false');
      for (const k of ['approvalTimeoutMinutes', 'activityRetentionDays'] as const) {
        if (k in body && (typeof body[k] !== 'number' || !Number.isFinite(body[k]))) throw new HttpError(400, `${k} must be a number`);
      }
      return json(patchPolicySettings(body));
    },
  },
];

registerRoutes(policyRoutes);
