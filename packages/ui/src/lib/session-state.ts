import type { ChatMessage, QueuedMessage, SessionState } from './claude-client';
import type { MessageReply } from './message-reply';
import type { MockupComment } from './mockup-inspector';
import type { PlanComment } from '../components/PlanPanel';
import type { PRInfo } from '../components/PRDetail';
import type { RequirementsSnapshot } from './requirements';

/** Local UI extensions layered on top of the server's `SessionState`. The
 *  server doesn't track these fields, so the `onSessionState` merge must
 *  preserve them across re-subscribes (see the merge in ChatApp). */
export type LocalSessionState = SessionState & {
  /** Unsent quotes, each with an optional note, scoped to this session like
   *  its draft and attachments. All of them go out in the next message. */
  replies?: MessageReply[];
  contextTokens: number;
  /** Server-managed turn queue for this session (always an array locally). */
  queuedMessages: QueuedMessage[];
  // Live HTML mockup preview shown in the side panel. UI-only — the bridge
  // server doesn't track this field, so the merge in `onSessionState` must
  // preserve `openMockup`/`lastMockup` from the existing local state.
  openMockup: { name: string; html: string } | null;
  // Most recent mockup, kept after the user closes the panel so the chat
  // header can offer a one-click "reopen" button.
  lastMockup: { name: string; html: string } | null;
  // Inspector comments per mockup name. Keyed by mockup name so they
  // survive `mockup_edit` re-broadcasts and tab switches.
  mockupComments: Record<string, MockupComment[]>;
  mockupInspect: boolean;
  // Live browser previews opened by `browser_open` — UI-only, same caveat
  // as `openMockup` so the `onSessionState` merge has to preserve them.
  // `browsers` is keyed by the model-supplied `name` (e.g. "qa-admin-
  // workflow"); multiple can coexist in a single session, each surfaced as
  // its own tab in the PanelsWorkspace. `openSeq` per
  // entry is bumped on every `open_browser` broadcast so the panel re-runs
  // its open effect when the same name is re-broadcast (retry after error,
  // reopen from chat-header chip).
  browsers: Record<string, { url: string; title: string; openSeq: number; cookieJar: string }>;
  /** Which browser name is currently revealed / focused. Tracks the visible
   *  browser panel tab and drives the focus-mode anchor + header-chip
   *  highlight. `null` when no browser is open. Matches a key in `browsers`. */
  activeBrowserName: string | null;
  /** Inspector comments, keyed by `name` then by URL — same name surviving
   *  navigations + matching the per-page-mounted dot lifecycle. */
  browserComments: Record<string, Record<string, MockupComment[]>>;
  /** Per-name inspect-mode toggle. Switching tabs preserves per-tab state. */
  browserInspect: Record<string, boolean>;
  /** Images pasted into the composer, awaiting the next send. Per-session so
   *  the focus-mode layout can show separate paste buffers in each pane. */
  pastedImages: { media_type: string; data: string; preview: string }[];
  /** Non-image files dropped into the composer, awaiting the next send. Sent
   *  as `codiby-file:` badges; the server grants the agent read access. */
  attachedFiles: { name: string; path: string; badge: string }[];
  // ExitPlanMode plan rendered in the side panel. UI-only — same merge
  // caveat as `openMockup`. `planRequestId` tracks the most recent perm
  // request id we auto-opened for so we don't reopen the panel after the
  // user closes it manually while permission is still pending.
  openPlan: { content: string; allowedPrompts?: { tool: string; prompt: string }[] } | null;
  lastPlan: { content: string; allowedPrompts?: { tool: string; prompt: string }[] } | null;
  /** PR open in the side panel. Per-session because a PR belongs to the work
   *  in one tab: when this was global, switching sessions carried the previous
   *  tab's PR along and showed it against the new session's repo. */
  openPR: PRInfo | null;
  planComments: PlanComment[];
  planRequestId: string | null;
  /** Requirements + Target snapshot, pushed by the bridge. Server-owned data,
   *  but kept here so the panel renders from the same per-session store as
   *  everything else. Null until the first fetch/broadcast lands. */
  requirements: RequirementsSnapshot | null;
  /** Whether the requirements tab is open in the panel workspace. Auto-opens
   *  the first time a session grows a target or a requirement. */
  requirementsOpen: boolean;
  /** Ids executing right now — local echo so a row shows the spinner before
   *  the server's `requirements` broadcast comes back. */
  requirementsRunning: string[];
};

/**
 * Remove the matching entry from `queuedMessages` when a user `message` echo
 * arrives from the server.
 *
 * Optimistic queue bubbles normally clear on `queue_updated`, but the server
 * skips `queue_updated` when it dispatches immediately (e.g. a turn finished
 * milliseconds before `send_message` landed, the provider auto-started, `/model`
 * intercepted the command, or an older remote bridge doesn't emit
 * `queue_updated` and assigns a fresh UUID). Matching by `id` first and falling
 * back to the oldest matching content keeps the bubble from sticking around as
 * a duplicate `• QUEUED` ghost.
 */
export function reconcileQueuedOnUserMessage(
  queued: QueuedMessage[],
  msg: Pick<ChatMessage, 'id' | 'role' | 'content'>,
  echoedText?: string,
): QueuedMessage[] {
  if (msg.role !== 'user' || queued.length === 0) return queued;
  const byId = queued.findIndex((q) => q.id === msg.id);
  if (byId !== -1) return queued.filter((_, i) => i !== byId);
  const byContent = queued.findIndex(
    (q) => q.content === msg.content || (echoedText !== undefined && q.content === echoedText),
  );
  if (byContent !== -1) return queued.filter((_, i) => i !== byContent);
  return queued;
}
