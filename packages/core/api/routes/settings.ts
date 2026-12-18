/**
 * Settings: the bridge's own settings pages (Telegram, Deepgram, voice,
 * Tailscale Funnel), the user's preferences, keyboard shortcut overrides and
 * the Claude Code hooks in ~/.claude/settings.json (or a project's).
 */

import { corsHeaders, PORT } from '../../config/config';
import { readClaudeHooks, writeClaudeHooks, type ClaudeHooks } from '../../config/claude-settings';
import { applyDeepgramSettings, deepgramSettingsView } from '../../integrations/deepgram';
import { applyTelegramSettings, telegramSettingsView } from '../../integrations/telegram';
import { SPEED_RANGE } from '../../integrations/tts';
import { applyVoiceSettings, voiceSettingsView } from '../../integrations/voice';
import { disableFunnel, enableFunnel, getFunnelStatus, getTailscaleHostname, isTailscaleAvailable } from '../../network/tailscale';
import { getDefaultModels } from '../../provider/default-model';
import { loadKeybindings, loadPreferences, loadTailscaleSettings, saveKeybindings, saveTailscaleSettings } from '../../session/storage';
import { ownerOnly } from '../access';
import { alias, badBody, createRouter, jsonObject, type Ctx, type Router } from '../router';

/** What this router needs from index.ts. */
export interface SettingsDeps {
  /** Merge-update preferences on disk and broadcast them to every frontend. */
  updatePreferences(partial: Record<string, unknown>): Record<string, unknown>;
  /** Switch live sessions that follow the default model to the new default. */
  applyDefaultModels(before: Record<string, string>): Promise<void>;
  /** Send the keybinding overrides to every connected frontend. */
  broadcastKeybindings(overrides: Record<string, string | null>): void;
}

export function createSettingsRouter(deps: SettingsDeps): Router {
  const router = createRouter();

  // ── Telegram ────────────────────────────────────────────────────────────────
  // Mapped onto the agent's first Telegram channel; the token is write-only.
  const getTelegram = () => Response.json(telegramSettingsView(), { headers: corsHeaders });
  // The legacy Telegram form adds owner chats — an owner change, held to the
  // same bar as the agent's own settings (agent/routes.ts).
  const updateTelegram = async (c: Ctx) => {
    const body = await c.req.raw.json().catch(() => ({}));
    const res = await applyTelegramSettings(body);
    return Response.json(res, { status: res.ok ? 200 : 400, headers: corsHeaders });
  };
  router.get('/settings/telegram', getTelegram);
  router.post('/settings/telegram/update', ownerOnly, updateTelegram);
  alias(router, 'GET /telegram/settings', 'GET /settings/telegram', getTelegram);
  alias(router, 'PUT /telegram/settings', 'POST /settings/telegram/update', ownerOnly, updateTelegram);

  // ── Deepgram ────────────────────────────────────────────────────────────────
  // API keys are write-only, like the Telegram token: any localhost caller (the
  // agent's own shell included) can read these GETs. An empty key on update
  // keeps the saved one; `clearApiKey: true` removes it.
  const getDeepgram = () => Response.json(deepgramSettingsView(), { headers: corsHeaders });
  const updateDeepgram = async (c: Ctx) => {
    const body = await c.req.raw.json().catch(() => ({}));
    return Response.json(applyDeepgramSettings(body), { headers: corsHeaders });
  };
  router.get('/settings/deepgram', getDeepgram);
  router.post('/settings/deepgram/update', updateDeepgram);
  alias(router, 'GET /deepgram/settings', 'GET /settings/deepgram', getDeepgram);
  alias(router, 'PUT /deepgram/settings', 'POST /settings/deepgram/update', updateDeepgram);

  // ── Voice ───────────────────────────────────────────────────────────────────
  const getVoice = () => Response.json({ ...voiceSettingsView(), speedRange: SPEED_RANGE }, { headers: corsHeaders });
  const updateVoice = async (c: Ctx) => {
    const body = await c.req.raw.json().catch(() => ({}));
    applyVoiceSettings(body && typeof body === 'object' ? body : {});
    return Response.json({ ok: true }, { headers: corsHeaders });
  };
  router.get('/settings/voice', getVoice);
  router.post('/settings/voice/update', updateVoice);
  alias(router, 'GET /voice/settings', 'GET /settings/voice', getVoice);
  alias(router, 'PUT /voice/settings', 'POST /settings/voice/update', updateVoice);

  // ── Tailscale Funnel ────────────────────────────────────────────────────────
  const getTailscale = () => {
    const settings = loadTailscaleSettings();
    const available = isTailscaleAvailable();
    const hostname = available ? getTailscaleHostname() : null;
    const status = available ? getFunnelStatus() : { active: false, ports: [] };
    return Response.json({
      funnelEnabled: settings.funnelEnabled,
      available,
      hostname,
      funnelActive: status.active,
      funnelPorts: status.ports,
      funnelUrl: settings.funnelEnabled && hostname ? `https://${hostname}` : null,
    }, { headers: corsHeaders });
  };
  const updateTailscale = async (c: Ctx) => {
    const body = await jsonObject<{ funnelEnabled?: boolean }>(c);
    if (!body) return badBody();
    const enabled = !!body.funnelEnabled;
    let error: string | null = null;
    if (enabled) {
      const res = enableFunnel(PORT);
      if (!res.ok) error = res.error;
    } else {
      const res = disableFunnel();
      if (!res.ok && isTailscaleAvailable()) error = res.error;
    }
    // Persist intent even if the CLI call fails so the UI reflects the user's
    // choice and we can surface the underlying error.
    saveTailscaleSettings({ funnelEnabled: enabled && !error });
    const hostname = isTailscaleAvailable() ? getTailscaleHostname() : null;
    const status = isTailscaleAvailable() ? getFunnelStatus() : { active: false, ports: [] };
    return Response.json({
      ok: !error,
      error,
      funnelEnabled: enabled && !error,
      available: isTailscaleAvailable(),
      hostname,
      funnelActive: status.active,
      funnelPorts: status.ports,
      funnelUrl: enabled && !error && hostname ? `https://${hostname}` : null,
    }, { status: error ? 400 : 200, headers: corsHeaders });
  };
  router.get('/settings/tailscale', getTailscale);
  router.post('/settings/tailscale/update', updateTailscale);
  alias(router, 'GET /tailscale/settings', 'GET /settings/tailscale', getTailscale);
  alias(router, 'PUT /tailscale/settings', 'POST /settings/tailscale/update', updateTailscale);

  // ── Preferences ─────────────────────────────────────────────────────────────
  router.get('/preferences', () => Response.json(loadPreferences(), { headers: corsHeaders }));
  const updatePrefs = async (c: Ctx) => {
    const body = await jsonObject(c);
    if (!body) return badBody();
    const before = 'defaultModels' in body ? getDefaultModels() : null;
    deps.updatePreferences(body);
    if (before) void deps.applyDefaultModels(before);
    return Response.json({ ok: true }, { headers: corsHeaders });
  };
  router.post('/preferences/update', updatePrefs);
  alias(router, 'PUT /preferences', 'POST /preferences/update', updatePrefs);

  // ── Keyboard shortcuts (user overrides; defaults live in the frontend) ──────
  router.get('/keybindings', () => Response.json(loadKeybindings(), { headers: corsHeaders }));
  const updateKeybindings = async (c: Ctx) => {
    // Replaces the whole overrides map (not a merge) so removing a key on the
    // client genuinely deletes the override. The body is the full overrides
    // object: command id → chord, or null to force-unbind.
    const body = await jsonObject<Record<string, string | null>>(c);
    if (!body || !Object.values(body).every((v) => v === null || typeof v === 'string')) {
      return Response.json({ error: 'Body must map command ids to a chord string or null' }, { status: 400, headers: corsHeaders });
    }
    saveKeybindings(body);
    deps.broadcastKeybindings(body);
    return Response.json({ ok: true }, { headers: corsHeaders });
  };
  router.post('/keybindings/update', updateKeybindings);
  alias(router, 'PUT /keybindings', 'POST /keybindings/update', updateKeybindings);

  // ── Claude hooks (read/write ~/.claude/settings.json and project) ───────────
  router.get('/claude-hooks', (c) => {
    const url = new URL(c.req.url);
    const scope = (url.searchParams.get('scope') || 'global') as 'global' | 'project';
    const cwd = url.searchParams.get('cwd') || undefined;
    try {
      const result = readClaudeHooks(scope, cwd);
      return Response.json(result, { headers: corsHeaders });
    } catch (e) {
      return Response.json({ error: String(e) }, { status: 400, headers: corsHeaders });
    }
  });
  const updateHooks = async (c: Ctx) => {
    const body = await jsonObject<{ scope?: 'global' | 'project'; cwd?: string; hooks?: ClaudeHooks }>(c);
    if (!body) return badBody();
    try {
      const result = writeClaudeHooks(body.scope || 'global', body.cwd, body.hooks || {});
      return Response.json({ ok: true, ...result }, { headers: corsHeaders });
    } catch (e) {
      return Response.json({ error: String(e) }, { status: 400, headers: corsHeaders });
    }
  };
  router.post('/claude-hooks/update', updateHooks);
  alias(router, 'PUT /claude-hooks', 'POST /claude-hooks/update', updateHooks);

  return router;
}
