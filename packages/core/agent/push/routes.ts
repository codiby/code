/**
 * `/agent/push/*` — all authenticated with the bridge's bearer token (the
 * phone already holds it for the host). Approving from a notification goes
 * through the policy area's `POST /agent/approvals/:requestId`, not here.
 */

import { z } from 'zod';
import { HttpError, errorJson, json, readBody } from '../http';
import { registerRoutes } from '../registry';
import { deleteDevice, getDevice, listDevices, listEnabledDevices, registerDevice, toDeviceView, updateDevice, type DevicePlatform } from './devices';
import { deleteServiceAccount, loadServiceAccount, parseServiceAccount, saveServiceAccount, serviceAccountInfo, ServiceAccountError } from './serviceAccount';
import { pushToDevices, resetPushClient } from './sender';
import { loadPushSettings, patchPushSettings } from './settings';

const MAX_TOKEN_LENGTH = 4096;
const MAX_NAME_LENGTH = 80;
const MAX_VERSION_LENGTH = 40;

type Body = Record<string, unknown>;

function optionalText(body: Body, key: string, max: number): string | null | undefined {
  const v = body[key];
  if (v === undefined) return undefined;
  if (v === null) return null;
  if (typeof v !== 'string') throw new HttpError(400, `"${key}" must be a string`);
  const t = v.replace(/[\u0000-\u001f\u007f]/g, ' ').trim();
  if (t.length > max) throw new HttpError(400, `"${key}" is longer than ${max} characters`);
  return t || null;
}

/** FCM registration tokens are opaque, but never contain whitespace or control characters. */
function parseToken(v: unknown, key: string): string {
  if (typeof v !== 'string' || !v.trim()) throw new HttpError(400, `"${key}" is required`);
  const token = v.trim();
  if (token.length < 20 || token.length > MAX_TOKEN_LENGTH || !/^[\x21-\x7e]+$/.test(token)) {
    throw new HttpError(400, `"${key}" is not an FCM registration token`);
  }
  return token;
}

function parsePlatform(v: unknown): DevicePlatform {
  if (v !== 'android' && v !== 'ios') throw new HttpError(400, '"platform" must be "android" or "ios"');
  return v;
}

function statusBody() {
  const sa = loadServiceAccount();
  const settings = loadPushSettings();
  const all = listDevices();
  return {
    configured: sa !== null,
    projectId: sa?.projectId ?? null,
    clientEmail: sa?.clientEmail ?? null,
    /** Enabled phones — the ones a push would reach. */
    devices: all.filter(d => d.disabledAt === null).length,
    totalDevices: all.length,
    lastError: settings.lastError?.message ?? null,
    lastErrorAt: settings.lastError?.at ?? null,
    lastSuccessAt: settings.lastSuccessAt,
    settings: {
      approvalsForAllSessions: settings.approvalsForAllSessions,
      notifications: settings.notifications,
    },
  };
}

const pushStatusSchema = z.object({
  configured: z.boolean().describe('A Firebase service account is stored.'),
  projectId: z.string().nullable(),
  clientEmail: z.string().nullable(),
  devices: z.number().describe('Enabled phones: the ones a push would reach.'),
  totalDevices: z.number(),
  lastError: z.string().nullable(),
  lastErrorAt: z.number().nullable(),
  lastSuccessAt: z.number().nullable(),
  settings: z.object({ approvalsForAllSessions: z.boolean(), notifications: z.boolean() }),
});

const deviceViewSchema = z.object({
  id: z.string(),
  platform: z.enum(['android', 'ios']),
  name: z.string().nullable(),
  appVersion: z.string().nullable(),
  createdAt: z.number(),
  lastSeenAt: z.number(),
  disabledAt: z.number().nullable(),
  lastError: z.string().nullable(),
  tokenHint: z.string().describe('Last characters of the FCM token.'),
});

registerRoutes([
  {
    method: 'GET',
    path: '/agent/push/status',
    summary: 'Push notification status',
    response: pushStatusSchema,
    handler: () => json(statusBody()),
  },
  {
    method: 'POST',
    path: '/agent/push/settings/update',
    aliases: ['PUT /agent/push/settings'],
    summary: 'Push notification settings',
    body: z.object({
      approvalsForAllSessions: z.boolean().optional(),
      notifications: z.boolean().optional(),
    }),
    response: pushStatusSchema,
    handler: async (req) => {
      const body = await readBody<Body>(req);
      const patch: { approvalsForAllSessions?: boolean; notifications?: boolean } = {};
      for (const key of ['approvalsForAllSessions', 'notifications'] as const) {
        if (body[key] === undefined) continue;
        if (typeof body[key] !== 'boolean') throw new HttpError(400, `"${key}" must be true or false`);
        patch[key] = body[key] as boolean;
      }
      patchPushSettings(patch);
      return json(statusBody());
    },
  },
  {
    method: 'POST',
    path: '/agent/push/firebase/update',
    aliases: ['PUT /agent/push/firebase'],
    summary: 'Set the Firebase credentials',
    body: z.object({
      serviceAccount: z.union([z.string(), z.record(z.string(), z.unknown())]).describe('The service account JSON key file, as an object or as text.'),
    }),
    response: z.object({
      ok: z.literal(true),
      projectId: z.string(),
      clientEmail: z.string(),
      privateKeyId: z.string().nullable(),
    }),
    handler: async (req) => {
      const body = await readBody<Body>(req);
      if (body.serviceAccount === undefined || body.serviceAccount === null) {
        throw new HttpError(400, '"serviceAccount" is required (the JSON key file, as an object or as text)');
      }
      let sa;
      try {
        sa = parseServiceAccount(body.serviceAccount);
      } catch (err) {
        if (err instanceof ServiceAccountError) throw new HttpError(400, err.message);
        throw err;
      }
      saveServiceAccount(sa);
      resetPushClient();
      // A new key deserves a fresh verdict; the old error was about the old key.
      patchPushSettings({ lastError: null });
      return json({ ok: true, ...serviceAccountInfo(sa) });
    },
  },
  {
    method: 'POST',
    path: '/agent/push/firebase/delete',
    aliases: ['DELETE /agent/push/firebase'],
    summary: 'Remove the Firebase credentials',
    response: z.object({ ok: z.literal(true), removed: z.boolean() }),
    handler: () => {
      const removed = deleteServiceAccount();
      resetPushClient();
      patchPushSettings({ lastError: null, lastSuccessAt: null });
      return json({ ok: true, removed });
    },
  },
  {
    method: 'GET',
    path: '/agent/push/devices',
    summary: 'Devices registered for push',
    response: z.object({ devices: z.array(deviceViewSchema) }),
    handler: () => json({ devices: listDevices().map(toDeviceView) }),
  },
  {
    method: 'POST',
    path: '/agent/push/devices',
    status: 201,
    summary: 'Register a device for push',
    description: 'Answers 201 for a new device, 200 when the token (or replacesToken) was already registered.',
    body: z.object({
      platform: z.enum(['android', 'ios']),
      token: z.string().describe('FCM registration token.'),
      name: z.string().nullable().optional(),
      appVersion: z.string().nullable().optional(),
      replacesToken: z.string().nullable().optional().describe("The device's previous FCM token, when it rotated."),
    }),
    response: z.object({ ok: z.literal(true), created: z.boolean(), device: deviceViewSchema, configured: z.boolean() }),
    handler: async (req) => {
      const body = await readBody<Body>(req);
      const platform = parsePlatform(body.platform);
      const token = parseToken(body.token, 'token');
      const replacesToken = body.replacesToken === undefined || body.replacesToken === null || body.replacesToken === ''
        ? null
        : parseToken(body.replacesToken, 'replacesToken');
      const { device, created } = registerDevice({
        platform,
        token,
        name: optionalText(body, 'name', MAX_NAME_LENGTH),
        appVersion: optionalText(body, 'appVersion', MAX_VERSION_LENGTH),
        replacesToken,
      });
      return json({ ok: true, created, device: toDeviceView(device), configured: loadServiceAccount() !== null }, created ? 201 : 200);
    },
  },
  {
    method: 'POST',
    path: '/agent/push/devices/:id/update',
    aliases: ['PATCH /agent/push/devices/:id'],
    summary: 'Update a device',
    body: z.object({
      name: z.string().nullable().optional(),
      disabled: z.boolean().optional(),
    }),
    response: z.object({ ok: z.literal(true), device: deviceViewSchema }),
    handler: async (req, params) => {
      const body = await readBody<Body>(req);
      const patch: { name?: string | null; disabled?: boolean } = {};
      const name = optionalText(body, 'name', MAX_NAME_LENGTH);
      if (name !== undefined) patch.name = name;
      if (body.disabled !== undefined) {
        if (typeof body.disabled !== 'boolean') throw new HttpError(400, '"disabled" must be true or false');
        patch.disabled = body.disabled;
      }
      if (!Object.keys(patch).length) throw new HttpError(400, 'Nothing to update (send "name" and/or "disabled")');
      const device = updateDevice(params.id!, patch);
      if (!device) return errorJson('Device not found', 404);
      return json({ ok: true, device: toDeviceView(device) });
    },
  },
  {
    method: 'POST',
    path: '/agent/push/devices/:id/delete',
    aliases: ['DELETE /agent/push/devices/:id'],
    summary: 'Unregister a device',
    response: z.object({ ok: z.literal(true) }),
    handler: (_req, params) => {
      if (!deleteDevice(params.id!)) return errorJson('Device not found', 404);
      return json({ ok: true });
    },
  },
  {
    method: 'POST',
    path: '/agent/push/test',
    summary: 'Send a test push notification',
    body: z.object({
      deviceId: z.string().nullable().optional().describe('Default: every enabled device.'),
    }),
    response: z.object({
      ok: z.boolean(),
      results: z.array(z.object({
        deviceId: z.string(),
        name: z.string().nullable(),
        ok: z.boolean(),
        error: z.string().optional(),
        disabled: z.boolean().optional().describe('The device was switched off because FCM rejected its token.'),
      })),
    }),
    handler: async (req) => {
      const body = await readBody<Body>(req);
      if (!loadServiceAccount()) return errorJson('Firebase is not configured — upload the service account key first', 409);
      let deviceIds: string[] | undefined;
      if (body.deviceId !== undefined && body.deviceId !== null) {
        if (typeof body.deviceId !== 'string' || !getDevice(body.deviceId)) return errorJson('Device not found', 404);
        deviceIds = [body.deviceId];
      } else if (!listEnabledDevices().length) {
        return errorJson('No enabled devices — open the Codiby app on your phone to register it', 409);
      }
      const outcome = await pushToDevices({
        type: 'notify',
        title: 'Codiby test',
        text: 'Push notifications are working.',
        priority: 'normal',
        sessionId: '',
        sessionName: '',
        quiet: false,
      }, { deviceIds });
      const results = outcome.configured ? outcome.results : [];
      return json({ ok: results.length > 0 && results.every(r => r.ok), results });
    },
  },
]);
