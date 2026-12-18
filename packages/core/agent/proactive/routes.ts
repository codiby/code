/**
 * Authed routes for the Heartbeat section:
 *   GET/PUT /agent/heartbeat · POST /agent/heartbeat/run
 *   GET /agent/reminders · DELETE /agent/reminders/:id
 */

import { ZodError, z } from 'zod';
import { isAgentEnabled, loadAgentConfig } from '../config';
import { HttpError, errorJson, json, readBody } from '../http';
import { registerRoutes } from '../registry';
import { managedStatus, runManagedNow, syncManagedAutomations, type ManagedKind } from './heartbeat';
import { queuedNotificationCount } from './notify';
import { cancelReminder, listReminders } from './reminders';
import {
  DEFAULT_BRIEF_PROMPT,
  DEFAULT_CHECKLIST,
  DEFAULT_HEARTBEAT_CRON,
  heartbeatMessagesToday,
  heartbeatPatchSchema,
  loadHeartbeatConfig,
  patchHeartbeatConfig,
} from './settings';

function heartbeatSnapshot() {
  const agent = loadAgentConfig();
  const config = loadHeartbeatConfig();
  const today = heartbeatMessagesToday(agent.persona.timezone);
  return {
    config,
    agentEnabled: agent.enabled,
    timezone: agent.persona.timezone,
    quietHours: agent.quietHours,
    today: { day: today.day, sent: today.sent, max: config.maxMessagesPerDay },
    queuedNotifications: queuedNotificationCount(),
    heartbeat: managedStatus('heartbeat'),
    morningBrief: managedStatus('morning_brief'),
    defaults: { interval: DEFAULT_HEARTBEAT_CRON, checklist: DEFAULT_CHECKLIST, briefPrompt: DEFAULT_BRIEF_PROMPT },
  };
}

const heartbeatSnapshotSchema = z.object({
  config: z.object({
    enabled: z.boolean(),
    interval: z.string().describe('5-field cron in the persona time zone.'),
    checklist: z.string(),
    maxMessagesPerDay: z.number(),
    morningBrief: z.object({ enabled: z.boolean(), time: z.string().describe('Local HH:MM.'), prompt: z.string() }),
  }),
  agentEnabled: z.boolean(),
  timezone: z.string(),
  quietHours: z.object({ enabled: z.boolean(), start: z.string(), end: z.string() }),
  today: z.object({ day: z.string(), sent: z.number(), max: z.number() }).describe('Messages the heartbeat sent today against its daily cap.'),
  queuedNotifications: z.number(),
  heartbeat: z.record(z.string(), z.unknown()).nullable().describe('Managed automation status; null until created.'),
  morningBrief: z.record(z.string(), z.unknown()).nullable(),
  defaults: z.object({ interval: z.string(), checklist: z.string(), briefPrompt: z.string() }),
});

function firstIssue(err: ZodError): string {
  const issue = err.issues[0];
  if (!issue) return 'Invalid input';
  return issue.path.length ? `${issue.path.join('.')}: ${issue.message}` : issue.message;
}

registerRoutes([
  {
    method: 'GET',
    path: '/agent/heartbeat',
    summary: 'Heartbeat settings (proactive check-ins)',
    response: heartbeatSnapshotSchema,
    handler: () => {
      // Cheap no-op when nothing drifted; repairs rows after a config edit made elsewhere.
      if (isAgentEnabled()) syncManagedAutomations();
      return json(heartbeatSnapshot());
    },
  },
  {
    method: 'POST',
    path: '/agent/heartbeat/update',
    aliases: ['PUT /agent/heartbeat'],
    summary: 'Update heartbeat settings',
    description: 'Partial update. Unknown keys are refused. Returns the same snapshot as GET.',
    body: heartbeatPatchSchema,
    response: heartbeatSnapshotSchema,
    handler: async (req) => {
      const parsed = heartbeatPatchSchema.safeParse(await readBody(req));
      if (!parsed.success) throw new HttpError(400, firstIssue(parsed.error));
      patchHeartbeatConfig(parsed.data);
      syncManagedAutomations();
      return json(heartbeatSnapshot());
    },
  },
  {
    method: 'POST',
    path: '/agent/heartbeat/run',
    summary: 'Run a heartbeat now',
    body: z.object({ kind: z.enum(['heartbeat', 'morning_brief']).optional().describe('Default heartbeat.') }),
    response: z.object({
      ok: z.boolean(),
      skipped: z.boolean(),
      run: z.record(z.string(), z.unknown()).describe('The automation run record.'),
    }),
    handler: async (req) => {
      const body = await readBody<{ kind?: unknown }>(req);
      const kind = body.kind ?? 'heartbeat';
      if (kind !== 'heartbeat' && kind !== 'morning_brief') throw new HttpError(400, 'kind must be "heartbeat" or "morning_brief"');
      const { run } = await runManagedNow(kind as ManagedKind);
      if (!run) return errorJson('A run for this schedule is already being recorded', 409);
      return json({ ok: run.status !== 'skipped' && run.status !== 'failed', skipped: run.status === 'skipped', run });
    },
  },
  {
    method: 'GET',
    path: '/agent/reminders',
    summary: 'Scheduled reminders',
    query: z.object({
      all: z.string().optional().describe("'1' or 'true' also lists finished and cancelled reminders."),
      limit: z.coerce.number().int().optional().describe('1–200 (default 100).'),
    }),
    response: z.object({ reminders: z.array(z.record(z.string(), z.unknown())) }),
    handler: (_req, _params, url) => {
      const all = url.searchParams.get('all');
      const limit = Math.min(200, Math.max(1, Number(url.searchParams.get('limit')) || 100));
      return json({ reminders: listReminders({ includeDone: all === '1' || all === 'true', limit }) });
    },
  },
  {
    method: 'POST',
    path: '/agent/reminders/:id/cancel',
    aliases: ['DELETE /agent/reminders/:id'],
    summary: 'Cancel a reminder',
    response: z.object({ ok: z.literal(true) }),
    handler: (_req, params) => {
      const id = params.id ?? '';
      if (!/^aut_[\w-]{1,80}$/.test(id)) throw new HttpError(400, 'Invalid reminder id');
      return cancelReminder(id) ? json({ ok: true }) : errorJson('Reminder not found', 404);
    },
  },
]);
