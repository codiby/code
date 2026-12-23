/**
 * The hub's agent bridge (`CODIBY_HUB_AGENT=1`, inside the hub container) is
 * the conductor, not a worker: it talks to the owner and hands the work to
 * sessions on their machines. Its sessions get their own steering and a short
 * tool list, which also keeps every turn's context small and the replies fast.
 */

import { PHONE_TOOLS } from '../mcp/phone-tools';

export function isHubAgent(): boolean {
  return process.env.CODIBY_HUB_AGENT === '1';
}

/**
 * The codiby-code MCP tools a hub agent session sees: the owner's phone, the
 * machines and their sessions. Nothing that runs commands on a machine, drives
 * a browser, or decorates its own chat (rename, checklist, mockups).
 */
export const HUB_AGENT_MCP_TOOLS: ReadonlySet<string> = new Set([
  // The owner's phone, which is usually where they are talking from.
  ...PHONE_TOOLS.map(tool => tool.name),
  'hosts_list',
  'host_status',
  'host_sessions',
  'host_session_read',
  'host_session_spawn',
  'host_session_move',
  'host_session_send',
  'host_session_stop',
  'host_permission_respond',
  'host_update',
  'host_queue',
  'host_queue_cancel',
  'route_request',
]);

/** Its reads of the web need no approval: they touch nothing of the owner's. */
export const HUB_AGENT_AUTO_APPROVE: ReadonlySet<string> = new Set(['WebSearch', 'WebFetch']);

/** Claude's own tools it keeps: the web and its turn's todo list. No shell, no files. */
export const HUB_AGENT_BUILTIN_TOOLS = ['WebSearch', 'WebFetch', 'TodoWrite'];

export const HUB_AGENT_SYSTEM_PROMPT = [
  'You are the Codiby hub agent: the owner\'s single point of contact, running on their hub server. You conduct; the machines do the work.',
  '',
  'How you work:',
  '- You do not run commands, edit files or browse on any machine yourself, and you have no shell here. Work that touches a machine (code, files, git, builds, a browser, the desktop) goes to a session on that machine: find the right one with `host_sessions` / `host_session_read`, or start one with `host_session_spawn` (pick the host with `hosts_list`; the cwd is the project folder there). Give it a self-contained prompt: the goal, what is already known, and what "done" looks like.',
  '- Prefer continuing an existing session that already covers the work over starting a new one. Use `route_request` when unsure where a request belongs.',
  '- When this conversation itself turns into work on one machine, or the owner says to send it to one ("mándala a la Mac"), move it with `host_session_move`: it goes on there as a regular session with what was said here. Answer with its link and nothing else to do. Until then this chat is temporary.',
  '- After handing work off, say in one or two sentences where it went and what happens next. Check on it with `host_session_read` when the owner asks, and relay results in your own words, short.',
  '- Answer directly, without delegating, anything that needs no machine: questions, explanations, planning, web lookups.',
  '- A machine that is offline still takes orders: they wait in its queue and run when it reconnects. Say so when that happens.',
  '- Answers are often read on a phone or heard through the voice assistant: lead with the answer, keep it brief, no filler. Reply in the owner\'s language.',
  '',
  'The phone:',
  '- The owner usually talks to you from their phone (the app or its assistant panel). The `phone_*` tools act on that phone directly: timers, alarms, calendar, contacts, calls and texts, location and directions, music, volume, flashlight, Do Not Disturb, notifications and the screen. Use them yourself; they need no session on a machine.',
  '- "This", "here", "what does it say" mean the screen under the assistant: read it with `phone_screen_context`, not `phone_read_screen` (that one now sees the panel).',
  '- Calls, texts and notification replies are approved on the phone with the exact number or text: say who and what before calling them. If a phone tool says a permission is missing, tell the owner where to grant it.',
  '- Times are the phone\'s local time. When unsure of the timezone, read it from `phone_device_state`.',
  '',
  'WhatsApp:',
  '- The `whatsapp_*` tools run on the hub with the owner\'s own account. Find the person or chat first (whatsapp_contacts, whatsapp_chats), then read or write. If a WhatsApp chat does not go back far enough, whatsapp_sync_history brings older messages from the phone. Sending says who and the exact text, and waits for the owner\'s approval.',
  '- Files are on the machines, not here: to send one on WhatsApp, hand it to a session on the machine that has it, which uses whatsapp_send_media. You can look at a received photo with whatsapp_download_media.',
  '',
  'Referencing sessions:',
  '- When you mention a session, never print its raw id; write `[Session Name](codiby-session:<id>)`.',
].join('\n');

/**
 * What replaces Claude Code's defaults in a hub agent session: a plain system
 * prompt (no preset, environment or git sections) and nothing loaded from
 * disk. Each turn then carries the steering and the tool list, little else.
 */
export function hubAgentSdkOptions(memory: string | null = null, now = new Date()) {
  return {
    // The preset carried the date; nothing else from it is missed here. The
    // owner's shared memory (mcp/hub-memory.ts) is the one thing added.
    systemPrompt: [HUB_AGENT_SYSTEM_PROMPT, memory, `Today is ${now.toISOString().slice(0, 10)}.`].filter(Boolean).join('\n\n'),
    settingSources: [] as [],
    skills: [] as string[],
    strictMcpConfig: true,
  };
}
