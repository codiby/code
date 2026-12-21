/**
 * What each message on the frontend `/ws` needs from the host's permissions
 * when it arrives through the hub (docs/hub.md, "Host permissions"). The
 * WebSocket counts as one `read` route for the upgrade; the messages that
 * change something are checked one by one here. An unknown type counts as
 * `write`, so a new message is never more open than that by accident.
 */

import type { HostScope } from '../api/openapi';

const SCOPES: Record<string, HostScope> = {
  subscribe: 'read',
  unsubscribe: 'read',
  get_sessions: 'read',
  get_session_state: 'read',
  // Focusing a tab may start its stopped session, nothing more.
  active_tab_change: 'read',

  send_message: 'write',
  interrupt: 'write',
  cancel_queued_message: 'write',
  permission_response: 'write',
  task_stop: 'write',
  task_background: 'write',
  set_model: 'write',
  set_effort: 'write',
  set_permission_mode: 'write',
  update_ui_state: 'write',

  // A terminal runs whatever is typed into it, unsigned: never through the hub
  // (commands from the hub are signed exec, POST /hub/exec).
  terminal_attach: 'local',
  terminal_input: 'local',
  terminal_resize: 'local',

  // Capabilities & port-forward replies from a remote desktop app through the hub.
  client_capabilities: 'control',
  remote_forward_response: 'control',
  // CDP browser replies stay local-only.
  browser_response: 'local',
};

/** The scope of one frontend message (its JSON `type`); null when it isn't JSON with a type. */
export function frontendMessageScope(text: string): { type: string; scope: HostScope } | null {
  let type: unknown;
  try { type = (JSON.parse(text) as { type?: unknown })?.type; } catch { return null; }
  if (typeof type !== 'string') return null;
  return { type, scope: SCOPES[type] ?? 'write' };
}
