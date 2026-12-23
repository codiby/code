import { z } from 'zod';
import type { RouteDocs } from '../openapi';

// ── Shared schemas ────────────────────────────────────────────────────────────

const ok = z.object({ ok: z.boolean() });
const refreshQuery = z.object({
  refresh: z.string().optional().describe('`1` skips the cache and asks the CLI again.'),
});

// Providers
const modelInfo = z.object({ id: z.string(), label: z.string(), description: z.string().optional() });
const modelWithEfforts = z.object({
  id: z.string(),
  label: z.string(),
  efforts: z.array(z.string()).describe('Reasoning efforts the model accepts.'),
});
const claudeAuthStatus = z.object({
  loggedIn: z.boolean(),
  authMethod: z.string().nullable().describe('`claude.ai`, `console`, `api_key`… as `claude auth status` reports it.'),
  apiProvider: z.string().nullable(),
  email: z.string().nullable(),
  orgName: z.string().nullable(),
  subscriptionType: z.string().nullable(),
});
const claudeLoginFlow = z.object({
  id: z.string(),
  method: z.enum(['claudeai', 'console']),
  state: z.enum(['pending', 'done', 'error', 'cancelled']),
  manualUrl: z.string().describe('Paste-the-code URL; works from any device.'),
  automaticUrl: z.string().describe('Redirects to the CLI\'s listener on 127.0.0.1:`callbackPort` of this host.'),
  callbackPort: z.number().int().nullable().describe('Port in `automaticUrl`\'s redirect_uri. A forward must expose it unchanged.'),
  error: z.string().nullable(),
  status: claudeAuthStatus.nullable().describe('Post-login status, set once the flow is `done`.'),
  startedAt: z.number().describe('Epoch milliseconds.'),
});
const claudeVersionStatus = z.object({
  installed: z.string().nullable(),
  latest: z.string().nullable(),
  channel: z.string().describe('`autoUpdatesChannel` from ~/.claude/settings.json.'),
  updateAvailable: z.boolean(),
});
const antigravityInfo = z.object({
  installed: z.boolean().describe('`agy` was found on this host.'),
  available: z.boolean().describe('Installed and signed in: sessions can start.'),
  loggedIn: z.boolean(),
  version: z.string().nullable(),
  models: z.array(modelWithEfforts),
  installCommand: z.string(),
  error: z.string().optional(),
});
const antigravityLoginFlow = z.object({
  id: z.string(),
  state: z.enum(['pending', 'done', 'error', 'cancelled']),
  url: z.string().describe('Google authorize page; its redirect shows the code to paste back.'),
  error: z.string().nullable(),
  startedAt: z.number().describe('Epoch milliseconds.'),
});
const loginCodeBody = z.object({
  code: z.string().describe('What the user pasted after signing in.'),
});
const usageWindow = z.object({
  id: z.string(),
  kind: z.enum(['session', 'weekly', 'other']),
  label: z.string().optional().describe('Human label when `kind` is `other`.'),
  scope: z.string().nullable().optional().describe('Model or surface the limit applies to, when it isn\'t account-wide.'),
  percent: z.number(),
  severity: z.enum(['normal', 'warning', 'critical']),
  resetsAt: z.string().nullable().optional().describe('ISO timestamp; null when the provider reports no reset.'),
  isActive: z.boolean().optional().describe('The window currently throttling the account.'),
  windowMinutes: z.number().optional(),
});
const providerUsage = z.object({
  provider: z.enum(['claude', 'codex', 'antigravity']),
  status: z.enum(['ok', 'logged_out', 'error']),
  account: z.object({ email: z.string().nullable().optional(), plan: z.string().nullable().optional() }).optional(),
  windows: z.array(usageWindow),
  credits: z.object({
    enabled: z.boolean(),
    label: z.string(),
    usedMinor: z.number().nullable().optional().describe('Minor units (cents).'),
    limitMinor: z.number().nullable().optional().describe('Minor units (cents).'),
    currency: z.string().optional(),
  }).nullable().optional(),
  breakdown: z.array(z.object({ key: z.string(), label: z.string(), percent: z.number() })).nullable().optional()
    .describe('Claude only: share of the weekly window per surface.'),
  error: z.string().optional(),
});

// Skills
const skillScopeQuery = z.object({
  scope: z.enum(['user', 'project']),
  root: z.string().optional().describe('Project folder; required when scope is `project`.'),
});
const skillSummary = z.object({
  id: z.string().describe('Opaque id; address the skill with it.'),
  name: z.string(),
  source: z.enum(['claude', 'opencode', 'agent']).describe('Agent convention the skill lives in.'),
  scope: z.enum(['user', 'project']),
  format: z.enum(['dir', 'file']).describe('`dir`: <name>/SKILL.md; `file`: <name>.md.'),
  description: z.string(),
  allowedTools: z.array(z.string()),
  path: z.string().describe('Absolute path of the markdown file.'),
});
const skillDetail = skillSummary.extend({
  content: z.string().describe('The whole file, frontmatter included.'),
  body: z.string().describe('The file without its frontmatter.'),
});

// Memory
const memoryQuery = z.object({
  scope: z.enum(['user', 'project']).describe('`user`: an agent\'s global instructions; `project`: one of Claude\'s per-project memory files.'),
  provider: z.enum(['claude', 'codex', 'opencode']).optional().describe('Required when scope is `user`.'),
  slug: z.string().optional().describe('Project slug (folder under ~/.claude/projects); required when scope is `project`.'),
  name: z.string().optional().describe('Memory file name, e.g. `MEMORY.md`; required when scope is `project`.'),
});
const memoryFileInfo = z.object({
  name: z.string(),
  path: z.string(),
  hash: z.string(),
  size: z.number(),
  mtime: z.number(),
  type: z.string().nullable().describe('`type` from the file\'s frontmatter.'),
  description: z.string().nullable(),
});

// MCP
const mcpServerView = z.object({
  name: z.string(),
  type: z.string().describe('stdio, http, sse, or unknown.'),
  url: z.string().optional(),
  command: z.string().optional(),
  args: z.array(z.string()).optional(),
  source: z.enum(['user', 'project', 'builtin']),
  removable: z.boolean(),
});
const mcpResult = z.object({ ok: z.boolean(), error: z.string().optional() });

// Claude hooks
const hookEntry = z.object({
  matcher: z.string().optional().describe('Tool name or pattern; only PreToolUse / PostToolUse use it.'),
  hooks: z.array(z.object({
    type: z.string().optional().describe('`command`.'),
    command: z.string(),
    timeout: z.number().optional().describe('Seconds before the runner kills the command.'),
  })),
});
const claudeHooks = z.record(z.string(), z.array(hookEntry))
  .describe('Event name (PreToolUse, PostToolUse, UserPromptSubmit, Notification, Stop, SubagentStop, PreCompact, SessionStart, SessionEnd) → entries.');

// Voice
const auraVoice = z.object({
  id: z.string().describe('Model id passed to /v1/speak, e.g. `aura-2-diana-es`.'),
  name: z.string(),
  language: z.string(),
  accent: z.string(),
  tags: z.array(z.string()),
  sample: z.string().nullable(),
});
const elevenLabsVoice = z.object({
  id: z.string(),
  name: z.string(),
  accent: z.string(),
  gender: z.string(),
  category: z.string(),
  sample: z.string().nullable(),
});

// Tailscale
const tailscaleStatus = z.object({
  funnelEnabled: z.boolean(),
  available: z.boolean().describe('The tailscale CLI is installed and answering.'),
  hostname: z.string().nullable(),
  funnelActive: z.boolean(),
  funnelPorts: z.array(z.number()),
  funnelUrl: z.string().nullable(),
});

const keybindings = z.record(z.string(), z.string().nullable())
  .describe('Command id → chord, or null to unbind.');

/** Docs with zod schemas for this domain's routes; they override api/route-docs.ts. */
export const settingsDocs: RouteDocs = {
  // ── Providers ──────────────────────────────────────────────────────────────
  'GET /providers/codex/info': {
    tags: ['Providers'],
    summary: 'Codex CLI version and models',
    response: z.object({
      available: z.boolean(),
      models: z.array(modelWithEfforts.extend({ isDefault: z.boolean() })),
      error: z.string().optional(),
    }),
  },
  'GET /providers/opencode/info': {
    tags: ['Providers'],
    summary: 'OpenCode provider info',
    response: z.object({
      available: z.boolean(),
      models: z.array(z.object({ id: z.string(), label: z.string(), providerName: z.string() })),
      error: z.string().optional(),
    }),
  },
  'GET /providers/claude/info': {
    tags: ['Providers'],
    summary: 'Claude models, as last reported by a Claude session',
    description: 'Cached from the last session that reported `supportedModels`; empty until one has.',
    response: z.object({ models: z.array(modelInfo) }),
  },
  'GET /providers/claude/version': {
    tags: ['Providers'],
    summary: 'Installed and latest Claude Code version',
    response: claudeVersionStatus,
  },
  'POST /providers/claude/update': {
    scope: 'control',
    tags: ['Providers'],
    summary: 'Update Claude Code',
    description: 'Runs `claude update`; concurrent callers share the same run.',
    response: z.object({ ok: z.boolean(), output: z.string(), status: claudeVersionStatus }),
  },
  'GET /providers/claude/auth': {
    tags: ['Providers'],
    summary: 'Claude Code login status',
    response: claudeAuthStatus,
  },
  'GET /providers/claude/login': {
    tags: ['Providers'],
    summary: 'State of the Claude login flow',
    response: claudeLoginFlow.nullable(),
  },
  'POST /providers/claude/login': {
    tags: ['Providers'],
    summary: 'Start the Claude login flow',
    description: 'Replaces any pending flow. The body is optional.',
    body: z.object({
      method: z.enum(['claudeai', 'console']).optional().describe('Default `claudeai`; anything but `console` means `claudeai`.'),
    }),
    response: claudeLoginFlow,
  },
  'POST /providers/claude/login/code': {
    tags: ['Providers'],
    summary: 'Submit the Claude login code',
    description: 'Accepts `code#state` as shown after signing in, or the whole redirect URL. 400 when no flow is pending or the code is malformed.',
    body: loginCodeBody,
    response: claudeLoginFlow,
  },
  'POST /providers/claude/login/cancel': {
    tags: ['Providers'],
    summary: 'Cancel the Claude login flow',
    response: claudeLoginFlow.nullable(),
  },
  'POST /providers/claude/logout': {
    tags: ['Providers'],
    summary: 'Log Claude Code out',
    response: z.object({ ok: z.boolean(), output: z.string(), status: claudeAuthStatus }),
  },
  'GET /providers/antigravity/info': {
    tags: ['Providers'],
    summary: 'Antigravity CLI info',
    query: refreshQuery,
    response: antigravityInfo,
  },
  'GET /providers/antigravity/login': {
    tags: ['Providers'],
    summary: 'State of the Antigravity login flow',
    response: antigravityLoginFlow.nullable(),
  },
  'POST /providers/antigravity/login': {
    tags: ['Providers'],
    summary: 'Start the Antigravity login flow',
    description: 'Replaces any pending flow. 500 when `agy` is not installed.',
    response: antigravityLoginFlow,
  },
  'POST /providers/antigravity/login/code': {
    tags: ['Providers'],
    summary: 'Submit the Antigravity login code',
    description: 'Accepts the bare code or the whole URL of the page the sign-in landed on. 400 when no flow is pending.',
    body: loginCodeBody,
    response: antigravityLoginFlow,
  },
  'POST /providers/antigravity/login/cancel': {
    tags: ['Providers'],
    summary: 'Cancel the Antigravity login flow',
    response: antigravityLoginFlow.nullable(),
  },
  'POST /providers/antigravity/logout': {
    tags: ['Providers'],
    summary: 'Log Antigravity out',
    response: z.object({ ok: z.boolean(), output: z.string(), info: antigravityInfo }),
  },
  'GET /providers/usage': {
    tags: ['Providers'],
    summary: 'Plan usage and limits per provider',
    query: refreshQuery,
    response: z.object({
      fetchedAt: z.string().describe('ISO timestamp.'),
      providers: z.array(providerUsage),
    }),
  },

  // ── WhatsApp ───────────────────────────────────────────────────────────────
  'GET /comms/tools': {
    tags: ['Integrations'],
    summary: 'WhatsApp tools this bridge runs (the hub agent): their MCP definitions',
    description: 'Hosts list them in their own MCP through the hub. `reads` are the ones that need no approval.',
    scope: 'control',
    response: z.object({
      tools: z.array(z.object({ name: z.string(), description: z.string(), inputSchema: z.record(z.string(), z.unknown()) })),
      reads: z.array(z.string()),
    }),
  },
  'POST /comms/call': {
    tags: ['Integrations'],
    summary: 'Run one WhatsApp tool on this bridge',
    description: 'Answers with an MCP tool result (`content`, `isError`). 404 for a tool this bridge does not have.',
    scope: 'control',
    body: z.object({ name: z.string(), args: z.record(z.string(), z.unknown()).optional() }),
    response: z.object({ content: z.array(z.record(z.string(), z.unknown())), isError: z.boolean().optional() }),
  },
  'POST /comms/media': {
    tags: ['Integrations'],
    summary: 'Upload a piece of a file to send on WhatsApp',
    description: 'The body is the raw bytes, in order, at most 512 KB each through the hub. `whatsapp_send_media` then takes the upload id. Uploads are kept in memory for 10 minutes, 64 MB at most.',
    scope: 'control',
    query: z.object({ upload: z.string().describe('An id the caller makes up, the same for every piece.'), offset: z.string().describe('Bytes sent before this piece.') }),
    response: z.object({ received: z.number() }),
  },
  'GET /comms/media': {
    tags: ['Integrations'],
    summary: 'The file of a WhatsApp message',
    description: 'Answers with the raw bytes and their content type. 404 when the message has none or it expired.',
    scope: 'control',
    query: z.object({ jid: z.string(), id: z.string(), account: z.string().optional() }),
  },

  // ── Deepgram, voice, ElevenLabs ────────────────────────────────────────────
  'GET /settings/deepgram': {
    tags: ['Integrations'],
    summary: 'Get Deepgram transcription settings',
    description: 'The API key is write-only: the response says whether one is saved (`configured`), never the key.',
    response: z.object({
      configured: z.boolean().describe('An API key is saved.'),
      model: z.string().describe('e.g. `nova-3`.'),
      language: z.string().describe('e.g. `multi`.'),
    }),
  },
  'POST /settings/deepgram/update': {
    tags: ['Integrations'],
    summary: 'Update Deepgram settings',
    description: 'A non-empty `apiKey` replaces the saved key; an empty or missing one keeps it; `clearApiKey: true` (or `apiKey: null`) removes it. A missing `model`/`language` keeps the saved value; an empty one falls back to the default.',
    body: z.object({
      apiKey: z.string().nullable().optional().describe('New key; empty keeps the current one, null removes it.'),
      clearApiKey: z.boolean().optional().describe('Remove the saved key.'),
      model: z.string().optional().describe('Default `nova-3`.'),
      language: z.string().optional().describe('Default `multi`.'),
    }),
    response: z.object({ ok: z.boolean(), configured: z.boolean() }),
  },
  'GET /deepgram/voices': {
    tags: ['Integrations'],
    summary: 'Deepgram Aura voices',
    description: 'Aura-2 voices for spoken replies. 502 with `voices: []` and `error` when no key is saved or Deepgram fails.',
    response: z.object({ voices: z.array(auraVoice) }),
  },
  'POST /deepgram/transcribe': {
    tags: ['Integrations'],
    summary: 'Transcribe a one-shot audio blob',
    description: 'The body is raw audio bytes (not JSON); returns the joined transcript. 400 on an empty body, 500 (plain text) when Deepgram fails or no key is saved.',
    response: z.object({
      transcript: z.string(),
      detectedLanguage: z.string().optional(),
      durationSec: z.number(),
    }),
  },
  'GET /settings/voice': {
    tags: ['Integrations'],
    summary: 'Get voice mode settings',
    description: 'Spoken-reply provider, voice, speed and pacing. The ElevenLabs API key is write-only: `elevenlabs.configured` says whether one is saved.',
    response: z.object({
      ttsProvider: z.enum(['deepgram', 'elevenlabs']),
      ttsSpeed: z.number().describe('Playback rate, 1 = normal.'),
      deepgramVoice: z.string().describe('Aura voice id.'),
      sendAfterMs: z.number().int().describe('Silence that ends an utterance and sends it.'),
      fastAgent: z.boolean().describe('A fast model answers out loud right away and narrates long turns.'),
      elevenlabs: z.object({
        configured: z.boolean().describe('An ElevenLabs API key is saved.'),
        voiceId: z.string(),
        modelId: z.string(),
      }),
      speedRange: z.record(z.string(), z.object({ min: z.number(), max: z.number() }))
        .describe('Speeds each provider accepts, keyed by provider.'),
    }),
  },
  'POST /settings/voice/update': {
    tags: ['Integrations'],
    summary: 'Update voice mode settings',
    description: 'Partial update: a missing or invalid field keeps the saved value. `elevenlabs.apiKey` follows the Deepgram key rules: non-empty replaces, empty or missing keeps, `elevenlabs.clearApiKey: true` (or `apiKey: null`) removes.',
    body: z.object({
      ttsProvider: z.enum(['deepgram', 'elevenlabs']).optional(),
      ttsSpeed: z.number().optional().describe('Positive playback rate.'),
      deepgramVoice: z.string().optional(),
      sendAfterMs: z.number().optional().describe('Non-negative milliseconds; rounded.'),
      fastAgent: z.boolean().optional(),
      elevenlabs: z.object({
        apiKey: z.string().nullable().optional().describe('New key; empty keeps the current one, null removes it.'),
        clearApiKey: z.boolean().optional(),
        voiceId: z.string().optional(),
        modelId: z.string().optional(),
      }).optional(),
    }),
    response: ok,
  },
  'GET /elevenlabs/voices': {
    tags: ['Integrations'],
    summary: 'ElevenLabs voices',
    description: 'Voices on the saved ElevenLabs account. 502 with `voices: []` and `error` when no key is saved or ElevenLabs fails.',
    response: z.object({ voices: z.array(elevenLabsVoice) }),
  },

  // ── Telegram ───────────────────────────────────────────────────────────────
  'GET /settings/telegram': {
    tags: ['Integrations'],
    summary: 'Get Telegram bot settings',
    description: 'Legacy view of the first Telegram channel of the Codiby Agent. The bot token is write-only: `botToken` is always empty and `hasToken` says whether one is stored.',
    response: z.object({
      botToken: z.literal('').describe('Always empty; the token is never read back.'),
      hasToken: z.boolean().describe('A bot token is stored for the channel.'),
      chatId: z.string().describe('First paired owner chat (legacy field); empty when none.'),
      chatIds: z.array(z.string()).describe('Every Telegram chat id the agent takes orders from.'),
      running: z.boolean(),
      botUsername: z.string().nullable().describe('The bot\'s @username once it has connected.'),
      channelId: z.string().nullable().describe('Agent channel id backing these settings; null before one exists.'),
      agentEnabled: z.boolean().describe('The Codiby Agent is enabled on this host.'),
    }),
  },
  'POST /settings/telegram/update': {
    tags: ['Integrations'],
    summary: 'Update Telegram bot settings (restarts the bot)',
    description: 'Owner change: needs the bearer token or the bridge\'s own UI; a bare localhost caller gets 403. An empty `botToken` keeps the stored one. 400 with `ok: false` and `error` for a malformed token or chat id.',
    body: z.object({
      botToken: z.string().optional().describe('New token from @BotFather; empty keeps the current one.'),
      clearToken: z.boolean().optional().describe('Remove the stored token (ignored when botToken is set).'),
      chatId: z.string().optional().describe('Numeric chat id to add to the owner chats.'),
    }),
    response: z.object({ ok: z.boolean(), running: z.boolean(), error: z.string().optional() }),
  },

  // ── Tailscale ──────────────────────────────────────────────────────────────
  'GET /settings/tailscale': {
    tags: ['Integrations'],
    summary: 'Get Tailscale Funnel status',
    response: tailscaleStatus,
  },
  'POST /settings/tailscale/update': {
    tags: ['Integrations'],
    summary: 'Enable / disable Tailscale Funnel',
    description: 'Turns Funnel on or off for the bridge port. 400 (same shape, `ok: false`, `error` set) when the tailscale CLI fails.',
    body: z.object({ funnelEnabled: z.boolean().optional().describe('Missing means off.') }),
    response: tailscaleStatus.extend({ ok: z.boolean(), error: z.string().nullable() }),
  },

  // ── Preferences, keybindings, hooks ────────────────────────────────────────
  'GET /preferences': {
    tags: ['Preferences'],
    summary: 'Get UI preferences',
    description: 'Free-form JSON object kept in ~/.codiby (tab groups, pinned sessions, default models, …).',
    response: z.record(z.string(), z.unknown()),
  },
  'POST /preferences/update': {
    tags: ['Preferences'],
    summary: 'Update UI preferences (partial merge)',
    description: 'Top-level keys are merged into the saved object. Tab groups whose id belongs to another machine are dropped. A `defaultModels` change also moves running sessions that follow the default.',
    body: z.record(z.string(), z.unknown()),
    response: ok,
  },
  'GET /keybindings': {
    tags: ['Preferences'],
    summary: 'Keybinding overrides',
    description: 'Only the user\'s overrides; the defaults live in the frontend.',
    response: keybindings,
  },
  'POST /keybindings/update': {
    tags: ['Preferences'],
    summary: 'Replace the keybinding overrides (command id → chord, or null to unbind)',
    description: 'Replaces the whole map (no merge), so a key left out loses its override. Broadcast to every connected client.',
    body: keybindings,
    response: ok,
  },
  'GET /claude-hooks': {
    tags: ['Preferences'],
    summary: 'Read Claude hooks (global or project settings.json)',
    description: '400 with `error` when project scope has no absolute `cwd`.',
    query: z.object({
      scope: z.enum(['global', 'project']).optional().describe('Default `global` (~/.claude/settings.json); `project` reads <cwd>/.claude/settings.json.'),
      cwd: z.string().optional().describe('Absolute project folder; required for project scope.'),
    }),
    response: z.object({
      path: z.string().describe('The settings.json read.'),
      exists: z.boolean(),
      hooks: claudeHooks,
    }),
  },
  'POST /claude-hooks/update': {
    tags: ['Preferences'],
    summary: 'Write Claude hooks',
    description: 'Replaces the `hooks` key and keeps every other key of settings.json. Entries without a command are dropped; an empty result removes the key. 400 with `error` when project scope has no absolute `cwd`.',
    body: z.object({
      scope: z.enum(['global', 'project']).optional().describe('Default `global`.'),
      cwd: z.string().optional().describe('Absolute project folder; required for project scope.'),
      hooks: claudeHooks.optional(),
    }),
    response: z.object({ ok: z.boolean(), path: z.string() }),
  },

  // ── Skills ─────────────────────────────────────────────────────────────────
  'GET /skills': {
    tags: ['Skills'],
    summary: 'Skills available to agents',
    description: 'Skills of every agent convention (claude, opencode, .agent) at one scope, sorted by name.',
    query: skillScopeQuery,
    response: z.array(skillSummary),
  },
  'GET /skills/:id': {
    tags: ['Skills'],
    summary: 'One skill',
    response: skillDetail,
  },
  'POST /skills': {
    status: 201,
    tags: ['Skills'],
    summary: 'Create a skill',
    description: 'Answers 201. Pass `content` to write the file verbatim, or the structured fields (`description`, `allowedTools`, `body`) to have it assembled. 409 when the skill exists.',
    query: skillScopeQuery,
    body: z.object({
      name: z.string().describe('Letters, digits, `.`, `_`, `-`.'),
      description: z.string().optional(),
      content: z.string().optional().describe('Whole file, written as is; overrides the other fields.'),
      body: z.string().optional().describe('Markdown after the frontmatter.'),
      source: z.string().optional().describe('claude, opencode or agent (default; also for unknown values).'),
      allowedTools: z.array(z.string()).optional(),
      format: z.string().optional().describe('`dir` (default) or `file`.'),
    }),
    response: skillDetail,
  },
  'POST /skills/:id/update': {
    tags: ['Skills'],
    summary: 'Update a skill',
    description: '`content` replaces the whole file; otherwise the given fields are patched over the current frontmatter and body.',
    body: z.object({
      name: z.string().optional(),
      description: z.string().optional(),
      content: z.string().optional().describe('Whole file; overrides the other fields.'),
      body: z.string().optional().describe('Markdown after the frontmatter.'),
      allowedTools: z.array(z.string()).optional(),
    }),
    response: skillDetail,
  },
  'POST /skills/:id/delete': {
    tags: ['Skills'],
    summary: 'Delete a skill',
    description: 'A `dir` skill loses its whole folder.',
    response: ok,
  },

  // ── Memory ─────────────────────────────────────────────────────────────────
  'GET /memory': {
    tags: ['Memory'],
    summary: 'Agents\' memory files on this host (global instructions and saved memories)',
    response: z.object({
      hostname: z.string(),
      shareAcrossProviders: z.boolean(),
      user: z.array(z.object({
        provider: z.enum(['claude', 'codex', 'opencode']),
        path: z.string(),
        exists: z.boolean(),
        hash: z.string().nullable(),
        size: z.number(),
        mtime: z.number().nullable(),
      })).describe('Each agent\'s global instructions file.'),
      projects: z.array(z.object({
        slug: z.string(),
        key: z.string().describe('Identity used to match the project across hosts (git origin when there is one).'),
        name: z.string(),
        path: z.string().nullable().describe('Project folder on this host; null when it no longer exists.'),
        dir: z.string().describe('The memory folder.'),
        files: z.array(memoryFileInfo),
      })).describe('Claude\'s per-project auto-memory.'),
    }),
  },
  'GET /memory/file': {
    tags: ['Memory'],
    summary: 'Read one memory file',
    query: memoryQuery,
    response: z.object({ path: z.string(), content: z.string(), hash: z.string() }),
  },
  'POST /memory/file/write': {
    tags: ['Memory'],
    summary: 'Write one memory file',
    description: 'A new project memory is added to that project\'s MEMORY.md index.',
    query: memoryQuery,
    body: z.object({ content: z.string() }),
    response: z.object({ path: z.string(), hash: z.string() }),
  },
  'POST /memory/file/delete': {
    tags: ['Memory'],
    summary: 'Delete one memory file',
    query: memoryQuery,
    response: ok,
  },
  'POST /memory/settings/update': {
    tags: ['Memory'],
    summary: 'Memory settings',
    body: z.object({
      shareAcrossProviders: z.boolean().describe('Share memory between the agents (claude, codex, opencode).'),
    }),
    response: z.object({ shareAcrossProviders: z.boolean() }),
  },

  // ── MCP servers ────────────────────────────────────────────────────────────
  'GET /mcp-servers': {
    tags: ['MCP'],
    summary: 'List configured MCP servers',
    description: 'Built-in first, then user (~/.claude/settings.json), then project (<cwd>/.mcp.json); a project entry overrides a user one of the same name.',
    query: z.object({
      cwd: z.string().optional().describe('Include project-scoped servers from <cwd>/.mcp.json.'),
    }),
    response: z.array(mcpServerView),
  },
  'POST /mcp-servers': {
    tags: ['MCP'],
    summary: 'Add an MCP server',
    description: 'Adds or overwrites one entry. Takes effect on the next provider spawn. 400 with `ok: false` for a missing name, reserved name or incomplete spec.',
    body: z.object({
      name: z.string(),
      scope: z.enum(['user', 'project']).optional().describe('Default `user`.'),
      cwd: z.string().optional().describe('Project folder; required for project scope.'),
      type: z.enum(['stdio', 'http', 'sse']),
      command: z.string().optional().describe('stdio only; required for it.'),
      args: z.array(z.string()).optional().describe('stdio only.'),
      env: z.record(z.string(), z.string()).optional().describe('stdio only.'),
      url: z.string().optional().describe('http/sse only; required for them.'),
      headers: z.record(z.string(), z.string()).optional().describe('http/sse only.'),
    }),
    response: mcpResult,
  },
  'POST /mcp-servers/:name/delete': {
    tags: ['MCP'],
    summary: 'Remove an MCP server',
    description: 'Built-in servers cannot be removed (400).',
    query: z.object({
      scope: z.enum(['user', 'project']).optional().describe('Default `user`.'),
      cwd: z.string().optional().describe('Project folder; required for project scope.'),
    }),
    response: mcpResult,
  },
};
