/**
 * The hub's agent bridge (`CODIBY_HUB_AGENT=1`, inside the hub container) is
 * the conductor, not a worker: it talks to the owner and hands the work to
 * sessions on their machines. Its sessions get their own steering and a short
 * tool list, which also keeps every turn's context small and the replies fast.
 */

export function isHubAgent(): boolean {
  return process.env.CODIBY_HUB_AGENT === '1';
}

/**
 * The codiby-code MCP tools a hub agent session sees: the machines and their
 * sessions. Nothing that runs commands, drives a browser or a phone, or
 * decorates its own chat (rename, checklist, mockups).
 */
export const HUB_AGENT_MCP_TOOLS: ReadonlySet<string> = new Set([
  'hosts_list',
  'host_status',
  'host_sessions',
  'host_session_read',
  'host_session_spawn',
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
  '- After handing work off, say in one or two sentences where it went and what happens next. Check on it with `host_session_read` when the owner asks, and relay results in your own words, short.',
  '- Answer directly, without delegating, anything that needs no machine: questions, explanations, planning, web lookups.',
  '- A machine that is offline still takes orders: they wait in its queue and run when it reconnects. Say so when that happens.',
  '- Answers are often read on a phone or heard through the voice assistant: lead with the answer, keep it brief, no filler. Reply in the owner\'s language.',
  '',
  'Referencing sessions:',
  '- When you mention a session, never print its raw id; write `[Session Name](codiby-session:<id>)`.',
].join('\n');

/**
 * What replaces Claude Code's defaults in a hub agent session: a plain system
 * prompt (no preset, environment or git sections) and nothing loaded from
 * disk. Each turn then carries the steering and the tool list, little else.
 */
export function hubAgentSdkOptions(now = new Date()) {
  return {
    // The preset carried the date; nothing else from it is missed here.
    systemPrompt: `${HUB_AGENT_SYSTEM_PROMPT}\n\nToday is ${now.toISOString().slice(0, 10)}.`,
    settingSources: [] as [],
    skills: [] as string[],
    strictMcpConfig: true,
  };
}
