/**
 * Plain words for what the hub agent is doing, for the voice panel: one line
 * per tool instead of its name and JSON (core provider/hub-agent.ts lists the
 * tools it has).
 */

const str = (value: unknown): string | null =>
  typeof value === 'string' && value.trim() ? value.trim() : null;

const clip = (text: string, max = 80): string =>
  text.length > max ? `${text.slice(0, max - 1).trimEnd()}…` : text;

/** `mcp__codiby-code__host_sessions` → `host_sessions`. */
export function bareToolName(name: string): string {
  const parts = name.split('__');
  return parts[parts.length - 1] ?? name;
}

/** What the agent is doing, as it happens ("Looking at Mac's sessions"). */
export function describeToolUse(name: string, input: Record<string, unknown> | null): string {
  const args = input ?? {};
  const host = str(args.host);
  const on = host ? ` on ${host}` : '';
  switch (bareToolName(name)) {
    case 'hosts_list':
      return 'Checking your machines';
    case 'host_status':
      return host ? `Checking ${host}` : 'Checking a machine';
    case 'host_sessions':
      return host ? `Looking at ${host}'s sessions` : 'Looking at your sessions';
    case 'host_session_read':
      return `Reading a session${on}`;
    case 'host_session_spawn':
      return `Starting a session${on}`;
    case 'host_session_send':
      return `Messaging a session${on}`;
    case 'host_session_stop':
      return `Stopping a session${on}`;
    case 'host_permission_respond':
      return `Answering a session's request${on}`;
    case 'host_update':
      return host ? `Updating ${host}` : 'Updating a machine';
    case 'host_queue':
    case 'host_queue_cancel':
      return host ? `Checking ${host}'s queue` : 'Checking a queue';
    case 'route_request':
      return 'Working out where this goes';
    case 'WebSearch':
      return str(args.query) ? `Searching the web for "${clip(str(args.query)!, 50)}"` : 'Searching the web';
    case 'WebFetch':
      return 'Reading a web page';
    case 'TodoWrite':
      return 'Planning the steps';
    case 'memory_save':
    case 'memory_update':
      return 'Saving to memory';
    case 'memory_search':
    case 'memory_projects':
      return 'Checking memory';
    case 'memory_delete':
      return 'Forgetting a memory';
    case 'whatsapp_status':
      return 'Checking WhatsApp';
    case 'whatsapp_chats':
      return 'Looking at WhatsApp chats';
    case 'whatsapp_contacts':
      return str(args.search) ? `Finding ${clip(str(args.search)!, 40)} on WhatsApp` : 'Finding a WhatsApp contact';
    case 'whatsapp_sync_history':
      return 'Bringing older WhatsApp messages';
    case 'whatsapp_messages':
      return 'Reading a WhatsApp chat';
    case 'whatsapp_send':
      return str(args.name) ? `Messaging ${str(args.name)} on WhatsApp` : 'Sending a WhatsApp message';
    case 'slack_search':
      return 'Searching Slack';
    case 'slack_channels':
    case 'slack_users':
      return 'Looking around Slack';
    case 'slack_read':
      return str(args.channel) ? `Reading ${str(args.channel)} on Slack` : 'Reading Slack';
    case 'slack_send':
      return str(args.channel) ? `Posting in ${str(args.channel)} on Slack` : 'Posting on Slack';
    case 'slack_whoami':
    case 'slack_self':
      return 'Checking Slack';
    case 'slack_edit':
      return 'Editing a Slack message';
    case 'slack_upload':
      return str(args.channel) ? `Uploading to ${str(args.channel)} on Slack` : 'Uploading to Slack';
    default:
      return 'Working on it';
  }
}

/** What an approval would let the agent do, as a question for the owner. */
export function describeApproval(name: string, input: Record<string, unknown> | null): {
  title: string;
  detail: string | null;
} {
  const args = input ?? {};
  const host = str(args.host) ?? 'a machine';
  const text = str(args.prompt) ?? str(args.text) ?? str(args.message);
  switch (bareToolName(name)) {
    case 'host_session_spawn':
      return { title: `Start a session on ${host}?`, detail: text ? clip(text, 160) : str(args.cwd) };
    case 'host_session_send':
      return { title: `Send a message to a session on ${host}?`, detail: text ? clip(text, 160) : null };
    case 'host_session_stop':
      return { title: `Stop a session on ${host}?`, detail: null };
    case 'host_permission_respond':
      return {
        title: `${args.allow === false ? 'Deny' : 'Approve'} a request of a session on ${host}?`,
        detail: null,
      };
    case 'host_update':
      return { title: `Update ${host} and restart its bridge?`, detail: null };
    case 'host_queue_cancel':
      return { title: `Cancel an order waiting for ${host}?`, detail: null };
    case 'route_request':
      return { title: 'Decide where this request goes?', detail: null };
    case 'memory_delete':
      return { title: 'Forget this?', detail: str(args.what) ?? null };
    case 'whatsapp_send':
      return { title: `Send a WhatsApp message to ${str(args.name) ?? str(args.jid) ?? 'someone'}?`, detail: text ? clip(text, 200) : null };
    case 'slack_send':
      return { title: `Post on Slack in ${str(args.channel) ?? 'a channel'}?`, detail: text ? clip(text, 200) : null };
    case 'slack_edit':
      return { title: 'Edit your Slack message?', detail: text ? clip(text, 200) : null };
    case 'slack_upload':
      return { title: `Upload ${str(args.path)?.split('/').pop() ?? 'a file'} to Slack?`, detail: str(args.comment) ?? null };
    default:
      return { title: `${describeToolUse(name, input)}?`, detail: null };
  }
}
