import { useState, useRef, useEffect, useLayoutEffect, useCallback, useMemo, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { ArrowDown, Send as SendIcon, PanelsTopLeft, PanelTop, PanelLeft, PanelRight, LayoutGrid, Search, Terminal, ChevronUp, ChevronDown, ChevronRight, X, Plus, Maximize2, Minimize2, Check, Sun, Moon, Eraser, FoldHorizontal, RectangleHorizontal, UnfoldHorizontal, Bot } from 'lucide-react';
import { Button, Select, SelectTrigger, SelectValue, SelectPopover, SelectIndicator, ListBox, ListBoxItem } from '@heroui/react';
import Editor, { DiffEditor, type Monaco } from '@monaco-editor/react';
import { DiffReview, type ReviewComment } from './DiffReview';
import { MONO_FONT_STACK } from '../lib/fonts';
import { useAutoCollapse } from '../lib/useAutoCollapse';
import { ImagePreview } from './ImagePreview';
import { Providers } from './Providers';
import { FileExplorer, type GitModifiedState } from './FileExplorer';
import { SessionTabStrip } from './SessionTabStrip';
import { TabBar, type NavView } from './TabBar';
import { SessionsBoardView } from './SessionsBoardView';
import { AutomationsView } from './AutomationsView';
import { AgentView } from './agent/AgentView';
import { StandaloneEditor, openFileDialog, confirmCloseStandaloneFile } from './StandaloneEditor';
import { useStandaloneFiles, openStandaloneFiles, saveStandaloneFile, hideStandaloneEditor, readLocalText } from '../lib/standalone-files';
import { ActivityBarSessionActions } from './ActivityBarSessionActions';
import { RunningInstancesButton } from './RunningInstancesButton';
import { MessageBubble, AgentBubble, ToolRunBubble, groupMessages, collapseToolRuns, AnsiText } from './MessageBubble';
import { TurnFold } from './TurnFold';
import { TurnMediaStrip } from './TurnMediaStrip';
import { foldTurns, isTurnMedia, isTurnWork } from '../lib/turns';
import { Markdown } from './Markdown';
import { NewSessionModal } from './NewSessionModal';
import { BypassWarningModal, shouldWarnBypass } from './BypassWarningModal';
import { BrowserUrlModal } from './BrowserUrlModal';
import { useSlashCommands, SlashCommandList } from './SlashCommandPicker';
import { useFileMention, FileMentionList } from './FileMentionPicker';
import { CommandPalette, type PaletteAction, type PaletteMode } from './CommandPalette';
import { ChatFindWidget } from './ChatFindWidget';
import { ProjectSettingsModal } from './ProjectSettingsModal';
import { SkillsModal } from './SkillsModal';
import { MemoryModal } from './MemoryModal';
import { ResourcesPanel } from './ResourcesPanel';
import { AgentsPanel } from './AgentsPanel';
import { publishSubagentMessage } from '../lib/subagent-bus';
import { groupTasks } from '../lib/subagents';
import { KeyboardShortcutsModal } from './KeyboardShortcutsModal';
import { chordTokens, matchCommand, resolveBindings, type KeybindingOverrides } from '../lib/keybindings';
import { ArchiveSuggestionPill } from './ArchiveSuggestionPill';
import { NewSessionSuggestionCard } from './NewSessionSuggestionCard';
import { seededPrompt, type NewSessionSuggestion } from '../lib/new-session-suggestion';
import { SessionDeleteToast, type PendingSessionDelete } from './SessionDeleteToast';
import { InteractiveTerminalBubble } from './InteractiveTerminalBubble';
import type { TerminalBubbleHandle } from './InteractiveTerminalBubble';
import type { TabGroupInfo, ProjectEnvVar } from '../lib/tab-groups';
import { GROUP_HEX_COLOR } from '../lib/tab-groups';
import { listProjects, projectOfRepo, projectOfSession, scopeToProject, sessionInProject, type Project, type ProjectFolder } from '../lib/project-scope';
import { parseStoredProjects, type StoredFolder, type StoredProject } from '../lib/project-sync';
import { ProjectDialog } from './ProjectDialog';
import { ProjectAddFolderModal } from './ProjectAddFolderModal';
import { ProjectSwitcher } from './ProjectSwitcher';
import { Overview, modelLabel } from './Overview';
import { Inbox } from './Inbox';
import { buildInboxRows, type InboxRow } from '../lib/inbox';
import { PluginLinkedItemPickers, PluginDetailView, PluginSidebarPanels } from './PluginExtensionPoints';
import { PRDetail, type PRInfo } from './PRDetail';
import { repoFromPrUrl, type PrLink } from '../lib/store/slices/prSlice';
import { useFileIndex } from '../lib/fuzzy-file-search';
import { buildBrowserRequestHandler as handleBrowserCdpRequest, browserLabelFor } from '../lib/browser-cdp-bridge';
import { getNative, tryInvokeNative } from '../lib/native';
import { registerDotenv, isDotenvPath } from '../lib/monaco-dotenv';
import { PanelsWorkspace } from '../panels/PanelsWorkspace';
import type { Tab as PanelTab } from '../panels/types';
// Browser names are validated by the bridge before any open_browser broadcast,
// but the palette action constructs a label client-side, so keep the same
// kebab/snake-case pattern in sync here.
const BROWSER_NAME_RE = /^[a-zA-Z0-9][a-zA-Z0-9_-]{0,39}$/;
// Notifications use the standard Web Notification API. Electron's Chromium
// surface implements it natively.
async function isPermissionGranted(): Promise<boolean> {
  if (typeof Notification === 'undefined') return false;
  return Notification.permission === 'granted';
}
async function requestPermission(): Promise<'granted' | 'denied' | 'default'> {
  if (typeof Notification === 'undefined') return 'denied';
  if (Notification.permission === 'granted') return 'granted';
  return await Notification.requestPermission();
}
function sendNotification(opts: { title: string; body?: string }): void {
  if (typeof Notification === 'undefined') return;
  if (Notification.permission !== 'granted') return;
  try { new Notification(opts.title, { body: opts.body }); } catch {}
}
import type { editor as MonacoEditor } from 'monaco-editor';
import {
  ClaudeClient,
  resolveServerUrl,
  setActiveRemoteId,
  type ChatMessage,
  type ConnectionStatus,
  type FileChange,
  type PermissionRequest,
  type RemoteTarget,
  type SessionActivity,
  type SessionInfo,
  type InboxItem,
  type SlackStatus,
  slackConnectionOf,
  type SessionInitInfo,
  type SupportedModel,
  type TerminalInfo,
} from '../lib/claude-client';
import {
  DIRECT_SESSION_NAME, DIRECT_TTL_MS, directHandoff, directMessageText, directPrompt, excerptOf, hostIdOf,
  parseDirectRecommendation, rankSessions, type DirectContext, type DirectRecommendation,
} from '../lib/direct-chat';
import { LspClient } from '../lib/lsp-client';
import { DebugPanel } from './DebugPanel';
import { type MockupComment } from '../lib/mockup-inspector';
import { MockupPanel } from './MockupPanel';
import { BrowserPanel, openBackgroundBrowserPreview } from './BrowserPanel';
import { PlanPanel } from './PlanPanel';
import { RequirementsPanel } from './RequirementsPanel';
import { RemoteVersionBanner } from './RemoteVersionBanner';
import { ClaudeUpdateDialog } from './ClaudeUpdateDialog';
import { ClaudeLoginDialog } from './ClaudeLoginDialog';
import { ResumeInterruptedDialog } from './ResumeInterruptedDialog';
import { CodexImportModal } from './CodexImportModal';
import type { RequirementsSnapshot } from '../lib/requirements';
import {
  ChatFocusLayout,
  persistWorkspaces,
  reconcileWorkspaceLayout,
  sameLayout,
  type Workspace,
} from './ChatFocusLayout';
import { BookmarkPlus, Code2, Eye, GitBranch, MessageCircle, MessageSquarePlus } from 'lucide-react';
import { PortForwardsPopover } from './PortForwardsPopover';
import { ChatComposer } from './ChatComposer';
import { addReply, canReplyTo, type MessageReply, readReplies, replyFromMessage, replyFromSelection, withReplies } from '../lib/message-reply';
import { ReplyHighlights } from './ReplyHighlights';
import { SelectionReply } from './SelectionReply';
import { GroupFolderDialog } from './GroupFolderDialog';
import { CtrlTabSwitcher } from './CtrlTabSwitcher';
import { GroupComposer } from './GroupComposer';
import { EmptyComposerStage } from './EmptyComposerStage';
import { ChatThread } from './ChatThread';
import { AskUserQuestionForm } from './chat/AskUserQuestionForm';
import { SearchPanel } from './search/SearchPanel';
import { FocusBrowserAnchor } from './browser/FocusBrowserAnchor';
import { useAppStore } from '../lib/store';
import { persistPrefs } from '../lib/store/persist-prefs';
import { parseGroupOrder, takeLegacyGroupOrder } from '../lib/group-order';
import { CHAT_WIDTH_CLASS, type ChatWidth } from '../lib/store/slices/preferencesSlice';
import {
  ancestorChain, descendantGroupIds, groupIdForCwd, isAncestorOf,
  projectGroupIdForRepo, repoRootOfWorktreeCwd, resolveGroupColor, WORKTREE_CWD_LOOSE_RE,
} from '../lib/group-tree';
import {
  groupIdOfRemoteKey, isRemoteGroupKey, mergeRemoteGroups, remoteGroupKey,
  remoteOfGroupKey, type RemoteGroupPrefs,
} from '../lib/remote-groups';
import type { LocalSessionState } from '../lib/session-state';
import { defaultModelLabel, readDefaultModels, resolveModelArg, type ModelChoice } from '../lib/default-models';
import { readDefaultPermissionMode } from '../lib/default-permission-mode';

/** Module-scoped empty-array sentinel for the BrowserPanel `comments` prop.
 *  Using `… || []` at the JSX site allocates a fresh array on every render
 *  and trips child useEffects that depend on the prop reference — the
 *  BrowserPanel was getting `set_comments([])` invoked continuously, which
 *  was wiping its inspector's local state every render. */
const NO_BROWSER_COMMENTS: MockupComment[] = [];

const IS_MAC = typeof navigator !== 'undefined' && /Mac|iPhone|iPad|iPod/.test(navigator.platform);
const MOD_KEY = IS_MAC ? '⌘' : 'Ctrl';

// Extensions that open in the image preview tab instead of the text editor.
const IMAGE_EXTS = new Set(['png', 'jpg', 'jpeg', 'gif', 'webp', 'bmp', 'ico', 'avif', 'svg']);

// Editor tabs that can flip to a rendered preview (see `toggle-markdown-preview`).
const isMarkdownPath = (path: string) => /\.(md|markdown|mdx)$/i.test(path);

// Display names for the providers a session can run on. Mirrors the labels in
// GroupComposer / NewSessionModal so the empty-session headline reads the same
// as the new-session screen it's modelled on.
/** Anything said in the session — system notices don't count. */
function hasConversation(messages: ChatMessage[]): boolean {
  return messages.some(m => m.role !== 'system');
}

const PROVIDER_LABELS: Record<string, string> = {
  claude: 'Claude',
  codex: 'Codex',
  opencode: 'OpenCode',
};

// Shared chime helper — used by both the desktop ChatApp and the mobile UI
// so the audio cue on permission requests / turn completion is identical.
import { playChime } from '../lib/chime';

// Accent hues for sessions without an explicit (remote) color. Picked to read
// well on the dark surface and stay distinct from one another.
const SESSION_ACCENT_PALETTE = [
  '#7c5cff', '#22d3ee', '#f59e0b', '#34d399',
  '#f87171', '#c084fc', '#38bdf8', '#fb7185',
];

/** Chat column widths offered by the segmented control in the chat panel's
 *  tab strip, next to the Resources chip. Order = left-to-right. */
const CHAT_WIDTH_OPTIONS: { value: ChatWidth; label: string; hint: string; Icon: typeof FoldHorizontal }[] = [
  { value: 'compact', label: 'Compact', hint: '896px', Icon: FoldHorizontal },
  { value: 'standard', label: 'Standard', hint: '1152px', Icon: RectangleHorizontal },
  { value: 'full', label: 'Full width', hint: 'no limit', Icon: UnfoldHorizontal },
];

/** How long a ctrl/⌘-click delete stays undoable. Long enough to read the
 *  toast and catch a mis-click, short enough that the tab list isn't lying for
 *  any meaningful time — nothing is sent to the server until it elapses. */
const UNDO_DELETE_WINDOW_MS = 7000;

/** Ids of optimistic sidebar rows carry this prefix. No server resource exists
 *  behind them, so every handler that would hit the bridge bails on one. */
const PENDING_SESSION_PREFIX = 'pending:';
export const isPendingSessionId = (id: string | null | undefined): boolean =>
  !!id && id.startsWith(PENDING_SESSION_PREFIX);
/** A group's "+" before its first message: a pending row that stays, focusable
 *  and editable, until the user sends (that creates the session) or leaves it. */
const DRAFT_SESSION_PREFIX = `${PENDING_SESSION_PREFIX}draft:`;
const isDraftSessionId = (id: string | null | undefined): boolean =>
  !!id && id.startsWith(DRAFT_SESSION_PREFIX);
/** localStorage key holding the drafts (session settings, group, text). */
const DRAFTS_KEY = 'codiby-session-drafts';
/** `groupId` is '' for a project's draft in a folder no group holds. */
interface StoredDraft { session: SessionInfo; groupId: string; projectId?: string; input: string }
function readStoredDrafts(): StoredDraft[] {
  try {
    const raw = JSON.parse(localStorage.getItem(DRAFTS_KEY) || '[]');
    return Array.isArray(raw) ? raw.filter(d => d && isDraftSessionId(d.session?.id) && (d.groupId || d.projectId)) : [];
  } catch { return []; }
}
const storedDraftIds = () => new Set(readStoredDrafts().map(d => d.session.id));

/** Stand-in tab shown while `POST /sessions` is in flight. Shaped like a real
 *  `SessionInfo` so the sidebar renders it with the ordinary "starting" dot. */
function makePlaceholderSession(cwd: string, remoteId: string | null, name = 'New session', provider?: string): SessionInfo {
  const now = Date.now();
  return {
    id: `${PENDING_SESSION_PREFIX}${crypto.randomUUID()}`,
    name,
    provider,
    cwd,
    created_at: now,
    updated_at: now,
    status: 'open',
    runtime_status: 'starting',
    ready: false,
    claude_session_id: null,
    ws_url: '',
    saved_commands: [],
    model: null,
    permission_mode: 'default',
    remoteId,
  };
}

// Streaming content lives directly in the `messages` array as a message flagged
// `streaming: true` — one per in-flight block (text and/or thinking). Only one
// block of each kind grows at a time, so we locate the live placeholder by its
// `streaming` flag plus the `isThinking` discriminator rather than threading a
// block id through the stream.
//
// The server sends the FULL accumulated text on each delta (replace semantics),
// so an upsert that overwrites `content` is exactly right.
function upsertStreamingBlock(
  messages: ChatMessage[],
  kind: 'text' | 'thinking',
  content: string,
): ChatMessage[] {
  const wantThinking = kind === 'thinking';
  const idx = messages.findIndex(m => m.streaming && !!m.isThinking === wantThinking);
  if (idx === -1) {
    // Don't materialise an empty placeholder (a stray empty delta shouldn't
    // spawn a blank bubble).
    if (!content) return messages;
    return [
      ...messages,
      {
        id: crypto.randomUUID(),
        role: 'assistant',
        content,
        timestamp: Date.now(),
        ...(wantThinking ? { isThinking: true } : {}),
        streaming: true,
        // Survives freezeStreaming (which only strips `streaming`) so the
        // permanent server copy can still adopt this slot after an interrupt.
        placeholder: true,
      },
    ];
  }
  // Empty content is the server's "preview consumed or discarded" signal —
  // drop the block instead of leaving a blank bubble behind. (Deltas never
  // shrink to empty: the server always sends the full accumulated text.)
  if (!content) return [...messages.slice(0, idx), ...messages.slice(idx + 1)];
  const next = messages.slice();
  next[idx] = { ...next[idx]!, content };
  return next;
}

// How many messages a session keeps in the store. Rendering already windows
// to `visibleMessageCount` (200); the store keeps a small margin over that
// and evicts the rest — the full transcript lives in the server's
// messages.jsonl and pages back in via `fetchOlderMessages`. Without this cap
// long-running background sessions accumulate every tool result and base64
// image for the life of the process, which is what was OOM-killing the
// renderer at multi-GB working sets.
const MESSAGE_WINDOW = 240;

/** Drop the oldest persisted messages beyond `cap`. Messages without a `seq`
 *  (optimistic sends, streaming placeholders, queued messages) are always
 *  kept — they're transient and the server hasn't acknowledged them yet. */
function trimMessageWindow(messages: ChatMessage[], cap: number): ChatMessage[] {
  if (messages.length <= cap) return messages;
  const persisted = messages
    .filter(m => typeof m.seq === 'number')
    .sort((a, b) => a.seq! - b.seq!);
  const transient = messages.filter(m => typeof m.seq !== 'number');
  return [...persisted.slice(-Math.max(0, cap - transient.length)), ...transient];
}

/** Highest server `seq` in the thread, or 0 when nothing is persisted yet. */
function lastSeq(messages: ChatMessage[]): number {
  let max = 0;
  for (const m of messages) if (typeof m.seq === 'number' && m.seq > max) max = m.seq;
  return max;
}

/** Timeline position: server messages by `seq`, local notes right after the
 *  message they were posted under, everything else (optimistic sends,
 *  streaming blocks) at the bottom. */
function messageSortKey(m: ChatMessage): number {
  if (typeof m.seq === 'number') return m.seq;
  if (typeof m.afterSeq === 'number') return m.afterSeq + 0.5;
  return Number.MAX_SAFE_INTEGER;
}

// Settle every still-growing block in place (used on interrupt / barge-in /
// turn end). The content keeps its exact slot in the array — it never
// re-anchors to the bottom, and no snapshot-with-new-id dance is needed because
// the streaming message IS already the permanent message.
function freezeStreaming(messages: ChatMessage[]): ChatMessage[] {
  if (!messages.some(m => m.streaming)) return messages;
  return messages.map(m => (m.streaming ? { ...m, streaming: false } : m));
}

/** Stable empty list, so the thread highlight doesn't re-run on every render. */
const NO_REPLIES: readonly MessageReply[] = [];

export function ChatApp() {
  // Session state now lives in the store (sessionsSlice). The store setters
  // keep the exact `useState` signature, so the onSessionState reducer and
  // every lifecycle handler below are unchanged — they just write to the store.
  const sessions = useAppStore(s => s.sessions);
  const setSessions = useAppStore(s => s.setSessions);
  // Session lifecycle is per-session and persisted server-side (status:
  // 'open' | 'archived'). The set below is derived from the sessions list
  // so callers that need O(1) membership lookups keep working without us
  // tracking duplicate state.
  const archivedSessionIds = useMemo(
    () => new Set(sessions.filter(s => s.status === 'archived').map(s => s.id)),
    [sessions],
  );
  const archivedIdsRef = useRef(archivedSessionIds);
  useEffect(() => { archivedIdsRef.current = archivedSessionIds; }, [archivedSessionIds]);
  const activeId = useAppStore(s => s.activeId);
  const setActiveId = useAppStore(s => s.setActiveId);
  // Ctrl+Tab switcher — open flag + currently-highlighted index. `ids` is
  // the frozen, tab-bar-ordered list the switcher renders for the lifetime
  // of one open cycle (see `buildSwitcherIds`).
  const [switcher, setSwitcher] = useState<{ open: boolean; idx: number; ids: string[] }>({
    open: false, idx: 0, ids: [],
  });
  // Sidebar tab ordering, project groups, pinning and expansion now live in
  // the Zustand store (tabGroupsSlice). The store setters keep the exact
  // `useState` signature (value or `prev => next` updater), so every handler
  // and the persistPrefs calls below are unchanged.
  const tabOrder = useAppStore(s => s.tabOrder);
  const setTabOrder = useAppStore(s => s.setTabOrder);
  const tabGroups = useAppStore(s => s.tabGroups);
  const setTabGroups = useAppStore(s => s.setTabGroups);
  const tabGroupMap = useAppStore(s => s.tabGroupMap);
  const setTabGroupMap = useAppStore(s => s.setTabGroupMap);
  const pinnedSessionIds = useAppStore(s => s.pinnedSessionIds);
  const setPinnedSessionIds = useAppStore(s => s.setPinnedSessionIds);
  const expandedGroupIds = useAppStore(s => s.expandedGroupIds);
  const setExpandedGroupIds = useAppStore(s => s.setExpandedGroupIds);
  const setGroupOrder = useAppStore(s => s.setGroupOrder);
  /** Group focused in the sidebar. When set, the main pane renders the
   *  inline new-session composer (GroupComposer) instead of the active
   *  session's chat body. Cleared as soon as a session is selected. */
  const selectedGroupId = useAppStore(s => s.selectedGroupId);
  const setSelectedGroupId = useAppStore(s => s.setSelectedGroupId);
  /** User-defined projects (lib/project-scope), synced via preferences. */
  const [storedProjects, setStoredProjects] = useState<Record<string, StoredProject>>({});
  /** Inbox items this machine's bridge holds (Slack, PRs), kept live. */
  const [inboxItems, setInboxItems] = useState<InboxItem[]>([]);
  /** Slack connections on this machine's bridge: project id (or `default`,
   *  the one made before projects had their own) → status. */
  const [slackConnections, setSlackConnections] = useState<Record<string, SlackStatus>>({});
  const [slackManifest, setSlackManifest] = useState('');
  /** The selected project, for handlers declared before it's computed: a
   *  group created while a project is selected belongs to that project. */
  const scopedProjectIdRef = useRef<string | null>(null);
  // Active top-level view in the main pane. 'sessions-board' shows the board and
  // 'automations' the scheduler screen; selecting any session or group snaps it
  // back to 'sessions'.
  const [activeNavView, setActiveNavView] = useState<NavView>('sessions');
  // Server-persisted UI preferences now live in the Zustand store
  // (preferencesSlice). Read them here as fine-grained selectors so the rest
  // of ChatApp keeps referencing the same variable names; writes go through
  // the slice actions (setPreference / setSessionAccent / setGlobalEnvVars),
  // which update the store and persist to the server in one step.
  //   - autoGroupSessions: auto-place new sessions into a project group.
  //   - autoFocusBrowserOnAction: bring a browser preview to front before an
  //     action-style browser_* tool runs. Per-project override wins.
  //   - showTelegramSession: show the Telegram bot pseudo-tab.
  //   - interruptOnSend: sending mid-turn barges in vs. queues.
  //   - colorChatBySession / tintChatBackground: per-session accent tinting.
  //   - chatWidth: max width of the chat column (compact / standard / full).
  //   - sessionAccents: per-session accent overrides (sessionId → hex).
  //   - globalEnvVars: env layered onto every Bash tool call / user terminal.
  const theme = useAppStore(s => s.theme);
  const setTheme = useAppStore(s => s.setTheme);
  const autoGroupSessions = useAppStore(s => s.autoGroupSessions);
  const groupSessionsByWorktree = useAppStore(s => s.groupSessionsByWorktree);
  const autoFocusBrowserOnAction = useAppStore(s => s.autoFocusBrowserOnAction);
  const showTelegramSession = useAppStore(s => s.showTelegramSession);
  const interruptOnSend = useAppStore(s => s.interruptOnSend);
  const colorChatBySession = useAppStore(s => s.colorChatBySession);
  const tintChatBackground = useAppStore(s => s.tintChatBackground);
  const chatWidth = useAppStore(s => s.chatWidth);
  const setChatWidth = useAppStore(s => s.setChatWidth);
  const chatWidthClass = CHAT_WIDTH_CLASS[chatWidth];
  const sessionAccents = useAppStore(s => s.sessionAccents);
  const globalEnvVars = useAppStore(s => s.globalEnvVars);
  const setPreference = useAppStore(s => s.setPreference);
  const setSessionAccent = useAppStore(s => s.setSessionAccent);
  const setGlobalEnvVars = useAppStore(s => s.setGlobalEnvVars);
  const hydratePreferences = useAppStore(s => s.hydratePreferences);

  // Reflect the chosen appearance onto <html>: the `light`/`dark` class drives
  // the CSS-variable palette (styles/global.css) and HeroUI's theming, while
  // `color-scheme` keeps native form controls / scrollbars in step.
  useEffect(() => {
    const root = document.documentElement;
    const light = theme === 'light';
    root.classList.toggle('light', light);
    root.classList.toggle('dark', !light);
    root.style.colorScheme = light ? 'light' : 'dark';
  }, [theme]);

  // Preferences are loaded inside the client connection effect below (before WS connect)

  /** Close a terminal — close === kill. DELETEs the terminal resource; the
   *  dock drops the tab when the `terminal_removed` broadcast lands (which
   *  also prunes activeShell state via onTerminalRemoved). Shared by the
   *  context menu, the chip's × button, and the tab strip's × button. */
  const dismissShellPersistent = (procId: string, shellId: string) => {
    if (!activeId) return;
    try { void clientRef.current?.deleteTerminal(activeId, procId); } catch {}
    setMinimizedShells(prev => {
      if (!prev.has(shellId)) return prev;
      const n = new Set(prev); n.delete(shellId); return n;
    });
  };

  /** Optimistic sidebar rows for worktree sessions whose POST is in flight.
   *  Merged into the list handed to the TabBar and dropped in the
   *  creator's `finally` — a failed create leaves no ghost behind. */
  // Drafts saved in this browser come back with the page.
  const [pendingSessions, setPendingSessions] = useState<SessionInfo[]>(
    () => readStoredDrafts().map(d => ({ ...d.session, runtime_status: 'stopped' as const })),
  );
  const [pendingGroupMap, setPendingGroupMap] = useState<Record<string, string>>(
    () => Object.fromEntries(readStoredDrafts().filter(d => d.groupId).map(d => [d.session.id, d.groupId])),
  );
  /** Drafts opened from a project's "+": draft id → project id. Their folder
   *  picker lists that project's folders, and the group follows the folder. */
  const [draftProjectMap, setDraftProjectMap] = useState<Record<string, string>>(
    () => Object.fromEntries(readStoredDrafts().filter(d => d.projectId).map(d => [d.session.id, d.projectId!])),
  );
  /** Session ids that existed when the in-flight placeholders were added:
   *  anything newer in the same folder is the create still landing. */
  const knownBeforePendingRef = useRef<Set<string>>(new Set());
  /** Draft sessions (a group's "+") whose first message is creating the real
   *  session right now. Every other draft is UI only: nothing exists on any
   *  host until the user sends. */
  const [launchingDraftIds, setLaunchingDraftIds] = useState<Set<string>>(() => new Set());
  /** Status changes made here and not yet confirmed by the bridge. A session
   *  list broadcast before the PATCH lands (stopping the provider broadcasts
   *  one) still says `open`, which put a closed tab back for a beat and then
   *  closed it again. Lists are corrected until they agree or this expires. */
  const statusOverridesRef = useRef(new Map<string, { status: 'open' | 'archived'; until: number }>());

  /** Each remote's own tab groups, as it reported them over its direct
   *  connection. Kept apart from `tabGroups` (which is this machine's, and the
   *  only thing ever persisted) and folded in for rendering by
   *  `mergeRemoteGroups`. */
  const [remoteGroupPrefs, setRemoteGroupPrefs] = useState<Record<string, RemoteGroupPrefs>>({});
  // `/default <model>` picks, per host ('' = this machine) then per provider.
  // Each bridge applies its own to sessions that have no model of their own.
  const [defaultModelsByHost, setDefaultModelsByHost] = useState<Record<string, Record<string, string>>>({});
  /** Mode new sessions start in, per host ('' = this machine). */
  const [defaultPermissionModeByHost, setDefaultPermissionModeByHost] = useState<Record<string, string>>({});

  /** Configured remotes, straight from the client's `/remotes` load and its
   *  broadcasts. Feeds the composer's "where does this run" selector. */
  const [remotes, setRemotes] = useState<RemoteTarget[]>([]);

  const GROUP_COLORS = ['blue', 'green', 'amber', 'violet', 'red', 'pink'];
  let groupColorIdx = Object.keys(tabGroups).length;

  const handleCreateGroup = (tabIds: string[]) => {
    const groupId = crypto.randomUUID();
    // A group always belongs to a project — capture the cwd from the first
    // member tab. This becomes the default cwd for any "+ New session in
    // group" actions later. Falls back to the active session's cwd, then
    // root, if no member is found.
    const firstMember = sessions.find(s => tabIds.includes(s.id));
    const groupCwd = firstMember?.cwd || sessions.find(s => s.id === activeId)?.cwd || '/';
    const groupName = firstMember?.cwd
      ? (firstMember.cwd.split(/[\\/]/).filter(Boolean).pop() || `Group ${Object.keys(tabGroups).length + 1}`)
      : `Group ${Object.keys(tabGroups).length + 1}`;
    // A folder for this directory may already exist — "Create group" on a
    // second session in `~/jovaz` was minting a twin of the `jovaz` folder
    // rather than filing the tab in it. Joining also skips the naming below:
    // the existing folder keeps its name, colour and place in the tree.
    const existingId = groupIdForCwd(groupCwd, tabGroups);
    if (existingId) {
      const joinedMap = { ...tabGroupMap };
      for (const id of tabIds) joinedMap[id] = existingId;
      setTabGroupMap(joinedMap);
      setExpandedGroupIds(prev => {
        const next = new Set(prev);
        for (const id of ancestorChain(tabGroups, existingId)) next.add(id);
        return next;
      });
      persistPrefs({ tabGroupMap: joinedMap });
      return;
    }

    // A worktree belongs to its repo, so its group nests under the project's
    // instead of landing beside it as a sibling. Same shape the bridge gives
    // the branch subgroups it creates itself: a branch icon, and no colour so
    // the whole project reads as one family (`resolveGroupColor`). Without a
    // group for the repo there is nothing to nest under, and it stays where it
    // would have gone before.
    const repoRoot = repoRootOfWorktreeCwd(groupCwd);
    const parentId = repoRoot ? projectGroupIdForRepo(repoRoot, tabGroups) : null;
    const newGroups: Record<string, TabGroupInfo> = {
      ...tabGroups,
      [groupId]: parentId
        ? { id: groupId, name: groupName, cwd: groupCwd, parentId, icon: 'git-branch' }
        : {
            id: groupId, name: groupName, cwd: groupCwd, parentId: null,
            color: GROUP_COLORS[groupColorIdx++ % GROUP_COLORS.length]!,
          },
    };
    const newMap = { ...tabGroupMap };
    for (const id of tabIds) newMap[id] = groupId;
    setTabGroups(newGroups);
    setTabGroupMap(newMap);
    setExpandedGroupIds(prev => {
      const next = new Set(prev);
      next.add(groupId);
      // A subgroup inside a collapsed project would be created out of sight.
      if (parentId) next.add(parentId);
      return next;
    });
    persistPrefs({ tabGroups: newGroups, tabGroupMap: newMap });
  };

  /** Create a free-form group at the sidebar root: no folder of its own, so it
   *  can hold sessions from any project. `tabIds` (optional) are filed in it
   *  right away; `allowEmpty` keeps it alive while it has none. The name is
   *  kept unique among root groups because the server folds same-name
   *  siblings into one (`dedupeGroups`). */
  const handleCreateFreeGroup = (tabIds: string[] = []) => {
    const groupId = crypto.randomUUID();
    const taken = new Set(Object.values(tabGroups)
      .filter(g => !g.parentId)
      .map(g => g.name.trim().toLowerCase()));
    let n = 1;
    while (taken.has(`group ${n}`)) n++;
    const newGroups: Record<string, TabGroupInfo> = {
      ...tabGroups,
      [groupId]: {
        id: groupId,
        name: `Group ${n}`,
        parentId: null,
        allowEmpty: true,
        color: GROUP_COLORS[groupColorIdx++ % GROUP_COLORS.length]!,
        ...(scopedProjectIdRef.current ? { projectId: scopedProjectIdRef.current } : {}),
      },
    };
    const newMap = { ...tabGroupMap };
    for (const id of tabIds) if (!isPendingSessionId(id)) newMap[id] = groupId;
    setTabGroups(newGroups);
    setTabGroupMap(newMap);
    setExpandedGroupIds(prev => new Set([...prev, groupId]));
    persistPrefs({ tabGroups: newGroups, tabGroupMap: newMap });
  };

  /** "New" on a group: create the session on the spot so it shows up in the
   *  group straight away; while it has no messages it renders the centred
   *  new-session composer (EmptyComposerStage). A group with no folder, or one
   *  no host has, falls back to the GroupComposer, which lets the user pick. */
  const creatingInGroupRef = useRef(false);
  /** First host in `candidates` (null = this machine) where `dir` exists, or
   *  undefined if none has it. An unreachable host counts as not having it.
   *  Hosts are asked in parallel; the order only breaks ties. */
  const hostWithFolder = async (dir: string, candidates: (string | null)[]): Promise<string | null | undefined> => {
    const c = clientRef.current;
    if (!c) return undefined;
    const target = dir.replace(/[\\/]+$/, '');
    const hosts = [...new Set(candidates)];
    const found = await Promise.all(hosts.map(host => c.listDirs(target, host)
      .then(dirs => dirs.some(d => d.replace(/[\\/]+$/, '') === target))
      .catch(() => false)));
    const i = found.indexOf(true);
    return i === -1 ? undefined : hosts[i];
  };
  const handleNewSessionInGroup = async (groupId: string) => {
    const group = sidebarGroups[groupId];
    if (!group) return;
    hideStandaloneEditor();
    setActiveNavView('sessions');
    setExpandedGroupIds(prev => new Set([...prev, groupId]));
    // The folder is optional. Without one (a group that mixes repos), or with
    // one no host has, the composer asks for a folder instead of guessing.
    const cwd = group.cwd || '';
    const showComposer = () => { setSelectedGroupId(groupId); setActiveId(null); };
    if (!cwd || !clientRef.current) { showComposer(); return; }
    // One blank draft per group is enough: "+" again goes back to it.
    const blank = pendingSessions.find(p => isDraftSessionId(p.id) && pendingGroupMap[p.id] === groupId
      && !launchingDraftIds.has(p.id) && !sessionStates[p.id]?.input.trim());
    if (blank) { setSelectedGroupId(null); setActiveId(blank.id); return; }
    if (creatingInGroupRef.current) return;
    creatingInGroupRef.current = true;
    // A draft row in the group on this frame. It lives only in this window:
    // the session is created, on the draft's host, when the first message is
    // sent — until then the user can still change host and provider.
    const initialHost = groupRemoteInfo[groupId]?.remoteId ?? null;
    const draft = openDraft(cwd, initialHost, groupId);
    try {
      // The folder decides the default host: a local group can hold a folder
      // that only exists on a remote (vtb lives on ryzen9). Prefer the group's
      // own host, then hosts its sessions in that folder run on, then the rest.
      const members = sessions.filter(s => sidebarGroupMap[s.id] === groupId && s.cwd === cwd);
      const remoteId = await hostWithFolder(cwd, [
        initialHost,
        ...members.map(s => s.remoteId ?? null),
        null,
        ...remotes.map(r => r.id),
      ]);
      if (remoteId === undefined) {
        dropDraft(draft.id);
        showComposer();
        return;
      }
      if (remoteId !== initialHost) {
        patchDraft(draft.id, { remoteId, permission_mode: defaultPermissionModeByHost[remoteId || ''] ?? 'default' });
      }
    } finally {
      creatingInGroupRef.current = false;
    }
  };

  /** Add a draft row (in `groupId`, if any) and focus it. */
  const openDraft = (cwd: string, host: string | null, groupId: string | null, projectId?: string): SessionInfo => {
    const stored = localStorage.getItem('claude-ui-last-provider');
    const provider = stored === 'codex' || (stored === 'opencode' && opencodeInfo?.available) ? stored : 'claude';
    // The final name, picked here so the row never changes name: the bridge
    // would call it `Session <count + 1>`, which only it can count.
    const nextNumber = 1 + Math.max(0, ...[...sessions, ...pendingSessions].map(s => Number(/^Session (\d+)$/.exec(s.name)?.[1] ?? 0)));
    const draft: SessionInfo = {
      ...makePlaceholderSession(cwd, host, `Session ${nextNumber}`, provider),
      id: `${DRAFT_SESSION_PREFIX}${crypto.randomUUID()}`,
      runtime_status: 'stopped',
      permission_mode: defaultPermissionModeByHost[host || ''] ?? 'default',
    };
    setPendingSessions(prev => [...prev, draft]);
    if (groupId) setPendingGroupMap(prev => ({ ...prev, [draft.id]: groupId }));
    if (projectId) setDraftProjectMap(prev => ({ ...prev, [draft.id]: projectId }));
    // Focus it now: the empty-session stage renders from local state alone.
    setSessionStates(prev => ({ ...prev, [draft.id]: emptyLocalState() }));
    setSelectedGroupId(null);
    setActiveId(draft.id);
    return draft;
  };

  /** A project's folders this window can reach: here, or on a known remote. */
  const reachableProjectFolders = (projectId: string): ProjectFolder[] =>
    (projectDefs[projectId]?.folders ?? []).filter(f => f.remoteId === null || remotes.some(r => r.id === f.remoteId));
  const projectFolderKey = (f: ProjectFolder) => `${f.remoteId ?? ''}|${f.path}`;
  /** The group a session in `path` files into: the folder's own root group,
   *  else any group on that exact folder. None leaves it ungrouped. */
  const groupForFolder = (path: string) =>
    projectGroupIdForRepo(path, sidebarGroups) ?? groupIdForCwd(path, sidebarGroups);

  /** "+" on a project: a draft in the folder the project was last used in.
   *  Its headline picks among the project's folders; each carries its host. */
  const handleNewSessionInProject = (projectId: string) => {
    const project = projectDefs[projectId];
    if (!project) return;
    const folders = reachableProjectFolders(projectId);
    // Nothing to pick from: the project's settings are where folders are added.
    if (!folders.length) { setProjectDialog(projectId); return; }
    hideStandaloneEditor();
    setActiveNavView('sessions');
    const blank = pendingSessions.find(p => isDraftSessionId(p.id) && draftProjectMap[p.id] === projectId
      && !launchingDraftIds.has(p.id) && !sessionStates[p.id]?.input.trim());
    if (blank) { setSelectedGroupId(null); setActiveId(blank.id); return; }
    const recent = [...sessions]
      .filter(s => s.status === 'open' && sessionInProject(s, project))
      .sort((a, b) => b.updated_at - a.updated_at)[0];
    const folder = (recent && folders.find(f => sessionInProject(recent, { ...project, folders: [f] }))) || folders[0]!;
    const groupId = groupForFolder(folder.path);
    if (groupId) setExpandedGroupIds(prev => new Set([...prev, groupId]));
    openDraft(folder.path, folder.remoteId, groupId, projectId);
  };

  /** Move a project draft to another of its project's folders (and host). */
  const changeDraftFolder = (id: string, key: string) => {
    const projectId = draftProjectMap[id];
    const folder = projectId ? reachableProjectFolders(projectId).find(f => projectFolderKey(f) === key) : undefined;
    if (folder) moveDraftToFolder(id, folder);
  };
  const moveDraftToFolder = (id: string, folder: ProjectFolder) => {
    const draft = pendingSessions.find(s => s.id === id);
    if (!draft) return;
    // Each host has its own default mode; an untouched draft follows it.
    const followsDefault = (draft.permission_mode || 'default') === (defaultPermissionModeByHost[draft.remoteId || ''] ?? 'default');
    patchDraft(id, {
      cwd: folder.path,
      remoteId: folder.remoteId,
      ...(followsDefault ? { permission_mode: defaultPermissionModeByHost[folder.remoteId || ''] ?? 'default' } : {}),
    });
    const groupId = groupForFolder(folder.path);
    setPendingGroupMap(prev => {
      const next = { ...prev };
      if (groupId) next[id] = groupId; else delete next[id];
      return next;
    });
    if (groupId) setExpandedGroupIds(prev => new Set([...prev, groupId]));
    setSwitchHostError(null);
  };

  /** Draft whose "Add folder to the project…" modal is open. */
  const [addFolderDraftId, setAddFolderDraftId] = useState<string | null>(null);
  /** Save `folder` into the draft's project, then point the draft at it. */
  const addFolderToDraftProject = (draftId: string, folder: ProjectFolder) => {
    const projectId = draftProjectMap[draftId];
    const prev = projectId ? storedProjects[projectId] : undefined;
    const project = projectId ? projectDefs[projectId] : undefined;
    if (!prev || !project) return;
    writeStoredProjects({
      ...storedProjects,
      [projectId!]: { ...prev, folders: toStoredFolders([...project.folders, folder]), updatedAt: Date.now() },
    });
    moveDraftToFolder(draftId, folder);
  };

  const patchDraft = (id: string, patch: Partial<SessionInfo>) => {
    setPendingSessions(prev => prev.map(s => (s.id === id ? { ...s, ...patch } : s)));
  };

  /** Forget a draft. Nothing exists on any host, so this is all of it. */
  const dropDraft = (id: string) => {
    setPendingSessions(prev => prev.filter(s => s.id !== id));
    setPendingGroupMap(prev => { const next = { ...prev }; delete next[id]; return next; });
    setDraftProjectMap(prev => { if (!(id in prev)) return prev; const next = { ...prev }; delete next[id]; return next; });
    setSessionStates(prev => { const next = { ...prev }; delete next[id]; return next; });
    setLaunchingDraftIds(prev => { if (!prev.has(id)) return prev; const next = new Set(prev); next.delete(id); return next; });
    setActiveId(prev => (prev === id ? null : prev));
  };

  /** First message of a draft: create the session where the draft points
   *  (host, provider, model, mode, effort) and send it there. */
  const launchDraft = async (id: string, text: string, images?: { media_type: string; data: string }[]) => {
    const draft = pendingSessions.find(s => s.id === id);
    const groupId = pendingGroupMap[id] ?? null;
    if (!draft || (!groupId && !draftProjectMap[id]) || launchingDraftIds.has(id)) return;
    const saved = getState(id);
    setLaunchingDraftIds(prev => new Set(prev).add(id));
    patchDraft(id, { runtime_status: 'starting' });
    knownBeforePendingRef.current = new Set(sessions.map(s => s.id));
    // Shown at once, like any send: the message lands in the thread and the
    // turn reads "Working" while the host creates the session. Both carry over
    // to the real session when it arrives.
    const userMsgId = crypto.randomUUID();
    updateLocalState(id, s => ({
      ...s,
      input: '', pastedImages: [], attachedFiles: [],
      messages: [...s.messages, {
        id: userMsgId, role: 'user', content: text, timestamp: Date.now(),
        images: images?.map(img => ({ media_type: img.media_type, data: img.data })),
      }],
      isStreaming: true,
      wasInterrupted: false,
      partialText: '',
      partialThinking: '',
    }));
    try {
      await handleSpawnInGroup(
        groupId, draft.cwd, draft.provider || 'claude', text, draft.model || undefined,
        draft.permission_mode || 'default', undefined, draft.remoteId ?? null, images,
        draft.effort || undefined, draft.name, id,
      );
      dropDraft(id);
    } catch (err) {
      // Nothing was created: give the message back so it can be sent again.
      setLaunchingDraftIds(prev => { const next = new Set(prev); next.delete(id); return next; });
      patchDraft(id, { runtime_status: 'stopped' });
      updateLocalState(id, s => ({
        ...s,
        input: saved.input,
        pastedImages: saved.pastedImages,
        attachedFiles: saved.attachedFiles,
        isStreaming: false,
        messages: [...s.messages.filter(m => m.id !== userMsgId), {
          id: crypto.randomUUID(), role: 'system', timestamp: Date.now(), afterSeq: lastSeq(s.messages),
          content: `Could not create the session: ${err instanceof Error ? err.message : String(err)}`,
        }],
      }));
    }
  };

  /** Merge `patch` into a local group. Undefined / empty values delete the
   *  key, so absence means "inherit" (or, for `cwd`, "no folder"). */
  const handlePatchGroup = (groupId: string, patch: Partial<TabGroupInfo>) => {
    const current = tabGroups[groupId];
    if (!current) return;
    const next: TabGroupInfo = { ...current, ...patch };
    for (const k of Object.keys(patch) as (keyof TabGroupInfo)[]) {
      if (patch[k] === undefined || patch[k] === '') delete (next as unknown as Record<string, unknown>)[k as string];
    }
    const newGroups = { ...tabGroups, [groupId]: next };
    setTabGroups(newGroups);
    persistPrefs({ tabGroups: newGroups });
  };
  /** Group whose folder dialog is open. */
  const [groupFolderEdit, setGroupFolderEdit] = useState<string | null>(null);

  /** Create an empty subgroup under `parentId`. Nesting is unbounded; the group
   *  carries no colour of its own so it inherits the parent's, and `allowEmpty`
   *  keeps the orphan-pruning pass from deleting it before anything is dragged
   *  in. */
  const handleCreateSubgroup = (parentId: string) => {
    const parent = tabGroups[parentId];
    if (!parent) return;
    const groupId = crypto.randomUUID();
    const siblings = Object.values(tabGroups).filter(g => (g.parentId ?? null) === parentId).length;
    const newGroups: Record<string, TabGroupInfo> = {
      ...tabGroups,
      [groupId]: {
        id: groupId,
        name: `Subgroup ${siblings + 1}`,
        cwd: parent.cwd,
        parentId,
        allowEmpty: true,
        ...(scopedProjectIdRef.current ? { projectId: scopedProjectIdRef.current } : {}),
      },
    };
    setTabGroups(newGroups);
    setExpandedGroupIds(prev => {
      const next = new Set(prev);
      next.add(parentId);
      next.add(groupId);
      return next;
    });
    persistPrefs({ tabGroups: newGroups });
  };

  /** Re-parent a group. `null` returns it to the sidebar root. Rejects a move
   *  into the group's own subtree, which would detach that whole branch from
   *  the tree. */
  const handleMoveGroup = (groupId: string, newParentId: string | null) => {
    const group = tabGroups[groupId];
    if (!group) return;
    if (newParentId) {
      if (!tabGroups[newParentId]) return;
      if (isAncestorOf(tabGroups, groupId, newParentId)) return;
    }
    if ((group.parentId ?? null) === newParentId) return;
    const newGroups: Record<string, TabGroupInfo> = {
      ...tabGroups,
      [groupId]: { ...group, parentId: newParentId },
    };
    setTabGroups(newGroups);
    if (newParentId) {
      setExpandedGroupIds(prev => {
        if (prev.has(newParentId)) return prev;
        const next = new Set(prev);
        next.add(newParentId);
        return next;
      });
    }
    persistPrefs({ tabGroups: newGroups });
  };

  /** Put `sessionIds` in a new group nested under `parentKey` (the sidebar's
   *  id — local, remote-only, or null for the root). A remote-only parent's
   *  tree belongs to that bridge, so the group is written there; a local
   *  group can't hang off a remote id, which is what stranded these at the
   *  top of the sidebar. Resolves to the new group's sidebar id. */
  const createNestedGroup = async (sessionIds: string[], parentKey: string | null, cwd: string): Promise<string | null> => {
    const id = crypto.randomUUID();
    const name = cwd.split(/[\\/]/).filter(Boolean).pop() || cwd;
    const branchIcon = WORKTREE_CWD_LOOSE_RE.test(cwd) ? { icon: 'git-branch' } : {};
    const remoteId = parentKey ? remoteOfGroupKey(parentKey) : null;
    if (remoteId) {
      const c = clientRef.current;
      const prefs = remoteGroupPrefs[remoteId];
      const parentId = groupIdOfRemoteKey(parentKey!);
      if (!c || !prefs || !parentId) return null;
      const groups = { ...prefs.tabGroups, [id]: { id, name, cwd, parentId, ...branchIcon } };
      const map = { ...prefs.tabGroupMap };
      for (const sid of sessionIds) map[sid] = id;
      setRemoteGroupPrefs(prev => ({ ...prev, [remoteId]: { tabGroups: groups, tabGroupMap: map } }));
      try {
        await c.updateRemotePreferences(remoteId, { tabGroups: groups, tabGroupMap: map });
      } catch (err) {
        console.error('[ChatApp] Failed to create remote group:', err);
        setRemoteGroupPrefs(prev => ({ ...prev, [remoteId]: prefs }));
        return null;
      }
      return remoteGroupKey(remoteId, id);
    }
    const group: TabGroupInfo = parentKey
      ? { id, name, cwd, parentId: parentKey, ...branchIcon }
      : { id, name, cwd, parentId: null, color: GROUP_COLORS[groupColorIdx++ % GROUP_COLORS.length]!, ...branchIcon };
    const newGroups = { ...tabGroups, [id]: group };
    const newMap = { ...tabGroupMap };
    for (const sid of sessionIds) newMap[sid] = id;
    setTabGroups(newGroups);
    setTabGroupMap(newMap);
    persistPrefs({ tabGroups: newGroups, tabGroupMap: newMap });
    return id;
  };

  /** Start a fresh session in the same folder (repo or worktree), on the same
   *  host and with the same provider/model as `sourceId`.
   *  - `sibling`: filed beside the source — its group, or loose if it has none.
   *  - `pair`: the two share a new group nested in the source's group; when
   *    that group already is this folder's, the new one just joins it.
   *  The bridge is told to skip its automatic grouping either way, so it can't
   *  file the new session somewhere else. */
  const handleNewSessionFromSession = async (sourceId: string, mode: 'sibling' | 'pair') => {
    const c = clientRef.current;
    const source = sessions.find(s => s.id === sourceId);
    if (!c || !source?.cwd) return;
    const remoteId = source.remoteId ?? null;
    const current = sidebarGroupMap[sourceId] ?? null;
    const joinCurrent = mode === 'sibling'
      || (!!current && sidebarGroups[current]?.cwd === source.cwd);
    const groupId = joinCurrent ? current : null;
    // A remote-only folder is recorded by its own bridge under its own id; a
    // local folder is recorded by the local bridge, or by us for a remote tab.
    const remoteGroup = groupId && isRemoteGroupKey(groupId);
    const bridgeGroupId = !groupId ? undefined
      : remoteGroup ? (remoteOfGroupKey(groupId) === remoteId ? groupIdOfRemoteKey(groupId) ?? undefined : undefined)
      : remoteId ? undefined : groupId;
    try {
      const session = await c.createSession(source.cwd, {
        provider: source.provider, model: source.model, effort: source.effort,
        remoteId, groupId: bridgeGroupId, ungrouped: !bridgeGroupId,
      });
      let expand: string | null = groupId;
      if (groupId) {
        if (remoteId && !remoteGroup) {
          const newMap = { ...tabGroupMap, [session.id]: groupId };
          setTabGroupMap(newMap);
          persistPrefs({ tabGroupMap: newMap });
        } else if (!remoteGroup) {
          setTabGroupMap(prev => ({ ...prev, [session.id]: groupId }));
        }
      } else if (mode === 'pair') {
        expand = await createNestedGroup([sourceId, session.id], current, source.cwd);
      }
      if (expand) {
        // The new group isn't in `sidebarGroups` yet; its ancestors are the source's.
        const open = [expand, ...ancestorChain(sidebarGroups, current)];
        setExpandedGroupIds(prev => new Set([...prev, ...open]));
      }
      c.subscribe(session.id);
      subscribedRef.current.add(session.id);
      setSelectedGroupId(null);
      setActiveNavView('sessions');
      setActiveId(session.id);
    } catch (err) {
      console.error('[ChatApp] Failed to start a session next to another:', err);
    }
  };

  /** "Create session" on the agent's new-session card: a sibling of
   *  `sourceId` (same host, provider and model, filed beside it), named and
   *  seeded with the agent's brief, which is sent as its first message.
   *  Throws so the card can show the failure. */
  const handleSuggestedSession = async (sourceId: string, suggestion: NewSessionSuggestion) => {
    const c = clientRef.current;
    const source = sessions.find(s => s.id === sourceId);
    if (!c || !source) throw new Error('Not connected. Please retry.');
    const cwd = suggestion.cwd || source.cwd;
    if (!cwd) throw new Error('This session has no folder to open the new one in.');
    const remoteId = source.remoteId ?? null;
    const groupId = sidebarGroupMap[sourceId] ?? null;
    const remoteGroup = groupId && isRemoteGroupKey(groupId);
    const bridgeGroupId = !groupId ? undefined
      : remoteGroup ? (remoteOfGroupKey(groupId) === remoteId ? groupIdOfRemoteKey(groupId) ?? undefined : undefined)
      : remoteId ? undefined : groupId;
    const session = await c.createSession(cwd, {
      name: suggestion.title,
      provider: source.provider, model: source.model, effort: source.effort,
      permissionMode: source.permission_mode,
      remoteId, groupId: bridgeGroupId, ungrouped: !groupId,
    });
    if (groupId && remoteId && !remoteGroup) {
      const newMap = { ...tabGroupMap, [session.id]: groupId };
      setTabGroupMap(newMap);
      persistPrefs({ tabGroupMap: newMap });
    } else if (groupId && !remoteGroup) {
      setTabGroupMap(prev => ({ ...prev, [session.id]: groupId }));
    }
    if (groupId) setExpandedGroupIds(prev => new Set([...prev, groupId, ...ancestorChain(sidebarGroups, groupId)]));
    c.subscribe(session.id);
    subscribedRef.current.add(session.id);
    setSelectedGroupId(null);
    setActiveNavView('sessions');
    setActiveId(session.id);
    c.sendMessage(session.id, seededPrompt(suggestion, { id: source.id, name: source.name }));
  };

  /** Branch a session: the bridge copies its transcript and forks the
   *  provider conversation on the first message, so both continue apart. */
  const handleBranchSession = async (sourceId: string) => {
    const c = clientRef.current;
    const source = sessions.find(s => s.id === sourceId);
    if (!c || !source) return;
    try {
      const session = await c.branchSession(sourceId);
      // The bridge files the branch beside a source in one of its own groups;
      // a remote tab in a local group is ours to file.
      const groupId = sidebarGroupMap[sourceId] ?? null;
      if (groupId && source.remoteId && !isRemoteGroupKey(groupId)) {
        const newMap = { ...tabGroupMap, [session.id]: groupId };
        setTabGroupMap(newMap);
        persistPrefs({ tabGroupMap: newMap });
      }
      c.subscribe(session.id);
      subscribedRef.current.add(session.id);
      setSelectedGroupId(null);
      setActiveNavView('sessions');
      setActiveId(session.id);
    } catch (err) {
      console.error('[ChatApp] Failed to branch session:', err);
    }
  };

  /** Spawn a session from the inline GroupComposer. The composer supplies
   *  the final cwd (which may be a freshly-created worktree path), the
   *  provider, and an optional first prompt to send right after the
   *  session boots. Handles group binding and
   *  legacy cwd backfill, plus a primer message. */
  const handleSpawnInGroup = async (
    /** null: no group (a project's folder no group holds). */
    groupId: string | null,
    cwd: string,
    provider: string,
    prompt: string,
    model?: string,
    permissionMode?: string,
    worktreeOrigin?: string,
    remoteId?: string | null,
    images?: { media_type: string; data: string }[],
    effort?: string,
    name?: string,
    /** Optimistic row this create replaces: focus moves from it to the real
     *  session (only if it still has focus), carrying over any draft. */
    placeholderId?: string,
  ) => {
    const c = clientRef.current;
    if (!c) throw new Error('Not connected. Please retry.');
    // Merged view: the composer also opens on folders that live on a remote.
    const group = groupId ? sidebarGroups[groupId] : undefined;
    if ((groupId && !group) || !cwd) throw new Error('Choose a project folder.');
    // A folder owned by a remote records its own membership; we neither write
    // nor persist a mapping into it.
    const ownedHere = !!groupId && !isRemoteGroupKey(groupId);
    try {
      // Local: the bridge owns the mapping write. Remote: it never reaches our
      // preferences, so the client persists it below.
      const session = await c.createSession(cwd, {
        name, provider, model, permissionMode, effort, groupCwd: worktreeOrigin,
        // Nothing to send yet: the provider spawns with the first message.
        deferStart: !prompt && !images?.length,
        groupId: remoteId || !ownedHere ? undefined : groupId!,
        remoteId: remoteId ?? (groupId ? remoteOfGroupKey(groupId) : null),
      });
      const newMap = ownedHere ? { ...tabGroupMap, [session.id]: groupId! } : tabGroupMap;
      if (ownedHere) setTabGroupMap(newMap);
      let nextGroups = tabGroups;
      if (ownedHere && group && !group.cwd) {
        // Prefer the parent repo over the worktree path so future opens
        // resolve to the main repo, matching handleWorktreeCreatedForGroup.
        nextGroups = { ...tabGroups, [groupId!]: { ...group, cwd: worktreeOrigin || cwd } };
        setTabGroups(nextGroups);
      }
      if (groupId) setExpandedGroupIds(prev => { const next = new Set(prev); next.add(groupId); return next; });
      c.subscribe(session.id);
      subscribedRef.current.add(session.id);
      if (placeholderId) {
        // Read the draft from the latest state: it was typed after this
        // closure was created.
        // Seed its local state from the placeholder's, so the empty-session
        // stage stays up through the swap instead of waiting a frame for
        // `session_state` (a new session has no history to wait for).
        setSessionStates(prev => {
          const from = prev[placeholderId];
          const draft = from?.input ?? '';
          if (draft) clientRef.current?.updateUIState(session.id, { input: draft });
          const base = prev[session.id] || emptyLocalState();
          // A draft's first message is already on screen with its "Working":
          // the real session picks them up instead of starting blank.
          const sent = prompt || images?.length
            ? { messages: from?.messages ?? base.messages, isStreaming: true }
            : {};
          return { ...prev, [session.id]: { ...base, ...(draft ? { input: draft } : {}), ...sent } };
        });
        setActiveId(prev => (prev === placeholderId ? session.id : prev));
      } else {
        setSelectedGroupId(null);
        setActiveId(session.id);
      }
      persistPrefs({
        ...(remoteId && ownedHere ? { tabGroupMap: newMap } : {}),
        ...(!ownedHere || group?.cwd ? {} : { tabGroups: nextGroups }),
      });
      if (prompt || images?.length) c.sendMessage(session.id, prompt || ' ', images);
    } catch (err) {
      console.error('[ChatApp] Failed to spawn session in group:', err);
      throw err;
    }
  };

  /** Spawn a session from the home GroupComposer (no group binding). The
   *  composer supplies the final cwd, provider, and an optional first prompt
   *  to send right after the session boots. Mirrors handleSpawnInGroup but
   *  skips the group wiring. */
  const handleSpawnHome = async (
    cwd: string,
    provider: string,
    prompt: string,
    model?: string,
    permissionMode?: string,
    worktreeOrigin?: string,
    remoteId?: string | null,
    images?: { media_type: string; data: string }[],
    effort?: string,
  ) => {
    const c = clientRef.current;
    if (!c || !cwd) throw new Error('Choose a folder and connect before creating a session.');
    try {
      // When the cwd is a worktree, autogroup under the parent repo's folder
      // name instead of the worktree branch. Server-side autogroup honors
      // the user's autoGroupSessions preference — if it's off, the session
      // still lands as an ungrouped tab.
      //
      // `remoteId` is the composer's host selector. Dropping it — as this did
      // — booted the session on this machine in a cwd that only exists on the
      // remote; autogrouping then happens on whichever bridge creates it.
      const session = await c.createSession(cwd, {
        provider, model, permissionMode, effort, groupCwd: worktreeOrigin, remoteId,
      });
      c.subscribe(session.id);
      subscribedRef.current.add(session.id);
      setActiveId(session.id);
      if (prompt || images?.length) c.sendMessage(session.id, prompt || ' ', images);
      return session.id;
    } catch (err) {
      console.error('[ChatApp] Failed to spawn session from home:', err);
      throw err;
    }
  };

  /** Direct chats still waiting for the agent's route, by session id. Held in
   *  memory only: after a reload the chat simply stays where it is. */
  const directChatsRef = useRef(new Map<string, DirectContext>());
  /** Replies whose route was already acted on (or attempted) — once each. */
  const routedRepliesRef = useRef(new Set<string>());

  /** The unpinned composer's send: open a disposable session that decides
   *  where the request belongs (see lib/direct-chat). */
  const handleDirectChat = async (
    prompt: string,
    provider: string,
    host: string | null,
    model?: string,
    permissionMode?: string,
    images?: { media_type: string; data: string }[],
    effort?: string,
  ) => {
    const c = clientRef.current;
    if (!c) throw new Error('Not connected yet.');
    const hereId = host ?? '';
    // Shown at once, like a draft's first send: a row with the message and a
    // "Working" turn, while hosts are read and the session is created. The
    // real session takes both over when it lands.
    // A draft id that is already launching: it renders exactly like a draft's
    // first send, and neither "leave" nor localStorage touch it.
    const placeholder: SessionInfo = {
      ...makePlaceholderSession('', hereId || null, DIRECT_SESSION_NAME, provider),
      id: `${DRAFT_SESSION_PREFIX}direct:${crypto.randomUUID()}`,
      disposable_ttl_ms: DIRECT_TTL_MS,
    };
    setDirectRetry(null);
    setLaunchingDraftIds(prev => new Set(prev).add(placeholder.id));
    setPendingSessions(prev => [...prev, placeholder]);
    setSessionStates(prev => ({
      ...prev,
      [placeholder.id]: {
        ...emptyLocalState(),
        messages: [{
          id: crypto.randomUUID(), role: 'user', content: prompt, timestamp: Date.now(),
          images: images?.map(img => ({ media_type: img.media_type, data: img.data })),
        }],
        isStreaming: true,
      },
    }));
    setSelectedGroupId(null);
    setActiveId(placeholder.id);
    try {
      await startDirectChat(placeholder.id, prompt, provider, hereId, model, permissionMode, images, effort);
      dropDraft(placeholder.id);
    } catch (err) {
      // Nothing was created: back to the composer with the message in it.
      dropDraft(placeholder.id);
      setDirectRetry({ prompt, error: err instanceof Error ? err.message : String(err) });
    }
  };

  /** The unpinned composer's text and error after a failed direct send. */
  const [directRetry, setDirectRetry] = useState<{ prompt: string; error: string } | null>(null);

  const startDirectChat = async (
    placeholderId: string,
    prompt: string,
    provider: string,
    hereId: string,
    model?: string,
    permissionMode?: string,
    images?: { media_type: string; data: string }[],
    effort?: string,
  ) => {
    const c = clientRef.current;
    if (!c) throw new Error('Not connected yet.');
    const withTimeout = <T,>(p: Promise<T>, ms: number, fallback: T) =>
      Promise.race([p.catch(() => fallback), new Promise<T>(r => setTimeout(() => r(fallback), ms))]);
    const hostRows = [{ id: '', name: 'Local' }, ...remotes.map(r => ({ id: r.id, name: r.name || r.id }))];
    const hosts = (await Promise.all(hostRows.map(async h => ({
      ...h, home: await withTimeout(c.getUserHome(h.id || null), 4000, ''),
    })))).filter(h => h.home);
    const reachable = new Set(hosts.map(h => h.id));
    const known = sessions.filter(s => reachable.has(hostIdOf(s)) && !isPendingSessionId(s.id));
    const candidates = rankSessions(known, prompt).slice(0, 24);
    const excerpts: DirectContext['excerpts'] = [];
    // Four reads at a time, so a big inventory doesn't flood the bridges.
    for (let i = 0; i < candidates.length; i += 4) {
      excerpts.push(...await Promise.all(candidates.slice(i, i + 4).map(async s => {
        const page = await withTimeout(
          c.hostFetch(s.remoteId ?? null, `/sessions/${s.id}/messages?before_seq=${Number.MAX_SAFE_INTEGER}&limit=6`)
            .then(r => (r.ok ? r.json() as Promise<{ messages: ChatMessage[] }> : null)),
          4000, null,
        );
        return { key: s.id, messages: page ? excerptOf(page.messages) : [] };
      })));
    }
    const context: DirectContext = { sessions: known.filter(s => !s.disposable_ttl_ms), hosts, excerpts };
    const here = hosts.find(h => h.id === hereId);
    if (!here) throw new Error(hereId ? 'That host is not responding.' : "Could not read this machine's home folder.");
    const session = await c.createSession(here.home, {
      name: DIRECT_SESSION_NAME, provider, model, permissionMode, effort,
      remoteId: hereId || null, disposableTtlMs: DIRECT_TTL_MS,
    });
    directChatsRef.current.set(session.id, context);
    c.subscribe(session.id);
    subscribedRef.current.add(session.id);
    // The message and its "Working" are already on screen: the real session
    // starts from them instead of blank.
    setSessionStates(prev => {
      const from = prev[placeholderId];
      const base = prev[session.id] || emptyLocalState();
      return { ...prev, [session.id]: { ...base, messages: from?.messages ?? base.messages, isStreaming: true } };
    });
    setActiveId(prev => (prev === placeholderId ? session.id : prev));
    c.sendMessage(session.id, directPrompt(prompt, context, hereId), images);
  };

  /** Carry out the agent's route. The direct chat is deleted once its request
   *  has landed elsewhere — everything it held travels with the handoff. */
  const deliverDirectRoute = async (tempId: string, rec: DirectRecommendation, messages: ChatMessage[]) => {
    const c = clientRef.current;
    const temp = sessions.find(s => s.id === tempId);
    if (!c || !temp) return;
    if (rec.kind === 'here') {
      await c.keepSession(tempId);
      await c.renameSession(tempId, rec.title);
      directChatsRef.current.delete(tempId);
      return;
    }
    const handoff = directHandoff(messages);
    let targetId: string;
    if (rec.kind === 'continue') {
      targetId = rec.session.id;
      if (rec.session.status === 'archived') await c.unarchiveSession(targetId);
    } else {
      const created = await c.createSession(rec.cwd, {
        name: rec.title, provider: temp.provider, remoteId: rec.hostId || null,
      });
      targetId = created.id;
    }
    directChatsRef.current.delete(tempId);
    c.subscribe(targetId);
    subscribedRef.current.add(targetId);
    setActiveId(targetId);
    c.sendMessage(targetId, handoff.text || ' ', handoff.images.length ? handoff.images : undefined);
    c.deleteSession(tempId).catch(() => {});
  };

  // Act on a direct chat's route as soon as the agent's turn ends.
  useEffect(() => {
    for (const [tempId, context] of directChatsRef.current) {
      const state = sessionStates[tempId];
      if (!state || state.isStreaming) continue;
      const last = [...state.messages].reverse().find(m => m.role === 'assistant' && !m.toolName && !m.isToolResult && !m.isThinking);
      if (!last || routedRepliesRef.current.has(last.id)) continue;
      const rec = parseDirectRecommendation(last.content || '', context);
      if (!rec) continue;
      routedRepliesRef.current.add(last.id);
      deliverDirectRoute(tempId, rec, state.messages).catch(err => {
        console.error('[ChatApp] Direct chat route failed:', err);
      });
    }
  });

  const handleGroupTabs = (tabIdA: string, tabIdB: string) => {
    handleCreateGroup([tabIdA, tabIdB]);
  };

  const handleAddToGroup = (tabId: string, groupId: string) => {
    if (isPendingSessionId(tabId)) return;
    // A folder that only exists on a remote is owned there. We have no way to
    // write into that machine's preferences, so the drop would survive until
    // the next reload and then snap back — refuse it instead.
    if (isRemoteGroupKey(groupId)) return;
    const newMap = { ...tabGroupMap, [tabId]: groupId };
    setTabGroupMap(newMap);
    setExpandedGroupIds(prev => {
      const next = new Set(prev);
      next.add(groupId);
      return next;
    });
    persistPrefs({ tabGroupMap: newMap });
  };

  const handleUngroupTab = (tabId: string) => {
    const newMap = { ...tabGroupMap };
    const groupId = newMap[tabId];
    delete newMap[tabId];
    // Drop the group when that emptied it — unless it still holds subgroups or
    // was created as a deliberately empty folder.
    const newGroups = { ...tabGroups };
    const stillHasChildren = !!groupId && Object.values(tabGroups).some(g => (g.parentId ?? null) === groupId);
    if (groupId && !Object.values(newMap).includes(groupId) && !stillHasChildren && !tabGroups[groupId]?.allowEmpty) {
      delete newGroups[groupId];
      setExpandedGroupIds(prev => {
        if (!prev.has(groupId)) return prev;
        const next = new Set(prev); next.delete(groupId); return next;
      });
    }
    setTabGroupMap(newMap);
    setTabGroups(newGroups);
    persistPrefs({ tabGroups: newGroups, tabGroupMap: newMap });
  };

  const lastActivePerGroup = useRef<Record<string, string>>({});

  // Track last active session per group, and auto-expand the active
  // session's group so the selected tab is always visible in the sidebar.
  useEffect(() => {
    if (!activeId) return;
    const groupId = tabGroupMap[activeId];
    if (!groupId) return;
    lastActivePerGroup.current[groupId] = activeId;
    setExpandedGroupIds(prev => {
      if (prev.has(groupId)) return prev;
      const next = new Set(prev);
      next.add(groupId);
      return next;
    });
  }, [activeId, tabGroupMap]);

  // Sessions floating as desktop bubbles (Electron only), and "back to tab"
  // from a bubble's panel, which lands here as a `dock` event.
  const [floatingIds, setFloatingIds] = useState<string[]>([]);
  useEffect(() => {
    const native = getNative();
    if (!native) return;
    void tryInvokeNative<string[]>('bubble_list').then(ids => { if (ids) setFloatingIds(ids); });
    return native.onBubbleEvent(msg => {
      if (msg.type === 'list') setFloatingIds(msg.ids);
      else if (msg.type === 'dock') setActiveId(msg.sessionId);
    });
  }, [setActiveId]);
  const toggleBubble = useCallback((sid: string) => {
    void tryInvokeNative(floatingIds.includes(sid) ? 'bubble_unfloat' : 'bubble_float', { sessionId: sid });
  }, [floatingIds]);

  // Invariant: a group with nothing in it should not exist. With nesting,
  // "nothing" means no sessions anywhere in its subtree *and* no child groups —
  // a project group whose sessions all live in subgroups has to survive. Groups
  // the user created explicitly as empty folders opt out via `allowEmpty`.
  useEffect(() => {
    const usedGroupIds = new Set(Object.values(tabGroupMap));
    const hasChildren = new Set(
      Object.values(tabGroups).map(g => g.parentId).filter((id): id is string => !!id),
    );
    const orphaned = Object.keys(tabGroups).filter(id =>
      !usedGroupIds.has(id) && !hasChildren.has(id) && !tabGroups[id]?.allowEmpty);
    if (orphaned.length === 0) return;
    const nextGroups = { ...tabGroups };
    for (const id of orphaned) delete nextGroups[id];
    setTabGroups(nextGroups);
    setExpandedGroupIds(prev => {
      let changed = false;
      const next = new Set(prev);
      for (const id of orphaned) if (next.delete(id)) changed = true;
      return changed ? next : prev;
    });
    persistPrefs({ tabGroups: nextGroups });
  }, [tabGroupMap, tabGroups]);

  /** Click on a group header in the sidebar: expand or collapse it, nothing
   *  else. It doesn't open the group composer or change the active session —
   *  that's what "New session in group" is for. */
  const handleToggleGroup = (groupId: string) => {
    setExpandedGroupIds(prev => {
      const next = new Set(prev);
      if (next.has(groupId)) next.delete(groupId);
      else next.add(groupId);
      return next;
    });
  };


  const handleRenameGroup = (groupId: string, name: string) => {
    // Remote-only folders are read-only here: the definition lives on the other
    // machine, and writing one into `tabGroups` would fabricate a local group.
    const current = tabGroups[groupId];
    if (!current) return;
    const newGroups = { ...tabGroups, [groupId]: { ...current, name } };
    setTabGroups(newGroups);
    persistPrefs({ tabGroups: newGroups });
  };

  /** Drop a group and everything nested under it. Member sessions survive as
   *  ungrouped tabs; only the grouping goes away. */
  /** Drop a folder that lives on another machine.
   *
   *  Its groups are that bridge's to keep, so the write goes there instead of
   *  into our preferences (which strip remote ids on the way out — the reason
   *  every menu entry silently did nothing on a remote folder). The sidebar is
   *  updated optimistically and confirmed by the remote's own broadcast. */
  const deleteRemoteGroup = async (remoteId: string, key: string) => {
    const c = clientRef.current;
    const prefs = remoteGroupPrefs[remoteId];
    const realId = groupIdOfRemoteKey(key);
    if (!c || !prefs || !realId || !prefs.tabGroups[realId]) return;
    const doomed = new Set([realId, ...descendantGroupIds(prefs.tabGroups, realId)]);
    const groups = { ...prefs.tabGroups };
    for (const id of doomed) delete groups[id];
    const map: Record<string, string> = {};
    for (const [sid, gid] of Object.entries(prefs.tabGroupMap)) if (!doomed.has(gid)) map[sid] = gid;

    setRemoteGroupPrefs(prev => ({ ...prev, [remoteId]: { tabGroups: groups, tabGroupMap: map } }));
    setExpandedGroupIds(prev => {
      const next = new Set(prev);
      let changed = false;
      for (const id of doomed) if (next.delete(remoteGroupKey(remoteId, id))) changed = true;
      return changed ? next : prev;
    });
    try {
      await c.updateRemotePreferences(remoteId, { tabGroups: groups, tabGroupMap: map });
    } catch (err) {
      // Put the folder back rather than leaving the sidebar claiming a deletion
      // the remote never accepted.
      console.error('[ChatApp] Failed to delete remote group:', err);
      setRemoteGroupPrefs(prev => ({ ...prev, [remoteId]: prefs }));
    }
  };

  const handleDeleteGroup = (groupId: string) => {
    const remoteId = remoteOfGroupKey(groupId);
    if (remoteId) { void deleteRemoteGroup(remoteId, groupId); return; }
    if (!tabGroups[groupId]) return;
    const doomed = new Set([groupId, ...descendantGroupIds(tabGroups, groupId)]);
    const newGroups = { ...tabGroups };
    for (const id of doomed) delete newGroups[id];
    const newMap: Record<string, string> = {};
    for (const [sid, gid] of Object.entries(tabGroupMap)) {
      if (!doomed.has(gid)) newMap[sid] = gid;
    }
    setTabGroups(newGroups);
    setTabGroupMap(newMap);
    setExpandedGroupIds(prev => {
      const next = new Set(prev);
      let changed = false;
      for (const id of doomed) if (next.delete(id)) changed = true;
      return changed ? next : prev;
    });
    persistPrefs({ tabGroups: newGroups, tabGroupMap: newMap });
  };

  const handleChangeGroupColor = (groupId: string, color: string) => {
    const current = tabGroups[groupId];
    if (!current) return;
    const newGroups = { ...tabGroups, [groupId]: { ...current, color } };
    setTabGroups(newGroups);
    persistPrefs({ tabGroups: newGroups });
  };

  const handleChangeGroupIcon = (groupId: string, icon: string | null) => {
    const current = tabGroups[groupId];
    if (!current) return;
    // null clears the icon (reverts to the colored dot). Otherwise spread
    // and overwrite. Use omit-pattern to actually remove the key when null.
    const next = { ...current };
    if (icon == null) delete next.icon;
    else next.icon = icon;
    const newGroups = { ...tabGroups, [groupId]: next };
    setTabGroups(newGroups);
    persistPrefs({ tabGroups: newGroups });
  };

  // Sessions parked in the board's Backlog lane. Synced through preferences
  // so every window and host shows the same board.
  const [boardBacklog, setBoardBacklog] = useState<Set<string>>(() => new Set());
  const handleSetBacklog = (sessionId: string, on: boolean) => {
    setBoardBacklog(prev => {
      if (prev.has(sessionId) === on) return prev;
      const next = new Set(prev);
      if (on) next.add(sessionId); else next.delete(sessionId);
      persistPrefs({ boardBacklog: [...next] });
      return next;
    });
  };

  const handleTogglePin = (sessionId: string) => {
    setPinnedSessionIds(prev => {
      const next = new Set(prev);
      if (next.has(sessionId)) next.delete(sessionId);
      else next.add(sessionId);
      persistPrefs({ pinnedSessionIds: [...next] });
      return next;
    });
  };

  const statuses = useAppStore(s => s.statuses);
  const setStatuses = useAppStore(s => s.setStatuses);
  /** Per-session running child processes + listening ports, pushed by the
   *  server's `session_activity`. Drives the sidebar badges. A session drops
   *  out of the map (badges hidden) once it reports fully idle. */
  const sessionActivity = useAppStore(s => s.sessionActivity);
  const setSessionActivity = useAppStore(s => s.setSessionActivity);
  /** Tunnel status per remote, pushed by the server's `remote.status`
   *  broadcasts. Drives the offline state on the chat-header forwards chip. */
  const remoteStatuses = useAppStore(s => s.remoteStatuses);
  const setRemoteStatuses = useAppStore(s => s.setRemoteStatuses);
  /** Ports each session has pushed out to the network, and whether this
   *  browser is on another machine. Together they decide the forwards chip. */
  const publishedPorts = useAppStore(s => s.publishedPorts);
  const setPublishedPorts = useAppStore(s => s.setPublishedPorts);
  const viewerIsRemote = useAppStore(s => s.viewerIsRemote);
  const setViewerIsRemote = useAppStore(s => s.setViewerIsRemote);
  // Terminals as first-class resources, keyed by sessionId. Fetched from the
  // bridge on connect (`onTerminalsSnapshot`) and kept in sync via the
  // `terminal_created` / `terminal_removed` / `terminal_exit` broadcasts. The
  // terminals dock renders straight from this — terminals are never inferred
  // from chat messages, and a create only shows up once its broadcast lands.
  // Terminals dock state now lives in the store (terminalsSlice).
  const terminals = useAppStore(s => s.terminals);
  const setTerminals = useAppStore(s => s.setTerminals);
  // Bottom Terminals panel — collapsed means the panel is a single status
  // strip with no xterm body shown; expanded means full tabbed UI. Starts
  // collapsed (VSCode-style); opening/spawning a shell auto-expands it.
  const terminalsPanelExpanded = useAppStore(s => s.terminalsPanelExpanded);
  const setTerminalsPanelExpanded = useAppStore(s => s.setTerminalsPanelExpanded);
  // The terminals dock is authored inside the chat panel (so it keeps all its
  // closures) but portaled into this host, which sits below the panels and
  // spans the full content width — VSCode-style, outside the file panels.
  const termDockHost = useAppStore(s => s.termDockHost);
  const setTermDockHost = useAppStore(s => s.setTermDockHost);
  /** Whether keyboard focus is inside the terminals dock — drives the same
   *  blue focus ring the workspace panels use. Tracked via a capture-phase
   *  pointer/focus listener since the xterm canvas doesn't bubble React focus. */
  const terminalsFocused = useAppStore(s => s.terminalsFocused);
  const setTerminalsFocused = useAppStore(s => s.setTerminalsFocused);
  useEffect(() => {
    if (!termDockHost) return;
    const onDown = (e: Event) => setTerminalsFocused(termDockHost.contains(e.target as Node));
    document.addEventListener('mousedown', onDown, true);
    document.addEventListener('focusin', onDown, true);
    return () => {
      document.removeEventListener('mousedown', onDown, true);
      document.removeEventListener('focusin', onDown, true);
    };
  }, [termDockHost]);
  /** Maximize toggles the panel height between the default ~340px and a
   *  much taller 70vh — handy when watching a noisy dev server. */
  const terminalsPanelMaximized = useAppStore(s => s.terminalsPanelMaximized);
  const setTerminalsPanelMaximized = useAppStore(s => s.setTerminalsPanelMaximized);
  /** User-resizable panel height in pixels. Persisted via prefs. Clamped
   *  to [120, viewportHeight * 0.85] at runtime. */
  const terminalsPanelHeight = useAppStore(s => s.terminalsPanelHeight);
  const setTerminalsPanelHeight = useAppStore(s => s.setTerminalsPanelHeight);
  /** True while the user is dragging the splitter — used to show an overlay
   *  that prevents iframes/xterm from eating mousemove events. */
  const panelResizing = useAppStore(s => s.panelResizing);
  const setPanelResizing = useAppStore(s => s.setPanelResizing);
  /** Per-session, per-shell custom display names. Persisted via the
   *  prefs system so renames survive across reloads. Falls back to the
   *  message's `terminalName` then to a derived value. */
  const shellRenames = useAppStore(s => s.shellRenames);
  const setShellRenames = useAppStore(s => s.setShellRenames);
  /** When non-null, the tab with this shellId renders an inline rename
   *  input instead of its display name. */
  const renamingShellId = useAppStore(s => s.renamingShellId);
  const setRenamingShellId = useAppStore(s => s.setRenamingShellId);
  /** Right-click context menu state for the tab strip. */
  const tabContextMenu = useAppStore(s => s.tabContextMenu);
  const setTabContextMenu = useAppStore(s => s.setTabContextMenu);
  // Server is the source of truth for session state. This map is populated only by server messages.
  const sessionStates = useAppStore(s => s.sessionStates);
  const setSessionStates = useAppStore(s => s.setSessionStates);
  const historyIdxRef = useRef(-1);
  const historyDraftRef = useRef('');
  const subscribedRef = useRef(new Set<string>());
  /** Subscribed without history; the first open loads it (`client.hydrate`). */
  const liteSubscribedRef = useRef(new Set<string>());
  // pastedImages now lives in LocalSessionState.pastedImages, so each
  // focus-mode pane can buffer its own pending images independently.
  // Pulled once from the bridge on mount via /providers/opencode/info.
  // `null` = probe in flight, `{available: false}` = opencode binary is
  // missing or its first boot failed (in which case the New Session
  // modal hides the OpenCode option). Populated from opencode's
  // provider.list, so it reflects whichever providers the user has
  // authenticated for.
  const opencodeInfo = useAppStore(s => s.opencodeInfo);
  const setOpencodeInfo = useAppStore(s => s.setOpencodeInfo);
  // Cached snapshot of the Claude Agent SDK's supportedModels(), shared by
  // every Claude picker. Populated lazily from `/providers/claude/info`; the
  // server fills the cache as soon as any Claude session reports its list.
  // Stays an empty array on first launch when no Claude session has booted yet.
  const claudeModels = useAppStore(s => s.claudeModels);
  const setClaudeModels = useAppStore(s => s.setClaudeModels);
  // Per-message-id set of interactive terminals the user has minimized via the
  // shells badge bar or bubble header. Transient UI state; not persisted.
  const minimizedShells = useAppStore(s => s.minimizedShells);
  const setMinimizedShells = useAppStore(s => s.setMinimizedShells);
  const toggleShellMinimized = useCallback((msgId: string) => {
    setMinimizedShells(prev => {
      const next = new Set(prev);
      if (next.has(msgId)) next.delete(msgId); else next.add(msgId);
      return next;
    });
  }, []);
  // Which interactive terminal's xterm is currently visible in the sticky bottom
  // panel. Switching the active shell keeps all the others mounted (hidden) so
  // scrollback + running processes survive. Per-session via a map keyed by sessionId.
  const activeShellBySession = useAppStore(s => s.activeShellBySession);
  const setActiveShellBySession = useAppStore(s => s.setActiveShellBySession);
  const visibleMessageCount = useAppStore(s => s.visibleMessageCount);
  const setVisibleMessageCount = useAppStore(s => s.setVisibleMessageCount);
  const [showNewSession, setShowNewSession] = useState(false);
  const [showCodexImport, setShowCodexImport] = useState(false);
  const turnCompleteIds = useAppStore(s => s.turnCompleteIds);
  const setTurnCompleteIds = useAppStore(s => s.setTurnCompleteIds);
  // Sessions whose turn finished while you were looking elsewhere — the
  // sidebar's "Waiting response". Unlike turnCompleteIds (a 3 s flash), this
  // holds until you've opened the session and moved on, or a new turn starts.
  const [awaitingReplyIds, setAwaitingReplyIds] = useState<Set<string>>(() => {
    try { return new Set(JSON.parse(localStorage.getItem('awaitingReplyIds') || '[]')); } catch { return new Set(); }
  });
  useEffect(() => {
    try { localStorage.setItem('awaitingReplyIds', JSON.stringify([...awaitingReplyIds])); } catch {}
  }, [awaitingReplyIds]);
  const markAwaitingReply = useCallback((sid: string, on: boolean) => {
    setAwaitingReplyIds(prev => {
      if (prev.has(sid) === on) return prev;
      const next = new Set(prev);
      if (on) next.add(sid); else next.delete(sid);
      return next;
    });
  }, []);
  const [showPalette, setShowPalette] = useState(false);
  const [paletteMode, setPaletteMode] = useState<PaletteMode>('commands');
  // ⌘F in-chat find widget (VSCode-style). Searches the active session's
  // rendered message stream via the CSS Custom Highlight API.
  const [findOpen, setFindOpen] = useState(false);
  // Session resources drawer (images, mockups, files) — opened from the chat
  // header chip. `resourcesRefresh` is bumped on ws events (new image/mockup)
  // so an open drawer refetches without a manual reload.
  const [resourcesOpen, setResourcesOpen] = useState(false);
  // Sub-agents drawer — same slot as Resources; opening one closes the other.
  const [agentsOpen, setAgentsOpen] = useState(false);
  const [resourcesRefresh, setResourcesRefresh] = useState(0);
  const [resourceCount, setResourceCount] = useState(0);
  const [explorerCollapsed, setExplorerCollapsed] = useState(false);
  // Search-as-a-card: when true the FileExplorer panel swaps its cards for the
  // search card. Driven from here so ⌘⇧F can toggle it.
  const [searchActive, setSearchActive] = useState(false);
  // Sidebar tab requested via keyboard shortcut. The nonce lets pressing the
  // same shortcut again re-fire (FileExplorer owns the actual active-tab state).
  const [tabRequest, setTabRequest] = useState<{ card: string; nonce: number } | null>(null);
  const tabNonceRef = useRef(0);
  const requestSidebarTab = useCallback((card: string) => {
    setExplorerCollapsed(false);
    setTabRequest({ card, nonce: ++tabNonceRef.current });
  }, []);
  const [projectSettings, setProjectSettings] = useState<{ open: boolean; sectionId?: string }>({ open: false });
  const [showSkills, setShowSkills] = useState(false);
  const [showMemory, setShowMemory] = useState(false);
  // Keyboard-shortcut overrides (command id → chord, or null to force-unbind);
  // defaults live in the keybinding registry. Hydrated from the bridge and kept
  // live across windows via the `onKeybindings` websocket broadcast.
  // Keybinding overrides now live in the store (keybindingsSlice).
  const kbOverrides = useAppStore(s => s.kbOverrides);
  const setKbOverrides = useAppStore(s => s.setKbOverrides);
  const [showShortcuts, setShowShortcuts] = useState(false);
  // Tracks whether a plugin's <PluginDetailView /> is currently visible. Updated
  // from the codiby-code:linked-item-changed event so the right panel can claim space.
  const [pluginDetailOpen, setPluginDetailOpen] = useState(false);
  // Pull-request state now lives in the store (prSlice).
  const prLinks = useAppStore(s => s.prLinks);
  const setPrLinks = useAppStore(s => s.setPrLinks);
  const showPrDropdown = useAppStore(s => s.showPrDropdown);
  const setShowPrDropdown = useAppStore(s => s.setShowPrDropdown);
  const sessionPrs = useAppStore(s => s.sessionPrs);
  const setSessionPrs = useAppStore(s => s.setSessionPrs);

  const gitModifiedCacheRef = useRef<Record<string, GitModifiedState>>({});
  // Git working-tree state now lives in the store (gitSlice).
  const gitModified = useAppStore(s => s.gitModified);
  const setGitModified = useAppStore(s => s.setGitModified);
  // Changes-section comparison mode: 'vs-main' lists everything this branch
  // changed relative to the base branch (merge-base); 'uncommitted' is the
  // classic staged/unstaged/untracked working-tree view. The resolved base
  // branch name (main/master/…) is detected per workspace. Refs mirror them so
  // refreshGitModified / diff handlers read the current value without re-binding.
  const changesCompare = useAppStore(s => s.changesCompare);
  const setChangesCompare = useAppStore(s => s.setChangesCompare);
  const baseBranch = useAppStore(s => s.baseBranch);
  const setBaseBranch = useAppStore(s => s.setBaseBranch);
  const changesCompareRef = useRef(changesCompare);
  changesCompareRef.current = changesCompare;
  const baseBranchRef = useRef(baseBranch);
  baseBranchRef.current = baseBranch;
  // Connection-level state now lives in the store (clientSlice).
  const client = useAppStore(s => s.client);
  const setClient = useAppStore(s => s.setClient);
  const clientRef = useRef<ClaudeClient | null>(null);
  // Imperative handles for each mounted terminal bubble (keyed by shell id) so
  // the Terminals panel toolbar can clear the active terminal.
  const shellTermHandles = useRef<Map<string, TerminalBubbleHandle>>(new Map());
  // Live mirror of `activeId` readable from long-lived client callbacks
  // (which capture the value at construction time otherwise).
  const activeIdRef = useRef<string | null>(null);
  activeIdRef.current = activeId;
  // A session counts as read once you leave it, not when you open it — so it
  // doesn't jump out of "Waiting response" while you're still reading it.
  const lastViewedIdRef = useRef(activeId);
  useEffect(() => {
    const prev = lastViewedIdRef.current;
    lastViewedIdRef.current = activeId;
    if (prev && prev !== activeId) markAwaitingReply(prev, false);
  }, [activeId, markAwaitingReply]);
  // Keep the Resources chip badge in sync with the active session's resource
  // count. Cheap (reads a manifest); refetched on ws-driven `resourcesRefresh`.
  useEffect(() => {
    let cancelled = false;
    if (!client || !activeId) { setResourceCount(0); return; }
    void client.listResources(activeId).then(r => { if (!cancelled) setResourceCount(r.length); });
    return () => { cancelled = true; };
  }, [client, activeId, resourcesRefresh]);
  const serverUrlRef = useRef<string>('');
  const scrollRef = useRef<HTMLDivElement>(null);
  const permRequestRef = useRef<HTMLDivElement>(null);
  const [chatSplitPct, setChatSplitPct] = useState(() => {
    try { return Number(localStorage.getItem('claude-ui-chat-split')) || 50; }
    catch { return 50; }
  });
  const [tabsCollapsed, setTabsCollapsed] = useState<boolean>(() => {
    try { return localStorage.getItem('claude-ui-tabs-collapsed') === '1'; }
    catch { return false; }
  });
  const toggleTabsCollapsed = useCallback(() => {
    setTabsCollapsed(v => {
      const next = !v;
      try { localStorage.setItem('claude-ui-tabs-collapsed', next ? '1' : '0'); } catch {}
      return next;
    });
  }, []);
  // Narrow windows leave no room for the chat between both panels: the file
  // explorer folds first, then the sessions sidebar. Neither write is
  // persisted, so widening the window brings back the previous layout.
  useAutoCollapse(1200, explorerCollapsed, setExplorerCollapsed);
  useAutoCollapse(960, tabsCollapsed, setTabsCollapsed);
  // Top-level layout mode — controls the shape of the main UI. "standard" keeps
  // the current IDE-style layout (sidebar + editor + chat); "focus" hides the
  // IDE chrome and tiles multiple chats. Wiring of the actual mode-switching
  // comes in follow-up steps — for now this just drives the title bar pill.
  // Layout mode + focus-mode workspace state now live in the store
  // (workspacesSlice); initial values are seeded there from localStorage.
  const layoutMode = useAppStore(s => s.layoutMode);
  const setLayoutMode = useAppStore(s => s.setLayoutMode);
  const changeLayoutMode = useCallback((mode: 'standard' | 'horizontal' | 'focus') => {
    setLayoutMode(mode);
    try { localStorage.setItem('claude-ui-layout-mode', mode); } catch {}
  }, [setLayoutMode]);

  // Workspace state for focus mode. Lifted out of ChatFocusLayout so the title
  // bar can surface workspace-level actions ("add active chat to workspace",
  // "new chat in workspace") next to the layout-mode pill.
  const focusWorkspaces = useAppStore(s => s.focusWorkspaces);
  const setFocusWorkspaces = useAppStore(s => s.setFocusWorkspaces);
  const activeWorkspaceId = useAppStore(s => s.activeWorkspaceId);
  const setActiveWorkspaceId = useAppStore(s => s.setActiveWorkspaceId);
  const activeWorkspace = useMemo(
    () => focusWorkspaces.find(w => w.id === activeWorkspaceId) ?? focusWorkspaces[0]!,
    [focusWorkspaces, activeWorkspaceId],
  );
  // Partial text/thinking frames are high-frequency and carry the full
  // accumulated string. Only visible chats need those transient frames; final
  // messages and status events still update every subscribed session. Selecting
  // a background session requests a fresh session_state before rendering it.
  const streamVisibleIdsRef = useRef<Set<string>>(new Set());
  streamVisibleIdsRef.current = new Set(
    layoutMode === 'focus'
      ? activeWorkspace?.sessionIds ?? []
      : activeId ? [activeId] : [],
  );
  // Picker popover for "add a chat to this workspace". Click-outside and
  // Escape close it; mounting is conditional in the JSX below.
  const [addChatPickerOpen, setAddChatPickerOpen] = useState(false);
  const addChatBtnRef = useRef<HTMLButtonElement>(null);
  const addChatPickerRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!addChatPickerOpen) return;
    const onDown = (e: MouseEvent) => {
      const t = e.target as Node;
      if (addChatPickerRef.current?.contains(t)) return;
      if (addChatBtnRef.current?.contains(t)) return;
      setAddChatPickerOpen(false);
    };
    const onKey = (e: KeyboardEvent) => { if (e.key === 'Escape') setAddChatPickerOpen(false); };
    document.addEventListener('mousedown', onDown);
    document.addEventListener('keydown', onKey);
    return () => {
      document.removeEventListener('mousedown', onDown);
      document.removeEventListener('keydown', onKey);
    };
  }, [addChatPickerOpen]);
  /** Move the given session into the currently-active workspace. Move
   *  semantics (not copy) — the session is removed from any other workspace
   *  that owned it so a chat is always in exactly one workspace. */
  const addSessionToActiveWorkspace = useCallback((sid: string) => {
    setFocusWorkspaces(prev => prev.map(w => {
      if (w.id === activeWorkspaceId) {
        if (w.sessionIds.includes(sid)) return w;
        const sessionIds = [...w.sessionIds, sid];
        return { ...w, sessionIds, layout: reconcileWorkspaceLayout(w.layout, sessionIds) };
      }
      if (w.sessionIds.includes(sid)) {
        const sessionIds = w.sessionIds.filter(id => id !== sid);
        return { ...w, sessionIds, layout: reconcileWorkspaceLayout(w.layout, sessionIds) };
      }
      return w;
    }));
  }, [activeWorkspaceId]);
  const chatDragging = useRef(false);
  // Mirrored as React state so we can render a transparent overlay over the
  // content area during a drag — without it, the cursor entering the
  // mockup iframe (separate browsing context) eats the mouseup and the
  // resize never ends.
  const [chatResizing, setChatResizing] = useState(false);
  const editorRef = useRef<MonacoEditor.IStandaloneCodeEditor | null>(null);
  const lspClientRef = useRef<LspClient | null>(null);
  const lspSessionIdRef = useRef<string | null>(null);
  const monacoRef = useRef<Monaco | null>(null);
  const [lspStatus, setLspStatus] = useState<'off' | 'connecting' | 'running' | 'error'>('off');
  const [lspMenu, setLspMenu] = useState(false);
  const [showDebugPanel, setShowDebugPanel] = useState(false);
  const [debugBreakpoints, setDebugBreakpoints] = useState<{ file: string; line: number; enabled: boolean }[]>([]);
  const [debugLine, setDebugLine] = useState<{ file: string; line: number } | null>(null);
  const debugDecorationsRef = useRef<string[]>([]);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  // Live unsaved buffer per editor path, keyed `${sessionId}::${path}`. Written
  // on every Monaco change (a ref write — no re-render) so switching away from a
  // pinned-and-modified tab and back restores the in-progress edits (only the
  // active tab's Monaco is mounted, so the rest rely on this).
  const liveBuffersRef = useRef<Record<string, string>>({});
  const liveBufKey = (sid: string, path: string) => `${sid}::${path}`;

  const emptyLocalState = (): LocalSessionState => ({
    messages: [], partialText: '', partialThinking: '', isStreaming: false, wasInterrupted: false, initInfo: null, permRequest: null,
    supportedModels: [],
    editorTabs: [], activeEditorPath: null, panelFocusTabId: null, panelFocusSeq: 0,
    openTerminalId: null, diffView: null, editorFullWidth: false,
    reviewComments: {}, reviewMode: false, reviewFiles: [], reviewIndex: 0, todos: [],
    input: '', inputHistory: [],
    replies: [],
    contextTokens: 0,
    pendingMessages: [],
    openMockup: null, lastMockup: null,
    mockupComments: {}, mockupInspect: false,
    browsers: {}, activeBrowserName: null,
    browserComments: {}, browserInspect: {},
    openPlan: null, lastPlan: null, planComments: [], planRequestId: null,
    openPR: null,
    pastedImages: [],
    attachedFiles: [],
    requirements: null, requirementsOpen: false, requirementsRunning: [],
  });

  const getState = (id: string | null): LocalSessionState => {
    if (!id) return emptyLocalState();
    return sessionStates[id] || emptyLocalState();
  };

  // setInput: update local state immediately and sync to server
  const setInput = (val: string | ((prev: string) => string)) => {
    if (!activeId) return;
    setInputForSession(activeId, val);
  };

  // Per-session variant — used by each focus-mode pane's composer so typing
  // into pane B edits session B's draft without forcing it active first.
  const setInputForSession = (sid: string, val: string | ((prev: string) => string)) => {
    if (!clientRef.current) return;
    const current = getState(sid).input;
    const newVal = typeof val === 'function' ? val(current) : val;
    setSessionStates(prev => ({
      ...prev,
      [sid]: { ...(prev[sid] || emptyLocalState()), input: newVal },
    }));
    if (!isPendingSessionId(sid)) clientRef.current.updateUIState(sid, { input: newVal });
    // Typing into a stopped session boots its provider, so the message goes
    // out the moment it's sent instead of waiting for the spawn.
    if (newVal.trim() && !current.trim()) warmSession(sid);
  };

  /** Ids with a warm-up resume in flight, so a burst of keystrokes asks once. */
  const warmingRef = useRef<Set<string>>(new Set());
  const warmSession = (sid: string) => {
    if (isPendingSessionId(sid) || warmingRef.current.has(sid)) return;
    if (sessions.find(s => s.id === sid)?.runtime_status !== 'stopped') return;
    warmingRef.current.add(sid);
    void reviveSession(sid).finally(() => warmingRef.current.delete(sid));
  };

  // Per-session paste buffer setter — symmetric with setInputForSession.
  const setPastedImagesForSession = (
    sid: string,
    val: { media_type: string; data: string; preview: string }[] |
         ((prev: { media_type: string; data: string; preview: string }[]) => { media_type: string; data: string; preview: string }[]),
  ) => {
    setSessionStates(prev => {
      const s = prev[sid] || emptyLocalState();
      const next = typeof val === 'function' ? val(s.pastedImages) : val;
      return { ...prev, [sid]: { ...s, pastedImages: next } };
    });
  };

  // Per-session dropped-file buffer — same shape of setter as the paste buffer.
  type AttachedFiles = LocalSessionState['attachedFiles'];
  const setAttachedFilesForSession = (sid: string, val: AttachedFiles | ((prev: AttachedFiles) => AttachedFiles)) => {
    setSessionStates(prev => {
      const s = prev[sid] || emptyLocalState();
      const next = typeof val === 'function' ? val(s.attachedFiles ?? []) : val;
      return { ...prev, [sid]: { ...s, attachedFiles: next } };
    });
  };

  const clearDraftAttachments = (sid: string) => {
    setPastedImagesForSession(sid, []);
    setAttachedFilesForSession(sid, []);
  };

  const updateLocalState = useCallback((id: string, fn: (prev: LocalSessionState) => LocalSessionState) => {
    setSessionStates(prev => {
      const current = prev[id] || emptyLocalState();
      return { ...prev, [id]: fn(current) };
    });
  }, []);

  // --- Editor tab helpers (VSCode-style preview tabs) ----------------------
  // Each open file is a panel tab. At most one is a `preview` tab; opening
  // another file replaces it in place. Double-clicking the tab or editing the
  // file pins it (preview=false). All operate on the given session.

  // Open a file in the editor: activate if already open; else replace the
  // current preview tab; else append a new (preview) tab. Always reveal it.
  const openFileInEditor = useCallback((sid: string, path: string, content: string, line?: number, opts?: { pin?: boolean; column?: number; readOnly?: boolean; image?: boolean }) => {
    const pin = opts?.pin ?? false;
    const column = opts?.column;
    const readOnly = opts?.readOnly;
    const image = opts?.image;
    updateLocalState(sid, s => {
      const tabs = s.editorTabs;
      const idx = tabs.findIndex(t => t.path === path);
      let nextTabs: typeof tabs;
      if (idx >= 0) {
        // A picture previously opened as text must switch renderers when
        // reopened through the image route, rather than keep the binary text.
        if (image && !tabs[idx].image) delete liveBuffersRef.current[liveBufKey(sid, path)];
        // Already open — keep its dirty/preview/read-only state, just update
        // the target line/column (and pin if requested), except for images.
        nextTabs = tabs.map((t, i) => i === idx
          ? { ...t, line, column, preview: pin ? false : t.preview,
              ...(image ? { content, image: true, readOnly: true, dirty: false } : {}) }
          : t);
      } else {
        const newTab = { path, content, line, column, dirty: false, preview: !pin, readOnly, image };
        const previewIdx = tabs.findIndex(t => t.preview);
        if (previewIdx >= 0) {
          // Replace the existing preview tab in place (keeps strip position).
          delete liveBuffersRef.current[liveBufKey(sid, tabs[previewIdx].path)];
          nextTabs = tabs.map((t, i) => i === previewIdx ? newTab : t);
        } else {
          nextTabs = [...tabs, newTab];
        }
      }
      return {
        ...s,
        editorTabs: nextTabs,
        activeEditorPath: path,
        panelFocusTabId: 'editor:' + path,
        panelFocusSeq: s.panelFocusSeq + 1,
      };
    });
  }, [updateLocalState]);

  // Pin a preview tab (double-click on the pill, or first edit).
  const pinEditor = useCallback((sid: string, path: string) => {
    updateLocalState(sid, s => ({
      ...s,
      editorTabs: s.editorTabs.map(t => t.path === path && t.preview ? { ...t, preview: false } : t),
    }));
  }, [updateLocalState]);

  // Mark a tab dirty/clean. Editing also pins it (a modified tab is never a
  // preview). Reverting to clean clears dirty but keeps it pinned.
  const markEditorDirty = useCallback((sid: string, path: string, dirty: boolean) => {
    updateLocalState(sid, s => ({
      ...s,
      editorTabs: s.editorTabs.map(t => t.path === path
        ? { ...t, dirty, preview: dirty ? false : t.preview }
        : t),
    }));
  }, [updateLocalState]);

  // Reveal an already-open editor tab (no content change).
  const setActiveEditor = useCallback((sid: string, path: string) => {
    updateLocalState(sid, s => (
      s.editorTabs.some(t => t.path === path)
        ? { ...s, activeEditorPath: path, panelFocusTabId: 'editor:' + path, panelFocusSeq: s.panelFocusSeq + 1 }
        : s
    ));
  }, [updateLocalState]);

  // Close an editor tab; if it was active, fall back to the left neighbour
  // (else null). Mirrors the browser close fallback.
  const closeEditor = useCallback((sid: string, path: string) => {
    if (lspSessionIdRef.current === sid) lspClientRef.current?.closeDocument(path);
    delete liveBuffersRef.current[liveBufKey(sid, path)];
    updateLocalState(sid, s => {
      const idx = s.editorTabs.findIndex(t => t.path === path);
      if (idx < 0) return s;
      const nextTabs = s.editorTabs.filter(t => t.path !== path);
      let nextActive = s.activeEditorPath;
      if (s.activeEditorPath === path) {
        const neighbour = nextTabs[idx - 1] ?? nextTabs[idx] ?? nextTabs[nextTabs.length - 1] ?? null;
        nextActive = neighbour ? neighbour.path : null;
      }
      return {
        ...s,
        editorTabs: nextTabs,
        activeEditorPath: nextActive,
        editorFullWidth: nextActive == null ? false : s.editorFullWidth,
        ...(nextActive ? { panelFocusTabId: 'editor:' + nextActive, panelFocusSeq: s.panelFocusSeq + 1 } : {}),
      };
    });
  }, [updateLocalState]);

  // Update a tab's saved baseline + dirty after a successful write.
  const setEditorSaved = useCallback((sid: string, path: string, content: string, newPath?: string) => {
    delete liveBuffersRef.current[liveBufKey(sid, path)];
    updateLocalState(sid, s => ({
      ...s,
      editorTabs: s.editorTabs.map(t => t.path === path
        ? { ...t, path: newPath ?? t.path, content, dirty: false, preview: false, deleted: false }
        : t),
      activeEditorPath: s.activeEditorPath === path ? (newPath ?? path) : s.activeEditorPath,
    }));
  }, [updateLocalState]);

  // Initialize client
  // Request notification permission on mount
  useEffect(() => {
    isPermissionGranted().then(granted => {
      if (!granted) requestPermission().catch(() => {});
    }).catch(() => {});
  }, []);

  useEffect(() => {
    let cancelled = false;
    resolveServerUrl().then(async serverUrl => {
      if (cancelled) return;
      serverUrlRef.current = serverUrl;

      // Preferences arrive on the multiplexed WebSocket *before* the session
      // list (server.ts guarantees the message order on connect), so the refs
      // below are populated by `onPreferences` before `onSessions` decides
      // which tabs to subscribe to.

      const c = new ClaudeClient(serverUrl, {
        onSessions: (incoming) => {
          const overrides = statusOverridesRef.current;
          const now = Date.now();
          const list = overrides.size === 0 ? incoming : incoming.map(s => {
            const o = overrides.get(s.id);
            if (!o) return s;
            if (s.status === o.status || now > o.until) { overrides.delete(s.id); return s; }
            return { ...s, status: o.status };
          });
          setSessions(list);
          // Subscribe to open sessions that aren't already subscribed
          const toSubscribe: string[] = [];
          for (const s of list) {
            if (s.status === 'archived') continue;
            if (subscribedRef.current.has(s.id)) continue;
            subscribedRef.current.add(s.id);
            toSubscribe.push(s.id);
            // A remote's histories come down one tunnel: fetch each only when
            // its tab is opened, or dozens of them queue behind each other and
            // every dot waits in "connecting" until its turn.
            // The open tab needs it now, and its hydrate effect already ran.
            const lite = !!s.remoteId && s.id !== useAppStore.getState().activeId;
            if (lite) liteSubscribedRef.current.add(s.id);
            c.subscribe(s.id, { lite });
            // No auto-resume here: persisted sessions are shown immediately
            // but their Claude process is only booted when the user focuses
            // the tab (`notifyActiveTab` below) or sends a message. The
            // server handles the dedupe + lazy spawn.
          }
          if (toSubscribe.length) {
            setStatuses(prev => {
              const next = { ...prev };
              for (const id of toSubscribe) next[id] = 'connecting';
              return next;
            });
          }

          // Restore session from URL hash on refresh. On a fresh app launch
          // the hash is empty and we land on the home screen; on browser
          // refresh the hash persists and we reopen that session.
          setActiveId(prev => {
            if (prev) return prev;
            const hashId = window.location.hash.slice(1);
            if (!hashId) return null;
            // A draft isn't on any host; it's back from localStorage.
            if (isDraftSessionId(hashId)) return storedDraftIds().has(hashId) ? hashId : null;
            const openList = list.filter(s => s.status === 'open');
            return openList.some(s => s.id === hashId) ? hashId : null;
          });
        },

        onSessionState: (sid, state) => {
          if (state.lite) {
            // No history in it: take the flags, keep whatever messages we have.
            const { messages: _none, partialText: _t, partialThinking: _th, ...flags } = state;
            setSessionStates(prev => {
              const existing = prev[sid];
              return {
                ...prev,
                // The server's copy of the draft trails the keystrokes still in
                // flight, so adopting it mid-typing deletes letters.
                [sid]: { ...(existing ?? emptyLocalState()), ...flags, ...(existing ? { input: existing.input } : {}) },
              };
            });
            return;
          }
          setSessionStates(prev => {
            const existing = prev[sid];
            // Merge messages: keep any local messages not in server state.
            // Drop local streaming placeholders — the authoritative in-flight
            // block is re-derived below from the server's partial* fields, so
            // keeping the old placeholder would duplicate it. Frozen previews
            // (placeholder without a seq) go too: the server either committed
            // that content as a real message on interrupt (already in
            // `state.messages` under its own id) or discarded it, and keeping
            // the local twin would pin a seq-less ghost to the bottom of the
            // timeline on every re-subscribe.
            const serverMsgIds = new Set((state.messages || []).map((m: any) => m.id));
            const localOnly = existing?.messages?.filter(m =>
              !serverMsgIds.has(m.id) && !m.streaming && !(m.placeholder && m.seq == null)
            ) || [];
            let mergedMessages = [...(state.messages || []), ...localOnly];
            // The server still tracks the live block as `partialText` /
            // `partialThinking` (the wire format is unchanged). On reconnect
            // mid-turn, fold those back into the unified array as streaming
            // items so the desktop renders them from `messages` like everything
            // else.
            if (state.partialThinking) mergedMessages = upsertStreamingBlock(mergedMessages, 'thinking', state.partialThinking);
            if (state.partialText) mergedMessages = upsertStreamingBlock(mergedMessages, 'text', state.partialText);
            // Bound the store: the focused session keeps whatever the user has
            // paged back to; everything else keeps just the window.
            {
              const { activeId: curActive, visibleMessageCount: curVisible } = useAppStore.getState();
              const cap = sid === curActive ? Math.max(MESSAGE_WINDOW, curVisible + 40) : MESSAGE_WINDOW;
              mergedMessages = trimMessageWindow(mergedMessages, cap);
            }
            return {
              ...prev,
              [sid]: {
                ...emptyLocalState(),
                ...state,
                messages: mergedMessages,
                // The local draft wins once it exists: the server's `input`
                // lags the keystrokes still in flight over the socket, and a
                // session_state lands mid-typing (e.g. the provider booting
                // on the first keystroke), so taking it erases letters.
                input: existing ? existing.input : (state.input ?? ''),
                // Preserve local-only fields (server doesn't track these,
                // so the spread of `state` would otherwise wipe them every
                // time we re-subscribe — e.g. switching to another tab and
                // back).
                // Pasted-but-unsent screenshots and queued messages are UI-only
                // (the server doesn't track them), so the `...state` spread would
                // otherwise wipe them whenever a session_state lands between paste
                // and send — which is exactly what happens on a fresh session's
                // first message as the provider boots.
                pastedImages: existing?.pastedImages ?? [],
                attachedFiles: existing?.attachedFiles ?? [],
                replies: existing?.replies ?? [],
                pendingMessages: existing?.pendingMessages ?? [],
                editorTabs: existing?.editorTabs ?? [],
                activeEditorPath: existing?.activeEditorPath ?? null,
                panelFocusTabId: existing?.panelFocusTabId ?? null,
                panelFocusSeq: existing?.panelFocusSeq ?? 0,
                contextTokens: existing?.contextTokens ?? 0,
                reviewComments: existing?.reviewComments ?? {},
                openMockup: existing?.openMockup ?? null,
                lastMockup: existing?.lastMockup ?? null,
                mockupComments: existing?.mockupComments ?? {},
                mockupInspect: false,
                browsers: existing?.browsers ?? {},
                activeBrowserName: existing?.activeBrowserName ?? null,
                browserComments: existing?.browserComments ?? {},
                browserInspect: existing?.browserInspect ?? {},
                openPlan: existing?.openPlan ?? null,
                lastPlan: existing?.lastPlan ?? null,
                openPR: existing?.openPR ?? null,
                planComments: existing?.planComments ?? [],
                planRequestId: existing?.planRequestId ?? null,
                // Requirements arrive over their own broadcasts and via a
                // REST refetch on subscribe, so they'd be wiped by the spread.
                requirements: existing?.requirements ?? null,
                requirementsOpen: existing?.requirementsOpen ?? false,
                requirementsRunning: existing?.requirementsRunning ?? [],
              },
            };
          });
          // Live terminals are fetched separately as a first-class resource
          // (client.fetchTerminals → onTerminalsSnapshot) as soon as we
          // subscribe — they're no longer reconstructed as chat messages.
        },

        onMessage: (sid, msg) => {
          // Images posted into the session are also filed as resources.
          if (msg.images?.length) setResourcesRefresh(n => n + 1);
          setSessionStates(prev => {
            const s = prev[sid] || emptyLocalState();
            // Deduplicate by ID — message may already exist from session_state restore
            if (s.messages.some(m => m.id === msg.id)) return prev;
            const contextTokens = msg.usage
              ? msg.usage.input_tokens + msg.usage.output_tokens
              : s.contextTokens;
            // If this is the server echo of an optimistic user message, upgrade
            // the local entry in place so it picks up the authoritative `seq`
            // and sorts into the correct timeline slot.
            if (msg.role === 'user' && msg.seq != null) {
              // A direct chat's echo carries the routing inventory after the
              // text the user typed (and saw on screen): compare that part.
              const echoed = directMessageText(msg.content || '');
              const idx = s.messages.findIndex(m =>
                m.role === 'user' && m.seq == null && !m.isPending
                && (m.content === msg.content || m.content === echoed)
              );
              if (idx !== -1) {
                const next = [...s.messages];
                // Keep the local key so React sees the same node: the bubble is
                // already on screen (and may be mid-entrance), it just gained a
                // `seq`.
                next[idx] = { ...msg, uiKey: next[idx]!.uiKey ?? next[idx]!.id };
                return { ...prev, [sid]: { ...s, messages: next, contextTokens } };
              }
            }
            // Completed assistant text/thinking block: adopt the live streaming
            // placeholder in its existing slot (now settled) instead of
            // appending a duplicate. The preview and the permanent bubble are
            // the SAME array item, so there's nothing to reconcile or clear.
            const isPlainAssistant = msg.role === 'assistant' && !msg.toolName && !msg.isToolResult;
            if (isPlainAssistant) {
              let idx = s.messages.findIndex(m => m.streaming && !!m.isThinking === !!msg.isThinking);
              if (idx === -1) {
                // Frozen preview: an interrupt ran freezeStreaming before this
                // permanent copy landed (the server commits the preview in its
                // interrupt handler; the broadcast arrives a beat after the
                // local freeze). `placeholder` survives the freeze, and the
                // content check — the permanent copy always equals or extends
                // the preview — keeps a stale orphan from an older turn from
                // swallowing an unrelated message. Newest match wins.
                for (let i = s.messages.length - 1; i >= 0; i--) {
                  const m = s.messages[i]!;
                  if (
                    m.placeholder && m.seq == null &&
                    !!m.isThinking === !!msg.isThinking &&
                    (msg.content.startsWith(m.content) || m.content.startsWith(msg.content))
                  ) {
                    idx = i;
                    break;
                  }
                }
              }
              if (idx !== -1) {
                const next = [...s.messages];
                // Same node as the preview it settles — see `uiKey`.
                next[idx] = { ...msg, uiKey: next[idx]!.uiKey ?? next[idx]!.id };
                return { ...prev, [sid]: { ...s, messages: next, contextTokens } };
              }
            }
            const { activeId: curActive, visibleMessageCount: curVisible } = useAppStore.getState();
            const cap = sid === curActive ? Math.max(MESSAGE_WINDOW, curVisible + 40) : MESSAGE_WINDOW;
            return {
              ...prev,
              [sid]: {
                ...s,
                messages: trimMessageWindow([...s.messages, msg], cap),
                contextTokens,
              },
            };
          });
        },

        onPartialText: (sid, text) => {
          if (!streamVisibleIdsRef.current.has(sid)) return;
          setSessionStates(prev => {
            const s = prev[sid] || emptyLocalState();
            return { ...prev, [sid]: { ...s, messages: upsertStreamingBlock(s.messages, 'text', text) } };
          });
        },

        onPartialThinking: (sid, text) => {
          if (!streamVisibleIdsRef.current.has(sid)) return;
          setSessionStates(prev => {
            const s = prev[sid] || emptyLocalState();
            return { ...prev, [sid]: { ...s, messages: upsertStreamingBlock(s.messages, 'thinking', text) } };
          });
        },

        onPermissionRequest: (sid, req) => {
          setSessionStates(prev => {
            const s = prev[sid] || emptyLocalState();
            return { ...prev, [sid]: { ...s, permRequest: req } };
          });
          playChime();
          // Notify when window is not focused
          if (!document.hasFocus()) {
            const body = req.toolName + (req.input?.file_path ? `: ${String(req.input.file_path).split('/').pop()}` : req.input?.command ? `: ${String(req.input.command).slice(0, 60)}` : '');
            isPermissionGranted().then(granted => {
              if (granted) sendNotification({ title: 'Claude needs approval', body });
            }).catch(() => {});
          }
        },

        onPermissionCancelled: (sid, requestId) => {
          setSessionStates(prev => {
            const s = prev[sid];
            if (!s || s.permRequest?.requestId !== requestId) return prev;
            return { ...prev, [sid]: { ...s, permRequest: null } };
          });
        },

        onCompaction: (sid, active) => {
          updateLocalState(sid, s => ({ ...s, isCompacting: active, isStreaming: active || s.isStreaming }));
        },
        onStatus: (sid, status) => {
          if (['turn_complete', 'interrupted', 'disconnected', 'error'].includes(status)) {
            updateLocalState(sid, s => ({ ...s, isCompacting: false }));
          }
          if (status === 'connected' || status === 'disconnected' || status === 'connecting' || status === 'error') {
            setStatuses(prev => ({ ...prev, [sid]: status as ConnectionStatus }));
          }
          if (status === 'turn_complete') {
            // Only chime when the session was actually streaming before (i.e. an
            // in-flight turn just finished). Avoids chimes on reconnect replays.
            let wasStreaming = false;
            setSessionStates(prev => {
              const s = prev[sid] || emptyLocalState();
              wasStreaming = !!s.isStreaming;
              // Settle any block still flagged streaming (normally all permanent
              // blocks have already adopted their placeholders by now — this is
              // a safety net so a dropped final block isn't lost).
              return { ...prev, [sid]: { ...s, isStreaming: false, wasInterrupted: false, messages: freezeStreaming(s.messages) } };
            });
            if (wasStreaming) playChime();
            // `wasStreaming` keeps reconnect replays from refilling the list.
            if (wasStreaming && sid !== activeIdRef.current) markAwaitingReply(sid, true);
            setTurnCompleteIds(prev => new Set(prev).add(sid));
            setTimeout(() => setTurnCompleteIds(prev => { const next = new Set(prev); next.delete(sid); return next; }), 3000);
          } else if (status === 'streaming') {
            markAwaitingReply(sid, false);
            setSessionStates(prev => {
              const s = prev[sid] || emptyLocalState();
              return { ...prev, [sid]: { ...s, isStreaming: true, wasInterrupted: false } };
            });
          } else if (status === 'interrupted') {
            // Server signals the previous turn died without onTurnComplete
            // (provider crash, hard exit, socket teardown mid-tool). Drop the
            // "thinking" state and surface a red dot in the tab so the user
            // knows to retry instead of staring at a stale orange forever.
            setSessionStates(prev => {
              const s = prev[sid] || emptyLocalState();
              // Keep any text/thinking that streamed before the turn died by
              // freezing the in-flight blocks in place (they're already in the
              // array — no snapshot needed).
              return { ...prev, [sid]: { ...s, isStreaming: false, messages: freezeStreaming(s.messages), wasInterrupted: true } };
            });
          }
        },

        // Live bytes stream straight into the xterm via the per-procId
        // subscription in ClaudeClient (see InteractiveTerminalBubble). This
        // global callback is intentionally a no-op — terminals are no longer
        // chat messages, so there's nothing to append here.
        onTerminalData: () => {},

        onTerminalsSnapshot: (sid, list) => {
          setTerminals(prev => ({ ...prev, [sid]: list }));
        },

        onTerminalCreated: (sid, terminal) => {
          setTerminals(prev => {
            const arr = prev[sid] || [];
            if (arr.some(t => t.procId === terminal.procId)) return prev;
            return { ...prev, [sid]: [...arr, terminal] };
          });
          // Auto-focus the freshly created terminal and open the dock, so a
          // user's `/terminal` (or an agent's spawn_terminal) surfaces right
          // away. Runs on the broadcast — never optimistically.
          setActiveShellBySession(prev => ({ ...prev, [sid]: terminal.procId }));
          setMinimizedShells(prev => { if (!prev.has(terminal.procId)) return prev; const n = new Set(prev); n.delete(terminal.procId); return n; });
          if (sid === activeIdRef.current) setTerminalsPanelExpanded(true);
        },

        onTerminalRemoved: (sid, procId) => {
          setTerminals(prev => {
            const arr = prev[sid];
            if (!arr) return prev;
            return { ...prev, [sid]: arr.filter(t => t.procId !== procId) };
          });
          setActiveShellBySession(prev => (prev[sid] === procId ? (() => { const { [sid]: _drop, ...rest } = prev; return rest; })() : prev));
        },

        onTerminalExit: (sid, procId, code) => {
          setTerminals(prev => {
            const arr = prev[sid];
            if (!arr) return prev;
            return { ...prev, [sid]: arr.map(t => t.procId === procId ? { ...t, exitCode: code } : t) };
          });
          refreshGitModified();
        },

        onTodos: (sid, todos) => {
          setSessionStates(prev => {
            const s = prev[sid] || emptyLocalState();
            return { ...prev, [sid]: { ...s, todos } };
          });
        },

        // Sub-agent tasks (Claude SDK task_* events) for the Agents drawer.
        onTaskUpdate: (sid, task) => {
          setSessionStates(prev => {
            const s = prev[sid] || emptyLocalState();
            return { ...prev, [sid]: { ...s, tasks: { ...(s.tasks ?? {}), [task.taskId]: task } } };
          });
        },
        // A sub-agent's own text/thinking: never added to the chat list.
        onSubagentMessage: (sid, message) => publishSubagentMessage(sid, message),

        // Requirements snapshot — the server pushes one on every mutation and
        // around every check run. Opens the panel the first time a session
        // grows a target or a requirement, then leaves it to the user.
        onRequirements: (sid, snapshot) => {
          setSessionStates(prev => {
            const s = prev[sid] || emptyLocalState();
            const firstContent = !s.requirements
              && (!!snapshot.target || snapshot.requirements.length > 0);
            return {
              ...prev,
              [sid]: {
                ...s,
                requirements: snapshot,
                requirementsOpen: s.requirementsOpen || firstContent,
                // The server is authoritative about what is still running.
                requirementsRunning: snapshot.requirements
                  .filter(r => r.status === 'running')
                  .map(r => r.id),
              },
            };
          });
        },

        // The auto-approved indicator is now baked into the tool_use ChatMessage
        // itself (`autoApproved: true`) and rendered as a badge in the ToolBubble
        // header — no separate system message is created. The callback remains
        // for protocol compatibility but is a no-op.
        onAutoApproved: () => {},

        onSessionName: (sid, name) => {
          setSessions(prev => prev.map(s => s.id === sid && s.name.startsWith('Session ') ? { ...s, name } : s));
        },

        onInitInfo: (sid, info) => {
          setSessionStates(prev => {
            const s = prev[sid] || emptyLocalState();
            return { ...prev, [sid]: { ...s, initInfo: info } };
          });
          setSessions(prev => prev.map(s => s.id === sid ? {
            ...s,
            model: info.model || s.model,
          } : s));
        },

        onSupportedModels: (sid, models) => {
          setSessionStates(prev => {
            const s = prev[sid] || emptyLocalState();
            return { ...prev, [sid]: { ...s, supportedModels: models } };
          });
        },

        // Server-initiated "open file in editor" — triggered by the
        // in-process SDK tool `open_file_in_editor`. We read the file via
        // the bridge client and drop it into that session's side editor;
        // the user sees it when they switch to the tab.
        onOpenFile: async (sid, path, line) => {
          const client = clientRef.current;
          if (!client) return;
          const file = await client.readFile(path);
          if (!file) return;
          // Opens as a preview tab, coexisting with any other open resources.
          openFileInEditor(sid, file.path, file.content, line ?? undefined);
        },

        // Server-initiated "open mockup preview" — triggered by the
        // in-process SDK tools `mockup_write` / `mockup_edit`. Drops the
        // HTML into the side panel where it renders inside a sandboxed
        // iframe.
        onOpenMockup: (sid, name, html) => {
          updateLocalState(sid, s => ({
            ...s,
            openMockup: { name, html },
            lastMockup: { name, html },
            openTerminalId: null,
            diffView: null,
            // Resources coexist as tabs now: editor/browser tabs stay open.
          }));
          // A mockup was just filed under the session's resources.
          setResourcesRefresh(n => n + 1);
        },

        // Server-initiated "open browser preview" — triggered by the
        // `browser_open` SDK tool. `name` selects/creates a named tab
        // within the session's browsers map; multiple can co-exist.
        // `openSeq` bumps per-name on every broadcast so the panel's
        // open-effect re-fires even for retry-after-error on the same URL.
        onOpenBrowser: (sid, name, url, title, cookieJar) => {
          if (!name || !url) return;
          const t = title || name;
          const jar = cookieJar || 'default';
          const openSeq = Date.now();
          // Create (or re-point) the native view now, hidden, instead of when
          // the panel first mounts: the panel only mounts for the session on
          // screen, and until then the agent's browser_* calls found no view
          // at all. The panel later opens with this same `openSeq`, which is
          // a pure reattach — the page the agent left is what the user sees.
          openBackgroundBrowserPreview({ label: browserLabelFor(sid, name), url, title: t, cookieJar: jar, openSeq });
          // The browser opens as its own panel tab and coexists with any
          // file/mockup/terminal tabs already open — we only bump the focus
          // seq so the workspace reveals (activates) this browser's tab.
          updateLocalState(sid, s => ({
            ...s,
            browsers: {
              ...s.browsers,
              [name]: { url, title: t, openSeq, cookieJar: jar },
            },
            activeBrowserName: name,
            panelFocusTabId: 'browser:' + name,
            panelFocusSeq: s.panelFocusSeq + 1,
          }));
        },

        // Server-initiated "focus this preview" — emitted by action-style
        // browser_* SDK tools (click/hover/type/…) when the auto-focus
        // setting resolves true. Only act if the preview is open in this
        // session; never re-open a closed tab from this hint. Also clears
        // competing side panels so the user actually sees the browser
        // when the action lands.
        onFocusBrowser: (sid, name) => {
          if (!name) return;
          updateLocalState(sid, s => {
            if (!s.browsers[name]) return s;
            return {
              ...s,
              activeBrowserName: name,
              panelFocusTabId: 'browser:' + name,
              panelFocusSeq: s.panelFocusSeq + 1,
            };
          });
        },

        // Server-initiated close for a specific named preview. The other
        // tabs in this session keep running. If the closed one was active,
        // fall back to whatever's still open (or `null` to hide the panel).
        onCloseBrowser: (sid, name) => {
          if (!name) return;
          updateLocalState(sid, s => {
            if (!s.browsers[name]) return s;
            const { [name]: _gone, ...rest } = s.browsers;
            const remaining = Object.keys(rest);
            const nextActive = s.activeBrowserName === name
              ? (remaining[0] ?? null)
              : s.activeBrowserName;
            const { [name]: _gi, ...nextInspect } = s.browserInspect;
            return { ...s, browsers: rest, activeBrowserName: nextActive, browserInspect: nextInspect };
          });
        },

        // Bridge → Electron CDP request forwarding (browser_snapshot,
        // browser_click, etc.). The handler routes to `cdp_*` IPC and
        // replies via `client.respondBrowserRequest`. Non-Electron viewers
        // (browser, mobile PWA) have no `window.codiby` bridge and
        // return an explicit error so the bridge surfaces it to the model.
        // The handler reads `name` off the request payload and builds the
        // correct OS-level webview label internally.
        onBrowserRequest: handleBrowserCdpRequest(
          (sid, requestId, payload) => c.respondBrowserRequest(sid, requestId, payload),
        ),

        // Initial-load + server-pushed preferences. Sent as the first WS
        // message on connect (so tabOrder/groups are populated before the
        // sessions list arrives) and again whenever a server-side mutation
        // broadcasts an update (e.g. MCP tools creating a group or moving
        // sessions between groups). Session visibility (open/archived)
        // lives on each session, not in preferences.
        onKeybindings: (overrides) => setKbOverrides(overrides || {}),
        // Repaints the PR badge when the agent links a PR through ui_link_pr,
        // or when another window links one.
        onPrLinks: (links) => setPrLinks((links || {}) as Record<string, PrLink[]>),
        onPreferences: (prefs) => {
          setDefaultModelsByHost(prev => ({ ...prev, '': readDefaultModels(prefs) }));
          setDefaultPermissionModeByHost(prev => ({ ...prev, '': readDefaultPermissionMode(prefs) }));
          if (Array.isArray(prefs.tabOrder)) {
            setTabOrder(prefs.tabOrder as string[]);
          }
          if (prefs.tabGroups && typeof prefs.tabGroups === 'object') {
            setTabGroups(prefs.tabGroups as any);
          }
          if (prefs.tabGroupMap && typeof prefs.tabGroupMap === 'object') {
            setTabGroupMap(prefs.tabGroupMap as any);
          }
          if (Array.isArray(prefs.pinnedSessionIds)) {
            setPinnedSessionIds(new Set(prefs.pinnedSessionIds as string[]));
          }
          if (Array.isArray(prefs.boardBacklog)) {
            setBoardBacklog(new Set(prefs.boardBacklog as string[]));
          }
          setStoredProjects(parseStoredProjects(prefs.projects));
          const groupOrder = parseGroupOrder(prefs.groupOrder);
          if (groupOrder) {
            setGroupOrder(groupOrder);
          } else {
            // A server that has never stored an order adopts the one this
            // window kept in localStorage before the order moved server-side.
            const legacy = takeLegacyGroupOrder();
            if (legacy) {
              setGroupOrder(legacy);
              persistPrefs({ groupOrder: legacy });
            }
          }
          // Toggles + accents + global env vars are owned by preferencesSlice.
          hydratePreferences(prefs);
          if (prefs.shellRenames && typeof prefs.shellRenames === 'object') {
            setShellRenames(prefs.shellRenames as Record<string, Record<string, string>>);
          }
          if (typeof prefs.terminalsPanelHeight === 'number') {
            const h = prefs.terminalsPanelHeight;
            if (h > 80 && h < 4000) setTerminalsPanelHeight(h);
          }
        },

        /** A remote's own preferences. Only its groups are kept, in a slot of
         *  their own — they are folded into the sidebar for rendering and never
         *  reach `tabGroups`, which is what gets persisted locally. An empty
         *  blob means the remote was removed. */
        onRemotePreferences: (remoteId, prefs) => {
          setDefaultModelsByHost(prev => ({ ...prev, [remoteId]: readDefaultModels(prefs) }));
          setDefaultPermissionModeByHost(prev => ({ ...prev, [remoteId]: readDefaultPermissionMode(prefs) }));
          const tabGroups = (prefs.tabGroups as Record<string, TabGroupInfo> | undefined) ?? {};
          const tabGroupMap = (prefs.tabGroupMap as Record<string, string> | undefined) ?? {};
          setRemoteGroupPrefs(prev => {
            if (!Object.keys(tabGroups).length && !Object.keys(tabGroupMap).length) {
              if (!prev[remoteId]) return prev;
              const next = { ...prev };
              delete next[remoteId];
              return next;
            }
            return { ...prev, [remoteId]: { tabGroups, tabGroupMap } };
          });
        },
        /** The machines a session can be spawned on, for the composer's host
         *  selector. */
        onRemotes: (list) => setRemotes(list),
        onInboxItem: (item) => setInboxItems(prev => [item, ...prev.filter(i => i.id !== item.id)]),
        onInboxRemoved: (id) => setInboxItems(prev => prev.filter(i => i.id !== id)),
        onSlackStatus: (id, status) => setSlackConnections(prev => {
          if (status.state === 'off') { const { [id]: _gone, ...rest } = prev; return rest; }
          return { ...prev, [id]: status };
        }),
        // The Inbox's open conversation listens for these (Inbox.tsx).
        onSlackMessage: (ev) => window.dispatchEvent(new CustomEvent('codiby:slack-message', { detail: ev })),
        onSlackReaction: (ev) => window.dispatchEvent(new CustomEvent('codiby:slack-reaction', { detail: ev })),

        onRemoteStatus: (remoteId, status, lastError) => {
          setRemoteStatuses(prev => ({ ...prev, [remoteId]: { status, lastError } }));
        },

        // External trigger (e.g. the `codiby` CLI) wants the UI to switch
        // to a specific session. Reopen it if it was archived so the tab
        // is actually visible before we activate it. The server
        // broadcasts the updated session list, which flips our derived
        // archived/open sets.
        onFocusSession: (sid) => {
          if (archivedIdsRef.current.has(sid)) {
            clientRef.current?.unarchiveSession(sid).catch(() => {});
          }
          setActiveId(sid);
        },

        // Server broadcasts this after an in-place /clear (no archive, no
        // rename). Reset local message state so the chat renders empty.
        onSessionCleared: (sid) => {
          setSessionStates(prev => {
            if (!prev[sid]) return prev;
            const next = { ...prev };
            next[sid] = { ...emptyLocalState(), input: prev[sid]!.input };
            return next;
          });
        },

        // The socket peer decided this, not the page URL — it is the same fact
        // that decides whether the agent gets told to forward its dev servers.
        onWelcome: ({ viewerIsRemote }) => {
          setViewerIsRemote(viewerIsRemote);
        },

        onPublishedPorts: (sid, ports) => {
          setPublishedPorts(prev => ({ ...prev, [sid]: ports }));
        },

        onFileChanges: (sid, changes, root) => {
          // Re-emit on a window event so any interested pane (file tree,
          // activity indicator, …) can react without ChatApp owning a
          // dedicated piece of state. Lightweight pub/sub.
          window.dispatchEvent(new CustomEvent('file_changes', { detail: { sessionId: sid, changes, root } }));
        },
        onBranchChanged: (sid, branch) => {
          window.dispatchEvent(new CustomEvent('branch_changed', { detail: { sessionId: sid, branch } }));
        },
        onSessionActivity: (sid, activity) => {
          setSessionActivity(prev => {
            // Drop fully-idle sessions from the map so the badges disappear and
            // the object stays small.
            if (activity.childProcessCount === 0 && activity.listeningPorts.length === 0) {
              if (!prev[sid]) return prev;
              const next = { ...prev };
              delete next[sid];
              return next;
            }
            return { ...prev, [sid]: activity };
          });
        },

        onConnectionChange: (status) => {
          if (status === 'connected') {
            subscribedRef.current.clear();
            // Server pushes session list on connect — no need to request
          }
        },
      });

      clientRef.current = c;
      setClient(c);
    });

    return () => { cancelled = true; clientRef.current?.destroy(); };
  }, []);

  // Load PR links.
  useEffect(() => {
    async function loadPrLinks() {
      try {
        const base = await resolveServerUrl();
        const res = await fetch(`${base}/pr-links`);
        if (res.ok) setPrLinks(await res.json());
      } catch {}
    }
    loadPrLinks();
  }, []);

  // Stop a session's Claude process without removing it from the sidebar — it
  // becomes "not running" and can be resumed later. Optimistic.
  const handleStopInstance = useCallback((id: string) => {
    clientRef.current?.stopSession(id).catch(() => {});
    setSessions(prev => prev.map(s => s.id === id ? { ...s, runtime_status: 'stopped' } : s));
  }, []);

  // Track whether a plugin's <PluginDetailView /> wants right-panel space.
  useEffect(() => {
    const handler = (e: Event) => {
      const ev = e as CustomEvent<{ item: { itemId: string } | null }>;
      setPluginDetailOpen(!!ev.detail?.item);
    };
    window.addEventListener('codiby-code:linked-item-changed', handler as EventListener);
    return () => window.removeEventListener('codiby-code:linked-item-changed', handler as EventListener);
  }, []);

  // Reopen a mockup from its chat bubble's "Open in preview" bar. The bubble
  // can't reach the per-session state, so it fires this event; we route it to
  // the active session (the only one whose chat is visible).
  useEffect(() => {
    const handler = (e: Event) => {
      const ev = e as CustomEvent<{ name: string; html: string }>;
      if (!activeId || !ev.detail?.name || ev.detail.html == null) return;
      const { name, html } = ev.detail;
      updateLocalState(activeId, s => ({
        ...s,
        openMockup: { name, html },
        lastMockup: { name, html },
        openTerminalId: null,
        diffView: null,
      }));
    };
    window.addEventListener('codiby-code:open-mockup', handler as EventListener);
    return () => window.removeEventListener('codiby-code:open-mockup', handler as EventListener);
  }, [activeId, updateLocalState]);

  // A saved-snippet badge (Markdown.tsx) or a diffdoc caption / line number
  // (DiffDoc.tsx) in the chat was clicked. Read the file and open it read-only
  // in the preview pane of the active session, scrolled to `line` when given.
  useEffect(() => {
    const handler = async (e: Event) => {
      const ev = e as CustomEvent<{ path: string; line?: number }>;
      const path = ev.detail?.path;
      if (!activeId || !path || !clientRef.current) return;
      if (IMAGE_EXTS.has((path.split('.').pop() || '').toLowerCase())) {
        const dataUrl = await clientRef.current.readFileDataUrl(path);
        if (dataUrl) openFileInEditor(activeId, path, dataUrl, undefined, { image: true, readOnly: true, pin: true });
        return;
      }
      const file = await clientRef.current.readFile(path);
      if (file) openFileInEditor(activeId, path, file.content, ev.detail?.line, { readOnly: true, pin: true });
    };
    window.addEventListener('codiby-code:open-file', handler as EventListener);
    return () => window.removeEventListener('codiby-code:open-file', handler as EventListener);
  }, [activeId, openFileInEditor]);

  // An `explain` block asked something on the reader's behalf — a decision they
  // picked, or a step they want rewritten (dispatched from Explain.tsx). It is a
  // real turn to the model; it just doesn't draw as a bubble, because the text
  // carries an anchor and `groupMessages` routes it back into the block.
  useEffect(() => {
    const handler = (e: Event) => {
      const text = (e as CustomEvent<{ text: string }>).detail?.text;
      if (!activeId || !text || !clientRef.current) return;
      updateLocalState(activeId, s => ({
        ...s,
        messages: [...s.messages, { id: crypto.randomUUID(), role: 'user' as const, content: text, timestamp: Date.now() }],
        isStreaming: true, wasInterrupted: false, partialText: '', partialThinking: '',
      }));
      clientRef.current.sendMessage(activeId, text);
    };
    window.addEventListener('codiby-code:send-message', handler as EventListener);
    return () => window.removeEventListener('codiby-code:send-message', handler as EventListener);
  }, [activeId, updateLocalState]);

  // A session deep-link chip in the chat was clicked (dispatched from
  // Markdown.tsx). Route it to the session switcher via a ref so the mount-once
  // listener always calls the latest handler without re-subscribing each render.
  const openSessionByIdRef = useRef<(id: string) => void>(() => {});
  useEffect(() => {
    const handler = (e: Event) => {
      const ev = e as CustomEvent<{ sessionId: string }>;
      const id = ev.detail?.sessionId;
      if (id) openSessionByIdRef.current(id);
    };
    window.addEventListener('codiby-code:open-session', handler as EventListener);
    return () => window.removeEventListener('codiby-code:open-session', handler as EventListener);
  }, []);

  // Close PR dropdown on outside click + fetch PRs when opened
  useEffect(() => {
    if (!showPrDropdown) return;
    const handler = () => setShowPrDropdown(false);
    document.addEventListener('click', handler);
    // Fetch PRs for current session cwd
    const cwd = active.initInfo?.cwd;
    if (cwd && clientRef.current) {
      clientRef.current.listPullRequests(cwd).then(prs => setSessionPrs(prs)).catch(() => {});
    }
    return () => document.removeEventListener('click', handler);
  }, [showPrDropdown]);

  // Pinned-to-bottom autoscroll: only nudge to the latest message when the
  // user is already there. If they scrolled up to read history, leave them
  // alone — the floating "scroll to latest" button below re-engages the pin.
  const stickToBottomRef = useRef(true);
  // Last scroll offset, mirrored on every scroll so we can re-apply it after
  // the chat pane remounts (e.g. when a right-panel tab opens/closes).
  const lastScrollTopRef = useRef(0);
  const [showScrollDown, setShowScrollDown] = useState(false);

  const scrollToBottom = useCallback(() => {
    const el = scrollRef.current;
    if (!el) return;
    el.scrollTop = el.scrollHeight;
    stickToBottomRef.current = true;
    setShowScrollDown(false);
  }, []);

  const handleMessagesScroll = useCallback(() => {
    const el = scrollRef.current;
    if (!el) return;
    const distanceFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
    lastScrollTopRef.current = el.scrollTop;
    stickToBottomRef.current = distanceFromBottom < 80;
    setShowScrollDown(distanceFromBottom > 200);
  }, []);

  // Callback ref for the active session's scroll container. The PanelsWorkspace
  // engine remounts this subtree whenever a right-panel tab opens/closes (the
  // layout tree flips between a single panel and a split), which would reset
  // the scroll to the top. Restoring here — at attach time, after children are
  // committed so scrollHeight is valid — survives those remounts: snap to the
  // latest message if the user was pinned to the bottom, else re-apply their
  // last offset. useCallback keeps the ref stable so it only fires on real
  // (un)mounts, not every render.
  const attachScrollRef = useCallback((node: HTMLDivElement | null) => {
    scrollRef.current = node;
    if (!node) return;
    node.scrollTop = stickToBottomRef.current ? node.scrollHeight : lastScrollTopRef.current;
  }, []);

  const handleOpenTerminal = useCallback((id: string) => {
    const sid = activeId;
    if (sid) updateLocalState(sid, s => ({ ...s, openTerminalId: id, diffView: null }));
  }, [activeId, updateLocalState]);

  // Tell the bridge which tab is active so it can lazily boot that session's
  // Claude process if it hasn't been resumed yet. Idempotent — the server
  // ignores the message when the provider is already running.
  useEffect(() => {
    if (!activeId || isPendingSessionId(activeId)) return;
    clientRef.current?.notifyActiveTab(activeId);
    // First open of a tab subscribed without its history: load it now.
    if (clientRef.current && liteSubscribedRef.current.delete(activeId)) clientRef.current.hydrate(activeId);
  }, [activeId, client]);

  // Leaving a draft with nothing typed throws it away: it was never more than
  // a composer, and an empty row per "+" would pile up in the group.
  const draftLeftRef = useRef<string | null>(activeId);
  useEffect(() => {
    const prev = draftLeftRef.current;
    draftLeftRef.current = activeId;
    if (!prev || prev === activeId || !isDraftSessionId(prev) || launchingDraftIds.has(prev)) return;
    const st = sessionStates[prev];
    if (st && (st.input.trim() || st.pastedImages.length || st.attachedFiles?.length)) return;
    dropDraft(prev);
  }, [activeId]);

  // Drafts live in this browser only, so they survive a reload without any
  // host knowing about them. Restored once; saved on every change to a
  // draft or its text. One being created is left out: it's on its way to the
  // host, and a reload mid-create would otherwise send it twice.
  const draftsRestoredRef = useRef(false);
  useEffect(() => {
    if (draftsRestoredRef.current) return;
    draftsRestoredRef.current = true;
    // The rows themselves came back with the state's initial value; this
    // gives each its text.
    const saved = readStoredDrafts();
    if (!saved.length) return;
    setSessionStates(prev => ({
      ...prev,
      ...Object.fromEntries(saved.map(d => [d.session.id, { ...emptyLocalState(), input: d.input || '' }])),
    }));
  }, []);
  useEffect(() => {
    if (!draftsRestoredRef.current) return;
    // Until the restored text is in state, saving would write it back empty.
    if (pendingSessions.some(p => isDraftSessionId(p.id) && !sessionStates[p.id])) return;
    const drafts: StoredDraft[] = pendingSessions
      .filter(p => isDraftSessionId(p.id) && !launchingDraftIds.has(p.id) && (pendingGroupMap[p.id] || draftProjectMap[p.id]))
      .map(p => ({
        session: p, groupId: pendingGroupMap[p.id] ?? '', input: sessionStates[p.id]?.input ?? '',
        ...(draftProjectMap[p.id] ? { projectId: draftProjectMap[p.id] } : {}),
      }));
    const json = JSON.stringify(drafts);
    if (localStorage.getItem(DRAFTS_KEY) === json) return;
    if (drafts.length) localStorage.setItem(DRAFTS_KEY, json); else localStorage.removeItem(DRAFTS_KEY);
  }, [pendingSessions, pendingGroupMap, draftProjectMap, launchingDraftIds, sessionStates]);


  // Sync active session to URL hash. The hash is what lets a webview reload
  // restore the previously-selected session, so we must NOT strip it on
  // mount when activeId is still null — `onSessions` reads the hash later
  // to do the restore. Only strip after a real null transition (e.g. the
  // user closed the last tab).
  const prevActiveIdRef = useRef<string | null>(null);
  useEffect(() => {
    if (activeId) {
      window.history.replaceState(null, '', `#${activeId}`);
    } else if (prevActiveIdRef.current && window.location.hash) {
      window.history.replaceState(null, '', window.location.pathname + window.location.search);
    }
    prevActiveIdRef.current = activeId;
  }, [activeId]);

  const active = getState(activeId);
  const { openMockup, openPlan, diffView, editorFullWidth, reviewComments, reviewMode, reviewFiles, reviewIndex, todos, input } = active;
  // Each open file is its own editor panel tab. `openFile`/`editorDirty` are
  // derived from the *active* editor tab so the LSP/debugger/save/line-jump
  // code that reads them keeps working transparently (it always sees the
  // visible file). `content` is the saved baseline; live edits live in Monaco
  // + `liveBuffersRef`.
  const activeEditorTab = active.activeEditorPath
    ? active.editorTabs.find(t => t.path === active.activeEditorPath) ?? null
    : null;
  const openFile = activeEditorTab
    ? { path: activeEditorTab.path, content: activeEditorTab.content, line: activeEditorTab.line, column: activeEditorTab.column, readOnly: activeEditorTab.readOnly ?? false }
    : null;
  const editorDirty = activeEditorTab?.dirty ?? false;
  const anyEditorOpen = active.editorTabs.length > 0;
  const openTerminal = active.openTerminalId ? active.messages.find(m => m.id === active.openTerminalId && m.isTerminal) || null : null;
  // Derived browser-panel state: a tab is "shown" only when there's an active
  // name AND that name still has an entry. Each open browser is its own panel
  // tab, so the right panel exists when ANY browser is open.
  const browserOpen = !!active.activeBrowserName && !!active.browsers[active.activeBrowserName];
  const activeBrowser = browserOpen ? active.browsers[active.activeBrowserName as string] : null;
  const anyBrowserOpen = Object.keys(active.browsers).length > 0;
  // Per-session, like every other side panel: switching tabs must not carry
  // this session's PR into the next one.
  const openPR = active.openPR;
  const setOpenPR = (next: PRInfo | null) => {
    if (activeId) updateLocalState(activeId, s => ({ ...s, openPR: next }));
  };
  // Unified reveal request handed to the PanelsWorkspace: switch its active tab
  // to whatever was last opened/focused (editor or browser) whenever
  // `panelFocusSeq` bumps, so re-opening an already-open tab still surfaces it.
  const panelFocusReq = active.panelFocusTabId
    ? { tabId: active.panelFocusTabId, nonce: active.panelFocusSeq }
    : null;
  const hasRightPanel = anyEditorOpen || !!openMockup || anyBrowserOpen || !!openPlan || !!openTerminal || !!diffView || pluginDetailOpen || !!openPR;

  // ── Linked PRs ───────────────────────────────────────────────────────────
  // A session that shipped changes to two repositories carries one link per
  // repo, so this is a list. Writes are optimistic *and* broadcast by the
  // server (`pr_links`), which is what makes an agent's `ui_link_pr` land here
  // without a reload.
  const linkedPrs: PrLink[] = (activeId && prLinks[activeId]) || [];
  /** Mirrors the server's matching rule: a link with no `repo` (legacy, or a
   *  PR resolved without a GitHub remote) matches on number alone. */
  const samePrLink = (a: { prNumber: number; repo?: string }, b: { prNumber: number; repo?: string }) =>
    a.prNumber === b.prNumber && (!a.repo || !b.repo || a.repo.toLowerCase() === b.repo.toLowerCase());
  const persistPrLink = (link: PrLink) => {
    const sid = activeId!;
    setPrLinks(prev => ({ ...prev, [sid]: [...(prev[sid] || []).filter(l => !samePrLink(l, link)), link] }));
    resolveServerUrl().then(base =>
      fetch(`${base}/pr-link/${sid}`, {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(link),
      }).catch(() => {})
    );
  };
  /** Drop one link, or every link on the session when `link` is omitted. */
  const dropPrLink = (link?: PrLink) => {
    const sid = activeId!;
    setPrLinks(prev => {
      const next = { ...prev };
      const remaining = link ? (next[sid] || []).filter(l => !samePrLink(l, link)) : [];
      if (remaining.length) next[sid] = remaining;
      else delete next[sid];
      return next;
    });
    const query = link
      ? `?prNumber=${link.prNumber}${link.repo ? `&repo=${encodeURIComponent(link.repo)}` : ''}`
      : '';
    resolveServerUrl().then(base =>
      fetch(`${base}/pr-link/${sid}${query}`, { method: 'DELETE' }).catch(() => {})
    );
  };
  /** Open a link in the right-hand PR pane. `cwd` rides along so a PR from the
   *  session's *second* repo still resolves — `gh` runs where the PR lives. */
  const openLinkedPr = (link: PrLink) => {
    setOpenPR({
      number: link.prNumber, title: link.title, url: link.url,
      headRefName: link.headRefName, state: link.state, cwd: link.cwd,
    });
    if (activeId) updateLocalState(activeId, s => ({ ...s, diffView: null }));
    // Clear any active plugin detail view so the PR can take the right pane.
    window.dispatchEvent(new CustomEvent('codiby-code:linked-item-changed', { detail: { providerId: '', item: null } }));
  };
  // While the inline GroupComposer is mounted (a group is focused but no
  // session inside it is selected) the main pane belongs to the composer, so
  // the per-session PanelsWorkspace must NOT render — otherwise the browser's
  // native BrowserView / mockup iframe floats over the composer. Gating the
  // workspace render here also unmounts BrowserPanel, which hides the view.
  const rightPanelVisible = hasRightPanel && !selectedGroupId;

  // Tear down a browser preview completely: destroy the BrowserView and drop
  // its panel tab + per-name inspect/comment state. If the closed browser was
  // the focused one, fall back to whichever browser is still open (or null).
  const closeBrowserFully = useCallback((sid: string, name: string) => {
    tryInvokeNative('close_browser_preview', { label: browserLabelFor(sid, name) });
    updateLocalState(sid, s => {
      const { [name]: _alive, ...restBrowsers } = s.browsers;
      const { [name]: _ins, ...restInspect } = s.browserInspect;
      const { [name]: _cmt, ...restComments } = s.browserComments;
      const remaining = Object.keys(restBrowsers);
      const nextActive = s.activeBrowserName === name
        ? (remaining[0] ?? null)
        : s.activeBrowserName;
      return {
        ...s,
        browsers: restBrowsers,
        browserInspect: restInspect,
        browserComments: restComments,
        activeBrowserName: nextActive,
        editorFullWidth: nextActive == null ? false : s.editorFullWidth,
      };
    });
  }, [updateLocalState]);

  // Snap back to the bottom whenever the active session changes — each tab
  // should open on its latest message, regardless of where the previous tab
  // had been scrolled. Done via a ref so the streaming-content effect below
  // can read the new pin state synchronously on the same render.
  useEffect(() => {
    stickToBottomRef.current = true;
    setShowScrollDown(false);
  }, [activeId]);

  useLayoutEffect(() => {
    if (!stickToBottomRef.current) return;
    const el = scrollRef.current;
    if (!el) return;
    el.scrollTop = el.scrollHeight;
    // `active.messages` gets a fresh array reference on every stream delta
    // (upsertStreamingBlock returns a new array), so depending on the array
    // itself keeps the view pinned as the live block grows — the length alone
    // wouldn't change while a single block streams.
  }, [activeId, active.messages]);


  // The composer textarea autosizes via inline `style.height` set in its
  // onInput handler. Clearing the value programmatically (after send, /clear,
  // history nav reset, etc.) doesn't fire `input`, so a long sent message
  // would leave the box visibly tall. Reset the inline height back to the
  // single-row baseline whenever the controlled value goes empty.
  useLayoutEffect(() => {
    if (input !== '') return;
    const el = inputRef.current;
    if (!el) return;
    el.style.height = 'auto';
  }, [input]);

  // Probe opencode once the bridge client is ready. The endpoint is
  // cached on the server side, so future calls (or a refresh of the
  // app) hit the cache instantly. We persist the result in state so
  // the model picker and provider gating in the New Session modal can
  // consume it without re-fetching per render. Depend on `client`
  // (state) rather than `clientRef.current` (ref): refs don't trigger
  // a re-run when they change, so a ref-only dep would silently miss
  // the moment the client becomes available.
  useEffect(() => {
    if (!client) return;
    if (opencodeInfo !== null) return;
    let cancelled = false;
    client.getOpencodeInfo()
      .then(info => { if (!cancelled) setOpencodeInfo({ available: info.available, models: info.models || [] }); })
      .catch(() => { if (!cancelled) setOpencodeInfo({ available: false, models: [] }); });
    return () => { cancelled = true; };
  }, [client, opencodeInfo]);

  // Seed the active session's published ports. The `published_ports`
  // broadcast keeps them fresh afterwards, but it only fires on a change —
  // without this seed a session that already had forwards open before this
  // tab connected would show an empty chip.
  useEffect(() => {
    if (!client || !activeId) return;
    let cancelled = false;
    const sid = activeId;
    client.listPublishedPorts(sid)
      .then(ports => { if (!cancelled) setPublishedPorts(prev => ({ ...prev, [sid]: ports })); })
      .catch(() => {});
    return () => { cancelled = true; };
  }, [client, activeId, setPublishedPorts]);

  // Prime the global Claude model cache from the bridge on connect. The
  // live `supported_models` WS message keeps the per-session lists fresh;
  // this seed covers pickers that render before any session is alive
  // (project settings, the new-session modal).
  useEffect(() => {
    if (!client) return;
    let cancelled = false;
    client.getClaudeInfo()
      .then(info => { if (!cancelled) setClaudeModels(info.models || []); })
      .catch(() => {});
    return () => { cancelled = true; };
  }, [client]);

  // The same WS message that updates per-session state also reflects the
  // latest SDK snapshot. Mirror it into the shared list so modals refresh
  // without an extra HTTP round-trip.
  useEffect(() => {
    if (!activeId) return;
    const list = sessionStates[activeId]?.supportedModels;
    if (!list || list.length === 0) return;
    setClaudeModels(prev => {
      if (prev.length === list.length && prev.every((m, i) => m.id === list[i].id && m.label === list[i].label)) return prev;
      return list;
    });
  }, [activeId, sessionStates]);

  // Jump to line/column when they change (clicking search results, or a
  // go-to-definition landing in the already-active file).
  useEffect(() => {
    if (openFile?.line && editorRef.current) {
      const line = openFile.line;
      const column = openFile.column ?? 1;
      editorRef.current.revealPositionInCenter({ lineNumber: line, column });
      editorRef.current.setPosition({ lineNumber: line, column });
      editorRef.current.focus();
    }
  }, [openFile?.line, openFile?.column, openFile?.path]);

  // Scroll when permission request appears (with delay for Monaco to mount)
  useEffect(() => {
    if (active.permRequest) {
      const scrollPermIntoView = () => {
        if (permRequestRef.current) {
          permRequestRef.current.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
        } else {
          scrollToBottom();
        }
      };
      scrollPermIntoView();
      const t = setTimeout(scrollPermIntoView, 300);
      return () => clearTimeout(t);
    }
  }, [active.permRequest, scrollToBottom]);

  // Auto-open the plan side panel the first time we see an `ExitPlanMode`
  // permission request. We track `planRequestId` so re-renders (or the user
  // closing the panel mid-decision) don't pop it back open. New plan
  // proposals replace any prior comments — they're per-plan-instance.
  useEffect(() => {
    if (!activeId) return;
    const req = active.permRequest;
    if (!req || req.toolName !== 'ExitPlanMode') return;
    const content = typeof req.input.plan === 'string' ? req.input.plan as string : '';
    if (!content) return;
    if (active.planRequestId === req.requestId) return;
    const allowedPrompts = Array.isArray(req.input.allowedPrompts)
      ? req.input.allowedPrompts as { tool: string; prompt: string }[]
      : undefined;
    updateLocalState(activeId, s => ({
      ...s,
      openPlan: { content, allowedPrompts },
      lastPlan: { content, allowedPrompts },
      planComments: [],
      planRequestId: req.requestId,
      openMockup: null,
      openTerminalId: null,
      diffView: null,
    }));
  }, [activeId, active.permRequest, active.planRequestId]);

  // Re-fetch open file and git status when new messages arrive
  const msgLenRef = useRef(0);
  useEffect(() => {
    const len = active.messages.length;
    if (len === msgLenRef.current) return;
    msgLenRef.current = len;
    if (!client) return;
    // Debounce: wait a bit for rapid message bursts
    const t = setTimeout(() => {
      if (activeId) {
        const sid = activeId;
        // Refresh on-disk content for every open editor tab, but never clobber
        // a tab with unsaved edits.
        for (const tab of active.editorTabs) {
          if (tab.dirty) continue;
          const curPath = tab.path;
          const curContent = tab.content;
          client.readFile(curPath).then(file => {
            if (file && file.content !== curContent) {
              updateLocalState(sid, s => ({
                ...s,
                editorTabs: s.editorTabs.map(x => x.path === curPath && !x.dirty ? { ...x, content: file.content } : x),
              }));
            }
          }).catch(() => {});
        }
      }
      refreshGitModified();
    }, 1000);
    return () => clearTimeout(t);
  }, [active.messages.length]);

  // Live editor sync, driven by the session file watcher (real-time, disk-truth):
  //   • change → reload on-disk content into an open, non-dirty tab for that file
  //   • unlink → strike through the tab (mark deleted) but KEEP the buffer so the
  //              user can re-save (Cmd+S) to resurrect the file
  //   • add    → a previously-deleted open tab reappeared on disk: clear the
  //              strike and reload its content
  // Unsaved edits are never clobbered (a dirty tab is left alone until saved).
  useEffect(() => {
    const sid = activeId;
    if (!sid) return;

    // Push fresh on-disk content into a tab. If it's the visible editor, update
    // the live Monaco model in place (preserving cursor) so the change shows
    // immediately — Monaco is uncontrolled, so state alone wouldn't repaint it.
    const reload = (abs: string) => {
      const client = clientRef.current;
      if (!client) return;
      client.readFile(abs).then(file => {
        if (!file) return;
        delete liveBuffersRef.current[liveBufKey(sid, abs)];
        if (activeEditorPathRef.current === abs && editorRef.current) {
          const ed = editorRef.current;
          const model = ed.getModel();
          if (model && model.getValue() !== file.content) {
            const pos = ed.getPosition();
            externalEditRef.current = true;
            try { model.setValue(file.content); } finally { externalEditRef.current = false; }
            if (pos) ed.setPosition(pos);
          }
        }
        updateLocalState(sid, s => ({
          ...s,
          editorTabs: s.editorTabs.map(t => t.path === abs
            ? { ...t, content: file.content, dirty: false, deleted: false }
            : t),
        }));
      }).catch(() => {});
    };

    const handler = (e: Event) => {
      const detail = (e as CustomEvent<{ sessionId: string; changes: FileChange[]; root?: string | null }>).detail;
      if (!detail || detail.sessionId !== sid) return;
      const root = detail.root || explorerRootRef.current;
      if (!root) return;
      const tabs = editorTabsRef.current;
      for (const c of detail.changes) {
        if (c.isDir) continue;
        const abs = root.endsWith('/') ? root + c.path : root + '/' + c.path;
        const tab = tabs.find(t => t.path === abs);
        if (!tab) continue;
        if (c.kind === 'unlink') {
          updateLocalState(sid, s => ({
            ...s,
            editorTabs: s.editorTabs.map(t => t.path === abs ? { ...t, deleted: true } : t),
          }));
        } else if (c.kind === 'add' || c.kind === 'change') {
          // Reload when the file reappeared (was struck through) or when it
          // changed and the tab has no unsaved edits. Leave dirty tabs alone.
          if (tab.deleted || !tab.dirty) reload(abs);
        }
      }
    };
    window.addEventListener('file_changes', handler);
    return () => window.removeEventListener('file_changes', handler);
  }, [activeId, updateLocalState]);

  // Restart-on-MCP-change: RestartSuggestionBanner (rendered at the app root)
  // asks us to restart a session — we own the connected client, so we run it
  // here and report the outcome back to the banner.
  useEffect(() => {
    const handler = (e: Event) => {
      const sid = (e as CustomEvent<{ sessionId: string | null }>).detail?.sessionId;
      const client = clientRef.current;
      const done = (ok: boolean, error?: string) =>
        window.dispatchEvent(new CustomEvent('session_restart_done', { detail: { sessionId: sid ?? null, ok, error } }));
      if (!sid || !client) { done(false, 'Session not available'); return; }
      client.restartSession(sid)
        .then(() => done(true))
        .catch(err => done(false, err instanceof Error ? err.message : "Couldn't restart"));
    };
    window.addEventListener('request_session_restart', handler);
    return () => window.removeEventListener('request_session_restart', handler);
  }, []);

  const handleNewSession = () => {
    setSelectedGroupId(null);
    setShowNewSession(true);
  };

  /** Open the unbound New chat draft. */
  const handleNewSessionComposer = () => {
    if (layoutMode === 'focus') { handleNewSession(); return; }
    hideStandaloneEditor();
    setSelectedGroupId(null);
    setActiveNavView('sessions');
    setActiveId(null);
  };

  const handleToggleAutoGroup = (next: boolean) => setPreference('autoGroupSessions', next);
  const handleToggleGroupByWorktree = (next: boolean) => setPreference('groupSessionsByWorktree', next);
  const handleToggleAutoFocusBrowserOnAction = (next: boolean) => setPreference('autoFocusBrowserOnAction', next);
  const handleToggleInterruptOnSend = (next: boolean) => setPreference('interruptOnSend', next);
  const handleToggleColorChatBySession = (next: boolean) => setPreference('colorChatBySession', next);
  const handleToggleTintChatBackground = (next: boolean) => setPreference('tintChatBackground', next);

  const handleCreateSession = async (cwd: string, provider?: string, remoteId?: string | null) => {
    const c = clientRef.current;
    if (!c) return;
    try {
      const session = await c.createSession(cwd, { provider, remoteId });
      setActiveId(session.id);
      c.subscribe(session.id);
      subscribedRef.current.add(session.id);
      // Autogrouping runs server-side in POST /sessions; the updated tab
      // groups arrive via the next `preferences` broadcast.
    } catch (err) {
      // Creating on a remote whose tunnel is down now throws rather than
      // quietly booting the session here, so this is reachable — say so
      // instead of swallowing it and leaving the click looking ignored.
      console.error('[ChatApp] Failed to create session:', err);
    }
  };

  /** Focus a session the bridge just imported; it may not be in the list yet. */
  const handleCodexImported = (sessionId: string) => {
    const c = clientRef.current;
    if (!c) return;
    setActiveId(sessionId);
    setActiveNavView('sessions');
    if (!subscribedRef.current.has(sessionId)) {
      c.subscribe(sessionId);
      subscribedRef.current.add(sessionId);
    }
  };

  // In-flight "Show older" page fetches, keyed by session — a re-click while
  // a page is loading must not fetch the same slice twice.
  const olderFetchRef = useRef<Set<string>>(new Set());

  /** Pull the page of history older than `beforeSeq` from the server and
   *  prepend it to the session's local window. */
  const loadOlderMessages = async (sid: string, beforeSeq: number) => {
    const c = clientRef.current;
    if (!c || olderFetchRef.current.has(sid)) return;
    olderFetchRef.current.add(sid);
    try {
      const { messages } = await c.fetchOlderMessages(sid, beforeSeq, 200);
      if (messages.length) {
        setSessionStates(prev => {
          const s = prev[sid];
          if (!s) return prev;
          const have = new Set(s.messages.map(m => m.id));
          const fresh = messages.filter(m => !have.has(m.id));
          if (!fresh.length) return prev;
          return { ...prev, [sid]: { ...s, messages: [...fresh, ...s.messages] } };
        });
      }
    } catch {
      // Non-fatal — the button stays visible and a re-click retries.
    } finally {
      olderFetchRef.current.delete(sid);
    }
  };

  const handleSelectSession = async (id: string) => {
    // Optimistic sidebar rows have no server session behind them yet; the
    // creator focuses the real one as soon as the POST lands. A draft has
    // nothing behind it either, but it's a composer the user can go back to.
    if (isDraftSessionId(id)) {
      hideStandaloneEditor();
      setActiveNavView('sessions');
      setSelectedGroupId(null);
      setActiveId(id);
      return;
    }
    if (isPendingSessionId(id)) return;
    const prevId = activeId;
    setActiveId(id);
    // Clicking the already-active session still means "back to the chat".
    hideStandaloneEditor();
    // Clicking a session tab takes focus away from any group composer.
    setActiveNavView('sessions');
    setSelectedGroupId(null);
    setVisibleMessageCount(200);
    historyIdxRef.current = -1;
    historyDraftRef.current = '';

    const session = sessions.find(s => s.id === id);
    const c = clientRef.current;
    if (!session || !c) return;

    // Keep the old session subscribed so we still receive updates — but drop
    // any paged-back history beyond the window; it lives on the server and
    // pages back in on demand.
    if (prevId && prevId !== id) {
      setSessionStates(prev => {
        const ps = prev[prevId];
        if (!ps || ps.messages.length <= MESSAGE_WINDOW) return prev;
        return { ...prev, [prevId]: { ...ps, messages: trimMessageWindow(ps.messages, MESSAGE_WINDOW) } };
      });
    }

    // Selecting never boots a stopped provider: it starts when the user starts
    // typing (setInputForSession) or sends. History loads without it.
    const status = statuses[id];
    if (!status || status === 'disconnected') {
      c.subscribe(session.id);
      subscribedRef.current.add(session.id);
      c.getSessionState(id);
    } else {
      // Already subscribed — just request current state
      c.getSessionState(id);
    }
  };

  /** Locally flip a session's status in the in-memory list — used to give
   *  the UI an immediate response while the PATCH request to the server
   *  is in flight. The authoritative update arrives via the broadcast
   *  session list right after. We also bump updated_at so the just-
   *  archived session jumps to the top of the restore dropdown right
   *  away instead of waiting for the server roundtrip. */
  const setSessionStatusLocal = (id: string, status: 'open' | 'archived') => {
    const now = Date.now();
    statusOverridesRef.current.set(id, { status, until: now + 10_000 });
    setSessions(prev => prev.map(s => s.id === id ? { ...s, status, updated_at: now } : s));
  };

  /** Hide a session from the tab bar (status=archived). Server persists
   *  it; the broadcast session list flips our derived archived set. */
  const handleArchiveSession = (id: string) => {
    setSessionStatusLocal(id, 'archived');
    clientRef.current?.archiveSession(id).catch(() => {});
  };

  const [closingSessionId, setClosingSessionId] = useState<string | null>(null);
  const [unsavedClosePrompt, setUnsavedClosePrompt] = useState(false);

  const closeTab = (id: string) => {
    const c = clientRef.current;
    c?.unsubscribe(id);
    subscribedRef.current.delete(id);
    setSessionStates(prev => { const next = { ...prev }; delete next[id]; return next; });
    setSessionStatusLocal(id, 'archived');
    c?.archiveAndStopSession(id).catch(() => {});
    if (activeId === id) {
      const openSessions = sessions.filter(s => s.id !== id && s.status === 'open');
      setActiveId(openSessions.length > 0 ? openSessions[0]!.id : null);
    }
  };

  /** Archive every session in a group's subtree in one go. The group itself
   *  is left alone: with no open members the sidebar hides it, and reopening
   *  any archived member brings it back in its old place. */
  const handleArchiveGroup = (groupId: string) => {
    const scope = new Set([groupId, ...descendantGroupIds(sidebarGroups, groupId)]);
    const ids = orderedOpenSessions
      .filter(s => scope.has(sidebarGroupMap[s.id] ?? ''))
      .map(s => s.id);
    if (ids.length === 0) return;
    const c = clientRef.current;
    const archived = new Set(ids);
    for (const id of ids) {
      c?.unsubscribe(id);
      subscribedRef.current.delete(id);
      c?.archiveAndStopSession(id).catch(() => {});
    }
    const now = Date.now();
    for (const id of ids) statusOverridesRef.current.set(id, { status: 'archived', until: now + 10_000 });
    setSessionStates(prev => {
      const next = { ...prev };
      for (const id of ids) delete next[id];
      return next;
    });
    setSessions(prev => prev.map(s => archived.has(s.id) ? { ...s, status: 'archived', updated_at: now } : s));
    if (activeId && archived.has(activeId)) {
      const next = sessions.find(s => s.status === 'open' && !archived.has(s.id));
      setActiveId(next?.id ?? null);
    }
  };

  const handleCloseTab = (id: string) => {
    if (isDraftSessionId(id) && !launchingDraftIds.has(id)) { dropDraft(id); return; }
    if (isPendingSessionId(id)) return;
    const state = getState(id);
    const hasRunningProcesses = state.isStreaming ||
      state.messages.some(m => m.isTerminal && m.exitCode === undefined && m.terminalCommand);
    if (hasRunningProcesses) {
      setClosingSessionId(id);
    } else {
      closeTab(id);
    }
  };

  const confirmCloseTab = async () => {
    const id = closingSessionId;
    if (!id) return;
    setClosingSessionId(null);
    closeTab(id);
  };

  const [restoreSessionId, setRestoreSessionId] = useState<string | null>(null);
  const [restoreCommands, setRestoreCommands] = useState<string[]>([]);

  const handleReopenSession = (id: string) => {
    setSessionStatusLocal(id, 'open');
    clientRef.current?.unarchiveSession(id).catch(() => {});
    setActiveId(id);
    // Reconnect — note: this does NOT auto-spawn the provider; the server
    // boots it lazily when notifyActiveTab fires from the active-tab effect.
    const session = sessions.find(s => s.id === id);
    if (session && clientRef.current) {
      clientRef.current.subscribe(session.id);
      subscribedRef.current.add(session.id);
      clientRef.current.getSessionState(id);
      // Check for saved commands
      if (session.saved_commands && session.saved_commands.length > 0) {
        setRestoreSessionId(id);
        setRestoreCommands(session.saved_commands);
      }
    }
  };

  // Kept fresh each render so the mount-once `codiby-code:open-session` listener
  // always sees the current sessions/handlers. Reopens the target if archived,
  // otherwise just selects it.
  openSessionByIdRef.current = (id: string) => {
    const session = sessions.find(s => s.id === id);
    if (session?.status === 'archived') handleReopenSession(id);
    else void handleSelectSession(id);
  };

  /** Permanently delete a session — drops it from the registry, deletes
   *  history, and (when `opts.worktree`) removes the underlying git
   *  worktree. Also tidies up local prefs (groups, ordering, archived/closed
   *  buckets) so the on-disk prefs file doesn't keep dangling ids. */
  const handlePurgeSession = async (id: string, opts: { worktree?: boolean; keepFocus?: boolean } = {}) => {
    const c = clientRef.current;
    if (!c) return;
    try {
      await c.purgeSession(id, opts);
    } catch (err) {
      console.error('[ChatApp] Purge failed:', err);
      return;
    }
    // Local cleanup so the active tab moves elsewhere if the deleted session
    // was the focused one. Mirrors closeTab() but for the destructive path.
    // `keepFocus` is for the deferred ctrl-click path, which already moved
    // focus when the row disappeared — re-running it here from a closure that
    // is seconds stale would yank the user off whatever tab they picked since.
    if (activeId === id && !opts.keepFocus) {
      const remaining = sessions.filter(s => s.id !== id && s.status === 'open');
      setActiveId(remaining.length > 0 ? remaining[0]!.id : null);
    }
    setSessionStates(prev => { const next = { ...prev }; delete next[id]; return next; });
    subscribedRef.current.delete(id);
    setTabOrder(prev => prev.filter(x => x !== id));
    setTabGroupMap(prev => {
      if (!prev[id]) return prev;
      const next = { ...prev };
      delete next[id];
      persistPrefs({ tabGroupMap: next });
      return next;
    });
    // Note: server already broadcasts the updated session list via
    // broadcastSessionList(), so the UI will drop the row automatically.
  };

  /** `/clear` — archive the current chat under "Cleared: <name>" and replace
   *  the active tab with a freshly-spawned session at the same position
   *  (same tabOrder slot, same group). The fresh session inherits cwd, name,
   *  model, permissionMode, provider so the user sees no visible disruption
   *  beyond an empty conversation. The new session has its own claudeSessionId
   *  because handleCreateSession spawns a provider session with no resume id.
   *
   *  Special case: `main-session` (the Telegram bot's pseudo-tab) cannot be
   *  archived or replaced because the Telegram bridge holds the session id
   *  externally. Instead we ask the server to clear the chat history and
   *  reset the provider session id in place — the next inbound message
   *  starts a fresh Claude conversation under the same UI tab. */
  const clearSession = async (targetId: string) => {
    const c = clientRef.current;
    if (!c) return;
    const old = sessions.find(s => s.id === targetId);
    if (!old) return;

    if (targetId === 'main-session') {
      try {
        await c.clearSessionMessages(targetId);
        // Server broadcasts `session_cleared`; the onSessionCleared handler
        // empties the local state. The clear also stops the provider, but the
        // lazy-boot effect only fires when `activeId` changes — which it
        // doesn't on an in-place clear. Without this nudge the tab sits on
        // "Waiting for connection..." until the user switches tabs or sends a
        // message. Re-arm the lazy boot now so it reconnects immediately.
        c.notifyActiveTab(targetId);
      } catch (err) {
        console.error('[ChatApp] /clear main-session failed:', err);
      }
      return;
    }

    const cwd = getState(targetId).initInfo?.cwd || old.cwd || '/';
    const originalName = old.name;
    const inheritedModel = old.model ?? null;
    const inheritedPermissionMode = old.permission_mode || 'default';
    const inheritedProvider = old.provider || 'claude';
    const groupId = tabGroupMap[targetId];

    let fresh;
    try {
      fresh = await c.createSession(cwd, {
        name: originalName,
        model: inheritedModel,
        permissionMode: inheritedPermissionMode,
        provider: inheritedProvider,
      });
    } catch (err) {
      console.error('[ChatApp] /clear createSession failed:', err);
      return;
    }

    // Rename the old chat so the archived list shows it as "Cleared: …",
    // then stop its provider (history file stays on disk).
    c.updateSession(targetId, { name: `Cleared: ${originalName}` }).catch(() => {});
    c.unsubscribe(targetId);
    subscribedRef.current.delete(targetId);
    setSessionStates(prev => { const next = { ...prev }; delete next[targetId]; return next; });

    // Archive the previous session server-side (history kept, hidden from tabs).
    setSessionStatusLocal(targetId, 'archived');
    c.archiveAndStopSession(targetId).catch(() => {});

    setTabOrder(prev => {
      const next = [...prev];
      const idx = next.indexOf(targetId);
      if (idx === -1) next.push(fresh.id);
      else next[idx] = fresh.id;
      persistPrefs({ tabOrder: next });
      return next;
    });

    if (groupId) {
      setTabGroupMap(prev => {
        const next = { ...prev };
        delete next[targetId];
        next[fresh.id] = groupId;
        persistPrefs({ tabGroupMap: next });
        return next;
      });
    }

    setActiveId(fresh.id);
    c.subscribe(fresh.id);
    subscribedRef.current.add(fresh.id);
  };

  /** Switch an empty session to another provider. A provider can't change
   *  under a live session, so this spawns a fresh one in the same folder,
   *  group, host and tab slot, then purges the empty original — nothing was
   *  said in it, so there's nothing to keep. */
  const [switchingProviderId, setSwitchingProviderId] = useState<string | null>(null);
  const [switchHostError, setSwitchHostError] = useState<{ id: string; message: string } | null>(null);
  const switchEmptySessionProvider = (targetId: string, provider: string) => {
    if (isDraftSessionId(targetId)) {
      // A draft is only a picture of the session to create: change the picture.
      localStorage.setItem('claude-ui-last-provider', provider);
      patchDraft(targetId, { provider, model: null, effort: null });
      return;
    }
    void recreateEmptySession(targetId, { provider });
  };
  /** Points an empty session at another machine. The folder has to exist
   *  there — the same path on another host is usually a different checkout or
   *  none. A draft just records the pick; a real empty session is recreated. */
  const switchEmptySessionHost = async (targetId: string, remoteId: string | null) => {
    const isDraft = isDraftSessionId(targetId);
    const old = isDraft ? pendingSessions.find(s => s.id === targetId) : sessions.find(s => s.id === targetId);
    if (!old || (old.remoteId ?? null) === remoteId || switchingProviderId) return;
    setSwitchHostError(null);
    const cwd = getState(targetId).initInfo?.cwd || old.cwd;
    setSwitchingProviderId(targetId);
    const found = await hostWithFolder(cwd, [remoteId]);
    setSwitchingProviderId(null);
    if (found === undefined) {
      const host = remoteId ? remotes.find(r => r.id === remoteId)?.name || 'that host' : 'this machine';
      setSwitchHostError({ id: targetId, message: `${cwd} doesn't exist on ${host}` });
      return;
    }
    if (isDraft) {
      // Each host has its own default mode; an untouched draft follows it.
      const followsDefault = (old.permission_mode || 'default') === (defaultPermissionModeByHost[old.remoteId || ''] ?? 'default');
      patchDraft(targetId, {
        remoteId,
        ...(followsDefault ? { permission_mode: defaultPermissionModeByHost[remoteId || ''] ?? 'default' } : {}),
      });
      return;
    }
    await recreateEmptySession(targetId, { remoteId });
  };
  const recreateEmptySession = async (targetId: string, change: { provider?: string; remoteId?: string | null }) => {
    const c = clientRef.current;
    const old = sessions.find(s => s.id === targetId);
    if (!c || !old || switchingProviderId) return;
    const provider = change.provider ?? (old.provider || 'claude');
    const groupId = sidebarGroupMap[targetId];
    const remoteId = change.remoteId !== undefined
      ? change.remoteId
      : old.remoteId ?? (groupId ? remoteOfGroupKey(groupId) : null);
    if (provider === (old.provider || 'claude') && remoteId === (old.remoteId ?? null)) return;
    if (hasConversation(sessionStates[targetId]?.messages ?? [])) return;
    setSwitchingProviderId(targetId);
    try {
      const ownedHere = !!groupId && !isRemoteGroupKey(groupId);
      const fresh = await c.createSession(getState(targetId).initInfo?.cwd || old.cwd, {
        name: old.name,
        provider,
        // Each host has its own default mode; a move keeps the user's pick.
        permissionMode: old.permission_mode || defaultPermissionModeByHost[remoteId || ''] || 'default',
        groupId: ownedHere && !remoteId ? groupId : undefined,
        remoteId,
        deferStart: true,
      });
      if (change.provider) localStorage.setItem('claude-ui-last-provider', provider);
      setTabOrder(prev => {
        const idx = prev.indexOf(targetId);
        const next = idx === -1 ? [...prev, fresh.id] : prev.map(x => (x === targetId ? fresh.id : x));
        persistPrefs({ tabOrder: next });
        return next;
      });
      if (ownedHere) {
        setTabGroupMap(prev => {
          const next = { ...prev, [fresh.id]: groupId };
          delete next[targetId];
          persistPrefs({ tabGroupMap: next });
          return next;
        });
      }
      setActiveId(fresh.id);
      c.subscribe(fresh.id);
      subscribedRef.current.add(fresh.id);
      await handlePurgeSession(targetId, { keepFocus: true });
    } catch (err) {
      console.error('[ChatApp] Empty session switch failed:', err);
      if (change.remoteId !== undefined) {
        setSwitchHostError({ id: targetId, message: err instanceof Error ? err.message : String(err) });
      }
    } finally {
      setSwitchingProviderId(null);
    }
  };

  /** State for the right-click → "Delete…" confirmation modal. Holds the
   *  cwd / worktree flag synchronously and back-fills uncommitted-change
   *  count once `getGitModified` returns. */
  const [deleteSessionPrompt, setDeleteSessionPrompt] = useState<{
    id: string;
    name: string;
    cwd: string;
    isWorktree: boolean;
    /** undefined while the git scan is in flight, then a number. */
    modifiedCount: number | undefined;
    /** Checkbox state — defaults to true when isWorktree (matches user
     *  expectation that "delete the session" includes the working tree). */
    deleteWorktree: boolean;
    /** True while the purge request is in flight, used to disable buttons. */
    submitting: boolean;
  } | null>(null);

  const handleRequestDeleteSession = async (id: string) => {
    const session = sessions.find(s => s.id === id);
    if (!session) return;
    // Match server-side `looksLikeWorktree` so the checkbox only appears
    // for paths the server can actually clean up.
    const isWorktree = WORKTREE_CWD_LOOSE_RE.test(session.cwd);
    setDeleteSessionPrompt({
      id,
      name: session.name,
      cwd: session.cwd,
      isWorktree,
      modifiedCount: undefined,
      deleteWorktree: isWorktree,
      submitting: false,
    });
    // Async git status — only relevant when there's actually a worktree to
    // potentially destroy. Skip the network round-trip otherwise.
    if (isWorktree) {
      try {
        const modified = await clientRef.current?.getGitModified(session.cwd);
        setDeleteSessionPrompt(prev => prev && prev.id === id
          ? { ...prev, modifiedCount: modified?.length ?? 0 }
          : prev);
      } catch {
        setDeleteSessionPrompt(prev => prev && prev.id === id
          ? { ...prev, modifiedCount: 0 }
          : prev);
      }
    } else {
      setDeleteSessionPrompt(prev => prev && prev.id === id
        ? { ...prev, modifiedCount: 0 }
        : prev);
    }
  };

  const confirmDeleteSession = async () => {
    const prompt = deleteSessionPrompt;
    if (!prompt || prompt.submitting) return;
    setDeleteSessionPrompt({ ...prompt, submitting: true });
    await handlePurgeSession(prompt.id, { worktree: prompt.isWorktree && prompt.deleteWorktree });
    setDeleteSessionPrompt(null);
  };

  /** Ctrl/⌘-click on a tab's ✕ — delete with no confirmation modal. The purge
   *  is deferred for `UNDO_DELETE_WINDOW_MS` instead: the row disappears at
   *  once (filtered out of `orderedOpenSessions`) while the toast offers Undo,
   *  and only when the window drains does anything reach the server. That's
   *  what makes an un-confirmed delete of a worktree safe — the working tree is
   *  still on disk for the whole undo window. */
  const [pendingDeletes, setPendingDeletes] = useState<PendingSessionDelete[]>([]);
  const pendingDeleteIds = useMemo(() => new Set(pendingDeletes.map(p => p.id)), [pendingDeletes]);
  /** Live timers, keyed by session id, so Undo can cancel and "delete now" can
   *  pre-empt. A ref — these must survive re-renders without restarting. */
  const pendingDeleteTimers = useRef(new Map<string, ReturnType<typeof setTimeout>>());

  const handleQuickDeleteSession = (id: string) => {
    // `main-session` is the Telegram pseudo-tab; it has no registry row to purge.
    if (id === 'main-session' || pendingDeleteTimers.current.has(id)) return;
    const session = sessions.find(s => s.id === id);
    if (!session) return;
    // Same rule as the confirm modal: a session living in a worktree takes the
    // worktree with it, so ctrl-click and the dialog's default agree.
    const worktree = WORKTREE_CWD_LOOSE_RE.test(session.cwd);

    // Move focus off the row now — it vanishes on this frame, so waiting for
    // handlePurgeSession would leave the chat pane pointed at a hidden tab.
    if (activeId === id) {
      const next = sessions.find(s =>
        s.id !== id && s.status === 'open' && !pendingDeleteIds.has(s.id) && s.id !== 'main-session');
      setActiveId(next ? next.id : null);
    }

    setPendingDeletes(prev => [...prev, {
      id, name: session.name, worktree, windowMs: UNDO_DELETE_WINDOW_MS,
    }]);
    pendingDeleteTimers.current.set(id, setTimeout(() => {
      pendingDeleteTimers.current.delete(id);
      setPendingDeletes(prev => prev.filter(p => p.id !== id));
      void handlePurgeSession(id, { worktree, keepFocus: true });
    }, UNDO_DELETE_WINDOW_MS));

    // Back-fill the uncommitted-change count the modal would have shown. It
    // only sharpens the toast's wording, so a failed scan just stays quiet.
    if (worktree) {
      void clientRef.current?.getGitModified(session.cwd)
        .then(modified => setPendingDeletes(prev => prev.map(p =>
          p.id === id ? { ...p, modifiedCount: modified?.length ?? 0 } : p)))
        .catch(() => {});
    }
  };

  const undoQuickDelete = (id: string) => {
    const timer = pendingDeleteTimers.current.get(id);
    if (timer) clearTimeout(timer);
    pendingDeleteTimers.current.delete(id);
    setPendingDeletes(prev => prev.filter(p => p.id !== id));
  };

  /** Dismissing the toast means "stop waiting", not "cancel" — fire the purge
   *  immediately and drop the row. */
  const flushQuickDelete = (id: string) => {
    const pending = pendingDeletes.find(p => p.id === id);
    if (!pending) return;
    const timer = pendingDeleteTimers.current.get(id);
    if (timer) clearTimeout(timer);
    pendingDeleteTimers.current.delete(id);
    setPendingDeletes(prev => prev.filter(p => p.id !== id));
    void handlePurgeSession(id, { worktree: pending.worktree, keepFocus: true });
  };

  // A pending delete that never fired (window closed, hot reload) leaves the
  // session intact on the server — the safe direction for a destructive op.
  useEffect(() => () => {
    for (const timer of pendingDeleteTimers.current.values()) clearTimeout(timer);
    pendingDeleteTimers.current.clear();
  }, []);

  /** State for the group context-menu → "Delete group…" confirmation modal.
   *  Bulk-deletes every session in the group; worktrees are aggregated so the
   *  user gets a single uncommitted-changes summary and one checkbox. */
  const [deleteGroupPrompt, setDeleteGroupPrompt] = useState<{
    groupId: string;
    name: string;
    members: { id: string; name: string; cwd: string; isWorktree: boolean }[];
    /** Sum of uncommitted changes across all worktree members; undefined
     *  while the per-cwd git scans are still in flight. */
    modifiedCount: number | undefined;
    deleteWorktrees: boolean;
    submitting: boolean;
  } | null>(null);

  /** Plan produced by `GET /sessions/auto-group`, held while the user decides.
   *  `error` doubles as the empty/failed state so the dialog always says
   *  something rather than flashing open and shut. */
  const [autoGroupPrompt, setAutoGroupPrompt] = useState<{
    groups: { name: string; groupId: string | null; exists: boolean; sessionIds: string[] }[];
    moved: number;
    submitting: boolean;
    error?: string;
  } | null>(null);

  /** Ask the bridge what it would do. The rules and the git repo-root
   *  resolution live there, shared with the mobile client — the renderer only
   *  shows the plan and relays the confirmation. */
  /** Remote sessions with no folder in the merged sidebar. The local bridge
   *  only knows its own sessions, so the client names these for it. */
  const looseRemoteSessions = () => orderedOpenSessions
    .filter(s => s.remoteId && s.cwd && !sidebarGroupMap[s.id])
    .map(s => ({ id: s.id, cwd: s.cwd }));

  const handleAutoGroupSessions = async () => {
    const c = clientRef.current;
    if (!c) return;
    setAutoGroupPrompt({ groups: [], moved: 0, submitting: true });
    try {
      const plan = await c.autoGroupSessions(false, looseRemoteSessions());
      setAutoGroupPrompt({ ...plan, submitting: false });
    } catch (err) {
      setAutoGroupPrompt({ groups: [], moved: 0, submitting: false, error: String(err) });
    }
  };

  const confirmAutoGroup = async () => {
    const c = clientRef.current;
    const prompt = autoGroupPrompt;
    if (!c || !prompt || prompt.submitting || !prompt.moved) return;
    setAutoGroupPrompt({ ...prompt, submitting: true });
    try {
      // The bridge writes tabGroups + tabGroupMap in one go and broadcasts the
      // result, which is what refreshes the sidebar — no local mirroring here.
      await c.autoGroupSessions(true, looseRemoteSessions());
      setAutoGroupPrompt(null);
    } catch (err) {
      setAutoGroupPrompt({ ...prompt, submitting: false, error: String(err) });
    }
  };

  const handleRequestDeleteGroup = async (groupId: string) => {
    // The merged view, so a folder owned by a remote can be deleted too — its
    // groups never reach `tabGroups`, which is why this used to return here
    // and the menu entry did nothing at all.
    const grp = sidebarGroups[groupId];
    if (!grp) return;
    // Deleting a group takes its whole subtree with it, so the confirmation has
    // to account for every nested session, not just the direct members.
    const doomed = new Set([groupId, ...descendantGroupIds(sidebarGroups, groupId)]);
    const members = sessions
      .filter(s => doomed.has(sidebarGroupMap[s.id] ?? ''))
      .map(s => ({
        id: s.id,
        name: s.name,
        cwd: s.cwd,
        isWorktree: WORKTREE_CWD_LOOSE_RE.test(s.cwd),
      }));
    const anyWorktree = members.some(m => m.isWorktree);
    setDeleteGroupPrompt({
      groupId,
      name: grp.name,
      members,
      modifiedCount: anyWorktree ? undefined : 0,
      deleteWorktrees: anyWorktree,
      submitting: false,
    });
    if (anyWorktree && clientRef.current) {
      try {
        const counts = await Promise.all(
          members
            .filter(m => m.isWorktree)
            .map(async m => {
              try { return (await clientRef.current!.getGitModified(m.cwd))?.length ?? 0; }
              catch { return 0; }
            }),
        );
        const total = counts.reduce((a, b) => a + b, 0);
        setDeleteGroupPrompt(prev => prev && prev.groupId === groupId
          ? { ...prev, modifiedCount: total }
          : prev);
      } catch {
        setDeleteGroupPrompt(prev => prev && prev.groupId === groupId
          ? { ...prev, modifiedCount: 0 }
          : prev);
      }
    }
  };

  const confirmDeleteGroup = async () => {
    const prompt = deleteGroupPrompt;
    if (!prompt || prompt.submitting) return;
    setDeleteGroupPrompt({ ...prompt, submitting: true });
    // Purge each member sequentially so server-side worktree removals don't
    // race against shared parent-repo locks.
    for (const m of prompt.members) {
      await handlePurgeSession(m.id, { worktree: m.isWorktree && prompt.deleteWorktrees });
    }
    // A folder on another machine is that bridge's record: the members are
    // purged above (each call routes to its own host), and the folder itself
    // goes through the remote write.
    const remoteId = remoteOfGroupKey(prompt.groupId);
    if (remoteId) {
      await deleteRemoteGroup(remoteId, prompt.groupId);
      setDeleteGroupPrompt(null);
      return;
    }
    // The orphan-pruning effect will remove the now-empty group entries, but
    // drop the whole subtree eagerly so the menu/sidebar updates without
    // waiting for the tabGroupMap re-render.
    setTabGroups(prev => {
      if (!prev[prompt.groupId]) return prev;
      const doomed = new Set([prompt.groupId, ...descendantGroupIds(prev, prompt.groupId)]);
      const next = { ...prev };
      for (const id of doomed) delete next[id];
      persistPrefs({ tabGroups: next });
      return next;
    });
    setExpandedGroupIds(prev => {
      const doomed = new Set([prompt.groupId, ...descendantGroupIds(tabGroups, prompt.groupId)]);
      const next = new Set(prev);
      let changed = false;
      for (const id of doomed) if (next.delete(id)) changed = true;
      return changed ? next : prev;
    });
    setDeleteGroupPrompt(null);
  };

  const confirmRestore = () => {
    const id = restoreSessionId;
    const cmds = restoreCommands;
    setRestoreSessionId(null);
    setRestoreCommands([]);
    if (!id || !clientRef.current) return;
    const session = sessions.find(s => s.id === id);
    const cwd = getState(id).initInfo?.cwd || session?.cwd || '/';
    // Re-run each command as a terminal resource — it shows up in the dock
    // once the `terminal_created` broadcast lands.
    for (const command of cmds) {
      void clientRef.current!.createTerminal(id, { command, cwd });
    }
    // Clear saved commands on server
    clientRef.current.saveCommands(id, []);
  };

  const dismissRestore = () => {
    const id = restoreSessionId;
    setRestoreSessionId(null);
    setRestoreCommands([]);
    if (id && clientRef.current) {
      clientRef.current.saveCommands(id, []);
    }
  };

  const handleResumeSession = async (id: string) => {
    const c = clientRef.current;
    if (!c) return;
    try {
      const updated = await c.resumeSession(id);
      setSessions(prev => prev.map(s => s.id === id ? updated : s));
      c.subscribe(updated.id);
      subscribedRef.current.add(updated.id);
      setActiveId(id);
    } catch {}
  };

  const handleRenameSession = async (id: string, name: string) => {
    const c = clientRef.current;
    if (!c || isPendingSessionId(id)) return;
    try {
      const updated = await c.renameSession(id, name);
      setSessions(prev => prev.map(s => s.id === id ? updated : s));
    } catch {}
  };

  // Per-session `codeBlock → badge` substitutions registered by the composer
  // when a large paste is offloaded to a file. Consumed (and cleared) on send.
  const snippetMapRef = useRef<Record<string, { block: string; badge: string }[]>>({});

  // Bring an offline session back to life so a just-staged message gets
  // flushed on reconnect — without the user having to switch tabs and back.
  // Resumes a stopped process; otherwise just (re)subscribes. Mirrors the
  // resume logic in handleSelectSession.
  const reviveSession = async (id: string) => {
    const c = clientRef.current;
    const session = sessions.find(s => s.id === id);
    if (!c || !session) return;
    try {
      if (session.runtime_status === 'stopped') {
        const updated = await c.resumeSession(id);
        setSessions(prev => prev.map(s => s.id === id ? updated : s));
        c.subscribe(updated.id);
        subscribedRef.current.add(updated.id);
        c.getSessionState(id);
      } else {
        c.subscribe(id);
        subscribedRef.current.add(id);
        c.getSessionState(id);
      }
    } catch (e) {
      console.error('[send] revive failed:', e);
    }
  };

  const handleSend = (sid: string | null = activeId) => {
    // The draft stays put and moves to the real session once it exists.
    if (!sid || !clientRef.current || (isPendingSessionId(sid) && !isDraftSessionId(sid))) return;
    const state = getState(sid);
    let text = state.input.trim();
    // Swap any file-backed code blocks (large pastes) for their reference badge:
    // the composer shows the full block, but the agent receives the file path.
    const snippetMaps = snippetMapRef.current[sid];
    if (snippetMaps && snippetMaps.length) {
      for (const m of snippetMaps) text = text.split(m.block).join(m.badge);
      snippetMapRef.current[sid] = [];
    }
    // Dropped files travel as path badges; the server grants the agent read
    // access to every linked path when the message arrives.
    const attachedFiles = state.attachedFiles ?? [];
    if (attachedFiles.length && !text.startsWith('>')) {
      text = [text, attachedFiles.map(f => f.badge).join('\n')].filter(Boolean).join('\n\n');
    }
    const sessionPastedImages = state.pastedImages;
    // Quotes with notes are a message on their own, even with an empty composer.
    const hasNotes = (state.replies ?? []).some(r => r.note?.trim());
    if (!text && sessionPastedImages.length === 0 && !hasNotes) return;

    // A group's draft: this message is what creates the session.
    if (isDraftSessionId(sid)) {
      void launchDraft(sid, text, sessionPastedImages.length
        ? sessionPastedImages.map(({ media_type, data }) => ({ media_type, data }))
        : undefined);
      return;
    }

    const session = sessions.find(s => s.id === sid);

    // Push to per-session input history
    if (text) {
      setSessionStates(prev => {
        const s = prev[sid] || emptyLocalState();
        const hist = [...s.inputHistory, text];
        if (hist.length > 100) hist.shift();
        return { ...prev, [sid]: { ...s, inputHistory: hist } };
      });
      // History refs are shared — they track navigation for whichever pane's
      // textarea last submitted, which is fine because nav is keyboard-driven
      // and only one textarea can be focused at a time.
      historyIdxRef.current = -1;
      historyDraftRef.current = '';
    }

    if (text === '/restart') {
      setInputForSession(sid, '');
      const messageId = crypto.randomUUID();
      // Every update reuses the first report's anchor, so the note stays where
      // `/restart` was typed while the restart's own messages land below it.
      const report = (content: string) => updateLocalState(sid, s => ({
        ...s,
        messages: [...s.messages.filter(m => m.id !== messageId), {
          id: messageId, role: 'system', content, timestamp: Date.now(),
          afterSeq: s.messages.find(m => m.id === messageId)?.afterSeq ?? lastSeq(s.messages),
        }],
      }));
      report('Restarting session…');
      void clientRef.current.restartSession(sid).then(
        () => report('Session restarted. Conversation preserved; configuration reloaded.'),
        error => report(`Could not restart session: ${error instanceof Error ? error.message : String(error)}`),
      );
      return;
    }

    // `/default [model|clear]`: the default model for this session's provider,
    // stored on the bridge that runs the session. Sessions left on "Default"
    // switch to it right away; ones with an explicit pick keep theirs.
    const defaultMatch = text.match(/^\/default(?:\s+([\s\S]+))?$/);
    if (defaultMatch && session) {
      setInputForSession(sid, '');
      const report = (content: string) => updateLocalState(sid, s => ({
        ...s,
        messages: [...s.messages, {
          id: crypto.randomUUID(), role: 'system', content, timestamp: Date.now(), afterSeq: lastSeq(s.messages),
        }],
      }));
      const provider = session.provider || 'claude';
      const hostKey = session.remoteId || '';
      const current = defaultModelsByHost[hostKey] ?? {};
      const arg = defaultMatch[1]?.trim() || '';
      void (async () => {
        const choices: ModelChoice[] = provider === 'opencode'
          ? (opencodeInfo?.models ?? [])
          : provider === 'codex'
            ? (await clientRef.current?.getCodexInfo(session.remoteId).catch(() => null))?.models ?? []
            : (state.supportedModels?.length ? state.supportedModels : claudeModels);
        if (!arg) {
          const label = defaultModelLabel(current[provider], choices);
          report(current[provider]
            ? `Default model for ${provider}: ${label}\nUsage: /default <model> · /default clear`
            : `No default model set for ${provider}${label ? ` (provider default: ${label})` : ''}.\nUsage: /default <model>`);
          return;
        }
        const clear = /^(clear|reset|none|default)$/i.test(arg);
        const model = clear ? null : resolveModelArg(arg, choices);
        const next = { ...current };
        if (model) next[provider] = model; else delete next[provider];
        setDefaultModelsByHost(prev => ({ ...prev, [hostKey]: next }));
        try {
          const ok = session.remoteId
            ? await clientRef.current!.updateRemotePreferences(session.remoteId, { defaultModels: next })
            : await clientRef.current!.updatePreferences({ defaultModels: next });
          if (!ok) throw new Error('the bridge rejected the change');
        } catch (error) {
          setDefaultModelsByHost(prev => ({ ...prev, [hostKey]: current }));
          report(`Could not save default model: ${error instanceof Error ? error.message : String(error)}`);
          return;
        }
        const label = model ? defaultModelLabel(model, choices) : null;
        report(model
          ? `Default model for ${provider} set to ${label}.${session.model ? ` This session stays on ${session.model}; pick "Default" to follow it.` : ''}`
          : `Default model for ${provider} cleared; the provider picks again.`);
      })();
      return;
    }

    // Client-side `/clear`: archive the current chat under "Cleared: …" and
    // replace the active tab with a fresh session in the same slot. Never
    // sent to Claude. Lives above /terminal so a future SDK-side `/clear`
    // can't override it.
    if (text === '/clear') {
      setInputForSession(sid, '');
      clearSession(sid);
      return;
    }

    // Interactive PTY terminal: /terminal [initial cmd]   or   /t [initial cmd]
    // Client-side only — never sent to Claude. Creates a terminal resource via
    // the CRUD endpoint; the dock adds it when the `terminal_created` broadcast
    // arrives (see onTerminalCreated), never optimistically.
    const slashTermMatch = text.match(/^\/(terminal|t)(?:\s+([\s\S]*))?$/);
    if (slashTermMatch) {
      const initialCmd = slashTermMatch[2]?.trim() || '';
      const cwd = state.initInfo?.cwd || session?.cwd || '/';
      void clientRef.current?.createTerminal(sid, { command: initialCmd || undefined, cwd });
      setInputForSession(sid, '');
      return;
    }

    // Terminal command: > command  — same terminal-resource path as /terminal.
    if (text.startsWith('>')) {
      const command = text.slice(1).trim();
      if (!command) return;
      const cwd = state.initInfo?.cwd || session?.cwd || '/';
      void clientRef.current?.createTerminal(sid, { command, cwd });
      setInputForSession(sid, '');
      return;
    }

    const images = sessionPastedImages.length > 0 ? sessionPastedImages.map(({ media_type, data }) => ({ media_type, data })) : undefined;

    // If a permission/AskUserQuestion is pending, sending a new message means
    // the user wants to redirect — auto-deny the pending tool so the agent
    // unblocks and consumes the new message instead of staying parked.
    if (state.permRequest) {
      clientRef.current.respondToPermission(sid, state.permRequest.requestId, false);
      updateLocalState(sid, s => ({ ...s, permRequest: null }));
    }

    const effectiveText = withReplies(text || ' ', state.replies ?? []);
    updateLocalState(sid, s => ({ ...s, replies: [] }));

    // Session closed (remote bridge offline / runtime stopped): stage the
    // message locally with a "sending" loader instead of dropping it. The
    // flush effect ships it once the session reconnects; a timeout flips it to
    // "not delivered" with a Retry button if reconnection doesn't happen.
    const sessionStatus = statuses[sid] || 'disconnected';
    if (sessionStatus !== 'connected') {
      const msgId = crypto.randomUUID();
      const stagedMsg = {
        id: msgId,
        role: 'user' as const,
        content: effectiveText,
        timestamp: Date.now(),
        images: images?.map(img => ({ media_type: img.media_type, data: img.data })),
        deliveryStatus: 'sending' as const,
      };
      updateLocalState(sid, s => ({ ...s, messages: [...s.messages, stagedMsg] }));
      setInputForSession(sid, '');
      clearDraftAttachments(sid);
      beginDelivery(sid, msgId);
      // Kick a resume/reconnect so the staged message ships on its own — a
      // stopped session would otherwise sit at "sending" until refocused.
      void reviveSession(sid);
      return;
    }

    const streamingNow = state.isStreaming;
    if (streamingNow) {
      const pendingId = crypto.randomUUID();
      const pendingMsg = {
        id: pendingId,
        role: 'user' as const,
        content: effectiveText,
        timestamp: Date.now(),
        images: images?.map(img => ({ media_type: img.media_type, data: img.data })),
        isPending: true,
      };
      if (interruptOnSend) {
        // Barge-in mode: cancel the in-flight turn and stage this message
        // as the sole pending item. The drain effect fires on the
        // streaming→idle transition the interrupt causes, pops this entry,
        // and ships it. Any messages that were already queued get dropped
        // — "interrupt" implies discarding the rest of the lineup too.
        clientRef.current.interrupt(sid);
        updateLocalState(sid, s => ({
          ...s,
          isStreaming: false,
          // Freeze whatever streamed before the barge-in in place, then append
          // the new user message at the end. The frozen thinking/text keeps its
          // slot in the timeline — it never re-anchors to the bottom — and the
          // new message sits below it.
          messages: [...freezeStreaming(s.messages).filter(m => !m.isPending), pendingMsg],
          pendingMessages: [{ id: pendingId, text: effectiveText, images }],
        }));
      } else {
        // Queue mode: append behind any other pending messages.
        updateLocalState(sid, s => ({
          ...s,
          messages: [...s.messages, pendingMsg],
          pendingMessages: [
            ...s.pendingMessages,
            { id: pendingId, text: effectiveText, images },
          ],
        }));
      }
      setInputForSession(sid, '');
      clearDraftAttachments(sid);
      return;
    }

    const userMsg = {
      id: crypto.randomUUID(),
      role: 'user' as const,
      content: effectiveText,
      timestamp: Date.now(),
      images: images?.map(img => ({ media_type: img.media_type, data: img.data })),
    };
    updateLocalState(sid, s => ({
      ...s,
      // Retire the adoption marker on any frozen preview before the new turn
      // starts: its permanent copy landed (or never will) within a beat of
      // the interrupt, and leaving the flag set would let a future assistant
      // message with a matching prefix get swallowed into an old slot.
      messages: [
        ...s.messages.map(m => (m.placeholder && !m.streaming ? { ...m, placeholder: undefined } : m)),
        userMsg,
      ],
      isStreaming: true,
      wasInterrupted: false,
      partialText: '',
      partialThinking: '',
    }));
    setInputForSession(sid, '');
    clearDraftAttachments(sid);
    clientRef.current.sendMessage(sid, effectiveText, images);
  };

  const handlePermission = (requestId: string, allow: boolean, updatedInput?: Record<string, unknown>) => {
    if (!activeId || !clientRef.current) return;
    clientRef.current.respondToPermission(activeId, requestId, allow, updatedInput);
    updateLocalState(activeId, s => ({ ...s, permRequest: null }));
  };

  const handleInterrupt = (sid: string | null = activeId) => {
    if (!sid || !clientRef.current) return;
    clientRef.current.interrupt(sid);
    updateLocalState(sid, s => ({
      ...s,
      isStreaming: false,
      pendingMessages: [],
      // Freeze the in-flight block in place (keep what streamed so far) and
      // strip the queued bubbles — Stop is a definite cancellation, so we don't
      // want them to keep sitting there.
      messages: freezeStreaming(s.messages).filter(m => !m.isPending),
    }));
  };

  const removePendingMessage = useCallback((sessionId: string, pendingId: string) => {
    updateLocalState(sessionId, s => ({
      ...s,
      pendingMessages: s.pendingMessages.filter(p => p.id !== pendingId),
      messages: s.messages.filter(m => m.id !== pendingId),
    }));
  }, [updateLocalState]);

  // ── Offline message delivery ──────────────────────────────────────────────
  // Messages composed while a session is closed are staged with
  // `deliveryStatus: 'sending'`. We nudge the server to (re)establish the
  // session and arm a timeout that flips the bubble to 'failed' (Retry button)
  // if it doesn't reconnect in time. The flush effect below ships the message
  // once the session's status flips to 'connected'.
  const DELIVERY_TIMEOUT_MS = 20_000;
  const deliveryTimersRef = useRef<Record<string, ReturnType<typeof setTimeout>>>({});

  const beginDelivery = useCallback((sessionId: string, msgId: string) => {
    // Prompt the server to bring the (remote) session back up. `subscribe` is
    // idempotent and triggers tunnel acquire + a fresh status broadcast.
    clientRef.current?.subscribe(sessionId);
    const existing = deliveryTimersRef.current[msgId];
    if (existing) clearTimeout(existing);
    deliveryTimersRef.current[msgId] = setTimeout(() => {
      delete deliveryTimersRef.current[msgId];
      updateLocalState(sessionId, s => ({
        ...s,
        messages: s.messages.map(m =>
          m.id === msgId && m.deliveryStatus === 'sending'
            ? { ...m, deliveryStatus: 'failed' as const }
            : m
        ),
      }));
    }, DELIVERY_TIMEOUT_MS);
  }, [updateLocalState]);

  const retryDelivery = useCallback((sessionId: string, msgId: string) => {
    updateLocalState(sessionId, s => ({
      ...s,
      messages: s.messages.map(m =>
        m.id === msgId ? { ...m, deliveryStatus: 'sending' as const, timestamp: Date.now() } : m
      ),
    }));
    beginDelivery(sessionId, msgId);
  }, [updateLocalState, beginDelivery]);

  /** Give up on a message that never reached the session. The flush effect
   *  ships straight from `messages`, so dropping it there is the whole cancel. */
  const cancelDelivery = useCallback((sessionId: string, msgId: string) => {
    const timer = deliveryTimersRef.current[msgId];
    if (timer) { clearTimeout(timer); delete deliveryTimersRef.current[msgId]; }
    updateLocalState(sessionId, s => ({ ...s, messages: s.messages.filter(m => m.id !== msgId) }));
  }, [updateLocalState]);

  // Clear any armed delivery timers on unmount.
  useEffect(() => () => {
    for (const t of Object.values(deliveryTimersRef.current)) clearTimeout(t);
    deliveryTimersRef.current = {};
  }, []);

  // Drain queued messages on streaming → idle transition. Each session keeps
  // its own queue; when its turn completes we pop the head, flip the
  // matching message bubble out of `isPending`, and ship it. Loop continues
  // naturally on the next streaming→idle transition.
  const lastStreamingRef = useRef<Record<string, boolean>>({});
  useEffect(() => {
    const client = clientRef.current;
    if (!client) return;
    for (const [sid, state] of Object.entries(sessionStates)) {
      const wasStreaming = lastStreamingRef.current[sid] ?? false;
      const isStreaming = !!state.isStreaming;
      if (wasStreaming && !isStreaming && state.pendingMessages.length > 0) {
        const [next, ...rest] = state.pendingMessages;
        if (!next) continue;
        updateLocalState(sid, s => ({
          ...s,
          messages: s.messages.map(m =>
            m.id === next.id ? { ...m, isPending: false, timestamp: Date.now() } : m
          ),
          isStreaming: true,
          wasInterrupted: false,
          partialText: '',
          partialThinking: '',
          pendingMessages: rest,
        }));
        client.sendMessage(sid, next.text, next.images);
        // Reflect the new streaming state immediately so the next render's
        // diff doesn't see a false→true→false flicker that re-fires drain.
        lastStreamingRef.current[sid] = true;
        continue;
      }
      lastStreamingRef.current[sid] = isStreaming;
    }
  }, [sessionStates, updateLocalState]);

  // Flush staged offline messages once a session reconnects. We ship the
  // earliest `deliveryStatus: 'sending'` message when the session is connected
  // and idle; the next one flushes after that turn completes (status flips back
  // to connected with isStreaming false), so a backlog drains one turn at a
  // time. Also covers the Retry path, which re-marks a failed message as
  // 'sending' while already connected.
  useEffect(() => {
    const client = clientRef.current;
    if (!client) return;
    for (const [sid, state] of Object.entries(sessionStates)) {
      if (statuses[sid] !== 'connected' || state.isStreaming) continue;
      const next = state.messages.find(m => m.deliveryStatus === 'sending');
      if (!next) continue;
      const timer = deliveryTimersRef.current[next.id];
      if (timer) { clearTimeout(timer); delete deliveryTimersRef.current[next.id]; }
      updateLocalState(sid, s => ({
        ...s,
        messages: s.messages.map(m =>
          m.id === next.id ? { ...m, deliveryStatus: undefined, timestamp: Date.now() } : m
        ),
        isStreaming: true,
        wasInterrupted: false,
        partialText: '',
        partialThinking: '',
      }));
      client.sendMessage(sid, next.content, next.images);
    }
  }, [statuses, sessionStates, updateLocalState]);

  const contentRef = useRef<HTMLDivElement>(null);
  const termPanelRef = useRef<HTMLPreElement>(null);

  // Auto-scroll terminal panel to bottom
  useEffect(() => {
    if (!termPanelRef.current || !openTerminal) return;
    const el = termPanelRef.current;
    const raf = requestAnimationFrame(() => {
      el.scrollTop = el.scrollHeight;
    });
    return () => cancelAnimationFrame(raf);
  }, [openTerminal?.content]);

  const handleFileOpen = async (path: string, line?: number) => {
    if (!client || !activeId) return;
    // Image files open in a dedicated preview tab rather than the text editor —
    // their bytes are binary and Monaco would only show garbage.
    if (IMAGE_EXTS.has((path.split('.').pop() || '').toLowerCase())) {
      const dataUrl = await client.readFileDataUrl(path);
      if (!dataUrl) return;
      const contentWidth = contentRef.current?.offsetWidth ?? 1200;
      if (contentWidth < 800) updateLocalState(activeId, s => ({ ...s, editorFullWidth: true }));
      openFileInEditor(activeId, path, dataUrl, undefined, { image: true, readOnly: true });
      return;
    }
    const file = await client.readFile(path);
    if (!file) return;
    // Opens as a preview tab. If the content area is too narrow for a split
    // view, open the editor fullscreen.
    const contentWidth = contentRef.current?.offsetWidth ?? 1200;
    if (contentWidth < 800) updateLocalState(activeId, s => ({ ...s, editorFullWidth: true }));
    openFileInEditor(activeId, file.path, file.content, line);
  };

  const handleFileDiff = async (path: string) => {
    if (!client || !activeId) return;
    // A changed image opens in the image preview tab — a text diff is
    // meaningless for binary, so show the current version visually instead.
    if (IMAGE_EXTS.has((path.split('.').pop() || '').toLowerCase())) { handleFileOpen(path); return; }
    const sid = activeId;
    const base = changesCompareRef.current === 'vs-main' ? baseBranchRef.current : null;
    const [file, original] = await Promise.all([
      client.readFile(path),
      client.readFileOriginal(path, base),
    ]);
    if (file) {
      updateLocalState(sid, s => ({ ...s, openTerminalId: null, diffView: { path, original, modified: file.content } }));
    }
  };

  const handleFileDiffFullView = async (path: string) => {
    if (!client || !activeId) return;
    if (IMAGE_EXTS.has((path.split('.').pop() || '').toLowerCase())) {
      handleFileOpen(path);
      updateLocalState(activeId, s => ({ ...s, editorFullWidth: !s.editorFullWidth }));
      return;
    }
    const sid = activeId;
    const base = changesCompareRef.current === 'vs-main' ? baseBranchRef.current : null;
    const [file, original] = await Promise.all([
      client.readFile(path),
      client.readFileOriginal(path, base),
    ]);
    if (file) {
      updateLocalState(sid, s => ({ ...s, openTerminalId: null, diffView: { path, original, modified: file.content }, editorFullWidth: !s.editorFullWidth }));
    }
  };

  const handleStartReview = () => {
    if (!activeId) return;
    const files = [...new Set([...gitModified.staged, ...gitModified.unstaged])].sort();
    if (files.length === 0) return;
    updateLocalState(activeId, s => ({ ...s, reviewMode: true, reviewFiles: files, reviewIndex: 0, editorFullWidth: true, openTerminalId: null }));
    loadReviewFile(files[0]!);
  };

  const loadReviewFile = async (path: string) => {
    if (!client || !activeId) return;
    const sid = activeId;
    const [file, original] = await Promise.all([
      client.readFile(path),
      client.readFileOriginal(path),
    ]);
    if (file) {
      updateLocalState(sid, s => ({ ...s, diffView: { path, original, modified: file.content } }));
    }
  };

  const handleReviewNav = (delta: number) => {
    if (!activeId) return;
    const st = getState(activeId);
    const newIdx = st.reviewIndex + delta;
    if (newIdx < 0 || newIdx >= st.reviewFiles.length) return;
    updateLocalState(activeId, s => ({ ...s, reviewIndex: newIdx }));
    loadReviewFile(st.reviewFiles[newIdx]!);
  };

  const handleSubmitReview = () => {
    if (!activeId || !clientRef.current) return;
    const st = getState(activeId);
    const allComments = Object.entries(st.reviewComments).flatMap(([path, cmts]) => {
      const rel = explorerRoot && path.startsWith(explorerRoot) ? path.slice(explorerRoot.length + 1) : path;
      return (cmts as ReviewComment[]).map(c => {
        const lineRef = c.startLine === c.endLine ? `L${c.startLine}` : `L${c.startLine}-${c.endLine}`;
        return `@${rel}:${lineRef} — ${c.text}`;
      });
    });
    if (allComments.length === 0) return;
    const reviewText = `Apply these changes to the code:\n${allComments.join('\n')}`;
    updateLocalState(activeId, s => ({
      ...s,
      messages: [...s.messages, { id: crypto.randomUUID(), role: 'user' as const, content: reviewText, timestamp: Date.now() }],
      isStreaming: true, wasInterrupted: false, partialText: '', partialThinking: '',
      reviewMode: false, reviewFiles: [], diffView: null, editorFullWidth: false, reviewComments: {},
    }));
    clientRef.current.sendMessage(activeId, reviewText);
  };

  const handleExitReview = () => {
    if (!activeId) return;
    updateLocalState(activeId, s => ({ ...s, reviewMode: false, reviewFiles: [], diffView: null, editorFullWidth: false }));
  };

  /** Pending "discard this file's changes" confirmation, raised from the diff
   *  viewer header. Only offered while the file has nothing staged, so the
   *  discard throws away exactly what the viewer is showing. */
  const [discardPrompt, setDiscardPrompt] = useState<{ path: string; untracked: boolean } | null>(null);

  const confirmDiscard = async () => {
    const p = discardPrompt;
    const root = explorerRootRef.current;
    if (!p || !clientRef.current || !root) return;
    setDiscardPrompt(null);
    const ok = await clientRef.current.gitDiscard(root, [p.path]);
    if (!ok) return;
    // The file matches HEAD again (or is gone) — nothing left to diff.
    if (activeId) {
      updateLocalState(activeId, s => (
        s.diffView?.path === p.path ? { ...s, diffView: null, editorFullWidth: false } : s
      ));
    }
    await refreshGitModified();
  };

  const explorerRootRef = useRef<string | null>(null);
  // Markdown editor tabs showing the rendered preview instead of Monaco, keyed
  // by session + path. View state only — not persisted.
  const [mdPreviewKeys, setMdPreviewKeys] = useState<Set<string>>(() => new Set());
  // Explorer root the user picked per session, with the cwd it was picked against.
  const [explorerRootPicks, setExplorerRootPicks] = useState<Record<string, { cwd: string; root: string }>>({});
  const toggleMarkdownPreview = useCallback((sid: string, path: string) => {
    if (!isMarkdownPath(path)) return;
    const key = liveBufKey(sid, path);
    setMdPreviewKeys(prev => {
      const next = new Set(prev);
      if (!next.delete(key)) next.add(key);
      return next;
    });
  }, []);
  // Mirrors the active session's open editor tabs so the file-watcher listener
  // (which runs outside render) can read the current set without re-subscribing.
  const editorTabsRef = useRef<LocalSessionState['editorTabs']>([]);
  const activeEditorPathRef = useRef<string | null>(null);
  // Set true while we push an external (on-disk) reload into Monaco so the
  // editor's onChange treats it as a disk update, not a user edit.
  const externalEditRef = useRef(false);

  const refreshGitModified = useCallback(async () => {
    const root = explorerRootRef.current;
    if (!client || !root) return;
    const base = changesCompareRef.current === 'vs-main' ? baseBranchRef.current : null;
    const entries = await client.getGitModified(root, base);
    const staged = new Set<string>();
    const unstaged = new Set<string>();
    const untracked = new Set<string>();
    const stats = new Map<string, { additions: number; deletions: number }>();
    for (const e of entries) {
      if (e.staged) staged.add(e.path);
      else unstaged.add(e.path);
      if (e.untracked) untracked.add(e.path);
      if (e.additions != null || e.deletions != null) {
        stats.set(e.path, { additions: e.additions ?? 0, deletions: e.deletions ?? 0 });
      }
    }
    const result = { staged, unstaged, untracked, stats };
    gitModifiedCacheRef.current[root] = result;
    // Only apply if still on the same root
    if (explorerRootRef.current === root) setGitModified(result);
  }, [client]);

  const untitledCountRef = useRef(0);
  /** Editor path that should take keyboard focus when it mounts (a file the
   *  user just created). Other opens — agent tools, LSP jumps — leave focus
   *  where it is so typing in the composer isn't hijacked. */
  const focusOnMountRef = useRef<string | null>(null);
  const [saveAsPrompt, setSaveAsPrompt] = useState<{ content: string } | null>(null);
  const [saveAsPath, setSaveAsPath] = useState('');
  const saveAsInputRef = useRef<HTMLInputElement>(null);

  const handleNewFile = () => {
    if (!activeId) return;
    untitledCountRef.current++;
    const name = `untitled-${untitledCountRef.current}`;
    // Untitled files are born pinned + dirty (never a preview).
    focusOnMountRef.current = name;
    openFileInEditor(activeId, name, '', undefined, { pin: true });
    markEditorDirty(activeId, name, true);
  };

  const handleSaveAs = (content: string) => {
    const root = explorerRootRef.current || '';
    setSaveAsPath(root ? `${root}/` : '');
    setSaveAsPrompt({ content });
    setTimeout(() => saveAsInputRef.current?.focus(), 50);
  };

  const confirmSaveAs = async () => {
    if (!saveAsPrompt || !saveAsPath.trim() || !clientRef.current || !activeId) return;
    const path = saveAsPath.trim();
    const ok = await clientRef.current.writeFile(path, saveAsPrompt.content);
    if (ok) {
      // Rename the untitled tab (the active one) to the real path, or open it
      // fresh if for some reason it's no longer around.
      const oldPath = getState(activeId).activeEditorPath;
      if (oldPath) setEditorSaved(activeId, oldPath, saveAsPrompt.content, path);
      else openFileInEditor(activeId, path, saveAsPrompt.content, undefined, { pin: true });
      refreshGitModified();
    }
    setSaveAsPrompt(null);
    setSaveAsPath('');
  };

  const handleSaveFileWrapped = async () => {
    if (!openFile || !activeId) return;
    if (openFile.readOnly) return; // dependency / external file — view only
    // Untitled files need Save As
    if (openFile.path.startsWith('untitled-')) {
      const editor = editorRef.current;
      const content = editor?.getValue() || openFile.content;
      handleSaveAs(content);
      return;
    }
    // Normal save
    if (!clientRef.current) return;
    const editor = editorRef.current;
    if (!editor) return;
    const content = editor.getValue();
    const filePath = openFile.path;
    try {
      const ok = await clientRef.current.writeFile(filePath, content);
      if (ok) {
        setEditorSaved(activeId, filePath, content);
        refreshGitModified();
      }
    } catch {}
  };

  const onChatResizeStart = useCallback((e: React.MouseEvent) => {
    e.preventDefault();
    chatDragging.current = true;
    setChatResizing(true);
    const container = contentRef.current;
    if (!container) return;
    let lastPct = chatSplitPct;
    const onMove = (ev: MouseEvent) => {
      if (!chatDragging.current || !container) return;
      const rect = container.getBoundingClientRect();
      lastPct = Math.max(25, Math.min(75, ((ev.clientX - rect.left) / rect.width) * 100));
      setChatSplitPct(lastPct);
    };
    const onUp = () => {
      chatDragging.current = false;
      setChatResizing(false);
      document.removeEventListener('mousemove', onMove);
      document.removeEventListener('mouseup', onUp);
      document.body.style.cursor = '';
      document.body.style.userSelect = '';
      try { localStorage.setItem('claude-ui-chat-split', String(lastPct)); } catch {}
    };
    document.addEventListener('mousemove', onMove);
    document.addEventListener('mouseup', onUp);
    document.body.style.cursor = 'col-resize';
    document.body.style.userSelect = 'none';
  }, [chatSplitPct]);

  const handleCloseCurrentPanel = () => {
    if (!activeId) return;
    const s = getState(activeId);
    const activeTab = s.activeEditorPath ? s.editorTabs.find(t => t.path === s.activeEditorPath) ?? null : null;
    if (activeTab) {
      if (activeTab.dirty) {
        setUnsavedClosePrompt(true);
        return;
      }
      closeEditor(activeId, activeTab.path);
    } else if (s.openTerminalId || s.diffView) {
      updateLocalState(activeId, st => ({ ...st, openTerminalId: null, diffView: null, editorFullWidth: false }));
    } else {
      handleCloseTab(activeId);
    }
  };

  // Spawn an anonymous interactive terminal in the dock for the active session
  // and focus it. Lifted to component scope (out of the terminals-dock render
  // closure) so the global keybinding handler can fire it too.
  const spawnNewTerminal = useCallback(() => {
    if (!activeId) return;
    const cwd = getState(activeId).initInfo?.cwd
      || sessions.find(s => s.id === activeId)?.cwd
      || '/';
    // Create a bare interactive shell via the CRUD endpoint. It appears in the
    // dock (auto-focused + expanded) when the `terminal_created` broadcast
    // lands — see onTerminalCreated.
    void clientRef.current?.createTerminal(activeId, { cwd });
    setTerminalsPanelExpanded(true);
  }, [activeId, sessions, getState]);
  const spawnNewTerminalRef = useRef(spawnNewTerminal);
  spawnNewTerminalRef.current = spawnNewTerminal;

  const openTerminalSearch = useCallback(() => {
    if (!activeId) return;
    const shells = terminals[activeId] || [];
    const activeShellId = activeShellBySession[activeId] || shells[shells.length - 1]?.id;
    if (activeShellId) shellTermHandles.current.get(activeShellId)?.openSearch();
  }, [activeId, terminals, activeShellBySession]);
  const openTerminalSearchRef = useRef(openTerminalSearch);
  openTerminalSearchRef.current = openTerminalSearch;

  // Toggle the terminals dock and move keyboard focus with it: revealing the
  // panel focuses the terminal (the active shell's xterm self-focuses on mount;
  // we focus the dock host as a fallback when there are no shells yet), while
  // hiding it returns focus to the chat input. Drives the `toggle-terminals`
  // command + palette action so the keyboard never gets stranded on a panel
  // that just disappeared.
  const toggleTerminals = useCallback(() => {
    setTerminalsPanelExpanded(prev => {
      const next = !prev;
      if (next) {
        // The dock was unmounted while collapsed, so its xterm re-mounts and
        // attaches `.xterm-helper-textarea` a few frames after React renders the
        // expanded panel. Poll for it, then fall back to focusing the host (e.g.
        // when there are no shells yet) so the panel always takes focus.
        const host = termDockHost;
        if (host) {
          let tries = 0;
          const grab = () => {
            // Only the active shell is visible; the others sit under a
            // `display:none` wrapper (offsetParent === null) and can't be
            // focused, so pick the one that's actually laid out.
            const ta = Array.from(host.querySelectorAll<HTMLElement>('.xterm-helper-textarea'))
              .find(el => el.offsetParent !== null);
            if (ta) { ta.focus(); return; }
            if (tries++ < 30) requestAnimationFrame(grab);
            else host.focus();
          };
          requestAnimationFrame(grab);
        }
      } else {
        requestAnimationFrame(() => inputRef.current?.focus());
      }
      return next;
    });
  }, [termDockHost]);
  const toggleTerminalsRef = useRef(toggleTerminals);
  toggleTerminalsRef.current = toggleTerminals;

  const saveRef = useRef(handleSaveFileWrapped);
  saveRef.current = handleSaveFileWrapped;
  const newFileRef = useRef(handleNewFile);
  newFileRef.current = handleNewFile;
  const closePanelRef = useRef(handleCloseCurrentPanel);
  closePanelRef.current = handleCloseCurrentPanel;

  /** Build the list of open session ids the switcher cycles through, in
   *  the same top-to-bottom order the user sees in the sidebar — that means
   *  *group-clustered*: walking `tabOrder`, the first time we hit a session
   *  belonging to a group, we emit all of that group's members in their
   *  `tabOrder` positions; subsequent encounters with the same group are
   *  skipped. Ungrouped sessions are emitted in place. `main-session` is
   *  hoisted to the front to mirror `openSessions`.
   *
   *  Mirrors `TabBar.tsx`'s render loop (lines ~517–546) so Ctrl+Tab order
   *  matches what the user sees. Intentionally **not** MRU and **not**
   *  recency-sorted within a group — cycling through "recently edited"
   *  makes the selected slot move under the user's fingers between
   *  Ctrl+Tab presses, which is disorienting. Top-to-bottom is predictable. */
  const buildSwitcherIds = useCallback((): string[] => {
    const liveOpen = sessions.filter(s => s.status !== 'archived');
    const liveById = new Map(liveOpen.map(s => [s.id, s]));

    // Tab-order walk with main-session hoisted to front; anything live but
    // missing from tabOrder is appended at the end so it stays reachable.
    const walk: string[] = [];
    const seen = new Set<string>();
    const pushId = (id: string) => {
      if (liveById.has(id) && !seen.has(id)) { walk.push(id); seen.add(id); }
    };
    if (liveById.has('main-session')) pushId('main-session');
    tabOrder.forEach(pushId);
    liveOpen.forEach(s => pushId(s.id));

    // Group-cluster pass: emit each top-level group's whole subtree together on
    // first hit. Clustering on the root ancestor (rather than the session's own
    // group) keeps a nested project contiguous in Ctrl-Tab order instead of
    // interleaving its subgroups with unrelated tabs.
    const rootOf = (sessionId: string): string | null => {
      const chain = ancestorChain(tabGroups, tabGroupMap[sessionId]);
      return chain.length ? chain[chain.length - 1]! : null;
    };
    const out: string[] = [];
    const emittedGroups = new Set<string>();
    for (const id of walk) {
      const root = rootOf(id);
      if (root) {
        if (emittedGroups.has(root)) continue;
        emittedGroups.add(root);
        for (const m of walk) {
          if (rootOf(m) === root) out.push(m);
        }
      } else {
        out.push(id);
      }
    }
    return out;
  }, [sessions, tabOrder, tabGroupMap, tabGroups]);

  // ── Keybinding registry wiring ──────────────────────────────────────────
  // Resolve the user's overrides against the registry defaults, and expose the
  // result plus the command→action map through refs so the global keydown
  // listener mounts once and never re-binds when a shortcut changes.
  const kbBindings = useMemo(() => resolveBindings(kbOverrides), [kbOverrides]);
  const kbBindingsRef = useRef(kbBindings);
  kbBindingsRef.current = kbBindings;

  // Mirror the terminals-dock focus flag into a ref so the once-mounted global
  // keydown handler can gate condition-scoped commands (e.g. `new-terminal`,
  // which only fires while focus is inside the dock).
  const terminalsFocusedRef = useRef(terminalsFocused);
  terminalsFocusedRef.current = terminalsFocused;

  // Standalone editor: files opened without a session (⌘O, a drop, Finder).
  // It covers the main area of the IDE layouts, so a file opened while in
  // focus mode switches back to the standard layout.
  const standaloneVisible = useStandaloneFiles(s => s.visible);
  useEffect(() => {
    if (standaloneVisible && layoutMode === 'focus') changeLayoutMode('standard');
  }, [standaloneVisible, layoutMode, changeLayoutMode]);

  // Going to a session, a group or another view puts the editor aside; its
  // tabs come back with the next open.
  useEffect(() => { hideStandaloneEditor(); }, [activeId, activeNavView, selectedGroupId]);

  /**
   * Where a file from ⌘O / a drop / Finder lands. These paths are on this
   * Mac, so a local session's editor can show them: they open there as a
   * pinned tab next to the chat. With no session — or a remote one, whose
   * editor reads from the remote host — they open in the standalone editor.
   * Focus mode and group view have no session editor on screen, so those use
   * the standalone one too.
   */
  const routeOpenFiles = async (paths: string[]) => {
    const c = clientRef.current;
    if (!c || paths.length === 0) return;
    const session = activeId ? sessions.find(s => s.id === activeId) : undefined;
    if (!session || session.remoteId || layoutMode === 'focus' || selectedGroupId) {
      const host = session?.remoteId ? (remotes.find(r => r.id === session.remoteId)?.name || session.remoteId) : null;
      const notice = host ? `Opened separately: session “${session!.name}” runs on ${host} and this file is on this Mac.` : null;
      await openStandaloneFiles(c, paths, notice);
      return;
    }
    const sid = session.id;
    const unreadable: string[] = [];
    for (const path of paths) {
      if (IMAGE_EXTS.has((path.split('.').pop() || '').toLowerCase())) {
        const dataUrl = await c.readFileDataUrl(path);
        if (dataUrl) openFileInEditor(sid, path, dataUrl, undefined, { image: true, readOnly: true, pin: true });
        else unreadable.push(path);
        continue;
      }
      const file = await readLocalText(c, path);
      if (file.content !== null) openFileInEditor(sid, path, file.content, undefined, { pin: true });
      else unreadable.push(path);
    }
    // Folders, binaries and unreadable files explain themselves in the standalone editor.
    if (unreadable.length) { await openStandaloneFiles(c, unreadable); return; }
    hideStandaloneEditor();
    setActiveNavView('sessions');
  };
  const routeOpenFilesRef = useRef(routeOpenFiles);
  routeOpenFilesRef.current = routeOpenFiles;

  // Files the OS handed to the desktop app (Finder "Open With", argv). Main
  // queues them; drain on connect and whenever it pings.
  useEffect(() => {
    const native = getNative();
    if (!client || !native?.onOpenFilesAvailable) return;
    const drain = () => {
      void native.invoke<string[]>('take_open_files').then(paths => routeOpenFilesRef.current(paths ?? [])).catch(() => {});
    };
    drain();
    return native.onOpenFilesAvailable(drain);
  }, [client]);

  // Files dropped anywhere on the window open in the standalone editor.
  // Drop zones that take files themselves (the composer attaches them) call
  // preventDefault first, so they keep working. Without the dragover
  // preventDefault, Electron would navigate the whole window to the file.
  useEffect(() => {
    const native = getNative();
    if (!client || !native) return;
    const hasFiles = (e: DragEvent) => !!e.dataTransfer?.types.includes('Files');
    const onDragOver = (e: DragEvent) => { if (hasFiles(e)) e.preventDefault(); };
    const onDrop = (e: DragEvent) => {
      if (!hasFiles(e)) return;
      if (e.defaultPrevented) return;
      e.preventDefault();
      const paths = [...(e.dataTransfer?.files ?? [])].map(f => native.getPathForFile(f)).filter(Boolean);
      void routeOpenFilesRef.current(paths);
    };
    window.addEventListener('dragover', onDragOver);
    window.addEventListener('drop', onDrop);
    return () => {
      window.removeEventListener('dragover', onDragOver);
      window.removeEventListener('drop', onDrop);
    };
  }, [client]);

  const commandHandlersRef = useRef<Record<string, () => void>>({});
  commandHandlersRef.current = {
    'command-palette': () => {
      if (showPalette && paletteMode === 'commands') setShowPalette(false);
      else { setPaletteMode('commands'); setShowPalette(true); }
    },
    'file-switcher': () => {
      if (showPalette && paletteMode === 'files') setShowPalette(false);
      else { setPaletteMode('files'); setShowPalette(true); }
    },
    'toggle-sidebar': () => toggleTabsCollapsed(),
    'toggle-explorer': () => setExplorerCollapsed(c => !c),
    'toggle-terminals': () => toggleTerminalsRef.current(),
    'new-terminal': () => spawnNewTerminalRef.current(),
    'find-in-terminal': () => openTerminalSearchRef.current(),
    'focus-chat-input': () => inputRef.current?.focus(),
    'find-in-chat': () => setFindOpen(true),
    'search-files': () => { setSearchActive(true); setExplorerCollapsed(false); },
    'open-file': () => { void openFileDialog(client, routeOpenFiles); },
    // While the standalone editor is up, save/close act on its tabs, not the session's.
    'save-file': () => {
      const { visible, activePath } = useStandaloneFiles.getState();
      if (visible) { if (activePath && client) void saveStandaloneFile(client, activePath); return; }
      saveRef.current();
    },
    'new-file': () => newFileRef.current(),
    'close-tab': () => {
      const { visible, activePath } = useStandaloneFiles.getState();
      if (visible) { if (activePath) confirmCloseStandaloneFile(activePath); return; }
      closePanelRef.current();
    },
    'toggle-markdown-preview': () => {
      const path = activeEditorPathRef.current;
      if (activeId && path) toggleMarkdownPreview(activeId, path);
    },
    'new-session': () => setShowNewSession(true),
    'clear-chat': () => { if (activeId) clearSession(activeId); },
    'archive-session': () => { if (activeId) handleCloseTab(activeId); },
    'sidebar-files': () => requestSidebarTab('files'),
    'sidebar-changes': () => requestSidebarTab('changes'),
    'sidebar-toolsmcp': () => requestSidebarTab('toolsmcp'),
    'sidebar-processes': () => requestSidebarTab('processes'),
    'sidebar-prs': () => requestSidebarTab('prs'),
  };

  // Hydrate overrides from the bridge once a client is connected; live edits
  // (incl. from another window) arrive via the onKeybindings broadcast.
  useEffect(() => {
    clientRef.current?.getKeybindings().then(setKbOverrides).catch(() => {});
  }, [client]);

  // The editor sends the full override map; persist it and reflect it locally.
  const persistKeybindings = useCallback((next: KeybindingOverrides) => {
    setKbOverrides(next);
    clientRef.current?.updateKeybindings(next).catch(() => {});
  }, []);

  // Global keyboard shortcuts
  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      // Ctrl+Tab session switcher. Hold Ctrl, tap Tab to advance, release
      // to commit. We don't gate on `metaKey` here because Cmd+Tab is the
      // macOS app switcher and out of reach for the browser anyway —
      // Ctrl+Tab is the cross-platform shortcut for in-app tab cycling.
      if (e.key === 'Tab' && e.ctrlKey) {
        e.preventDefault();
        setSwitcher(prev => {
          // Opening for the first time: snapshot the tab-bar-ordered list.
          // Pre-select the neighbour of the currently-active session — next
          // on plain Ctrl+Tab, previous on Ctrl+Shift+Tab — so a single tap
          // + release advances by one slot, matching browser tab cycling.
          if (!prev.open) {
            const ids = buildSwitcherIds();
            if (ids.length < 2) return prev;
            const activeIdx = activeId ? ids.indexOf(activeId) : -1;
            const base = activeIdx === -1 ? 0 : activeIdx;
            const nextIdx = e.shiftKey
              ? (base - 1 + ids.length) % ids.length
              : (base + 1) % ids.length;
            return { open: true, idx: nextIdx, ids };
          }
          // Already open: cycle within the snapshot.
          const n = prev.ids.length;
          if (n === 0) return prev;
          const nextIdx = e.shiftKey
            ? (prev.idx - 1 + n) % n
            : (prev.idx + 1) % n;
          return { ...prev, idx: nextIdx };
        });
        return;
      }

      // Every other global shortcut resolves through the editable keybinding
      // registry (see src/lib/keybindings.ts). The Shift+Tab permission-mode
      // cycle keeps its own focus-gated handler below.
      const cmdId = matchCommand(e, kbBindingsRef.current, {
        terminalsFocused: terminalsFocusedRef.current,
      });
      if (cmdId) {
        const fn = commandHandlersRef.current[cmdId];
        if (fn) {
          e.preventDefault();
          fn();
        }
      }
    };
    window.addEventListener('keydown', handler);
    return () => window.removeEventListener('keydown', handler);
  }, [buildSwitcherIds]);

  // Ctrl-release commits the switcher selection — classic hold-to-show.
  // Esc cancels without switching. Both only matter while the switcher is
  // open, so we mount the listeners conditionally.
  useEffect(() => {
    if (!switcher.open) return;
    const onKeyUp = (e: KeyboardEvent) => {
      if (e.key === 'Control' || e.key === 'Meta') {
        const target = switcher.ids[switcher.idx];
        setSwitcher({ open: false, idx: 0, ids: [] });
        if (target && target !== activeId) handleSelectSession(target);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        setSwitcher({ open: false, idx: 0, ids: [] });
      } else if (e.key === 'Enter') {
        e.preventDefault();
        const target = switcher.ids[switcher.idx];
        setSwitcher({ open: false, idx: 0, ids: [] });
        if (target && target !== activeId) handleSelectSession(target);
      }
    };
    window.addEventListener('keyup', onKeyUp);
    window.addEventListener('keydown', onKeyDown);
    return () => {
      window.removeEventListener('keyup', onKeyUp);
      window.removeEventListener('keydown', onKeyDown);
    };
    // handleSelectSession is stable for the relevant scope; including the
    // switcher state ensures we always commit the latest highlight.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [switcher.open, switcher.idx, switcher.ids, activeId]);

  const activeStatus = activeId ? (statuses[activeId] || 'disconnected') : 'disconnected';
  const activeSession = sessions.find(s => s.id === activeId);

  // Keep the module-level "active remote" in sync so the client auto-injects
  // `?remoteId=` on session-agnostic endpoints (file browse, git, search…)
  // while a remote tab is focused. Done in the render body (not a useEffect)
  // because child effects — most notably FileExplorer's `listFiles` on
  // `rootPath` change — run BEFORE parent effects in React's commit phase.
  // If we waited for an effect, the first fetch after a tab change would
  // still see the previous tab's remoteId and hit the wrong filesystem.
  setActiveRemoteId(activeSession?.remoteId ?? null);

  // Bypass-mode warning gate. Switching a session to `bypassPermissions`
  // pops a confirmation modal the first time; the user can tick "don't show
  // again" to suppress it on future flips.
  const [pendingBypassSessionId, setPendingBypassSessionId] = useState<string | null>(null);
  // "Open Browser…" palette action — flipped to true to show the URL modal.
  // Replaces a `window.prompt` call that Chromium silently disables in
  // Electron (the action used to no-op when the user picked it).
  const [browserUrlModalOpen, setBrowserUrlModalOpen] = useState(false);

  // ---------------------------------------------------------------------------
  // Requirements actions.
  //
  // Every mutation here is a USER action by construction: the agent's tools can
  // only append requirements and queue proposals, so approving, waiving,
  // and deleting have no path except this panel.
  // ---------------------------------------------------------------------------

  /** Fold a REST response back into the session store. */
  const applyRequirementsSnapshot = useCallback((
    sid: string,
    snapshot: RequirementsSnapshot | null,
    opts?: { openIfFirst?: boolean },
  ) => {
    if (!snapshot) return;
    setSessionStates(prev => {
      const s = prev[sid] || emptyLocalState();
      // Only the very first snapshot for a session may open the panel: once
      // `requirements` is non-null the user's open/closed choice sticks.
      const firstContent = opts?.openIfFirst
        && !s.requirements
        && (!!snapshot.target || snapshot.requirements.length > 0);
      return {
        ...prev,
        [sid]: {
          ...s,
          requirements: snapshot,
          requirementsOpen: s.requirementsOpen || !!firstContent,
          requirementsRunning: snapshot.requirements.filter(r => r.status === 'running').map(r => r.id),
        },
      };
    });
  }, []);

  const refreshRequirements = useCallback(async (sid: string) => {
    const c = clientRef.current;
    if (!c) return;
    const snapshot = await c.fetchRequirements(sid);
    applyRequirementsSnapshot(sid, snapshot, { openIfFirst: true });
  }, [applyRequirementsSnapshot]);

  const runRequirements = useCallback(async (sid: string, ids?: string[]) => {
    const c = clientRef.current;
    if (!c) return;
    // Local echo: the run is synchronous on the server and can take a while,
    // so mark the targeted rows busy immediately.
    setSessionStates(prev => {
      const s = prev[sid] || emptyLocalState();
      const targets = ids ?? (s.requirements?.requirements ?? [])
        .filter(r => r.state === 'draft' || r.state === 'locked')
        .map(r => r.id);
      return { ...prev, [sid]: { ...s, requirementsRunning: targets } };
    });
    const snapshot = await c.runRequirements(sid, ids);
    applyRequirementsSnapshot(sid, snapshot);
    setSessionStates(prev => {
      const s = prev[sid];
      return s ? { ...prev, [sid]: { ...s, requirementsRunning: [] } } : prev;
    });
  }, [applyRequirementsSnapshot]);

  // First paint / reload / reconnect: the WS only pushes *changes*, so pull the
  // current snapshot whenever a session becomes the active one.
  useEffect(() => {
    if (!client || !activeId) return;
    void refreshRequirements(activeId);
  }, [client, activeId, refreshRequirements]);

  const applyPermissionMode = useCallback((sessionId: string, mode: string) => {
    const c = clientRef.current;
    if (!c) return;
    setSessions(prev => prev.map(s => s.id === sessionId ? { ...s, permission_mode: mode } : s));
    c.setPermissionMode(sessionId, mode);
    c.updateSession(sessionId, { permissionMode: mode }).catch(() => {});
  }, []);

  /** Saved on the bridge that hosts the session, like the default model, so
   *  it applies to whatever spawns there (composer, MCP, other windows). */
  const setDefaultPermissionMode = useCallback(async (remoteId: string | null | undefined, mode: string) => {
    const c = clientRef.current;
    if (!c) return;
    const hostKey = remoteId || '';
    let previous: string | undefined;
    setDefaultPermissionModeByHost(prev => { previous = prev[hostKey]; return { ...prev, [hostKey]: mode }; });
    const ok = await (remoteId
      ? c.updateRemotePreferences(remoteId, { defaultPermissionMode: mode })
      : c.updatePreferences({ defaultPermissionMode: mode })
    ).catch(() => false);
    if (!ok) setDefaultPermissionModeByHost(prev => ({ ...prev, [hostKey]: previous ?? 'default' }));
  }, []);

  /** Same idea as `setDefaultPermissionMode`, but per host *and* provider —
   *  the same bridge-saved preference the `/default` chat command writes. */
  const setDefaultModel = useCallback(async (remoteId: string | null | undefined, provider: string, model: string) => {
    const c = clientRef.current;
    if (!c) return;
    const hostKey = remoteId || '';
    let previous: Record<string, string> | undefined;
    let next: Record<string, string> = {};
    setDefaultModelsByHost(prev => {
      previous = prev[hostKey];
      next = { ...previous };
      if (model) next[provider] = model; else delete next[provider];
      return { ...prev, [hostKey]: next };
    });
    const ok = await (remoteId
      ? c.updateRemotePreferences(remoteId, { defaultModels: next })
      : c.updatePreferences({ defaultModels: next })
    ).catch(() => false);
    if (!ok) setDefaultModelsByHost(prev => ({ ...prev, [hostKey]: previous ?? {} }));
  }, []);

  const requestPermissionMode = useCallback((sessionId: string, mode: string) => {
    if (mode === 'bypassPermissions' && shouldWarnBypass()) {
      setPendingBypassSessionId(sessionId);
      return;
    }
    applyPermissionMode(sessionId, mode);
  }, [applyPermissionMode]);

  // Shift+Tab cycles the active session's permission mode while the chat
  // input is focused. Outside the chat input we leave Shift+Tab alone so the
  // browser's reverse focus traversal still works.
  useEffect(() => {
    const PERMISSION_MODES = ['default', 'acceptEdits', 'plan', 'bypassPermissions'] as const;
    const handler = (e: KeyboardEvent) => {
      if (e.key !== 'Tab' || !e.shiftKey) return;
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      if (document.activeElement !== inputRef.current) return;
      if (!activeId) return;
      if (!clientRef.current) return;
      e.preventDefault();
      const current = (activeSession?.permission_mode || 'default') as typeof PERMISSION_MODES[number];
      const idx = PERMISSION_MODES.indexOf(current);
      const next = PERMISSION_MODES[(idx === -1 ? 0 : idx + 1) % PERMISSION_MODES.length]!;
      requestPermissionMode(activeId, next);
    };
    window.addEventListener('keydown', handler);
    return () => window.removeEventListener('keydown', handler);
  }, [activeId, activeSession?.permission_mode, requestPermissionMode]);

  // Ordered sessions for tab bar — anything with status === 'open'. The
  // Telegram bot's "main-session" pseudo-tab is pinned to the front when
  // visible, and hidden entirely when toggled off in Settings → Telegram
  // (it can't be closed from the regular UI, this is the only escape hatch).
  // Sessions inside their ctrl-click undo window are filtered out here rather
  // than in the sidebar alone, so the tab strip, ⌃Tab switcher and every other
  // consumer agree the tab is gone while the purge is still deferred.
  const orderedOpenSessions = useMemo(() => sessions
    .filter(s => s.status === 'open' && (showTelegramSession || s.id !== 'main-session') && !pendingDeleteIds.has(s.id))
    .sort((a, b) => {
      if (a.id === 'main-session') return -1;
      if (b.id === 'main-session') return 1;
      const ai = tabOrder.indexOf(a.id);
      const bi = tabOrder.indexOf(b.id);
      return (ai === -1 ? Infinity : ai) - (bi === -1 ? Infinity : bi);
    }), [sessions, tabOrder, showTelegramSession, pendingDeleteIds]);

  /** What the sidebar renders: the real sessions plus any optimistic rows for
   *  creates still in flight, so pressing "+" on a group paints a tab on the
   *  same frame. Only the sidebar sees these — every other consumer keeps
   *  working off `orderedOpenSessions`, which holds server-confirmed sessions
   *  only. */
  const sidebarSessions = useMemo(() => {
    if (!pendingSessions.length) return orderedOpenSessions;
    // The bridge announces a new session before `createSession` returns and
    // before its group is written, so it would flash ungrouped. Keep it hidden
    // behind its placeholder until it has a group, then swap the two in the
    // same render.
    // Only creates in flight are landing: an idle draft has no POST behind it,
    // and an unrelated session in its folder must neither hide nor replace it.
    const inFlight = pendingSessions.filter(p => !isDraftSessionId(p.id) || launchingDraftIds.has(p.id));
    const known = knownBeforePendingRef.current;
    const landing = (s: SessionInfo) => !known.has(s.id) && inFlight.some(p => p.cwd === s.cwd);
    const arrived = new Set(orderedOpenSessions.filter(s => landing(s) && tabGroupMap[s.id]).map(s => s.cwd));
    return [
      ...orderedOpenSessions.filter(s => !landing(s) || tabGroupMap[s.id]),
      ...pendingSessions.filter(p => !inFlight.includes(p) || !arrived.has(p.cwd)),
    ];
  }, [orderedOpenSessions, pendingSessions, tabGroupMap, launchingDraftIds]);
  /** Session ids this machine's own bridge owns. Used to spot an id that also
   *  exists on a remote (`main-session` is on every machine) so the remote's
   *  grouping can't drag the local tab away. */
  const localSessionIds = useMemo(
    () => new Set(sessions.filter(s => !s.remoteId).map(s => s.id)),
    [sessions],
  );

  /** The sidebar's view of the groups: this machine's, plus every remote's
   *  folded in by name, so one project spread across two machines is one
   *  folder. `tabGroups` / `tabGroupMap` stay local-only — they are what
   *  `persistPrefs` writes — and nothing derived here is ever saved. */
  const { groups: sidebarGroups, map: mergedGroupMap } = useMemo(
    () => mergeRemoteGroups({
      groups: tabGroups,
      map: tabGroupMap,
      remotes: remoteGroupPrefs,
      localSessionIds,
    }),
    [tabGroups, tabGroupMap, remoteGroupPrefs, localSessionIds],
  );

  const sidebarGroupMap = useMemo(
    () => (pendingSessions.length ? { ...mergedGroupMap, ...pendingGroupMap } : mergedGroupMap),
    [mergedGroupMap, pendingGroupMap, pendingSessions.length],
  );

  /** Derive a remoteId/color/name for each tab group from its members. A
   *  group is "remote" only when every member sits on the same remote (mixed
   *  groups stay local — there's no sensible color to pick otherwise). The
   *  GroupComposer uses this to spawn new sessions on the right remote, and
   *  the sidebar / tab strip use it to tint the group header. */
  const groupRemoteInfo = useMemo(() => {
    const out: Record<string, { remoteId: string; remoteName: string | null; remoteColor: string | null }> = {};
    // A session counts towards its own group *and* every ancestor, so a parent
    // whose sessions all live in subgroups still shows the remote pill.
    const byGroup = new Map<string, SessionInfo[]>();
    for (const s of sessions) {
      // The merged view, so a session grouped on its own machine still counts
      // towards the folder it renders in here.
      const gid = mergedGroupMap[s.id];
      if (!gid) continue;
      for (const ancestor of ancestorChain(sidebarGroups, gid)) {
        let list = byGroup.get(ancestor);
        if (!list) { list = []; byGroup.set(ancestor, list); }
        list.push(s);
      }
    }
    for (const [gid, members] of byGroup) {
      const ids = new Set(members.map(m => m.remoteId ?? null));
      if (ids.size !== 1) continue;
      const remoteId = [...ids][0];
      if (!remoteId) continue;
      const first = members.find(m => m.remoteId === remoteId);
      out[gid] = {
        remoteId,
        remoteName: first?.remoteName ?? null,
        remoteColor: first?.remoteColor ?? null,
      };
    }
    // A folder that only exists on a remote keeps its pill even while that
    // remote is offline and has no sessions to vote with.
    for (const gid of Object.keys(sidebarGroups)) {
      if (out[gid]) continue;
      const remoteId = remoteOfGroupKey(gid);
      if (!remoteId) continue;
      const sample = sessions.find(s => s.remoteId === remoteId);
      out[gid] = {
        remoteId,
        remoteName: sample?.remoteName ?? null,
        remoteColor: sample?.remoteColor ?? null,
      };
    }
    return out;
  }, [sessions, mergedGroupMap, sidebarGroups]);

  // Sessions surfaced in the "+" dropdown's CLOSED section. Now backed by
  // the archived status — the legacy three-state model collapsed into
  // two, so "recently closed" and "archived" are the same list. The
  // most-recent-first sort lives further down (depends on
  // sessionLastMessageAt, which itself depends on sessionStates).
  const archivedSessions = useMemo(
    () => sessions.filter(s => s.status === 'archived'),
    [sessions],
  );
  // A tool still running keeps the turn open, so `isStreaming` already covers
  // it. Don't infer "busy" from an unpaired Bash tool_use: Codex background
  // execs never get a result, and loading such a history on open flipped the
  // session into "Working" without a message being sent.
  const sessionStreaming = useMemo(() => Object.fromEntries(Object.entries(sessionStates).map(([id, s]) => [id, !!s.isStreaming])), [sessionStates]);
  const sessionInterrupted = useMemo(() => Object.fromEntries(Object.entries(sessionStates).map(([id, s]) => [id, !!s.wasInterrupted])), [sessionStates]);
  const sessionHasPermission = useMemo(() => Object.fromEntries(Object.entries(sessionStates).map(([id, s]) => [id, !!s.permRequest])), [sessionStates]);

  // ── Inbox ───────────────────────────────────────────────────────────────
  useEffect(() => {
    if (!client) return;
    void client.getInbox().then(setInboxItems).catch(() => {});
    void client.getSlack().then(r => { setSlackConnections(r.connections ?? {}); setSlackManifest(r.manifest ?? ''); }).catch(() => {});
  }, [client]);

  // ── Project scope ─────────────────────────────────────────────────────────
  // Projects are user-defined (name, colour, folders per host) and synced in
  // the preferences. Which one is selected is a per-window view choice, so
  // that lives in localStorage.
  const [activeProjectId, setActiveProjectIdState] = useState<string | null>(() => {
    try { return localStorage.getItem('activeProjectId') || null; } catch { return null; }
  });
  const setActiveProjectId = (id: string | null) => {
    setActiveProjectIdState(id);
    try {
      if (id) localStorage.setItem('activeProjectId', id);
      else localStorage.removeItem('activeProjectId');
    } catch {}
  };
  // ── Host identities, for projects that span machines ────────────────────
  // A folder names its host by `host_…`, the identity each bridge keeps for
  // good, so "the Mac" means the same machine when ryzen9 reads the project.
  const [localHostId, setLocalHostId] = useState<string | null>(null);
  const [remoteHostIds, setRemoteHostIds] = useState<Record<string, string>>({});
  useEffect(() => {
    if (!client) return;
    void client.getHostInfo(null).then(info => { if (info?.hostId) setLocalHostId(info.hostId); }).catch(() => {});
  }, [client]);
  useEffect(() => {
    if (!client) return;
    for (const r of remotes) {
      if (r.hostId || remoteHostIds[r.id] || remoteStatuses[r.id]?.status !== 'online') continue;
      void client.getHostInfo(r.id)
        .then(info => { if (info?.hostId) setRemoteHostIds(prev => ({ ...prev, [r.id]: info.hostId })); })
        .catch(() => {});
    }
  }, [client, remotes, remoteStatuses, remoteHostIds]);
  /** Remote id → host identity. The registry already knows it for paired
   *  hosts, so a remote that is offline or slow to answer `/host` still
   *  resolves — otherwise its folders read as an unknown host. */
  const hostIdsByRemote = useMemo(() => {
    const out: Record<string, string> = { ...remoteHostIds };
    for (const r of remotes) if (r.hostId) out[r.id] = r.hostId;
    return out;
  }, [remotes, remoteHostIds]);
  const remoteIdOfHost = (hostId: string) => Object.keys(hostIdsByRemote).find(k => hostIdsByRemote[k] === hostId) ?? null;

  /** Projects as the UI uses them: live ones, each folder's host translated
   *  to this window's terms (null = this machine, else a remote's id). A host
   *  not reachable from here gets an id that matches no session. */
  const projectDefs = useMemo(() => {
    const out: Record<string, Project> = {};
    for (const p of Object.values(storedProjects)) {
      if (p.deleted) continue;
      out[p.id] = {
        id: p.id, name: p.name, color: p.color, githubOrgs: p.githubOrgs,
        folders: p.folders.map(f => ({
          path: f.path,
          remoteId: f.hostId
            ? (f.hostId === localHostId ? null : remoteIdOfHost(f.hostId) ?? `host:${f.hostId}`)
            : f.remoteId ?? null,
        })),
      };
    }
    return out;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [storedProjects, localHostId, hostIdsByRemote]);
  const toStoredFolders = (folders: ProjectFolder[]): StoredFolder[] => folders.map(f => {
    const hostId = f.remoteId === null ? localHostId
      : f.remoteId.startsWith('host:') ? f.remoteId.slice(5)
      : hostIdsByRemote[f.remoteId] ?? null;
    return hostId ? { path: f.path, hostId } : { path: f.path, remoteId: f.remoteId };
  });
  const writeStoredProjects = (next: Record<string, StoredProject>) => {
    setStoredProjects(next);
    persistPrefs({ projects: next });
  };

  // Project replication between hosts is the bridges' job (core/projects):
  // this window only saves projects and shows what the bridge broadcasts.
  /** The project dialog: `null` closed, `''` a new project, else the id. */
  const [projectDialog, setProjectDialog] = useState<string | null>(null);
  const projects = useMemo(() => listProjects({
    projects: projectDefs,
    sessions: orderedOpenSessions,
    isLive: id => !!sessionStreaming[id],
    isWaiting: id => !!sessionHasPermission[id],
  }), [projectDefs, orderedOpenSessions, sessionStreaming, sessionHasPermission]);
  // A deleted project drops back to "All projects" instead of an empty sidebar.
  const scopedProject = activeProjectId ? projectDefs[activeProjectId] ?? null : null;
  const scopedProjectId = scopedProject?.id ?? null;
  scopedProjectIdRef.current = scopedProjectId;
  const scopedSidebar = useMemo(
    () => scopeToProject({ groups: sidebarGroups, map: sidebarGroupMap, sessions: sidebarSessions }, scopedProject),
    [sidebarGroups, sidebarGroupMap, sidebarSessions, scopedProject],
  );
  /** The Board shows every session, closed ones included — narrowed the same way. */
  const boardScope = useMemo(
    () => scopeToProject({ groups: sidebarGroups, map: mergedGroupMap, sessions }, scopedProject),
    [sidebarGroups, mergedGroupMap, sessions, scopedProject],
  );
  /** With "All projects", the project each board session belongs to — the
   *  list view tags its rows with it. */
  const boardProjectOf = useMemo(() => {
    if (scopedProject) return undefined;
    const out: Record<string, { name: string; color?: string }> = {};
    for (const s of boardScope.sessions) {
      const pid = projectOfSession(s, projectDefs);
      const p = pid ? projectDefs[pid] : undefined;
      if (p) out[s.id] = { name: p.name, color: p.color };
    }
    return out;
  }, [boardScope.sessions, projectDefs, scopedProject]);
  /** With "All projects", the sidebar lists one section per project, then
   *  the sessions no project claims. Each section is the scope of its
   *  project, so a group shared by two projects shows under both. */
  const projectSections = useMemo(() => {
    if (scopedProject || !projects.length) return undefined;
    const input = { groups: sidebarGroups, map: sidebarGroupMap, sessions: sidebarSessions };
    const claimed = new Set<string>();
    const sections = projects.map(p => {
      const scope = scopeToProject(input, p);
      for (const s of scope.sessions) claimed.add(s.id);
      return { key: p.id, name: p.name, color: p.color, ...scope };
    });
    const rest = sidebarSessions.filter(s => !claimed.has(s.id));
    const keep = new Set<string>();
    for (const s of rest) for (const id of ancestorChain(sidebarGroups, sidebarGroupMap[s.id])) keep.add(id);
    // Empty folders no project shows stay reachable here — but one inside a
    // project's group already shows there, and must not drag its parent along.
    const shown = new Set(sections.flatMap(s => Object.keys(s.groups)));
    const used = new Set(Object.values(sidebarGroupMap));
    for (const g of Object.values(sidebarGroups)) {
      if (!g.allowEmpty || used.has(g.id) || shown.has(g.id)) continue;
      if (g.projectId && projectDefs[g.projectId]) continue;
      for (const id of ancestorChain(sidebarGroups, g.id)) keep.add(id);
    }
    const groups = Object.fromEntries([...keep].map(id => [id, sidebarGroups[id]!]));
    const restIds = new Set(rest.map(s => s.id));
    const map = Object.fromEntries(Object.entries(sidebarGroupMap).filter(([sid, gid]) => restIds.has(sid) && keep.has(gid)));
    sections.push({ key: '__none__', name: 'No project', color: undefined, groups, map, sessions: rest });
    return sections;
  }, [scopedProject, projects, sidebarGroups, sidebarGroupMap, sidebarSessions, projectDefs]);
  // Project shortcuts: Ctrl+` → All projects, Ctrl+1…9 → the projects in the
  // switcher's order. Ctrl itself (not ⌘), so they never shadow the ⌘-based
  // bindings, and matched by physical key so any keyboard layout works.
  const projectsRef = useRef(projects);
  projectsRef.current = projects;
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return;
      if (e.code === 'Backquote' || e.key === '`') {
        e.preventDefault();
        setActiveProjectId(null);
        return;
      }
      const n = /^Digit([1-9])$/.exec(e.code)?.[1];
      const p = n ? projectsRef.current[Number(n) - 1] : undefined;
      if (p) { e.preventDefault(); setActiveProjectId(p.id); }
    };
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  /** Folders open sessions run in — the dialog's one-click suggestions. */
  const projectFolderSuggestions = useMemo(() => {
    const seen = new Set<string>();
    const out: ProjectFolder[] = [];
    for (const s of orderedOpenSessions) {
      if (!s.cwd) continue;
      // A worktree suggests its repo, which is what a project wants.
      const path = repoRootOfWorktreeCwd(s.cwd) ?? s.cwd;
      const key = `${s.remoteId ?? ''}:${path}`;
      if (seen.has(key)) continue;
      seen.add(key);
      out.push({ path, remoteId: s.remoteId ?? null });
    }
    return out;
  }, [orderedOpenSessions]);
  /** "New session" while a project is selected starts in its first folder. */
  const newSessionInScope = () => { setSelectedGroupId(null); handleNewSessionComposer(); };

  // Per-session "last message at" timestamp — used by the vertical TabBar
  // to render a "5m ago" / "2h ago" / "3d ago" hint per tab. Falls back to
  // the session's createdAt if no messages exist yet.
  const sessionLastMessageAt = useMemo(() => {
    const out: Record<string, number> = {};
    for (const s of sessions) {
      const local = sessionStates[s.id];
      const msgs = local?.messages || [];
      // Walk from the end and pick the most recent timestamped message.
      // Tool use / tool result messages DO count toward recency — a session
      // grinding through Read/Bash/Edit during a long agentic turn is the most
      // recently active one, and skipping its tool chatter used to freeze its
      // "last time" (and sink it in the order) until a final text reply landed.
      // Only pure UI bookkeeping (system notes: terminal/mockup spawn, etc.) is
      // ignored, since those aren't really the agent talking.
      let last = 0;
      for (let i = msgs.length - 1; i >= 0; i--) {
        const m = msgs[i];
        if (m.role === 'system') continue;
        const t = m.timestamp;
        if (typeof t === 'number' && t > last) { last = t; break; }
      }
      // Take the max of the locally-derived last message and the server's
      // `updated_at` (bumped on every real message, including thinking). For a
      // session whose messages aren't loaded locally — a background tab, or one
      // mid-resubscribe where `messages` was momentarily reset — `last` is 0, so
      // relying on it alone would sink the session to `created_at` ("1d") and
      // then snap it back once messages reload. `updated_at` keeps it stable and
      // reflects activity even while it's only thinking.
      out[s.id] = Math.max(last, s.updated_at ?? 0, s.created_at ?? 0);
    }
    return out;
  }, [sessions, sessionStates]);

  // Per-session "last message the user sent" — the sidebar order. Agent
  // replies, tool calls, renames etc. don't move a session. The server's
  // `last_sent_at` covers sessions whose messages aren't loaded; the local
  // scan makes a just-sent message count before the list refreshes. Bridges
  // older than `last_sent_at` fall back to the old activity order.
  const sessionLastSentAt = useMemo(() => {
    const out: Record<string, number> = {};
    for (const s of sessions) {
      if (s.last_sent_at === undefined) { out[s.id] = sessionLastMessageAt[s.id] ?? 0; continue; }
      const msgs = sessionStates[s.id]?.messages || [];
      let last = 0;
      for (let i = msgs.length - 1; i >= 0; i--) {
        const m = msgs[i];
        if (m.role !== 'user' || m.isToolResult || m.toolName) continue;
        if (typeof m.timestamp === 'number') { last = m.timestamp; break; }
      }
      out[s.id] = Math.max(last, s.last_sent_at);
    }
    return out;
  }, [sessions, sessionStates, sessionLastMessageAt]);

  // Per-session "where it left off" preview — the last real assistant/user
  // line (skipping system notes, tool calls and thinking), trimmed to a
  // single line. Feeds the Sessions overview board/list so each card recovers
  // its context without opening the session.
  const sessionLastPreview = useMemo(() => {
    const out: Record<string, string> = {};
    for (const s of sessions) {
      const msgs = sessionStates[s.id]?.messages || [];
      let preview = '';
      for (let i = msgs.length - 1; i >= 0; i--) {
        const m = msgs[i];
        if (m.role === 'system') continue;
        if (m.isToolResult || m.toolName) continue;
        if (m.isThinking) continue;
        const c = (m.role === 'user' ? readReplies(m.content || '').text : m.content || '').trim();
        if (!c) continue;
        preview = c;
        break;
      }
      out[s.id] = preview.replace(/\s+/g, ' ').slice(0, 160);
    }
    return out;
  }, [sessions, sessionStates]);

  /** The Inbox: stored items plus what the sessions in scope wait on. */
  const inboxRows = useMemo(() => buildInboxRows(
    // A project shows the Slack it is connected to; All projects shows every
    // connection's.
    scopedProject ? inboxItems.filter(i =>
      i.source === 'slack' ? slackConnectionOf(i) === scopedProject.id
      : i.source === 'pr' ? projectOfRepo(String(i.context.repo ?? ''), [scopedProject]) === scopedProject.id
      : true) : inboxItems,
    scopedProject ? scopedSidebar.sessions.filter(s => !isPendingSessionId(s.id)) : orderedOpenSessions,
    {
      hasPermission: sessionHasPermission,
      interrupted: sessionInterrupted,
      awaitingReply: awaitingReplyIds,
      working: sessionStreaming,
      lastMessageAt: sessionLastMessageAt,
      lastPreview: sessionLastPreview,
      lastMessage: (sid) => {
        // The newest agent (or user) text, whole — the detail renders it.
        const msgs = sessionStates[sid]?.messages || [];
        for (let i = msgs.length - 1; i >= 0; i--) {
          const m = msgs[i]!;
          if (m.role === 'system' || m.isToolResult || m.toolName || m.isThinking) continue;
          const c = (m.role === 'user' ? readReplies(m.content || '').text : m.content || '').trim();
          if (c) return c;
        }
        return undefined;
      },
      agent: (sid) => {
        const s = sessions.find(x => x.id === sid);
        if (!s || s.status !== 'open') return { sessionId: sid, name: s?.name ?? 'Agent session', state: 'gone', preview: sessionLastPreview[sid] ?? '' };
        const state = sessionHasPermission[sid] ? 'waiting'
          : sessionStreaming[sid] || s.runtime_status === 'starting' ? 'working'
          : awaitingReplyIds.has(sid) ? 'finished' : 'idle';
        return { sessionId: sid, name: s.name, state, preview: sessionLastPreview[sid] ?? '' };
      },
      describe: (s) => {
        const gid = mergedGroupMap[s.id];
        const where = (gid && sidebarGroups[gid]?.name) || s.cwd.split(/[\\/]/).filter(Boolean).pop() || s.cwd;
        // A remote session may not report its model; name the provider then.
        const model = s.model || s.provider_default_model;
        const provider = s.provider === 'codex' ? 'Codex' : s.provider === 'opencode' ? 'OpenCode' : 'Claude';
        return `${where} · ${model ? modelLabel(model) : provider}`;
      },
    },
  ), [inboxItems, scopedProject, scopedSidebar.sessions, orderedOpenSessions, sessionHasPermission, sessionInterrupted,
    awaitingReplyIds, sessionLastMessageAt, sessionLastPreview, mergedGroupMap, sidebarGroups, sessions, sessionStreaming, sessionStates]);
  /** "Done": a stored item closes on the bridge (every window follows); a
   *  session row clears the flag that put it there. A pending permission
   *  can't be dismissed — it needs a decision, so it opens the session. */
  const handleInboxDone = (row: InboxRow) => {
    if (row.item) {
      setInboxItems(prev => prev.filter(i => i.id !== row.item!.id));
      void clientRef.current?.inboxDone(row.item.id).catch(() => {});
      return;
    }
    const sid = row.sessionId;
    if (!sid) return;
    if (row.bucket === 'finished') setAwaitingReplyIds(prev => { const next = new Set(prev); next.delete(sid); return next; });
    else if (row.bucket === 'broke') updateLocalState(sid, st => ({ ...st, wasInterrupted: false }));
    else { setActiveNavView('sessions'); void handleSelectSession(sid); }
  };

  // Archived list shown in the TabBar's restore dropdown — sorted
  // most-recent first. We trust the server-stamped `updated_at` (bumped
  // on message/archive/rename) so a session you just closed jumps to
  // the top even though its in-memory state was cleared.
  const closedSessions = useMemo(
    () => archivedSessions
      .slice()
      .sort((a, b) => (b.updated_at ?? b.created_at ?? 0) - (a.updated_at ?? a.created_at ?? 0)),
    [archivedSessions],
  );

  const handleReorder = (fromId: string, toId: string) => {
    if (isPendingSessionId(fromId) || isPendingSessionId(toId)) return;
    setTabOrder(prev => {
      // Ensure all open session IDs are in the order
      const openIds = sessions.filter(s => s.status === 'open').map(s => s.id);
      const order = prev.filter(id => openIds.includes(id));
      for (const id of openIds) { if (!order.includes(id)) order.push(id); }
      // Move fromId to toId's position
      const fromIdx = order.indexOf(fromId);
      const toIdx = order.indexOf(toId);
      if (fromIdx === -1 || toIdx === -1) return prev;
      order.splice(fromIdx, 1);
      order.splice(toIdx, 0, fromId);
      persistPrefs({ tabOrder: order });
      return order;
    });
  };

  // A session can span several folders (cwd + additional directories). The
  // explorer shows the cwd unless the user picked another root — a pick only
  // holds while the cwd it was made against is still the cwd, so the tree
  // follows the agent when it moves the working directory.
  const workspaceRoots = useMemo(() => activeSession
    ? [...new Set([activeSession.cwd, ...(activeSession.additional_directories ?? [])].filter(Boolean))]
    : [], [activeSession?.cwd, activeSession?.additional_directories]); // eslint-disable-line react-hooks/exhaustive-deps
  const rootPick = activeId ? explorerRootPicks[activeId] : undefined;
  const explorerRoot = rootPick && rootPick.cwd === activeSession?.cwd && workspaceRoots.includes(rootPick.root)
    ? rootPick.root
    : active.initInfo?.cwd || activeSession?.cwd || null;
  explorerRootRef.current = explorerRoot;
  editorTabsRef.current = active.editorTabs;
  activeEditorPathRef.current = active.activeEditorPath;

  // A file is read-only when it lives outside the project (e.g. a TS lib
  // .d.ts) or inside any node_modules — we open dependency declarations for
  // navigation, not editing.
  const isExternalPath = useCallback((path: string) => {
    if (path.includes('/node_modules/')) return true;
    if (explorerRoot && path !== explorerRoot && !path.startsWith(explorerRoot.replace(/\/$/, '') + '/')) return true;
    return false;
  }, [explorerRoot]);

  // Cross-file go-to-definition target. The backend (local or remote tunnel)
  // serves the file via readFile; externals open read-only. We reveal the
  // exact line/column the LSP pointed at (first result only).
  const navigateToDefinition = useCallback(async (rawPath: string, sel?: { startLineNumber?: number; startColumn?: number }) => {
    if (!clientRef.current || !activeId) return;
    const file = await clientRef.current.readFile(rawPath);
    if (!file) return;
    openFileInEditor(activeId, file.path, file.content, sel?.startLineNumber, {
      column: sel?.startColumn,
      readOnly: isExternalPath(file.path),
    });
  }, [activeId, isExternalPath, openFileInEditor]);

  // Registered editor openers always use the current session navigation callback.
  const navigateToDefinitionRef = useRef(navigateToDefinition);
  useEffect(() => { navigateToDefinitionRef.current = navigateToDefinition; }, [navigateToDefinition]);

  const loadLspModelRef = useRef<(uri: string, forEdit: boolean) => Promise<MonacoEditor.ITextModel | null>>(async () => null);
  loadLspModelRef.current = async (uri, forEdit) => {
    const monaco = monacoRef.current;
    const sid = activeId;
    const client = clientRef.current;
    if (!monaco || !sid || !client) return null;
    const resource = monaco.Uri.parse(uri);
    if (resource.scheme !== 'file') return null;
    const path = resource.fsPath;
    if (forEdit && isExternalPath(path)) throw new Error('Cannot rename symbols in read-only files.');
    let model = monaco.editor.getModel(resource);
    const tab = editorTabsRef.current.find(tab => tab.path === path);
    const file = tab || await client.readFile(path);
    if (!file) return null;
    if (!model) {
      const extension = path.split('.').pop()?.toLowerCase();
      const language = ['ts', 'tsx', 'mts', 'cts'].includes(extension || '') ? 'typescript'
        : ['js', 'jsx', 'mjs', 'cjs'].includes(extension || '') ? 'javascript' : undefined;
      model = monaco.editor.getModel(resource) || monaco.editor.createModel(liveBuffersRef.current[liveBufKey(sid, path)] ?? file.content, language, resource);
    }
    if (forEdit) {
      // Keep the rename input mounted; expose affected files as pinned tabs.
      updateLocalState(sid, state => ({ ...state, editorTabs: state.editorTabs.some(tab => tab.path === path)
        ? state.editorTabs.map(tab => tab.path === path ? { ...tab, preview: false } : tab)
        : [...state.editorTabs, { path, content: file.content, dirty: false, preview: false }] }));
      lspClientRef.current?.syncModel(model);
    }
    return model;
  };

  // Load git modified when root changes — instant from cache, then refresh
  useEffect(() => {
    if (explorerRoot) {
      const cached = gitModifiedCacheRef.current[explorerRoot];
      if (cached) setGitModified(cached);
      else setGitModified({ staged: new Set(), unstaged: new Set(), untracked: new Set(), stats: new Map() });
    } else {
      setGitModified({ staged: new Set(), unstaged: new Set(), untracked: new Set(), stats: new Map() });
    }
    refreshGitModified();
  }, [explorerRoot, refreshGitModified]);

  // Resolve the base branch for the "vs <base>" comparison, once per
  // workspace. Prefer the ref this branch was actually cut from (reflog, via
  // git-info) — stacked branches compare against their real parent, not
  // main — then the usual trunk names, then the first local branch.
  useEffect(() => {
    if (!explorerRoot || !client) return;
    let cancelled = false;
    Promise.all([
      client.getGitInfo(explorerRoot),
      client.listBranches(explorerRoot),
    ]).then(([info, { local, remote }]) => {
      if (cancelled) return;
      const all = [...local, ...remote];
      const pick = info.parent_branch
        || ['main', 'master', 'develop', 'trunk'].find(b => all.includes(b));
      setBaseBranch(pick || local[0] || 'main');
    }).catch(() => {});
    return () => { cancelled = true; };
  }, [explorerRoot, client]);

  // Re-fetch the changes list when the comparison mode or base branch changes.
  useEffect(() => { refreshGitModified(); }, [changesCompare, baseBranch, refreshGitModified]);

  // Fetch git branch for status bar
  // Git branch + switcher state now live in the store (gitSlice).
  const gitBranch = useAppStore(s => s.gitBranch);
  const setGitBranch = useAppStore(s => s.setGitBranch);
  const branchMenu = useAppStore(s => s.branchMenu);
  const setBranchMenu = useAppStore(s => s.setBranchMenu);
  const branchFilter = useAppStore(s => s.branchFilter);
  const setBranchFilter = useAppStore(s => s.setBranchFilter);
  const branchBtnRef = useRef<HTMLButtonElement>(null);
  const branchInputRef = useRef<HTMLInputElement>(null);

  const openBranchMenu = (anchor?: HTMLElement | null) => {
    const c = clientRef.current;
    const root = explorerRootRef.current;
    const rect = (anchor ?? branchBtnRef.current)?.getBoundingClientRect() || new DOMRect(10, window.innerHeight - 30, 100, 20);
    setBranchMenu({ local: [], remote: [], current: gitBranch || '', rect });
    setBranchFilter('');
    if (c && root) {
      c.listBranches(root).then(data => {
        setBranchMenu(prev => prev ? { ...prev, local: data.local || [], remote: data.remote || [], current: data.current || '' } : null);
        setTimeout(() => branchInputRef.current?.focus(), 50);
      }).catch(() => {});
    }
  };

  const doCheckout = async (branch: string) => {
    const c = clientRef.current;
    const root = explorerRootRef.current;
    if (!c || !root) return;
    setBranchMenu(null);
    const result = await c.checkoutBranch(root, branch);
    if (result.ok && result.branch) {
      setGitBranch(result.branch);
      refreshGitModified();
    }
  };

  useEffect(() => {
    if (!client || !explorerRoot) { setGitBranch(null); return; }
    client.getGitInfo(explorerRoot).then(info => {
      setGitBranch(info.is_git ? info.branch || null : null);
    }).catch(() => setGitBranch(null));
  }, [client, explorerRoot]);

  // The server watcher pushes a branch_changed event when the active session's
  // repo switches branches (checkout from a terminal, an agent, or another
  // worktree). Update the status bar and re-read the changes list without
  // re-polling git on a timer.
  useEffect(() => {
    const handler = (e: Event) => {
      const detail = (e as CustomEvent<{ sessionId: string; branch: string }>).detail;
      if (!detail || detail.sessionId !== activeId) return;
      setGitBranch(detail.branch || null);
      refreshGitModified();
    };
    window.addEventListener('branch_changed', handler);
    return () => window.removeEventListener('branch_changed', handler);
  }, [activeId, refreshGitModified]);

  // Client-side builtin slash commands (intercepted in handleSend, never sent to Claude).
  const BUILTIN_SLASH_COMMANDS = ['restart', 'default', 'terminal', 't'];
  const sdkSlashCommands = active.initInfo?.slashCommands || [];
  const slashCommands = [...BUILTIN_SLASH_COMMANDS, ...sdkSlashCommands.filter((c: string) => !BUILTIN_SLASH_COMMANDS.includes(c))];
  const slash = useSlashCommands(input, slashCommands);
  const fileIndex = useFileIndex(client, explorerRoot);
  const fileMention = useFileMention(input, fileIndex);

  const paletteActions: PaletteAction[] = [
    { id: 'new-session', label: 'New Session', chord: kbBindings['new-session'] ?? undefined, section: 'Sessions', onRun: () => setShowNewSession(true) },
    { id: 'import-codex-session', label: 'Import Codex Session…', section: 'Sessions', onRun: () => setShowCodexImport(true) },
    { id: 'focus-input', label: 'Focus Chat Input', chord: kbBindings['focus-chat-input'] ?? undefined, section: 'Navigation', onRun: () => inputRef.current?.focus() },
    { id: 'toggle-sidebar', label: tabsCollapsed ? 'Show Sessions Sidebar' : 'Hide Sessions Sidebar', chord: kbBindings['toggle-sidebar'] ?? undefined, section: 'Navigation', onRun: () => toggleTabsCollapsed() },
    { id: 'toggle-explorer', label: explorerCollapsed ? 'Show File Explorer' : 'Hide File Explorer', chord: kbBindings['toggle-explorer'] ?? undefined, section: 'Navigation', onRun: () => setExplorerCollapsed(c => !c) },
    { id: 'toggle-terminals', label: terminalsPanelExpanded ? 'Collapse Terminals' : 'Expand Terminals', chord: kbBindings['toggle-terminals'] ?? undefined, section: 'Navigation', onRun: () => toggleTerminals() },
    { id: 'close-editor', label: 'Close Editor / Tab', chord: kbBindings['close-tab'] ?? undefined, section: 'Navigation', onRun: () => closePanelRef.current() },
    { id: 'new-file', label: 'New File', chord: kbBindings['new-file'] ?? undefined, section: 'Editor', onRun: handleNewFile },
    { id: 'save-file', label: 'Save File', chord: kbBindings['save-file'] ?? undefined, section: 'Editor', onRun: handleSaveFileWrapped },
    ...(activeId && active.activeEditorPath && isMarkdownPath(active.activeEditorPath) ? [{
      id: 'toggle-markdown-preview', label: 'Toggle Markdown Preview', chord: kbBindings['toggle-markdown-preview'] ?? undefined, section: 'Editor',
      onRun: () => toggleMarkdownPreview(activeId, active.activeEditorPath!),
    }] : []),
    { id: 'clear-chat', label: 'Clear Chat', chord: kbBindings['clear-chat'] ?? undefined, section: 'Session', onRun: () => { if (activeId) clearSession(activeId); } },
    { id: 'keyboard-shortcuts', label: 'Keyboard Shortcuts', section: 'Navigation', onRun: () => setShowShortcuts(true) },
    { id: 'organize-tabs', label: 'Organize Tabs by Folder', section: 'Sessions', onRun: async () => {
      const c = clientRef.current;
      if (!c) return;
      const openSessions = sessions.filter(s => s.status === 'open');
      // Resolve the main repo path for each session's cwd via git info
      const cwds = openSessions.map(s => getState(s.id).initInfo?.cwd || s.cwd || '/');
      const uniqueCwds = [...new Set(cwds)];
      const gitInfos = await Promise.all(uniqueCwds.map(cwd => c.getGitInfo(cwd).catch(() => ({ is_git: false as const }))));
      const cwdToFolder: Record<string, string> = {};
      for (let i = 0; i < uniqueCwds.length; i++) {
        const info = gitInfos[i]!;
        let repoPath: string;
        if (info.is_git && info.worktrees?.length) {
          // First worktree is always the main repo
          repoPath = info.worktrees[0]!.path;
        } else if (info.is_git && info.top_level) {
          repoPath = info.top_level;
        } else {
          repoPath = uniqueCwds[i]!;
        }
        cwdToFolder[uniqueCwds[i]!] = repoPath.split('/').filter(Boolean).pop() || '/';
      }
      // Group sessions by resolved folder name
      const folderMap: Record<string, string[]> = {};
      for (const s of openSessions) {
        const cwd = getState(s.id).initInfo?.cwd || s.cwd || '/';
        const folder = cwdToFolder[cwd] || cwd.split(/[\\/]/).filter(Boolean).pop() || '/';
        (folderMap[folder] ||= []).push(s.id);
      }
      const newGroups = { ...tabGroups };
      const newMap = { ...tabGroupMap };
      // Remove existing group assignments for open sessions
      for (const s of openSessions) delete newMap[s.id];
      // Clean up now-empty groups
      const usedGroupIds = new Set(Object.values(newMap));
      for (const gid of Object.keys(newGroups)) {
        if (!usedGroupIds.has(gid)) delete newGroups[gid];
      }
      for (const [folder, ids] of Object.entries(folderMap)) {
        if (ids.length < 1) continue;
        let groupId = Object.keys(newGroups).find(gid => newGroups[gid]!.name === folder);
        if (!groupId) {
          groupId = crypto.randomUUID();
          const color = GROUP_COLORS[groupColorIdx++ % GROUP_COLORS.length]!;
          newGroups[groupId] = { id: groupId, name: folder, color };
        }
        for (const id of ids) newMap[id] = groupId;
      }
      setTabGroups(newGroups);
      setTabGroupMap(newMap);
      persistPrefs({ tabGroups: newGroups, tabGroupMap: newMap });
    } },
    { id: 'command-palette', label: 'Command Palette', chord: kbBindings['command-palette'] ?? undefined, section: 'Navigation', onRun: () => {} },
    { id: 'open-browser', label: 'Open Browser…', section: 'Browser', onRun: () => {
      if (!activeId) return;
      // Defer the actual URL prompt to a React modal — `window.prompt` is
      // disabled by Chromium in Electron, so the historical inline `prompt()`
      // call was a silent dead end.
      setBrowserUrlModalOpen(true);
    } },
    ...(activeId && active.isStreaming ? [{ id: 'stop', label: 'Stop Generation', keys: ['escape'] as string[], section: 'Session', onRun: handleInterrupt }] : []),
    ...sessions.map(s => ({
      id: `switch-${s.id}`,
      label: `Switch to ${s.name}`,
      section: 'Sessions',
      onRun: () => handleSelectSession(s.id),
    })),
    ...slashCommands.map(cmd => ({
      id: `slash-${cmd}`,
      label: `/${cmd}`,
      section: 'Slash Commands',
      onRun: () => { setInput(`/${cmd} `); inputRef.current?.focus(); },
    })),
  ];

  const handleSlashSelect = (cmd: string) => {
    setInput(`/${cmd} `);
  };

  const handleFileMentionSelect = (file: { name: string; path: string; rel: string; type?: 'file' | 'dir' }) => {
    // Replace @query with @filepath (trailing slash signals directory)
    const before = input.slice(0, fileMention.atIdx);
    const suffix = file.type === 'dir' ? '/' : '';
    setInput(`${before}@${file.rel}${suffix} `);
  };

  // LSP language IDs that we support
  const LSP_LANGUAGES = new Set(['typescript', 'typescriptreact', 'javascript', 'javascriptreact']);

  const handleEditorMount = useCallback((editor: MonacoEditor.IStandaloneCodeEditor, monaco: Monaco) => {
    editorRef.current = editor;
    monacoRef.current = monaco;

    const opener = monaco.editor.registerEditorOpener({
      openCodeEditor: async (source: MonacoEditor.ICodeEditor, resource: import('monaco-editor').Uri, selection?: import('monaco-editor').IRange | import('monaco-editor').IPosition) => {
        if (source !== editor || resource.scheme !== 'file') return false;
        if (resource.toString() === source.getModel()?.uri.toString()) return false;
        const range = selection && ('startLineNumber' in selection
          ? selection : { startLineNumber: selection.lineNumber, startColumn: selection.column });
        await navigateToDefinitionRef.current(resource.fsPath, range);
        return true;
      },
    });
    // Monaco uses Cmd+click on macOS. Also accept the requested Ctrl+click.
    const controlClick = editor.onMouseDown((event) => {
      if (!event.event.ctrlKey || event.event.metaKey || event.event.altKey || event.event.shiftKey || !event.target.position ||
          event.target.type !== monaco.editor.MouseTargetType.CONTENT_TEXT) return;
      if (!IS_MAC) return; // Monaco already handles Ctrl+click on Windows/Linux.
      event.event.preventDefault();
      event.event.stopPropagation();
      editor.setPosition(event.target.position);
      void editor.getAction('editor.action.revealDefinition')?.run();
    });
    editor.onDidDispose(() => { opener.dispose(); controlClick.dispose(); });

    // Jump to line/column if specified (search results, go-to-definition)
    if (openFile?.line) {
      const line = openFile.line;
      const column = openFile.column ?? 1;
      setTimeout(() => {
        editor.revealPositionInCenter({ lineNumber: line, column });
        editor.setPosition({ lineNumber: line, column });
        editor.focus();
      }, 50);
    }
    // Cmd+Option+K: reference file/selection in chat
    editor.addAction({
      id: 'reference-in-chat',
      label: 'Reference in Chat',
      keybindings: [
        monaco.KeyMod.CtrlCmd | monaco.KeyMod.Alt | monaco.KeyCode.KeyK,
      ],
      run: (ed) => {
        const model = ed.getModel();
        if (!model) return;
        const selection = ed.getSelection();
        const hasSelection = selection && !selection.isEmpty();
        const filePath = openFile?.path || '';
        const relativePath = explorerRoot && filePath.startsWith(explorerRoot)
          ? filePath.slice(explorerRoot.length + 1)
          : filePath;

        let reference: string;
        if (hasSelection) {
          const startLine = selection!.startLineNumber;
          const endLine = selection!.endLineNumber;
          const lineRef = startLine === endLine ? `L${startLine}` : `L${startLine}-${endLine}`;
          reference = `@${relativePath}:${lineRef}`;
        } else {
          reference = `@${relativePath}`;
        }

        setInput(prev => {
          const sep = prev && !prev.endsWith(' ') ? ' ' : '';
          return `${prev}${sep}${reference} `;
        });
        // Focus the chat input
        setTimeout(() => inputRef.current?.focus(), 50);
      },
    });

    // Cmd+K: open the Command Palette. Monaco reserves Cmd+K as a chord leader
    // (Cmd+K Cmd+S, etc.) and swallows the keydown before it bubbles to the
    // window-level keybinding handler, so we bind it explicitly here and route
    // to the same handler the global registry uses. (Cmd+P isn't a Monaco chord,
    // so the file switcher already works without this.)
    editor.addAction({
      id: 'open-command-palette',
      label: 'Command Palette',
      keybindings: [monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyK],
      run: () => { commandHandlersRef.current['command-palette']?.(); },
    });

    // --- Fix with AI (quick fix + context menu) ---
    const fixWithAiCommandId = 'fix-with-ai-' + Math.random().toString(36).slice(2);
    monaco.editor.registerCommand(fixWithAiCommandId, (_accessor: any, message: string) => {
      setInput(message);
      setTimeout(() => inputRef.current?.focus(), 50);
    });

    monaco.languages.registerCodeActionProvider('*', {
      provideCodeActions(model, _range, context) {
        const diagnostics = context.markers.filter(m => m.severity >= monaco.MarkerSeverity.Warning);
        if (diagnostics.length === 0) return { actions: [], dispose() {} };

        const filePath = openFile?.path || '';
        const relativePath = explorerRoot && filePath.startsWith(explorerRoot)
          ? filePath.slice(explorerRoot.length + 1)
          : filePath;

        // Deduplicate by message to avoid showing identical quick fixes
        const seen = new Set<string>();
        const actions: any[] = [];
        for (const marker of diagnostics) {
          if (seen.has(marker.message)) continue;
          seen.add(marker.message);
          const line = marker.startLineNumber;
          const message = `Fix this error in @${relativePath}:L${line}\n\`\`\`\n${marker.message}\n\`\`\``;
          actions.push({
            title: `Fix with AI: ${marker.message.slice(0, 60)}${marker.message.length > 60 ? '…' : ''}`,
            kind: 'quickfix',
            diagnostics: [marker],
            command: { id: fixWithAiCommandId, title: 'Fix with AI', arguments: [message] },
          });
        }

        return { actions, dispose() {} };
      },
    });

    // Keybinding: Cmd+Shift+. to fix the error at cursor with AI
    editor.addAction({
      id: 'fix-error-with-ai',
      label: 'Fix with AI',
      keybindings: [
        monaco.KeyMod.CtrlCmd | monaco.KeyMod.Shift | monaco.KeyCode.Period,
      ],
      precondition: undefined,
      run: (ed) => {
        const position = ed.getPosition();
        const model = ed.getModel();
        if (!position || !model) return;
        const markers = monaco.editor.getModelMarkers({ resource: model.uri })
          .filter(m => m.severity >= monaco.MarkerSeverity.Warning &&
            position.lineNumber >= m.startLineNumber && position.lineNumber <= m.endLineNumber);
        if (markers.length === 0) return;
        const filePath = openFile?.path || '';
        const relativePath = explorerRoot && filePath.startsWith(explorerRoot)
          ? filePath.slice(explorerRoot.length + 1) : filePath;
        const seen = new Set<string>();
        const errors: string[] = [];
        for (const m of markers) {
          if (seen.has(m.message)) continue;
          seen.add(m.message);
          errors.push(m.message);
        }
        const line = position.lineNumber;
        setInput(`Fix this error in @${relativePath}:L${line}\n\`\`\`\n${errors.join('\n')}\n\`\`\``);
        setTimeout(() => inputRef.current?.focus(), 50);
      },
    });

    // --- Breakpoint gutter ---
    editor.onMouseDown((e) => {
      if (e.target.type === monaco.editor.MouseTargetType.GUTTER_GLYPH_MARGIN && e.target.position) {
        const line = e.target.position.lineNumber;
        const filePath = openFile?.path;
        if (filePath) {
          setDebugBreakpoints(prev => {
            const existing = prev.find(bp => bp.file === filePath && bp.line === line);
            if (existing) return prev.filter(bp => bp !== existing);
            return [...prev, { file: filePath, line, enabled: true }];
          });
        }
      }
    });

    // Preserve the existing diagnostic ownership: the project LSP supplies errors.
    monaco.languages.typescript?.typescriptDefaults?.setDiagnosticsOptions({ noSemanticValidation: true, noSyntaxValidation: true });
    monaco.languages.typescript?.javascriptDefaults?.setDiagnosticsOptions({ noSemanticValidation: true, noSyntaxValidation: true });

    // Read the mounted model, not the active tab captured before React switched it.
    const model = editor.getModel();
    if (model && LSP_LANGUAGES.has(model.getLanguageId()) && activeId) {
      const sid = activeId;
      const connect = async () => {
        const serverUrl = await resolveServerUrl();
        if (editor.getModel() !== model || model.isDisposed()) return;
        let lsp = lspClientRef.current;
        if (!lsp || lspSessionIdRef.current !== sid) {
          lsp?.dispose();
          setLspStatus('connecting');
          const sessionCwd = active.initInfo?.cwd || sessions.find(s => s.id === sid)?.cwd || '/';
          lsp = new LspClient({ serverUrl, sessionId: sid, languageId: 'typescript', rootUri: monaco.Uri.file(sessionCwd).toString(), monaco,
            loadModel: (uri, forEdit) => lspSessionIdRef.current === sid ? loadLspModelRef.current(uri, forEdit) : Promise.resolve(null),
            onDocumentChange: (path, content) => {
              liveBuffersRef.current[liveBufKey(sid, path)] = content;
              if (!externalEditRef.current) updateLocalState(sid, state => ({ ...state, editorTabs: state.editorTabs.map(tab => tab.path === path
                ? { ...tab, dirty: content !== tab.content, preview: content !== tab.content ? false : tab.preview } : tab) }));
            },
          });
          lspClientRef.current = lsp;
          lspSessionIdRef.current = sid;
          await lsp.start();
          if (lspClientRef.current !== lsp) return;
          setLspStatus('running');
        }
        await lsp.start();
        if (lspClientRef.current === lsp && !model.isDisposed()) lsp.syncModel(model);
      };
      void connect().catch(error => { console.warn('LSP start failed:', error); setLspStatus('error'); });
    }
  }, [openFile, explorerRoot, activeId]);

  // Update breakpoint + debug line decorations in the editor
  useEffect(() => {
    const editor = editorRef.current;
    const monaco = monacoRef.current;
    if (!editor || !monaco) return;
    const filePath = openFile?.path;
    if (!filePath) return;

    const decorations: any[] = [];

    // Breakpoint dots
    for (const bp of debugBreakpoints) {
      if (bp.file !== filePath || !bp.enabled) continue;
      decorations.push({
        range: new monaco.Range(bp.line, 1, bp.line, 1),
        options: {
          isWholeLine: false,
          glyphMarginClassName: 'debug-breakpoint',
          glyphMarginHoverMessage: { value: 'Breakpoint' },
        },
      });
    }

    // Current debug line
    if (debugLine && debugLine.file === filePath) {
      decorations.push({
        range: new monaco.Range(debugLine.line, 1, debugLine.line, 1),
        options: {
          isWholeLine: true,
          className: 'debug-current-line',
          glyphMarginClassName: 'debug-current-arrow',
        },
      });
    }

    debugDecorationsRef.current = editor.deltaDecorations(debugDecorationsRef.current, decorations);
  }, [debugBreakpoints, debugLine, openFile?.path]);

  const restartLsp = useCallback(async () => {
    if (!activeId || !monacoRef.current) return;
    lspClientRef.current?.dispose();
    lspClientRef.current = null;
    lspSessionIdRef.current = null;
    setLspStatus('connecting');
    const sessionCwd = active.initInfo?.cwd || sessions.find(s => s.id === activeId)?.cwd || '/';
    const serverUrl = await resolveServerUrl();
    const monaco = monacoRef.current;
    const lsp = new LspClient({ serverUrl, sessionId: activeId, languageId: 'typescript', rootUri: monaco.Uri.file(sessionCwd).toString(), monaco,
      loadModel: (uri, forEdit) => loadLspModelRef.current(uri, forEdit),
      onDocumentChange: (path, content) => {
        liveBuffersRef.current[liveBufKey(activeId, path)] = content;
        if (!externalEditRef.current) updateLocalState(activeId, state => ({ ...state, editorTabs: state.editorTabs.map(tab => tab.path === path
          ? { ...tab, dirty: content !== tab.content, preview: content !== tab.content ? false : tab.preview } : tab) }));
      },
    });
    lspClientRef.current = lsp;
    lspSessionIdRef.current = activeId;
    try {
      await lsp.start();
      if (lspClientRef.current !== lsp) return;
      setLspStatus('running');
      if (openFile) {
        const model = editorRef.current?.getModel();
        if (model) lsp.syncModel(model);
      }
    } catch (e) {
      console.warn('LSP restart failed:', e);
      setLspStatus('error');
    }
  }, [activeId, active.initInfo?.cwd, openFile]);

  // Dispose LSP client when session changes or component unmounts
  useEffect(() => {
    return () => {
      lspClientRef.current?.dispose();
      lspClientRef.current = null;
      lspSessionIdRef.current = null;
      setLspStatus('off');
    };
  }, [activeId]);

  // Reconcile focus-mode workspaces with the host's open-sessions list: drop
  // sessions from workspaces once they close externally (and collapse their
  // panes), while preserving empty placeholder slots.
  //
  // We deliberately do NOT auto-assign open sessions to a workspace anymore —
  // workspaces start empty and the user picks which chats fill each slot. A
  // newly-opened chat therefore stays out of the grid until it's explicitly
  // assigned (via a slot picker or the title-bar "+chat" picker).
  useEffect(() => {
    const hostIds = new Set(orderedOpenSessions.map(s => s.id));
    setFocusWorkspaces(prev => {
      let changed = false;
      const cleaned = prev.map(w => {
        const validIds = w.sessionIds.filter(id => hostIds.has(id));
        const newLayout = reconcileWorkspaceLayout(w.layout, validIds);
        if (
          validIds.length === w.sessionIds.length &&
          sameLayout(newLayout, w.layout)
        ) return w;
        changed = true;
        return { ...w, sessionIds: validIds, layout: newLayout };
      });
      return changed ? cleaned : prev;
    });
  }, [orderedOpenSessions]);

  useEffect(() => {
    persistWorkspaces(focusWorkspaces, activeWorkspaceId);
  }, [focusWorkspaces, activeWorkspaceId]);

  const handleCloseWorkspace = useCallback((id: string) => {
    setFocusWorkspaces(prev => {
      if (prev.length <= 1) return prev;
      const next = prev.filter(w => w.id !== id);
      if (id === activeWorkspaceId) {
        setActiveWorkspaceId(next[0]!.id);
      }
      return next;
    });
  }, [activeWorkspaceId]);

  const handleRenameWorkspace = useCallback((id: string, name: string) => {
    const trimmed = name.trim();
    if (!trimmed) return;
    setFocusWorkspaces(prev => prev.map(w => (w.id === id ? { ...w, name: trimmed } : w)));
  }, []);

  const handleReorderWorkspaces = useCallback((fromId: string, toId: string, position: 'above' | 'below') => {
    if (fromId === toId) return;
    setFocusWorkspaces(prev => {
      const fromIdx = prev.findIndex(w => w.id === fromId);
      if (fromIdx === -1) return prev;
      const moved = prev[fromIdx]!;
      const without = prev.filter((_, i) => i !== fromIdx);
      const toIdx = without.findIndex(w => w.id === toId);
      if (toIdx === -1) return prev;
      const insertAt = position === 'below' ? toIdx + 1 : toIdx;
      const next = [...without];
      next.splice(insertAt, 0, moved);
      return next;
    });
  }, []);

  // A stable accent color per session. Remote sessions keep their assigned
  // color; local ones get a deterministic hue from a palette so each chat has
  // a consistent identity across its focus-mode pane header and message cards.
  const getSessionAccent = useCallback((sid: string): string => {
    // 1. explicit per-session override
    const override = sessionAccents[sid];
    if (override) return override;
    // 2. inherit the session's group accent color, if grouped. Subgroups are
    //    created without a color, so walk up to the ancestor that sets one.
    const gid = tabGroupMap[sid];
    const groupColor = gid ? resolveGroupColor(tabGroups, gid, '') : undefined;
    if (groupColor && GROUP_HEX_COLOR[groupColor]) return GROUP_HEX_COLOR[groupColor]!;
    // 3. remote color
    const s = sessions.find(x => x.id === sid);
    if (s?.remoteColor) return s.remoteColor;
    // 4. deterministic palette hue from the id
    let h = 0;
    for (let i = 0; i < sid.length; i++) h = (h * 31 + sid.charCodeAt(i)) >>> 0;
    return SESSION_ACCENT_PALETTE[h % SESSION_ACCENT_PALETTE.length]!;
  }, [sessions, sessionAccents, tabGroupMap, tabGroups]);

  /** Set (or clear, when color is null) a session's accent override. */
  const handlePickSessionAccent = useCallback((sid: string, color: string | null) => {
    setSessionAccent(sid, color);
  }, [setSessionAccent]);

  // Render a composer for any given session. Used by both layouts: the
  // standard chat tree renders the active session's composer inline; the
  // focus-mode grid renders one per pane so the streaming/loader animation
  // is visible everywhere an agent is working.
  // `inline`: shown outside the sessions view (the Inbox) — focusing it must
  // not jump to the session, and the archive pill has no place there.
  const renderComposer = (sid: string, opts?: { inline?: boolean }) => {
    const s = sessionStates[sid];
    if (!s) return null;
    const isDraft = isDraftSessionId(sid);
    const sess = sessions.find(x => x.id === sid) ?? (isDraft ? pendingSessions.find(x => x.id === sid) : undefined);
    // A stopped provider isn't "offline": sending (or typing) starts it. A
    // draft is ready to send as is — the send is what creates it.
    const rawStatus: ConnectionStatus = isDraft ? 'connected'
      : statuses[sid] || (isPendingSessionId(sid) ? 'connecting' : 'disconnected');
    const status: ConnectionStatus = rawStatus === 'disconnected' && sess?.runtime_status === 'stopped' ? 'connected' : rawStatus;
    const BUILTINS = ['restart', 'default', 'terminal', 't'];
    const sdkCommands = s.initInfo?.slashCommands || [];
    const sessionSlashCommands = [
      ...BUILTINS,
      ...sdkCommands.filter((c: string) => !BUILTINS.includes(c)),
    ];
    return (
      <>
      {!opts?.inline && <ArchiveSuggestionPill
        messages={s.messages}
        streaming={s.isStreaming}
        typing={!!s.input.trim()}
        chord={kbBindings['archive-session'] ?? null}
        onArchive={() => handleCloseTab(sid)}
        className="-mb-1"
      />}
      {!opts?.inline && <NewSessionSuggestionCard
        messages={s.messages}
        streaming={s.isStreaming}
        onCreate={suggestion => handleSuggestedSession(sid, suggestion)}
        onContinue={() => clientRef.current?.sendMessage(sid, 'Continue here, in this session.')}
        className="-mb-1"
      />}
      <ChatComposer
        key={sid}
        sessionId={sid}
        widthClass={chatWidthClass}
        autoFocus={!opts?.inline && sid === activeId}
        input={s.input}
        replies={s.replies ?? []}
        onChangeReplies={(next) => updateLocalState(sid, st => ({ ...st, replies: next(st.replies ?? []) }))}
        getThread={() => scrollRef.current}
        onChangeInput={(val) => setInputForSession(sid, val)}
        pastedImages={s.pastedImages}
        onChangePastedImages={(val) => setPastedImagesForSession(sid, val)}
        attachedFiles={s.attachedFiles ?? []}
        onChangeAttachedFiles={(val) => setAttachedFilesForSession(sid, val)}
        active={s}
        activeSession={sess ?? undefined}
        connectionStatus={status}
        opencodeInfo={opencodeInfo}
        claudeModels={claudeModels}
        defaultModel={defaultModelsByHost[sess?.remoteId || '']?.[sess?.provider || 'claude']}
        defaultPermissionMode={defaultPermissionModeByHost[sess?.remoteId || '']}
        onSetDefaultPermissionMode={(mode) => { void setDefaultPermissionMode(sess?.remoteId, mode); }}
        onSetDefaultModel={(model) => { void setDefaultModel(sess?.remoteId, sess?.provider || 'claude', model); }}
        slashCommands={sessionSlashCommands}
        client={client}
        cwd={s.initInfo?.cwd || sess?.cwd || null}
        onSend={() => handleSend(sid)}
        onRegisterSnippet={(block, badge) => { (snippetMapRef.current[sid] ||= []).push({ block, badge }); }}
        onInterrupt={() => handleInterrupt(sid)}
        onSelectModel={(modelId) => {
          if (isDraft) { patchDraft(sid, { model: modelId || null }); return; }
          if (!clientRef.current) return;
          const prevModel = sess?.model ?? null;
          if (prevModel === (modelId || null)) return;
          clientRef.current.setModel(sid, modelId);
          setSessions(prev => prev.map(x => x.id === sid ? { ...x, model: modelId || null } : x));
        }}
        onSelectPermissionMode={(mode) => {
          if (isDraft) { patchDraft(sid, { permission_mode: mode }); return; }
          if (!clientRef.current) return;
          requestPermissionMode(sid, mode);
        }}
        onSelectEffort={(effort) => {
          if (isDraft) { patchDraft(sid, { effort: effort || null }); return; }
          if (!clientRef.current) return;
          const prevEffort = sess?.effort ?? null;
          if (prevEffort === (effort || null)) return;
          clientRef.current.setEffort(sid, effort);
          setSessions(prev => prev.map(x => x.id === sid ? { ...x, effort: effort || null } : x));
        }}
        onFocus={() => { if (!opts?.inline && sid !== activeId) handleSelectSession(sid); }}
      />
      </>
    );
  };

  const composerNode = activeId ? renderComposer(activeId) : null;

  /**
   * A session with no messages gets the group's new-session screen: the
   * composer centred under a "New session in <folder> with <provider>"
   * headline (see EmptyComposerStage), docking to the bottom once the first
   * message lands.
   *
   * There's no flash risk on tab switch — the composer isn't rendered at all
   * until `session_state` has landed with the replayed history (renderComposer
   * bails on a missing entry). The latch covers the remaining edge: an entry
   * created by some other broadcast that beats the state replay.
   */
  const seenNonEmptyRef = useRef<Set<string>>(new Set());
  const activeStageState = activeId ? sessionStates[activeId] : undefined;
  // System notices (a provider that failed to launch, say) don't make a
  // session non-empty: it can still be recreated under another provider.
  const activeStageEmpty = !activeStageState || !hasConversation(activeStageState.messages);
  if (activeId && !activeStageEmpty) seenNonEmptyRef.current.add(activeId);
  const composerCentered =
    !!activeId
    && !selectedGroupId
    && layoutMode !== 'focus'
    && !!activeStageState
    && activeStageEmpty
    && !seenNonEmptyRef.current.has(activeId);

  // EmptyComposerStage is a full-width child of the chat pane, so centred it
  // would sit on top of the drawers beside the chat (Agents, Resources).
  // While it's centred the pane leaves their width out: padding on the pane,
  // cancelled on the chat row by a matching negative margin so the chat and
  // the drawers keep their size. Docked, the composer spans the whole pane,
  // under the drawers. Measured, not hard-coded: the drawers own their widths.
  const [chatRowEl, setChatRowEl] = useState<HTMLDivElement | null>(null);
  const [stageReserve, setStageReserve] = useState(0);
  const [stageDocking, setStageDocking] = useState(false);
  const stagePrevRef = useRef({ sid: activeId, centered: composerCentered });
  useLayoutEffect(() => {
    const prev = stagePrevRef.current;
    stagePrevRef.current = { sid: activeId, centered: composerCentered };
    const body = chatRowEl?.firstElementChild as HTMLElement | null | undefined;
    if (!chatRowEl || !body || !composerCentered) {
      // First message with a drawer open: widen back alongside the stage's
      // dock tween instead of jumping sideways under the drawer.
      if (stageReserve > 0 && prev.centered && prev.sid === activeId) setStageDocking(true);
      setStageReserve(0);
      return;
    }
    // Measured here too, not only from the observer, so a drawer opening is
    // reserved for before the frame paints rather than one frame later.
    const measure = () => setStageReserve(Math.max(0, Math.round(chatRowEl.clientWidth - body.offsetWidth)));
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(chatRowEl);
    ro.observe(body);
    return () => ro.disconnect();
  }, [chatRowEl, composerCentered, activeId, resourcesOpen, agentsOpen]);
  useEffect(() => {
    if (!stageDocking) return;
    const t = setTimeout(() => setStageDocking(false), 700);
    return () => clearTimeout(t);
  }, [stageDocking]);

  const activeStageSession = activeId
    ? sessions.find(s => s.id === activeId) ?? pendingSessions.find(s => s.id === activeId)
    : undefined;
  const activeStageCwd = activeStageState?.initInfo?.cwd || activeStageSession?.cwd || '';
  const activeStageFolder = activeStageCwd.split('/').filter(Boolean).pop() || activeStageCwd || 'this folder';
  const activeStageProvider = PROVIDER_LABELS[activeStageSession?.provider ?? 'claude']
    ?? (activeStageSession?.provider ?? 'Claude');

  /**
   * Render the per-session chat scroll area (messages + streaming partials +
   * inline permission request). Used by both layouts: the standard view
   * mounts it once for the active session; focus mode mounts it per pane so
   * every session's history and live stream is visible at once.
   *
   * `scrollRef` / `permRequestRef` are global refs tied to the currently-
   * active session's auto-scroll behavior, so we only attach them when this
   * pane is the active one. Non-active panes still scroll naturally — they
   * just don't drive the global scroll-to-bottom indicator.
   */
  const renderChatBody = (sid: string, accent?: string): ReactNode => {
    const cs = getState(sid);
    const status: ConnectionStatus = statuses[sid] || 'disconnected';
    const isActiveSession = sid === activeId;
    return (
      // The tint spans the whole pane; the scroll column inside it is capped
      // by the chat-width preference and centred, so narrowing the chat never
      // leaves a stripe of untinted background beside it.
      <div
        className="flex-1 min-w-0 min-h-0 flex flex-col items-center"
        style={accent && tintChatBackground ? { backgroundColor: `${accent}0d` } : undefined}
      >
      <ChatThread
        sessionId={sid}
        attachRef={isActiveSession ? attachScrollRef : undefined}
        onScroll={isActiveSession ? handleMessagesScroll : undefined}
        className={`w-full ${chatWidthClass} flex-1 min-h-0 overflow-y-auto overflow-x-hidden px-4 py-4 space-y-1`}
      >
        {/* With the composer centred (EmptyComposerStage) the "send a message"
            prompt is redundant and would collide with it — only the
            not-yet-connected states are still worth surfacing, and those go to
            the top so the centre stays clear. */}
        {cs.messages.length === 0 && !(isActiveSession && composerCentered && status === 'connected') && (
          <div className={`flex items-center justify-center ${isActiveSession && composerCentered ? 'pt-2' : 'h-full'}`}>
            <p className="text-zinc-600 text-sm">
              {status === 'connecting' ? 'Connecting to Claude...' :
               status === 'connected' ? 'Send a message to start' :
               'Waiting for connection...'}
            </p>
          </div>
        )}
        {(() => {
          // Older history can be hidden in two places: locally (fetched but
          // beyond the render window) and on the server (evicted from the
          // store, or never sent — subscribe only replays the last 200).
          // `seq` is dense per session starting at 1, so the lowest local seq
          // tells us exactly how many older messages the server still holds.
          let minSeq = Infinity;
          for (const m of cs.messages) {
            if (typeof m.seq === 'number' && m.seq < minSeq) minSeq = m.seq;
          }
          const olderOnServer = Number.isFinite(minSeq) ? Math.max(0, minSeq - 1) : 0;
          const hiddenLocal = Math.max(0, cs.messages.length - visibleMessageCount);
          const totalHidden = hiddenLocal + olderOnServer;
          if (totalHidden <= 0) return null;
          return (
            <button
              className="w-full py-2 text-xs text-zinc-500 hover:text-zinc-300 transition-colors"
              onClick={() => {
                setVisibleMessageCount(prev => prev + 200);
                // Local window doesn't cover the next page — pull the older
                // slice from the server transcript.
                if (hiddenLocal < 200 && olderOnServer > 0) loadOlderMessages(sid, minSeq);
              }}
            >
              Show {Math.min(200, totalHidden)} older messages ({totalHidden} hidden)
            </button>
          );
        })()}
        {(() => {
          // Agent cards nest their sub-agent's tool calls; any other sub-agent
          // message (a workflow's agents) belongs to the Agents drawer.
          const agentCardIds = new Set(cs.messages.filter(m => m.toolName === 'Agent').map(m => m.id));
          const grouped = collapseToolRuns(groupMessages(
            [...cs.messages]
              .filter(m => {
                if (m.agentId && !(m.parentToolUseId && agentCardIds.has(m.parentToolUseId))) return false;
                // Queued user messages render after the live thinking/text
                // preview (below), so the in-flight assistant turn they
                // interrupted stays above them in the timeline. Keeping them
                // in this list would float them above the live preview.
                if (m.isPending) return false;
                if (m.isTerminal && !m.isManagedTerminal) return false;
                // Terminals are a first-class resource rendered only in the
                // bottom Terminals dock — never inline in the chat stream.
                // (Old persisted history may still carry these flags.)
                if (m.isInteractiveTerminal) return false;
                return true;
              })
              .sort((a, b) => messageSortKey(a) - messageSortKey(b))
              .slice(-visibleMessageCount)
          ));
          const activeAskId = cs.permRequest?.toolName === 'AskUserQuestion' ? cs.permRequest.requestId : null;
          // `inFold`: rendered inside a finished turn's folded work, where
          // nothing is ever the live tail of the thread.
          const renderItem = (item: (typeof grouped)[number], i: number, count: number, inFold = false) => {
            const isLast = !inFold && i === count - 1;
            if ('agent' in item) {
              return <AgentBubble key={item.agent.id} agent={item.agent} children={item.children} onOpenTerminal={handleOpenTerminal} />;
            }
            if ('toolRun' in item) {
              const hasContentAfter = inFold || i < count - 1;
              return (
                <ToolRunBubble
                  key={item.items[0]!.id}
                  group={item}
                  onOpenTerminal={handleOpenTerminal}
                  sessionId={sid}
                  client={clientRef.current || undefined}
                  hasContentAfter={hasContentAfter}
                  // Opened turn folds list every step; the live turn shows each
                  // run as one line that rolls through its tools.
                  collapse={!inFold}
                  live={!!cs.isStreaming && !hasContentAfter}
                />
              );
            }
            // Inside the fold, finished reasoning adds nothing the steps don't
            // already say; narration is dimmed below (it's the working-out).
            if (inFold && item.isThinking) return null;
            const isAskTool = item.toolName === 'AskUserQuestion' && Array.isArray((item.toolInput as any)?.questions);
            const hasResult = !!(item as any).toolResult;
            const answerCb = isLast && isAskTool && !hasResult
              ? (answers: Record<string, string>) => {
                  if (activeAskId && item.id === activeAskId && cs.permRequest) {
                    handlePermission(cs.permRequest.requestId, true, { ...cs.permRequest.input, answers });
                    return;
                  }
                  if (!clientRef.current) return;
                  clientRef.current.respondToPermission(sid, item.id, true, { ...(item.toolInput as object), answers });
                  const lines = Object.entries(answers).map(([q, v]) => `- ${q} → ${v}`);
                  clientRef.current.sendMessage(sid, lines.join('\n'));
                }
              : undefined;
            return (
              <div key={item.uiKey ?? item.id} id={`msg-${item.id}`} className={inFold && !item.toolName ? 'opacity-70' : undefined}>
                <MessageBubble
                  message={item}
                  onReply={(message) => updateLocalState(sid, st => ({ ...st, replies: addReply(st.replies, replyFromMessage(message)) }))}
                  onOpenTerminal={handleOpenTerminal}
                  isLast={isLast}
                  onAnswerAskUser={answerCb}
                  sessionId={sid}
                  client={clientRef.current || undefined}
                  accent={accent}
                  interactiveMinimized={item.isInteractiveTerminal ? minimizedShells.has(item.id) : undefined}
                  onToggleInteractiveMinimize={item.isInteractiveTerminal ? toggleShellMinimized : undefined}
                  onCancelPending={(id) => removePendingMessage(sid, id)}
                  onRetry={(id) => retryDelivery(sid, id)}
                  onCancelDelivery={(id) => cancelDelivery(sid, id)}
                />
              </div>
            );
          };
          // A finished turn's narration and tools fold into one line above its
          // answer (lib/turns.ts); the turn still running stays as it streams.
          const turns = foldTurns(grouped, { live: !!cs.isStreaming, interrupted: !!cs.wasInterrupted });
          return turns.map((item, i) => {
            if (isTurnWork(item)) {
              return (
                <TurnFold key={item.key} stats={item.stats} stopped={item.stopped}>
                  {item.items.map((child, j) => renderItem(child, j, item.items.length, true))}
                </TurnFold>
              );
            }
            if (isTurnMedia(item)) return <TurnMediaStrip key={item.key} items={item.items} />;
            return renderItem(item, i, turns.length);
          });
        })()}
        {/* Live thinking/text is no longer a bottom-anchored side channel — it
            renders inline in the grouped list above as `streaming` messages, so
            nothing extra goes here. */}
        {/* Queued user messages — rendered after the in-flight assistant turn so
            they sit below the thinking/text they follow, preserving timeline
            order. */}
        {cs.messages.filter(m => m.isPending).map((m, idx, arr) => (
          <div key={m.id} id={`msg-${m.id}`}>
            <MessageBubble
              message={m}
              onOpenTerminal={handleOpenTerminal}
              isLast={idx === arr.length - 1}
              sessionId={sid}
              client={clientRef.current || undefined}
              accent={accent}
              onCancelPending={(id) => removePendingMessage(sid, id)}
              onRetry={(id) => retryDelivery(sid, id)}
              onCancelDelivery={(id) => cancelDelivery(sid, id)}
            />
          </div>
        ))}
        {/* Inline permission request — skip for AskUserQuestion (rendered inline by the tool card) */}
        {cs.permRequest && cs.permRequest.toolName !== 'AskUserQuestion' && (() => {
          const req = cs.permRequest;
          const input = req.input;
          const isEdit = req.toolName === 'Edit' && typeof input.old_string === 'string' && typeof input.new_string === 'string';
          const isBash = req.toolName === 'Bash' && typeof input.command === 'string';
          const isWrite = req.toolName === 'Write' && typeof input.content === 'string';
          const isPlan = req.toolName === 'ExitPlanMode';
          const planContent = isPlan && typeof input.plan === 'string' ? input.plan as string : null;
          const allowedPrompts = isPlan && Array.isArray(input.allowedPrompts) ? input.allowedPrompts as { tool: string; prompt: string }[] : [];
          const isAskUser = req.toolName === 'AskUserQuestion';
          const askQuestions = isAskUser && Array.isArray(input.questions) ? input.questions as { question: string; header?: string; options?: { label: string; description?: string }[]; multiSelect?: boolean }[] : [];
          const filePath = typeof input.file_path === 'string' ? input.file_path : null;
          const ext = filePath?.split('.').pop() || '';
          const langMap: Record<string, string> = { ts: 'typescript', tsx: 'typescriptreact', js: 'javascript', jsx: 'javascriptreact', py: 'python', rs: 'rust', go: 'go', json: 'json', css: 'css', html: 'html', md: 'markdown', sh: 'shell', bash: 'shell', yml: 'yaml', yaml: 'yaml', toml: 'toml', sql: 'sql' };
          const lang = filePath && isDotenvPath(filePath) ? 'dotenv' : (langMap[ext] || 'plaintext');
          const oldLines = isEdit ? (input.old_string as string).split('\n').length : 0;
          const newLines = isEdit ? (input.new_string as string).split('\n').length : 0;
          const diffHeight = isEdit ? Math.min(Math.max(oldLines, newLines) * 19 + 20, 300) : 0;
          return (
            <div ref={isActiveSession ? permRequestRef : undefined} className={`py-1 pl-3 ml-1 border-l-2 ${isAskUser ? 'border-violet-500/50' : 'border-amber-500/50'}`}>
              <div className="flex items-center gap-2 mb-1">
                <span className="text-[11px] font-mono text-violet-400">{isAskUser ? 'Question' : req.toolName}</span>
                {!isAskUser && <span className="text-[10px] text-amber-400 bg-amber-400/10 px-1.5 py-0.5 rounded">permission required</span>}
              </div>
              {filePath && (
                <p className="text-[11px] text-zinc-500 font-mono mb-1 truncate">{filePath}</p>
              )}
              {req.description && !filePath && (
                <p className="text-[12px] text-zinc-400 mb-1">{req.description}</p>
              )}
              {isEdit && (
                <div className="rounded overflow-hidden border border-border mb-2" style={{ height: diffHeight }}>
                  <DiffEditor
                    original={input.old_string as string}
                    modified={input.new_string as string}
                    language={lang}
                    theme="vs-dark"
                    options={{
                      readOnly: true,
                      renderSideBySide: true,
                      minimap: { enabled: false },
                      scrollBeyondLastLine: false,
                      fontFamily: MONO_FONT_STACK,
                      fontSize: 12,
                      lineNumbers: 'off',
                      glyphMargin: false,
                      folding: false,
                      lineDecorationsWidth: 0,
                      overviewRulerLanes: 0,
                      scrollbar: { vertical: 'hidden', horizontal: 'auto' },
                      renderOverviewRuler: false,
                      contextmenu: false,
                      domReadOnly: true,
                    }}
                  />
                </div>
              )}
              {isBash && (
                <div className="rounded bg-[#0d0d0d] border border-border mb-2 px-3 py-2">
                  <pre className="text-[12px] font-mono text-green-400 whitespace-pre-wrap break-all m-0 leading-snug">
                    <span className="text-zinc-600 select-none">$ </span>{input.command as string}
                  </pre>
                </div>
              )}
              {isWrite && (
                <div className="rounded overflow-hidden border border-border mb-2" style={{ height: Math.min(((input.content as string).split('\n').length) * 19 + 20, 250) }}>
                  <Editor
                    value={input.content as string}
                    language={lang}
                    theme="vs-dark"
                    options={{
                      readOnly: true,
                      minimap: { enabled: false },
                      scrollBeyondLastLine: false,
                      fontFamily: MONO_FONT_STACK,
                      fontSize: 12,
                      lineNumbers: 'on',
                      glyphMargin: false,
                      folding: false,
                      overviewRulerLanes: 0,
                      scrollbar: { vertical: 'hidden', horizontal: 'auto' },
                      renderOverviewRuler: false,
                      contextmenu: false,
                      domReadOnly: true,
                    }}
                  />
                </div>
              )}
              {isPlan && (
                <div className="rounded border border-violet-500/30 bg-violet-500/5 mb-2 px-3 py-2 flex items-center justify-between gap-3">
                  <div className="flex items-center gap-2 min-w-0">
                    <span className="text-[10px] text-violet-400">◆</span>
                    <span className="text-[11px] text-violet-300 font-semibold uppercase tracking-wide shrink-0">Plan</span>
                    <span className="text-[11px] text-zinc-500 truncate">
                      {planContent ? (planContent.split('\n').find(l => l.trim()) || '').slice(0, 80) : 'No plan content'}
                    </span>
                  </div>
                  {planContent && !cs.openPlan && (
                    <button
                      className="text-[11px] text-violet-300 hover:text-violet-200 hover:bg-violet-500/15 rounded px-2 py-0.5 shrink-0"
                      onClick={() => updateLocalState(sid, s => ({
                        ...s,
                        openPlan: { content: planContent, allowedPrompts },
                        lastPlan: { content: planContent, allowedPrompts },
                        openMockup: null, openTerminalId: null, diffView: null,
                      }))}
                      title="Reopen plan in the side panel"
                    >
                      Open in side panel
                    </button>
                  )}
                </div>
              )}
              {isAskUser && askQuestions.length > 0 && (
                <AskUserQuestionForm
                  questions={askQuestions}
                  onSubmit={(answers) => {
                    handlePermission(req.requestId, true, { ...input, answers });
                  }}
                />
              )}
              {!isEdit && !isBash && !isWrite && !isPlan && !isAskUser && (
                <pre className="text-[11px] text-zinc-500 whitespace-pre-wrap break-all m-0 mb-2 bg-transparent p-0 max-h-40 overflow-auto leading-tight">
                  {JSON.stringify(input, null, 2)}
                </pre>
              )}
              {!isAskUser && <div className="flex items-center gap-2">
                <button
                  className="flex items-center gap-1.5 px-3 py-1 rounded text-[12px] bg-green-600/15 text-green-400 hover:bg-green-600/25 transition-colors"
                  onClick={() => {
                    handlePermission(req.requestId, true);
                    if (isPlan && clientRef.current) {
                      setSessions(prev => prev.map(s => s.id === sid ? { ...s, permission_mode: 'acceptEdits' } : s));
                    }
                  }}
                >
                  Allow
                </button>
                {isPlan && (
                  <button
                    className="flex items-center gap-1.5 px-3 py-1 rounded text-[12px] bg-violet-600/15 text-violet-400 hover:bg-violet-600/25 transition-colors"
                    onClick={() => {
                      handlePermission(req.requestId, true);
                      if (clientRef.current) {
                        setSessions(prev => prev.map(s => s.id === sid ? { ...s, permission_mode: 'acceptEdits' } : s));
                        clientRef.current.setPermissionMode(sid, 'acceptEdits');
                        clientRef.current.updateSession(sid, { permissionMode: 'acceptEdits' }).catch(() => {});
                      }
                    }}
                  >
                    Approve &amp; Accept Edits
                  </button>
                )}
                {isPlan && (
                  <button
                    className="flex items-center gap-1.5 px-3 py-1 rounded text-[12px] bg-amber-600/15 text-amber-400 hover:bg-amber-600/25 transition-colors"
                    onClick={() => {
                      handlePermission(req.requestId, true);
                      if (clientRef.current) {
                        setSessions(prev => prev.map(s => s.id === sid ? { ...s, permission_mode: 'bypassPermissions' } : s));
                        clientRef.current.setPermissionMode(sid, 'bypassPermissions');
                        clientRef.current.updateSession(sid, { permissionMode: 'bypassPermissions' }).catch(() => {});
                      }
                    }}
                    title="Approve the plan and stop asking for permission for the rest of the session"
                  >
                    Approve &amp; Bypass
                  </button>
                )}
                <button
                  className="flex items-center gap-1.5 px-3 py-1 rounded text-[12px] bg-red-600/15 text-red-400 hover:bg-red-600/25 transition-colors"
                  onClick={() => handlePermission(req.requestId, false)}
                >
                  Deny
                </button>
              </div>}
            </div>
          );
        })()}
      </ChatThread>
      </div>
    );
  };

  // The titlebar. Horizontal and focus layouts pin it across the window;
  // the standard layout renders it inside the floating content panel as the
  // path bar (project / branch / session), with the sidebar running full
  // height beside it.
  const isStandardShell = layoutMode === 'standard';
  const sessionHistoryControls = (
    <>
      <ActivityBarSessionActions
        closedSessions={closedSessions}
        onReopen={handleReopenSession}
        onArchive={handleArchiveSession}
      />
      <RunningInstancesButton
        sessions={sessions}
        sessionStreaming={sessionStreaming}
        sessionHasPermission={sessionHasPermission}
        onStop={handleStopInstance}
      />
    </>
  );
  const titlebar = (
    <>
        {/* Custom title bar — system chrome is hidden via Electron's
         *  `titleBarStyle: 'hiddenInset'`, which keeps the macOS traffic lights
         *  on the left and frees up the rest of the bar for our own content.
         *  The whole strip is a drag region, except for interactive controls
         *  (layout-mode pill) which opt out with `app-region: no-drag`. */}
        <div
          className={`app-titlebar flex items-center select-none ${
            isStandardShell
              ? 'path-bar relative shrink-0 h-12 pl-2.5 pr-3 border-b'
              : `fixed top-0 left-0 right-0 z-[9999] border-b ${layoutMode === 'horizontal'
                ? 'h-10 bg-[#131418] border-[#2a2b30]'
                : 'h-9 bg-base border-border'}`
          }`}
          style={{ WebkitAppRegion: 'drag' } as React.CSSProperties}
        >
          {/* Reserve room for macOS traffic lights / Windows left padding.
              In the standard shell the sidebar owns that corner — unless it's
              collapsed, and then the lights sit over the panel's top-left. */}
          {isStandardShell
            ? null
            : IS_MAC ? <div className="w-20 shrink-0" /> : <div className="w-3 shrink-0" />}

          {/* Session controls — collapse toggle (standard only) +
              history. Live in the titlebar so the activity bar stays focused
              on view switching, and so they're reachable in every mode. In the
              standard shell history/running move to the right-hand cluster so
              the left reads as a path. */}
          <div
            className="flex items-center gap-0.5 mr-1 shrink-0"
            style={{ WebkitAppRegion: 'no-drag' } as React.CSSProperties}
          >
            {isStandardShell && (
              <button
                className="w-7 h-7 flex items-center justify-center rounded-md text-zinc-500 hover:text-zinc-200 hover:bg-surface-light transition-colors"
                onClick={toggleTabsCollapsed}
                title={tabsCollapsed ? 'Show sidebar' : 'Hide sidebar'}
                aria-label={tabsCollapsed ? 'Show sidebar' : 'Hide sidebar'}
              >
                <PanelLeft className="w-[15px] h-[15px]" strokeWidth={1.6} />
              </button>
            )}
            {!isStandardShell && sessionHistoryControls}
          </div>

          {/* Path: / project / branch / session. */}
          {isStandardShell && (
            <>
              <span className="path-slash" aria-hidden>/</span>
              <ProjectSwitcher
                projects={projects}
                activeProjectId={scopedProjectId}
                totalSessions={orderedOpenSessions.length}
                onSelect={setActiveProjectId}
                onNew={() => setProjectDialog('')}
                onEdit={(id) => setProjectDialog(id)}
              />
            </>
          )}
          {isStandardShell && gitBranch && (
            <>
              <span className="path-slash" aria-hidden>/</span>
              <button
                type="button"
                onClick={(e) => { e.stopPropagation(); openBranchMenu(e.currentTarget); }}
                className="h-7 flex items-center gap-1.5 px-2 rounded-md text-zinc-300 hover:bg-surface-light transition-colors shrink-0"
                style={{ WebkitAppRegion: 'no-drag' } as React.CSSProperties}
                title="Switch branch"
              >
                <GitBranch className="w-3.5 h-3.5 text-zinc-500" strokeWidth={1.6} />
                <span className="font-mono text-[12px]">{gitBranch}</span>
              </button>
            </>
          )}
          {isStandardShell && activeId && activeNavView === 'sessions' && !selectedGroupId && (
            <>
              <span className="path-slash" aria-hidden>/</span>
              <span className="text-[13px] font-medium text-zinc-200 truncate min-w-0 max-w-[260px] mr-2">
                {(activeSession ?? pendingSessions.find(s => s.id === activeId))?.name}
              </span>
            </>
          )}
          {isStandardShell && activeNavView !== 'sessions' && (
            <>
              <span className="path-slash" aria-hidden>/</span>
              <span className="text-[13px] font-medium text-zinc-200 mr-2">
                {activeNavView === 'overview' ? 'Overview' : activeNavView === 'inbox' ? 'Inbox' : activeNavView === 'sessions-board' ? 'Board' : activeNavView === 'agent' ? 'Agent' : 'Automations'}
              </span>
            </>
          )}

          {/* Active-session info controls — relocated here from the old
              per-chat info bar. Sits just after the session controls on the
              left; opts out of the window drag region so the buttons click. */}
          {activeId && (!isStandardShell || activeNavView === 'sessions') && (
            <div
              className="flex items-center gap-2 mr-2 min-w-0 shrink"
              style={{ WebkitAppRegion: 'no-drag' } as React.CSSProperties}
            >
              {!isStandardShell && activeSession?.provider && (
                <span className="text-[10px] uppercase tracking-wider px-1.5 py-0.5 rounded bg-surface-light text-zinc-300 font-semibold">
                  {activeSession.provider === 'claude' ? 'Claude'
                    : activeSession.provider === 'codex' ? 'Codex'
                    : activeSession.provider === 'opencode' ? 'OpenCode'
                    : activeSession.provider}
                </span>
              )}
              {!isStandardShell && active.initInfo?.version && (
                <span className="text-xs text-zinc-600">
                  v{active.initInfo.version} · {active.initInfo.tools.length} tools
                </span>
              )}

              {getNative() && (
                <button
                  className={`w-7 h-6 flex items-center justify-center rounded-md transition-colors ${
                    floatingIds.includes(activeId)
                      ? 'text-[#c8956b] bg-[#c8956b]/15'
                      : 'text-zinc-500 hover:text-[#c8956b] hover:bg-surface-light'
                  }`}
                  onClick={() => toggleBubble(activeId)}
                  title={floatingIds.includes(activeId) ? 'Stop floating this chat' : 'Float this chat as a bubble'}
                  aria-label={floatingIds.includes(activeId) ? 'Stop floating this chat' : 'Float this chat as a bubble'}
                >
                  <MessageCircle className="w-3.5 h-3.5" />
                </button>
              )}

              {/* Plugin-contributed linked-item pickers (e.g. ticket linker) */}
              <PluginLinkedItemPickers sessionId={activeId} />

              {/* PR badges — one chip per linked PR, so a session spanning two
                  repos shows both. The trailing button opens the picker. */}
              <div className="relative flex items-center gap-1">
                {linkedPrs.map(link => (
                  <button
                    key={`${link.repo || ''}#${link.prNumber}`}
                    className="flex items-center gap-1.5 px-2 py-0.5 rounded text-[11px] bg-green-500/15 text-green-400 border border-green-500/25 hover:bg-green-500/25 transition-colors"
                    onClick={(e) => { e.stopPropagation(); openLinkedPr(link); }}
                    onContextMenu={(e) => { e.preventDefault(); e.stopPropagation(); setShowPrDropdown(!showPrDropdown); }}
                    title={`${link.repo ? `${link.repo} ` : ''}PR #${link.prNumber}: ${link.title} (right-click to change)`}
                  >
                    <svg className="w-3 h-3" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2"><circle cx="18" cy="18" r="3" /><circle cx="6" cy="6" r="3" /><path d="M6 9v12M18 9a9 9 0 01-9 9" /></svg>
                    #{link.prNumber}
                  </button>
                ))}
                <button
                  className="flex items-center gap-1.5 px-2 py-0.5 rounded text-[11px] text-zinc-600 hover:text-zinc-400 hover:bg-surface-light border border-transparent transition-colors"
                  onClick={(e) => { e.stopPropagation(); setShowPrDropdown(!showPrDropdown); }}
                  title={linkedPrs.length ? 'Link another PR' : 'Link a PR'}
                >
                  {linkedPrs.length ? (
                    <svg className="w-3 h-3" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2"><path d="M12 5v14M5 12h14" strokeLinecap="round" /></svg>
                  ) : (
                    <>
                      <svg className="w-3 h-3" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2"><circle cx="18" cy="18" r="3" /><circle cx="6" cy="6" r="3" /><path d="M6 9v12M18 9a9 9 0 01-9 9" /></svg>
                      Link PR
                    </>
                  )}
                </button>

                {showPrDropdown && (
                  <div
                    className="absolute left-0 top-7 z-50 w-80 max-h-80 bg-[#2a2a2a] border border-border-light rounded-lg shadow-xl overflow-hidden"
                    onClick={(e) => e.stopPropagation()}
                  >
                    {/* Already-linked PRs first. They're listed here as well as
                        below because a link from the session's *other* repo
                        never appears in `sessionPrs`, and would otherwise be
                        impossible to unlink from the UI. */}
                    {linkedPrs.length > 0 && (
                      <div className="border-b border-border">
                        {linkedPrs.map(link => (
                          <div
                            key={`linked-${link.repo || ''}#${link.prNumber}`}
                            className="w-full flex items-center gap-2 px-3 py-1.5 text-[11px] hover:bg-surface-light transition-colors"
                          >
                            <span className="text-green-400 shrink-0">#{link.prNumber}</span>
                            <span className="text-zinc-400 truncate flex-1 min-w-0">{link.repo || link.title}</span>
                            <button
                              className="text-zinc-600 hover:text-red-400 transition-colors shrink-0"
                              title={`Unlink #${link.prNumber}`}
                              onClick={() => {
                                dropPrLink(link);
                                if (linkedPrs.length === 1) setShowPrDropdown(false);
                              }}
                            >
                              <svg className="w-3 h-3" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2"><path d="M18 6L6 18M6 6l12 12" strokeLinecap="round" /></svg>
                            </button>
                          </div>
                        ))}
                        {linkedPrs.length > 1 && (
                          <button
                            className="w-full px-3 py-1.5 text-[11px] text-red-400 hover:bg-surface-light transition-colors text-left"
                            onClick={() => { dropPrLink(); setShowPrDropdown(false); }}
                          >
                            Unlink all
                          </button>
                        )}
                      </div>
                    )}
                    <div className="overflow-y-auto max-h-52">
                      {sessionPrs.length === 0 ? (
                        <div className="px-3 py-3 text-[11px] text-zinc-600">No pull requests found for this repo.</div>
                      ) : sessionPrs.map(pr => {
                        const isLinked = linkedPrs.some(l => l.prNumber === pr.number);
                        const stateColor = pr.isDraft ? 'bg-amber-400' : pr.state === 'OPEN' ? 'bg-green-400' : pr.state === 'MERGED' ? 'bg-violet-400' : 'bg-zinc-500';
                        return (
                          <button
                            key={pr.number}
                            className={`w-full flex items-start gap-2 px-3 py-2 text-left hover:bg-surface-light transition-colors ${isLinked ? 'bg-green-500/10' : ''}`}
                            title={isLinked ? 'Click to unlink' : 'Click to link'}
                            onClick={() => {
                              const link: PrLink = {
                                prNumber: pr.number, title: pr.title, url: pr.url,
                                headRefName: pr.headRefName, state: pr.state,
                                repo: repoFromPrUrl(pr.url),
                                cwd: activeSession?.cwd,
                                linkedAt: Date.now(), linkedBy: 'user',
                              };
                              // Clicking a linked PR toggles it off — that's how
                              // you swap one of several links without losing the
                              // others.
                              if (isLinked) dropPrLink(link);
                              else persistPrLink(link);
                              setShowPrDropdown(false);
                            }}
                          >
                            <span className={`w-1.5 h-1.5 rounded-full shrink-0 mt-1.5 ${stateColor}`} />
                            <div className="min-w-0">
                              <div className="flex items-center gap-1">
                                <span className="text-[10px] text-green-400 shrink-0">#{pr.number}</span>
                                <span className="text-[11px] text-zinc-300 truncate">{pr.title}</span>
                              </div>
                              <span className="text-[10px] text-zinc-600 font-mono">{pr.headRefName}</span>
                            </div>
                          </button>
                        );
                      })}
                    </div>
                  </div>
                )}
              </div>

            </div>
          )}

          {/* Horizontal mode: session tab strip takes the middle.
              Standard/Focus mode: centered "current session" pill opens
              the command palette. */}
          {layoutMode === 'horizontal' ? (
            <SessionTabStrip
              sessions={orderedOpenSessions}
              activeSessionId={activeId}
              sessionStatuses={statuses}
              sessionStreaming={sessionStreaming}
              sessionInterrupted={sessionInterrupted}
              sessionTurnComplete={turnCompleteIds}
              sessionHasPermission={sessionHasPermission}
              tabGroups={sidebarGroups}
              tabGroupMap={mergedGroupMap}
              groupRemoteInfo={groupRemoteInfo}
              expandedGroupIds={expandedGroupIds}
              onSelect={handleSelectSession}
              onClose={handleCloseTab}
              onQuickDelete={handleQuickDeleteSession}
              onNew={handleNewSession}
              onToggleGroup={handleToggleGroup}
              onCloseGroup={handleRequestDeleteGroup}
            />
          ) : isStandardShell ? (
            <>
              <div className="flex-1" />
              {/* Right-aligned search, as in the path-bar design: the session
                  name already sits in the path, so the pill just says Search. */}
              <button
                onClick={() => { setPaletteMode('commands'); setShowPalette(true); }}
                title="Commands (⌘K) · Go to file (⌘P)"
                className="path-search group h-[30px] w-[220px] shrink-0 pl-2.5 pr-1.5 mr-1.5 flex items-center gap-2 rounded-[7px] bg-surface-light text-zinc-600 transition-colors"
                style={{ WebkitAppRegion: 'no-drag' } as React.CSSProperties}
              >
                <Search className="w-[15px] h-[15px] shrink-0" strokeWidth={1.6} />
                <span className="flex-1 text-left text-[13px]">Search</span>
                <kbd className="path-kbd">⌘K</kbd>
              </button>
              <div className="flex items-center gap-0.5 mr-1" style={{ WebkitAppRegion: 'no-drag' } as React.CSSProperties}>
                {sessionHistoryControls}
              </div>
            </>
          ) : (
            <>
              <div className="flex-1" />
              <button
                onClick={() => { setPaletteMode('commands'); setShowPalette(true); }}
                title="Commands (⌘K) · Go to file (⌘P)"
                className="group absolute left-1/2 -translate-x-1/2 h-6 w-[420px] max-w-[40vw] px-2.5 flex items-center gap-2 bg-surface hover:bg-surface-light border border-border hover:border-border-light rounded-md transition-colors"
                style={{ WebkitAppRegion: 'no-drag' } as React.CSSProperties}
              >
                <Search className="w-3.5 h-3.5 shrink-0 text-zinc-500 group-hover:text-zinc-400" />
                <span className="flex-1 min-w-0 text-center text-[12px] font-medium text-zinc-200 truncate">
                  {(activeSession ?? pendingSessions.find(s => s.id === activeId))?.name ?? 'No active session'}
                </span>
                <span className="flex items-center gap-0.5 shrink-0 text-[10px] text-zinc-500 group-hover:text-zinc-400 font-mono">
                  <kbd className="px-1 py-px bg-surface-lighter border border-border rounded">⌘</kbd>
                  <kbd className="px-1 py-px bg-surface-lighter border border-border rounded">P</kbd>
                </span>
              </button>
            </>
          )}

          {/* Port forwards chip — renders when the session lives on a remote,
              when this browser is on another machine, or when either kind of
              forward is open. The popover handles its own visibility. */}
          <div className="ml-auto mr-1.5 flex items-center" style={{ WebkitAppRegion: 'no-drag' } as React.CSSProperties}>
            <PortForwardsPopover
              client={client}
              session={activeSession}
              tunnelStatus={activeSession?.remoteId ? remoteStatuses[activeSession.remoteId]?.status : undefined}
              publishedPorts={activeSession ? publishedPorts[activeSession.id] : undefined}
              viewerIsRemote={viewerIsRemote}
            />
          </div>

          {/* Right cluster: workspace actions (only in focus mode) + layout
              switcher. Both groups opt out of the drag region so clicks
              register as button presses instead of starting a window drag. */}
          {layoutMode === 'focus' && (
            <div
              className="mr-1.5 flex items-center gap-0.5 relative"
              style={{ WebkitAppRegion: 'no-drag' } as React.CSSProperties}
            >
              <button
                ref={addChatBtnRef}
                onClick={() => setAddChatPickerOpen(v => !v)}
                title="Add a chat to this workspace"
                className="w-7 h-6 flex items-center justify-center rounded-md text-zinc-500 hover:text-zinc-200 hover:bg-surface-light transition-colors"
              >
                <BookmarkPlus className="w-3.5 h-3.5" />
              </button>
              <button
                onClick={handleNewSession}
                title="New chat in this workspace"
                className="w-7 h-6 flex items-center justify-center rounded-md text-zinc-500 hover:text-zinc-200 hover:bg-surface-light transition-colors"
              >
                <MessageSquarePlus className="w-3.5 h-3.5" />
              </button>
              {addChatPickerOpen && (() => {
                // Group sessions by their tab-group id (using `tabGroupMap`),
                // collecting ungrouped sessions into a synthetic "Ungrouped"
                // bucket so every session shows up even if it isn't grouped.
                const buckets = new Map<string, { id: string; name: string; sessions: SessionInfo[] }>();
                const UNGROUPED = '__ungrouped__';
                for (const s of orderedOpenSessions) {
                  const gid = tabGroupMap[s.id] ?? UNGROUPED;
                  if (!buckets.has(gid)) {
                    const meta = gid === UNGROUPED
                      ? { id: UNGROUPED, name: 'Ungrouped' }
                      : { id: gid, name: tabGroups[gid]?.name ?? 'Group' };
                    buckets.set(gid, { ...meta, sessions: [] });
                  }
                  buckets.get(gid)!.sessions.push(s);
                }
                const sections = Array.from(buckets.values());
                return (
                  <div
                    ref={addChatPickerRef}
                    className="absolute right-0 top-7 z-[10000] w-72 max-h-[420px] overflow-y-auto bg-surface border border-border-light rounded-lg shadow-xl py-1"
                  >
                    {orderedOpenSessions.length === 0 ? (
                      <div className="px-3 py-4 text-xs text-zinc-500 text-center">No open chats.</div>
                    ) : (
                      sections.map(section => (
                        <div key={section.id}>
                          <div className="px-3 pt-2 pb-1 text-[10px] uppercase tracking-wider text-zinc-500 font-semibold">
                            {section.name}
                          </div>
                          {section.sessions.map(s => {
                            const inWs = activeWorkspace?.sessionIds.includes(s.id) ?? false;
                            const status = statuses[s.id] || 'disconnected';
                            const dot =
                              status === 'connected' ? 'bg-green-400' :
                              status === 'connecting' ? 'bg-amber-400' :
                              'bg-zinc-600';
                            return (
                              <button
                                key={s.id}
                                disabled={inWs}
                                onClick={() => {
                                  addSessionToActiveWorkspace(s.id);
                                  setAddChatPickerOpen(false);
                                }}
                                className="w-full px-3 py-1.5 flex items-center gap-2 text-left hover:bg-surface-light disabled:opacity-40 disabled:hover:bg-transparent"
                              >
                                <span className={`w-2 h-2 rounded-full shrink-0 ${dot}`} />
                                <div className="flex-1 min-w-0">
                                  <div className="text-[12.5px] text-zinc-200 truncate">{s.name}</div>
                                  <div className="text-[10.5px] text-zinc-500 font-mono truncate">{s.cwd}</div>
                                </div>
                                {inWs && (
                                  <span className="text-[10px] text-zinc-500 shrink-0">In workspace</span>
                                )}
                              </button>
                            );
                          })}
                        </div>
                      ))
                    )}
                  </div>
                );
              })()}
            </div>
          )}

          {/* Right: theme toggle + new-terminal + layout-mode pill (clickable — opt out of drag) */}
          <button
            onClick={() => setTheme(theme === 'light' ? 'dark' : 'light')}
            title={theme === 'light' ? 'Switch to dark mode' : 'Switch to light mode'}
            aria-label={theme === 'light' ? 'Switch to dark mode' : 'Switch to light mode'}
            style={{ WebkitAppRegion: 'no-drag' } as React.CSSProperties}
            className={isStandardShell ? "mr-0.5 flex items-center justify-center w-7 h-7 rounded-md text-zinc-500 hover:text-zinc-200 hover:bg-surface-light transition-colors" : "mr-1.5 flex items-center justify-center w-7 h-7 rounded-lg bg-surface border border-border text-zinc-500 hover:text-zinc-300 transition-colors"}
          >
            {theme === 'light'
              ? <Moon className="w-4 h-4" strokeWidth={1.75} />
              : <Sun className="w-4 h-4" strokeWidth={1.75} />}
          </button>
          <button
            onClick={() => spawnNewTerminal()}
            title="New terminal"
            aria-label="New terminal"
            style={{ WebkitAppRegion: 'no-drag' } as React.CSSProperties}
            className={isStandardShell ? "mr-0.5 flex items-center justify-center w-7 h-7 rounded-md text-zinc-500 hover:text-zinc-200 hover:bg-surface-light transition-colors" : "mr-1.5 flex items-center justify-center w-7 h-7 rounded-lg bg-surface border border-border text-zinc-500 hover:text-zinc-300 transition-colors"}
          >
            <Terminal className="w-4 h-4" strokeWidth={1.75} />
          </button>
          <div
            className={isStandardShell ? "mr-2 flex items-center gap-0.5 rounded-lg p-0.5" : "mr-1.5 flex items-center gap-0.5 bg-surface border border-border rounded-lg p-0.5"}
            style={{ WebkitAppRegion: 'no-drag' } as React.CSSProperties}
          >
            <button
              onClick={() => changeLayoutMode('standard')}
              className={`flex items-center justify-center w-7 h-6 rounded-md transition-colors ${
                layoutMode === 'standard'
                  ? 'bg-surface-lighter text-zinc-100 ring-1 ring-border-light'
                  : 'text-zinc-500 hover:text-zinc-300'
              }`}
              title="Standard layout (vertical tabs)"
            >
              <PanelsTopLeft className="w-3.5 h-3.5" />
            </button>
            <button
              onClick={() => changeLayoutMode('horizontal')}
              className={`flex items-center justify-center w-7 h-6 rounded-md transition-colors ${
                layoutMode === 'horizontal'
                  ? 'bg-surface-lighter text-zinc-100 ring-1 ring-border-light'
                  : 'text-zinc-500 hover:text-zinc-300'
              }`}
              title="Horizontal tabs"
            >
              <PanelTop className="w-3.5 h-3.5" />
            </button>
            <button
              onClick={() => changeLayoutMode('focus')}
              className={`flex items-center justify-center w-7 h-6 rounded-md transition-colors ${
                layoutMode === 'focus'
                  ? 'bg-surface-lighter text-zinc-100 ring-1 ring-border-light'
                  : 'text-zinc-500 hover:text-zinc-300'
              }`}
              title="Chat Focus layout"
            >
              <LayoutGrid className="w-3.5 h-3.5" />
            </button>
          </div>
          {/* File-explorer panel toggle — pinned to the far right of the
              titlebar, since the Explorer is docked on the right of the chat. */}
          {activeNavView === 'sessions' && (
            <button
              onClick={() => setExplorerCollapsed(c => !c)}
              title={explorerCollapsed ? 'Show file explorer' : 'Hide file explorer'}
              aria-label={explorerCollapsed ? 'Show file explorer' : 'Hide file explorer'}
              style={{ WebkitAppRegion: 'no-drag' } as React.CSSProperties}
              className={`${IS_MAC ? (isStandardShell ? 'mr-0' : 'mr-3') : 'mr-36'} w-7 h-7 flex items-center justify-center rounded-md transition-colors ${
                explorerCollapsed ? 'text-zinc-500 hover:text-zinc-200 hover:bg-surface-light' : 'text-zinc-200 bg-surface-light'
              }`}
            >
              <PanelRight className="w-3.5 h-3.5" />
            </button>
          )}
        </div>
    </>
  );

  return (
    <Providers>
      <div className="h-screen bg-base flex flex-col overflow-hidden">
        {layoutMode !== 'standard' && titlebar}
        {layoutMode === 'focus' ? (
          <div className="flex-1 flex min-h-0 min-w-0 pt-9 relative">
            <ChatFocusLayout
              sessions={orderedOpenSessions}
              activeSessionId={activeId}
              onSelectSession={handleSelectSession}
              paneAccent={colorChatBySession ? getSessionAccent : undefined}
              accentPalette={SESSION_ACCENT_PALETTE}
              onPickAccent={handlePickSessionAccent}
              onExpandSession={(sid) => { handleSelectSession(sid); changeLayoutMode('standard'); }}
              renderComposer={renderComposer}
              renderBody={(sid) => renderChatBody(sid, colorChatBySession ? getSessionAccent(sid) : undefined)}
              workspaces={focusWorkspaces}
              setWorkspaces={setFocusWorkspaces}
              activeWorkspaceId={activeWorkspaceId}
              setActiveWorkspaceId={setActiveWorkspaceId}
              onCloseWorkspace={handleCloseWorkspace}
              onRenameWorkspace={handleRenameWorkspace}
              onReorderWorkspaces={handleReorderWorkspaces}
            />
            {/* Off-screen-but-measurable anchor that keeps the embedded
                BrowserView attached (and its bounds fresh) while the panel
                chrome is unmounted. Without it the webview's bounds would
                go stale on layout switches and the page would jump on the
                way back to standard layout. */}
            {browserOpen && activeId && activeBrowser && active.activeBrowserName && (
              <FocusBrowserAnchor
                label={browserLabelFor(activeId, active.activeBrowserName)}
                url={activeBrowser.url}
                title={activeBrowser.title}
                openSeq={activeBrowser.openSeq}
                cookieJar={activeBrowser.cookieJar}
              />
            )}
          </div>
        ) : (
        <div className={`flex-1 flex min-h-0 min-w-0 ${layoutMode === 'horizontal' ? 'pt-10' : isStandardShell ? '' : 'pt-9'}`}>
          {/* Standard layout keeps the vertical TabBar sidebar; horizontal
              layout drops it because the SessionTabStrip in the titlebar
              handles session navigation. */}
          {layoutMode === 'standard' && (
            <TabBar
              sessions={scopedSidebar.sessions}
              closedSessions={closedSessions}
              activeSessionId={activeId}
              sessionStatuses={statuses}
              sessionStreaming={sessionStreaming}
              sessionInterrupted={sessionInterrupted}
              sessionTurnComplete={turnCompleteIds}
              sessionAwaitingReply={awaitingReplyIds}
              sessionHasPermission={sessionHasPermission}
              sessionActivity={sessionActivity}
              sessionLastMessageAt={sessionLastMessageAt}
              sessionLastSentAt={sessionLastSentAt}
              pinnedSessionIds={pinnedSessionIds}
              onTogglePin={handleTogglePin}
              onKeepSession={id => { void clientRef.current?.keepSession(id); }}
              onSelect={handleSelectSession}
              onNew={newSessionInScope}
              onClose={handleCloseTab}
              onReopen={handleReopenSession}
              onRename={handleRenameSession}
              onReorder={handleReorder}
              accentPalette={SESSION_ACCENT_PALETTE}
              getSessionAccent={getSessionAccent}
              onPickSessionAccent={colorChatBySession ? handlePickSessionAccent : undefined}
              tabGroups={scopedSidebar.groups}
              tabGroupMap={scopedSidebar.map}
              projectSections={projectSections}
              inboxCount={inboxRows.length}
              groupRemoteInfo={groupRemoteInfo}
              expandedGroupIds={expandedGroupIds}
              onCreateGroup={handleCreateGroup}
              onCreateFreeGroup={handleCreateFreeGroup}
              onGroupTabs={handleGroupTabs}
              onAddToGroup={handleAddToGroup}
              onUngroupTab={handleUngroupTab}
              onToggleGroup={handleToggleGroup}
              onCreateSubgroup={handleCreateSubgroup}
              onEditGroupFolder={(groupId) => { if (tabGroups[groupId]) setGroupFolderEdit(groupId); }}
              onMoveGroup={handleMoveGroup}
              onAutoGroupSessions={handleAutoGroupSessions}
              onRenameGroup={handleRenameGroup}
              onChangeGroupColor={handleChangeGroupColor}
              onChangeGroupIcon={handleChangeGroupIcon}
              onArchiveSession={handleArchiveSession}
              onRequestDelete={handleRequestDeleteSession}
              onQuickDelete={handleQuickDeleteSession}
              onRequestDeleteGroup={handleRequestDeleteGroup}
              onArchiveGroup={handleArchiveGroup}
              onNewSessionInGroup={handleNewSessionInGroup}
              onNewSessionInProject={handleNewSessionInProject}
              onNewSessionFromSession={handleNewSessionFromSession}
              onBranchSession={handleBranchSession}
              collapsed={tabsCollapsed}
              onToggleCollapsed={toggleTabsCollapsed}
              activeNavView={activeNavView}
              onSelectNavView={(v) => { hideStandaloneEditor(); setActiveNavView(v); }}
              onOpenSkills={() => setShowSkills(true)}
              onOpenMemory={() => setShowMemory(true)}
              onOpenSettings={() => setProjectSettings({ open: true })}
            />
          )}
          {/* Side Panel (Explorer) is rendered on the RIGHT, after the chat
              content — see below. */}

          {/* Standard shell: one floating panel holding the path bar and the
              content (chat + explorer). Other layouts keep the old flat flow,
              so the wrappers collapse to `display: contents` there. */}
          <div className={isStandardShell ? 'shell-panel flex-1 flex flex-col min-w-0 min-h-0' : 'contents'}>
          {isStandardShell && titlebar}
          <div className={isStandardShell ? 'flex-1 flex min-h-0 min-w-0' : 'contents'}>

          {/* `[&>*]:min-h-0`: each view below is a flex column child of this
              pane, and one without `min-h-0` grows to its content's height
              instead of scrolling inside the pane. Set here so a view that
              leaves it out (the Board does) still scrolls. */}
          <div className="app-main flex-1 flex flex-col min-w-0 [&>*]:min-h-0">
            {standaloneVisible ? (
              <StandaloneEditor client={client} onOpenPaths={(paths) => routeOpenFilesRef.current(paths)} />
            ) : activeNavView === 'inbox' ? (
              <Inbox
                client={client}
                rows={inboxRows}
                slackConnections={slackConnections}
                slackManifest={slackManifest}
                scopedProjectId={scopedProjectId}
                onEditProject={(id) => setProjectDialog(id)}
                projects={projects}
                defaultProjectId={scopedProjectId}
                onOpenSession={(id) => { setActiveNavView('sessions'); void handleSelectSession(id); }}
                onArchiveSession={handleCloseTab}
                renderSession={(id) => (
                  <>
                    {renderChatBody(id)}
                    <div className="ib-composer">{renderComposer(id, { inline: true })}</div>
                  </>
                )}
                onViewSession={(id) => {
                  // A remote session subscribed without its history: load it now.
                  if (clientRef.current && liteSubscribedRef.current.delete(id)) clientRef.current.hydrate(id);
                }}
                onRead={(row) => { if (row.item && !row.item.readAt) void client?.inboxRead(row.item.id).catch(() => {}); }}
                onDone={handleInboxDone}
                onHandToAgent={async ({ cwd, remoteId, prompt, itemId }) => {
                  const stored = localStorage.getItem('claude-ui-last-provider');
                  const provider = stored === 'codex' || (stored === 'opencode' && opencodeInfo?.available) ? stored : 'claude';
                  // Stay in the Inbox: the item turns into a live card of the
                  // session working on it.
                  try {
                    const sid = await handleSpawnHome(cwd, provider, prompt, undefined, defaultPermissionModeByHost[remoteId || ''] ?? 'default', undefined, remoteId);
                    if (!sid) return;
                    setInboxItems(prev => prev.map(i => i.id === itemId ? { ...i, context: { ...i.context, sessionId: sid, handedAt: Date.now() } } : i));
                    void clientRef.current?.linkInboxSession(itemId, sid).catch(() => {});
                  } catch (err) {
                    alert((err as Error).message);
                  }
                }}
              />
            ) : activeNavView === 'overview' ? (
              <Overview
                client={client}
                sessions={scopedSidebar.sessions}
                projectName={scopedProject?.name ?? 'All projects'}
                statuses={statuses}
                streaming={sessionStreaming}
                hasPermission={sessionHasPermission}
                interrupted={sessionInterrupted}
                turnComplete={turnCompleteIds}
                awaitingReply={awaitingReplyIds}
                lastSentAt={sessionLastSentAt}
                onSelectSession={(id) => { setActiveNavView('sessions'); handleSelectSession(id); }}
              />
            ) : activeNavView === 'sessions-board' ? (
              <SessionsBoardView
                sessions={boardScope.sessions}
                statuses={statuses}
                streaming={sessionStreaming}
                hasPermission={sessionHasPermission}
                lastMessageAt={sessionLastMessageAt}
                lastPreview={sessionLastPreview}
                prLinks={prLinks}
                tabGroups={boardScope.groups}
                tabGroupMap={boardScope.map}
                onSelectSession={handleSelectSession}
                onAssignGroup={(sid, gid) => gid ? handleAddToGroup(sid, gid) : handleUngroupTab(sid)}
                backlog={boardBacklog}
                onSetBacklog={handleSetBacklog}
                projectOf={boardProjectOf}
              />
            ) : activeNavView === 'agent' ? (
              client ? <AgentView client={client} onOpenSession={handleSelectSession} /> : null
            ) : activeNavView === 'automations' ? (
              <AutomationsView
                client={client}
                defaultCwd={
                  [...sessions]
                    .sort((a, b) => (sessionLastMessageAt[b.id] || 0) - (sessionLastMessageAt[a.id] || 0))
                    .find(s => s.cwd)?.cwd || ''
                }
                onOpenSession={handleSelectSession}
              />
            ) : !activeId ? (
              <GroupComposer
                defaultModelsByHost={defaultModelsByHost}
                defaultPermissionModeByHost={defaultPermissionModeByHost}
                onSetDefaultPermissionMode={(remoteId, mode) => { void setDefaultPermissionMode(remoteId, mode); }}
                onSetDefaultModel={(remoteId, provider, model) => { void setDefaultModel(remoteId, provider, model); }}
                key={selectedGroupId || (scopedProject ? `new-chat:${scopedProject.id}` : "new-chat")}
                groupName={selectedGroupId ? sidebarGroups[selectedGroupId]?.name || "" : ""}
                groupCwd={
                  // The unpinned composer (no group, no project) starts with no
                  // folder: sending without one lets the agent route it.
                  (!selectedGroupId && !scopedProject) ? '' :
                  (selectedGroupId ? sidebarGroups[selectedGroupId]?.cwd || sessions.find(s => sidebarGroupMap[s.id] === selectedGroupId)?.cwd : null) ||
                  // A selected project starts new sessions in its first folder.
                  scopedProject?.folders[0]?.path ||
                  // Most recent session's cwd is a sensible default; the
                  // composer's folder picker still surfaces all recent dirs.
                  // Local sessions only: this composer starts on this machine,
                  // and a remote's path here put `/home/jovaz/...` in front of
                  // a selector reading "Local".
                  [...sessions]
                    .sort((a, b) => (sessionLastMessageAt[b.id] || 0) - (sessionLastMessageAt[a.id] || 0))
                    .find(s => s.cwd && !s.remoteId)?.cwd || ''
                }
                client={client}
                opencodeInfo={opencodeInfo}
                claudeModels={claudeModels}
                remotes={remotes}
                remoteId={selectedGroupId ? groupRemoteInfo[selectedGroupId]?.remoteId ?? null : scopedProject?.folders[0]?.remoteId ?? null}
                remoteName={selectedGroupId ? groupRemoteInfo[selectedGroupId]?.remoteName ?? null
                  : scopedProject?.folders[0]?.remoteId ? remotes.find(r => r.id === scopedProject.folders[0]!.remoteId)?.name ?? null : null}
                remoteColor={selectedGroupId ? groupRemoteInfo[selectedGroupId]?.remoteColor ?? null
                  : scopedProject?.folders[0]?.remoteId ? remotes.find(r => r.id === scopedProject.folders[0]!.remoteId)?.color ?? null : null}
                onSpawn={selectedGroupId
                  ? (...args) => handleSpawnInGroup(selectedGroupId, ...args)
                  : async (...args) => { await handleSpawnHome(...args); }}
                onDirect={!selectedGroupId && !scopedProject ? handleDirectChat : undefined}
                initialPrompt={!selectedGroupId && !scopedProject ? directRetry?.prompt : undefined}
                initialError={!selectedGroupId && !scopedProject ? directRetry?.error : undefined}
                onBranchChanged={setGitBranch}
              />
            ) : (
              <>
              <div ref={contentRef} className="flex-1 flex min-h-0">
                {/* Unified session workspace — chat (left) + resources (right),
                    or the group composer, all inside one per-session PanelsWorkspace.
                    Sidebars stay outside; everything else in the central area is a tab. */}
                {(activeId || (selectedGroupId && sidebarGroups[selectedGroupId])) && (() => {
                  const groupMode = !!(selectedGroupId && sidebarGroups[selectedGroupId]);
                  const wsId = groupMode ? ('group:' + (selectedGroupId || 'x')) : (activeId || 'none');
                  const panelTabs: PanelTab[] = [];
                  if (groupMode) {
                    panelTabs.push({ id: 'group-composer', kind: 'group-composer', title: sidebarGroups[selectedGroupId as string]!.name, icon: '✦', zone: 'chat', closable: false });
                  } else if (activeId) {
                    panelTabs.push({ id: 'chat', kind: 'chat', title: 'Chat', icon: '💬', zone: 'chat', closable: false });
                    // One panel tab per open file (VSCode-style). At most one
                    // is an italic `preview` tab, replaced when the next file
                    // opens unless pinned (double-click) or modified.
                    for (const t of active.editorTabs) {
                      // Files outside the session's folder (e.g. opened from Finder) say so.
                      const outside = !!explorerRoot && !t.path.startsWith(explorerRoot.replace(/\/$/, '') + '/') && !t.path.startsWith('untitled-');
                      panelTabs.push({ id: 'editor:' + t.path, kind: t.image ? 'image' : 'editor', title: t.path.split('/').pop() || 'editor', icon: t.image ? '🖼️' : '📄', dirty: t.dirty, preview: t.preview, deleted: t.deleted, badge: outside ? 'fuera' : undefined, zone: 'main' });
                    }
                    if (openMockup) panelTabs.push({ id: 'mockup', kind: 'mockup', title: openMockup.name, icon: '🎨', zone: 'main' });
                    // One panel tab per open browser — the previews live
                    // side-by-side in the panel strip instead of behind an
                    // in-component tab bar. Tab id encodes the browser name.
                    for (const [bName, b] of Object.entries(active.browsers)) {
                      panelTabs.push({ id: 'browser:' + bName, kind: 'browser', title: b.title || bName, icon: '🌐', zone: 'main' });
                    }
                    if (openPlan) panelTabs.push({ id: 'plan', kind: 'plan', title: 'Plan', icon: '📋', zone: 'main' });
                    if (active.requirementsOpen) {
                      const p = active.requirements?.progress;
                      panelTabs.push({
                        id: 'requirements',
                        kind: 'requirements',
                        title: p && p.locked > 0 ? `Requerimientos ${p.passing}/${p.locked}` : 'Requerimientos',
                        icon: '✓',
                        zone: 'main',
                      });
                    }
                    if (pluginDetailOpen) panelTabs.push({ id: 'plugin', kind: 'plugin', title: 'Plugin', icon: '🧩', zone: 'main' });
                    if (openPR) panelTabs.push({ id: 'pr', kind: 'pr', title: openPR.number ? ('PR #' + openPR.number) : 'PR', icon: '◧', zone: 'main' });
                    if (openTerminal) panelTabs.push({ id: 'terminal', kind: 'terminal', title: openTerminal.terminalCommand || 'terminal', icon: '▸', zone: 'main' });
                    if (diffView) panelTabs.push({ id: 'diff', kind: 'diff', title: diffView.path.split('/').pop() || 'diff', icon: '±', zone: 'main' });
                  }

                  const closePanelTab = (tab: PanelTab) => {
                    if (!activeId) return;
                    switch (tab.kind) {
                      case 'editor': case 'image': closeEditor(activeId, tab.id.slice('editor:'.length)); break;
                      case 'mockup': updateLocalState(activeId, s => ({ ...s, openMockup: null, editorFullWidth: false, mockupInspect: false })); break;
                      case 'browser': closeBrowserFully(activeId, tab.id.slice('browser:'.length)); break;
                      case 'plan': updateLocalState(activeId, s => ({ ...s, openPlan: null, editorFullWidth: false })); break;
                      case 'requirements': updateLocalState(activeId, s => ({ ...s, requirementsOpen: false, editorFullWidth: false })); break;
                      case 'plugin': setPluginDetailOpen(false); break;
                      case 'pr': setOpenPR(null); break;
                      case 'terminal': updateLocalState(activeId, s => ({ ...s, openTerminalId: null })); break;
                      case 'diff': updateLocalState(activeId, s => ({ ...s, diffView: null, editorFullWidth: false })); break;
                    }
                  };

                  const renderPanelTab = (tab: PanelTab) => {
                    switch (tab.kind) {
                      case 'chat': {
                        // Same curve and length as EmptyComposerStage's dock tween.
                        const dockTransition = 'duration-[620ms] ease-[cubic-bezier(0.65,0,0.35,1)] motion-reduce:transition-none';
                        return (
                          <div
                            className={`h-full w-full min-h-0 min-w-0 flex flex-col overflow-hidden relative ${stageDocking ? `transition-[padding-right] ${dockTransition}` : ''}`}
                            style={stageReserve ? { paddingRight: stageReserve } : undefined}
                          >
                  <ChatFindWidget
                    open={findOpen}
                    onClose={() => setFindOpen(false)}
                    getContainer={() => scrollRef.current}
                  />
                  {activeId && (
                    <SelectionReply
                      getContainer={() => scrollRef.current}
                      canReply={(id) => {
                        const m = getState(activeId).messages.find(x => x.id === id);
                        return !!m && canReplyTo(m);
                      }}
                      onReply={(id, text) => {
                        const m = getState(activeId).messages.find(x => x.id === id);
                        if (m) updateLocalState(activeId, st => ({ ...st, replies: addReply(st.replies, replyFromSelection(m, text)) }));
                      }}
                    />
                  )}
                  {activeId && (
                    <ReplyHighlights
                      getContainer={() => scrollRef.current}
                      replies={getState(activeId).replies ?? NO_REPLIES}
                    />
                  )}
                  <div
                    ref={setChatRowEl}
                    className={`flex flex-1 min-h-0 ${stageDocking ? `transition-[margin-right] ${dockTransition}` : ''}`}
                    style={stageReserve ? { marginRight: -stageReserve } : undefined}
                  >
                  {/* When a group is focused (sidebar click) but no session
                      inside it is selected, render the inline new-session
                      composer instead of the chat body. Otherwise mount the
                      active session's chat (same path used by focus mode). */}
                  {selectedGroupId && tabGroups[selectedGroupId] ? (
                    <GroupComposer
                      defaultModelsByHost={defaultModelsByHost}
                      defaultPermissionModeByHost={defaultPermissionModeByHost}
                      onSetDefaultPermissionMode={(remoteId, mode) => { void setDefaultPermissionMode(remoteId, mode); }}
                      onSetDefaultModel={(remoteId, provider, model) => { void setDefaultModel(remoteId, provider, model); }}
                      groupName={sidebarGroups[selectedGroupId]!.name}
                      groupCwd={
                        sidebarGroups[selectedGroupId]!.cwd
                          || sessions.find(s => sidebarGroupMap[s.id] === selectedGroupId)?.cwd
                          || ''
                      }
                      client={client}
                      opencodeInfo={opencodeInfo}
                      claudeModels={claudeModels}
                      remoteId={groupRemoteInfo[selectedGroupId]?.remoteId ?? null}
                      remoteName={groupRemoteInfo[selectedGroupId]?.remoteName ?? null}
                      remoteColor={groupRemoteInfo[selectedGroupId]?.remoteColor ?? null}
                      remotes={remotes}
                      onSpawn={(cwd, provider, prompt, model, permissionMode, worktreeOrigin, remoteId, images, effort) =>
                        handleSpawnInGroup(selectedGroupId, cwd, provider, prompt, model, permissionMode, worktreeOrigin, remoteId, images, effort)
                      }
                      onBranchChanged={setGitBranch}
                    />
                  ) : (
                    activeId && renderChatBody(activeId, colorChatBySession ? getSessionAccent(activeId) : undefined)
                  )}

                  {/* Task panel */}
                  {todos.length > 0 && (
                    <div className="w-48 border-l border-border shrink-0 flex flex-col overflow-hidden">
                      <div className="flex items-center justify-between px-3 py-1.5 border-b border-border shrink-0">
                        <span className="text-[11px] font-semibold text-zinc-500 uppercase tracking-wider">Tasks</span>
                        <span className="text-[10px] text-zinc-600">{todos.filter(t => t.status === 'completed').length}/{todos.length}</span>
                      </div>
                      <div className="flex-1 overflow-y-auto px-2 py-1.5">
                        {todos.map((todo, i) => (
                          <div key={i} className={`flex items-start gap-1.5 text-[11px] py-0.5 ${todo.status === 'completed' ? 'text-zinc-600' : todo.status === 'in_progress' ? 'text-zinc-200' : 'text-zinc-500'}`}>
                            <span className="w-4 text-center shrink-0 mt-px">
                              {todo.status === 'completed' ? <span className="text-green-400">&#x2713;</span> :
                               todo.status === 'in_progress' ? <span className="w-1.5 h-1.5 rounded-full bg-amber-400 animate-pulse inline-block" /> :
                               <span className="w-1.5 h-1.5 rounded-full border border-zinc-600 inline-block" />}
                            </span>
                            <span className={todo.status === 'completed' ? 'line-through' : ''}>
                              {todo.status === 'in_progress' && todo.activeForm ? todo.activeForm : todo.content}
                            </span>
                          </div>
                        ))}
                      </div>
                      {todos.every(t => t.status === 'completed') && activeId && (
                        <div className="border-t border-border p-1.5 shrink-0">
                          <button
                            type="button"
                            className="w-full text-[11px] text-zinc-400 hover:text-zinc-100 bg-surface-light/40 hover:bg-surface-light rounded py-1 transition-colors"
                            onClick={() => {
                              updateLocalState(activeId, s => ({ ...s, todos: [] }));
                              // Persist the clear on the bridge too — otherwise the
                              // server keeps the todos snapshot and re-broadcasts it
                              // on the next reconnect (which fires on window refocus
                              // via visibilitychange), reopening the panel.
                              clientRef.current?.updateUIState(activeId, { todos: [] });
                            }}
                          >
                            Close
                          </button>
                        </div>
                      )}
                    </div>
                  )}

                  {/* Session resources drawer — pasted images, generated
                      mockups, files. Opened from the Resources chip above. */}
                  {resourcesOpen && activeId && (
                    <ResourcesPanel
                      open={resourcesOpen}
                      onClose={() => setResourcesOpen(false)}
                      client={client}
                      sessionId={activeId}
                      refreshKey={resourcesRefresh}
                    />
                  )}
                  {/* Sub-agents drawer — opened from the Agents chip above. */}
                  {agentsOpen && activeId && (
                    <AgentsPanel
                      open={agentsOpen}
                      onClose={() => setAgentsOpen(false)}
                      client={client}
                      sessionId={activeId}
                      tasks={sessionStates[activeId]?.tasks ?? {}}
                      messages={sessionStates[activeId]?.messages ?? []}
                    />
                  )}
                  </div>

                  {termDockHost && createPortal((() => {
                    if (!activeId) return null;
                    // Terminals are a first-class resource — the dock renders
                    // straight from the fetched list, not from chat messages.
                    const shells = terminals[activeId] || [];
                    const hasShells = shells.length > 0;
                    const activeShellId = hasShells
                      ? (activeShellBySession[activeId] || shells[shells.length - 1]!.id)
                      : null;
                    const runningCount = shells.filter(s => s.exitCode === null).length;
                    const idleCount = shells.length - runningCount;
                    // "(interactive shell)" is the server's placeholder command
                    // for a bare shell — surface a friendlier label instead.
                    const shellLabel = (s: TerminalInfo): string =>
                      s.terminalName || (s.command && s.command !== '(interactive shell)' ? s.command : 'shell');

                    // Close === kill: DELETE the terminal; the tab disappears
                    // when the `terminal_removed` broadcast lands (which also
                    // clears activeShell state via onTerminalRemoved).
                    const dismissProcId = (procId: string, shellId: string) => {
                      try { void clientRef.current?.deleteTerminal(activeId, procId); } catch {}
                      setMinimizedShells(prev => {
                        if (!prev.has(shellId)) return prev;
                        const n = new Set(prev); n.delete(shellId); return n;
                      });
                    };

                    // Helper used by both the collapsed bar and the expanded
                    // panel toolbar. Anonymous shells (no terminalName) live
                    // only in the panel — the chat filter excludes them. Shares
                    // the same component-scoped implementation as the
                    // `new-terminal` keybinding (see spawnNewTerminal).
                    const spawnNewShellHere = spawnNewTerminal;

                    // Collapsed state — thin status bar with counter + chips.
                    // Hidden entirely when no terminals are open; spawn a new
                    // one from the header's terminal button (see spawnNewTerminal).
                    if (!terminalsPanelExpanded) {
                      if (!hasShells) return null;
                      return (
                        <div
                          className={`order-last shrink-0 mx-1.5 mb-1.5 rounded-[12px] border ${terminalsFocused ? 'border-blue-500/60' : 'border-[#2a2b30]'} bg-[image:linear-gradient(180deg,#141519,#101113)] shadow-[inset_0_1px_0_rgba(255,255,255,0.06),0_6px_18px_rgba(0,0,0,0.3)] px-3 py-1.5 flex items-center gap-2.5 transition-colors`}
                          title={hasShells ? 'Expand Terminals panel' : 'No terminals yet'}
                        >
                          <button
                            type="button"
                            onClick={() => hasShells && setTerminalsPanelExpanded(true)}
                            className="flex items-center gap-2.5 flex-1 min-w-0 text-left cursor-pointer disabled:cursor-default"
                            disabled={!hasShells}
                          >
                            <Terminal className={`w-3.5 h-3.5 ${hasShells ? 'text-emerald-400' : 'text-zinc-600'}`} strokeWidth={1.75} />
                            <span className="text-[11.5px] text-zinc-300 font-medium">Terminals</span>
                            <span className="text-[10.5px] text-zinc-500 font-mono">
                              {hasShells ? `${runningCount} running${idleCount ? ` · ${idleCount} idle` : ''}` : 'none'}
                            </span>
                            <span className="inline-flex items-center gap-1.5 ml-1">
                              {shells.filter(s => s.exitCode === null).slice(-4).map(s => {
                                const pid = s.procId || s.id;
                                const renamed = shellRenames[activeId]?.[pid];
                                return (
                                  <span
                                    key={s.id}
                                    className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded bg-emerald-500/10 border border-emerald-500/30 text-[10px] font-mono text-emerald-300"
                                    title={renamed || shellLabel(s)}
                                  >
                                    <span className="w-1 h-1 rounded-full bg-emerald-400 animate-pulse" />
                                    {(renamed || shellLabel(s)).slice(0, 14)}
                                  </span>
                                );
                              })}
                            </span>
                          </button>
                          <div className="ml-auto inline-flex items-center gap-1 shrink-0">
                            <button
                              type="button"
                              onClick={spawnNewShellHere}
                              className="h-6 px-2 inline-flex items-center gap-1 rounded text-[10.5px] text-zinc-300 hover:text-zinc-100 hover:bg-surface-light"
                              title="New shell"
                            >
                              <Plus className="w-3 h-3" />
                              new
                            </button>
                            {hasShells && (
                              <button
                                type="button"
                                onClick={() => setTerminalsPanelExpanded(true)}
                                className="h-6 w-6 inline-flex items-center justify-center rounded text-zinc-500 hover:text-zinc-200 hover:bg-surface-light"
                                title="Expand panel"
                              >
                                <ChevronUp className="w-3 h-3" />
                              </button>
                            )}
                          </div>
                        </div>
                      );
                    }

                    // Expanded state — full bottom panel. `order-last` pins
                    // it under the composer regardless of JSX position.
                    const startResize = (e: React.MouseEvent) => {
                      e.preventDefault();
                      // Maximize state is incompatible with manual drag — clear it
                      // so the splitter has a known starting height to grow from.
                      if (terminalsPanelMaximized) setTerminalsPanelMaximized(false);
                      const startY = e.clientY;
                      const startHeight = terminalsPanelMaximized
                        ? Math.round(window.innerHeight * 0.7)
                        : terminalsPanelHeight;
                      setPanelResizing(true);
                      const onMove = (ev: MouseEvent) => {
                        const dy = startY - ev.clientY; // dragging up grows the panel
                        const next = startHeight + dy;
                        const max = Math.round(window.innerHeight * 0.85);
                        const clamped = Math.min(max, Math.max(120, next));
                        setTerminalsPanelHeight(clamped);
                      };
                      const onUp = () => {
                        document.removeEventListener('mousemove', onMove);
                        document.removeEventListener('mouseup', onUp);
                        setPanelResizing(false);
                        // Persist whatever the final value ended up being.
                        setTerminalsPanelHeight(h => { persistPrefs({ terminalsPanelHeight: h }); return h; });
                      };
                      document.addEventListener('mousemove', onMove);
                      document.addEventListener('mouseup', onUp);
                    };
                    return (
                      <div
                        className={`order-last shrink-0 mx-1.5 mb-1.5 rounded-[12px] border ${terminalsFocused ? 'border-blue-500/60' : 'border-[#2a2b30]'} bg-base overflow-hidden shadow-[inset_0_1px_0_rgba(255,255,255,0.06),0_6px_18px_rgba(0,0,0,0.3)] flex flex-col relative transition-colors`}
                        style={{ height: terminalsPanelMaximized ? '70vh' : terminalsPanelHeight }}
                      >
                        {/* Drag handle — 6px-tall hit zone pinned just inside the
                            top edge (kept inside so the rounded card's overflow
                            clip doesn't swallow it). 2px line on hover. */}
                        <div
                          onMouseDown={startResize}
                          onDoubleClick={() => setTerminalsPanelHeight(340)}
                          title="Drag to resize · double-click to reset"
                          className="absolute top-0 left-0 right-0 h-1.5 z-20 cursor-row-resize group"
                          style={{ touchAction: 'none' }}
                        >
                          <div className={`absolute inset-x-0 top-0 h-[2px] transition-colors ${panelResizing ? 'bg-violet-500' : 'bg-transparent group-hover:bg-violet-500/60'}`} />
                        </div>
                        {/* Fullscreen overlay during resize so xterm / iframes
                            don't swallow the mousemove. */}
                        {panelResizing && <div className="fixed inset-0 z-[9999] cursor-row-resize" />}
                        {/* Tab strip + tools — fixed h-9 keeps the active
                            indicator consistent regardless of tab count.
                            Active state uses an inset box-shadow so the
                            indicator never bleeds into the parent border. */}
                        <div className="flex items-center border-b border-border bg-surface/40 shrink-0 h-9">
                          <div className="flex items-stretch overflow-x-auto h-full">
                            {shells.map(sh => {
                              const running = sh.exitCode === null;
                              const code = sh.exitCode;
                              const exited = !running;
                              const isActive = sh.id === activeShellId;
                              const procId = sh.procId || sh.id;
                              const renamed = shellRenames[activeId]?.[procId];
                              const fallback = shellLabel(sh).slice(0, 24);
                              const name = renamed || fallback;
                              const isRenaming = renamingShellId === sh.id;
                              const dotCls = running
                                ? 'bg-emerald-400 animate-pulse'
                                : code === 0 ? 'bg-zinc-600' : 'bg-red-400';
                              return (
                                <button
                                  key={sh.id}
                                  onClick={() => {
                                    if (isRenaming) return;
                                    setActiveShellBySession(prev => ({ ...prev, [activeId]: sh.id }));
                                    setMinimizedShells(prev => {
                                      if (!prev.has(sh.id)) return prev;
                                      const n = new Set(prev); n.delete(sh.id); return n;
                                    });
                                  }}
                                  onContextMenu={(e) => {
                                    e.preventDefault();
                                    setTabContextMenu({
                                      shellId: sh.id,
                                      procId,
                                      running,
                                      x: e.clientX,
                                      y: e.clientY,
                                    });
                                  }}
                                  onDoubleClick={(e) => {
                                    e.stopPropagation();
                                    setRenamingShellId(sh.id);
                                  }}
                                  className={`group relative inline-flex items-center gap-2 h-full px-3 text-[12px] transition-colors max-w-[220px] ${
                                    isActive
                                      ? 'text-zinc-50 bg-violet-500/[0.07]'
                                      : exited
                                        ? 'text-zinc-500 hover:text-zinc-300 hover:bg-white/[0.02]'
                                        : 'text-zinc-400 hover:text-zinc-100 hover:bg-white/[0.02]'
                                  }`}
                                  style={isActive ? { boxShadow: 'inset 0 -2px 0 #8b5cf6' } : undefined}
                                  title={`${name}${sh.cwd ? ' · ' + sh.cwd : ''} — double-click or right-click to rename`}
                                >
                                  <span
                                    className={`w-2 h-2 rounded-full shrink-0 ${dotCls}`}
                                    style={isActive ? { boxShadow: '0 0 0 3px rgba(139, 92, 246, 0.18)' } : undefined}
                                  />
                                  {isRenaming ? (
                                    <input
                                      autoFocus
                                      defaultValue={renamed || fallback}
                                      onClick={(e) => e.stopPropagation()}
                                      onKeyDown={(e) => {
                                        if (e.key === 'Enter') {
                                          const next = (e.currentTarget.value || '').trim();
                                          setShellRenames(prev => {
                                            const sidMap = { ...(prev[activeId] || {}) };
                                            if (next) sidMap[procId] = next; else delete sidMap[procId];
                                            const out = { ...prev, [activeId]: sidMap };
                                            persistPrefs({ shellRenames: out });
                                            return out;
                                          });
                                          setRenamingShellId(null);
                                        } else if (e.key === 'Escape') {
                                          setRenamingShellId(null);
                                        }
                                      }}
                                      onBlur={(e) => {
                                        const next = (e.currentTarget.value || '').trim();
                                        setShellRenames(prev => {
                                          const sidMap = { ...(prev[activeId] || {}) };
                                          if (next && next !== fallback) sidMap[procId] = next;
                                          else delete sidMap[procId];
                                          const out = { ...prev, [activeId]: sidMap };
                                          persistPrefs({ shellRenames: out });
                                          return out;
                                        });
                                        setRenamingShellId(null);
                                      }}
                                      className="bg-transparent border border-violet-500/50 rounded px-1 py-px font-medium text-[12px] text-zinc-50 outline-none focus:border-violet-400 min-w-[80px] max-w-[140px]"
                                    />
                                  ) : (
                                    <span className="font-medium truncate">{name}</span>
                                  )}
                                  {!isRenaming && (
                                    <span
                                      role="button"
                                      tabIndex={-1}
                                      onClick={(e) => {
                                        e.stopPropagation();
                                        if (running) {
                                          try { clientRef.current?.killTerminal(activeId, procId); } catch {}
                                        } else {
                                          dismissProcId(procId, sh.id);
                                        }
                                      }}
                                      className="opacity-0 group-hover:opacity-100 w-4 h-4 inline-flex items-center justify-center rounded text-zinc-500 hover:text-red-300 hover:bg-red-500/10 transition-opacity"
                                      title={running ? 'Kill shell' : 'Remove from chat'}
                                    >
                                      <X className="w-3 h-3" />
                                    </span>
                                  )}
                                </button>
                              );
                            })}
                          </div>
                          <div className="ml-auto flex items-center gap-0.5 px-1.5">
                            <button
                              type="button"
                              onClick={spawnNewShellHere}
                              className="h-6 px-2 inline-flex items-center gap-1 rounded text-[11px] text-zinc-300 hover:text-zinc-100 hover:bg-surface-light"
                              title="New shell"
                            >
                              <Plus className="w-3 h-3" />
                              new
                            </button>
                            {activeShellId && (
                              <button
                                type="button"
                                onClick={() => shellTermHandles.current.get(activeShellId)?.openSearch()}
                                className="h-6 w-6 rounded inline-flex items-center justify-center text-zinc-400 hover:text-zinc-100 hover:bg-surface-light"
                                title="Find in terminal"
                              >
                                <Search className="w-3 h-3" />
                              </button>
                            )}
                            {activeShellId && (
                              <button
                                type="button"
                                onClick={() => { try { shellTermHandles.current.get(activeShellId)?.clear(); } catch {} }}
                                className="h-6 w-6 rounded inline-flex items-center justify-center text-zinc-400 hover:text-zinc-100 hover:bg-surface-light"
                                title="Clear terminal"
                              >
                                <Eraser className="w-3 h-3" />
                              </button>
                            )}
                            <span className="w-1 h-1 rounded-full bg-zinc-700 mx-1.5" />
                            <button
                              type="button"
                              onClick={() => setTerminalsPanelMaximized(v => !v)}
                              className="h-6 w-6 rounded inline-flex items-center justify-center text-zinc-400 hover:text-zinc-100 hover:bg-surface-light"
                              title={terminalsPanelMaximized ? 'Restore panel height' : 'Maximize panel'}
                            >
                              {terminalsPanelMaximized
                                ? <Minimize2 className="w-3 h-3" />
                                : <Maximize2 className="w-3 h-3" />}
                            </button>
                            <button
                              type="button"
                              onClick={() => setTerminalsPanelExpanded(false)}
                              className="h-6 w-6 rounded inline-flex items-center justify-center text-zinc-400 hover:text-zinc-100 hover:bg-surface-light"
                              title="Collapse panel"
                            >
                              <ChevronDown className="w-3.5 h-3.5" />
                            </button>
                          </div>
                        </div>

                        {/* xterm body — all shells stay mounted so scrollback/cursor survives tab switching */}
                        <div className="flex-1 min-h-0 relative">
                          {!hasShells && (
                            <div className="absolute inset-0 flex items-center justify-center text-zinc-500 text-[12px] gap-3">
                              <span>No terminals open.</span>
                              <button
                                type="button"
                                onClick={spawnNewShellHere}
                                className="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-md border border-violet-500/40 bg-violet-500/10 text-violet-200 hover:bg-violet-500/20 text-[11.5px]"
                              >
                                <Plus className="w-3 h-3" />
                                New shell
                              </button>
                            </div>
                          )}
                          {shells.map(sh => (
                            <div
                              key={sh.id}
                              className="absolute inset-0"
                              style={sh.id === activeShellId ? undefined : { display: 'none' }}
                            >
                              {clientRef.current && (
                                <InteractiveTerminalBubble
                                  ref={(h) => {
                                    if (h) shellTermHandles.current.set(sh.id, h);
                                    else shellTermHandles.current.delete(sh.id);
                                  }}
                                  terminal={sh}
                                  sessionId={activeId}
                                  client={clientRef.current}
                                  hideHeader
                                  hidden={sh.id !== activeShellId}
                                />
                              )}
                            </div>
                          ))}
                        </div>
                      </div>
                    );
                  })(), termDockHost)}

                  {/* Floating "scroll to latest" — appears when the user has
                      scrolled away from the bottom while the assistant streams.
                      Clicking re-pins the chat to the latest message. */}
                  {showScrollDown && (
                    <button
                      type="button"
                      onClick={scrollToBottom}
                      aria-label="Scroll to latest"
                      className="absolute bottom-24 left-1/2 -translate-x-1/2 z-30 w-9 h-9 rounded-full bg-zinc-900/85 border border-white/10 text-zinc-200 hover:bg-zinc-800 shadow-2xl flex items-center justify-center"
                      style={{
                        backdropFilter: 'blur(20px) saturate(180%)',
                        WebkitBackdropFilter: 'blur(20px) saturate(180%)',
                      }}
                    >
                      <ArrowDown size={16} />
                    </button>
                  )}

                  {/* Input — hidden while the inline GroupComposer is mounted,
                      since the composer renders its own send affordance.
                      EmptyComposerStage stays mounted either way: it owns the
                      centred → docked transition, so it can't be swapped in
                      only for the empty case. */}
                  {!selectedGroupId && composerNode && activeId && (
                    <EmptyComposerStage
                      sessionId={activeId}
                      centered={composerCentered}
                      folderName={activeStageFolder}
                      providerLabel={activeStageProvider}
                      provider={activeStageSession?.provider || 'claude'}
                      providerOptions={Object.entries(PROVIDER_LABELS)
                        .filter(([key]) => key !== 'opencode' || opencodeInfo?.available)
                        .map(([key, label]) => ({ key, label }))}
                      onProviderChange={(provider) => { void switchEmptySessionProvider(activeId, provider); }}
                      switchingProvider={switchingProviderId === activeId}
                      hosts={remotes.length > 0 ? [{ id: null, name: 'Local', color: '#71717a' }, ...remotes.map(r => ({ id: r.id, name: r.name || r.id, color: r.color ?? undefined }))] : undefined}
                      host={activeStageSession?.remoteId ?? null}
                      onHostChange={(remoteId) => { void switchEmptySessionHost(activeId, remoteId); }}
                      hostError={switchHostError?.id === activeId ? switchHostError.message : null}
                      {...(() => {
                        // A project's draft: its folders replace the host picker.
                        const project = activeId ? projectDefs[draftProjectMap[activeId] ?? ''] : undefined;
                        if (!project || !activeStageSession) return {};
                        return {
                          project: { name: project.name, color: project.color ? GROUP_HEX_COLOR[project.color] : undefined },
                          folders: reachableProjectFolders(project.id).map(f => {
                            const remote = f.remoteId ? remotes.find(r => r.id === f.remoteId) : undefined;
                            return {
                              key: projectFolderKey(f),
                              name: f.path.split(/[\\/]/).filter(Boolean).pop() || f.path,
                              hostName: remote ? remote.name || remote.id : undefined,
                              hostColor: remote?.color ?? undefined,
                            };
                          }),
                          folderKey: projectFolderKey({ path: activeStageSession.cwd, remoteId: activeStageSession.remoteId ?? null }),
                          onFolderChange: (key: string) => changeDraftFolder(activeId!, key),
                          onAddFolder: () => setAddFolderDraftId(activeId),
                        };
                      })()}
                      branch={gitBranch}
                      getThreadEl={() => scrollRef.current}
                      widthClass={chatWidthClass}
                    >
                      {composerNode}
                    </EmptyComposerStage>
                  )}
                          </div>
                        );
                      }
                      case 'group-composer': {
                        return (
                          <div className="h-full w-full min-h-0 min-w-0 flex flex-col overflow-y-auto">
                    <GroupComposer
                      defaultModelsByHost={defaultModelsByHost}
                      defaultPermissionModeByHost={defaultPermissionModeByHost}
                      onSetDefaultPermissionMode={(remoteId, mode) => { void setDefaultPermissionMode(remoteId, mode); }}
                      onSetDefaultModel={(remoteId, provider, model) => { void setDefaultModel(remoteId, provider, model); }}
                      groupName={sidebarGroups[selectedGroupId]!.name}
                      groupCwd={
                        sidebarGroups[selectedGroupId]!.cwd
                          || sessions.find(s => sidebarGroupMap[s.id] === selectedGroupId)?.cwd
                          || ''
                      }
                      client={client}
                      opencodeInfo={opencodeInfo}
                      claudeModels={claudeModels}
                      remoteId={groupRemoteInfo[selectedGroupId]?.remoteId ?? null}
                      remoteName={groupRemoteInfo[selectedGroupId]?.remoteName ?? null}
                      remoteColor={groupRemoteInfo[selectedGroupId]?.remoteColor ?? null}
                      remotes={remotes}
                      onSpawn={(cwd, provider, prompt, model, permissionMode, worktreeOrigin, remoteId, images, effort) =>
                        handleSpawnInGroup(selectedGroupId, cwd, provider, prompt, model, permissionMode, worktreeOrigin, remoteId, images, effort)
                      }
                      onBranchChanged={setGitBranch}
                    />
                          </div>
                        );
                      }
                      case 'image': {
                        if (!activeId) return null;
                        const iPath = tab.id.slice('editor:'.length);
                        const iTab = active.editorTabs.find(t => t.path === iPath);
                        if (!iTab) return null;
                        return (
                          <ImagePreview
                            path={iPath}
                            src={iTab.content}
                            onClose={() => closeEditor(activeId, iPath)}
                            onReveal={() => client?.revealInFinder(iPath)}
                          />
                        );
                      }
                      case 'editor': {
                        if (!activeId) return null;
                        // Each open file is its own panel tab; the path is in
                        // the tab id. Only the active tab mounts (Panel renders
                        // the active tab only), so there's exactly one Monaco.
                        const ePath = tab.id.slice('editor:'.length);
                        const eTab = active.editorTabs.find(t => t.path === ePath);
                        if (!eTab) return null;
                        const liveKey = liveBufKey(activeId, ePath);
                        const isMd = isMarkdownPath(ePath);
                        const mdPreview = isMd && mdPreviewKeys.has(liveKey);
                        const previewChord = kbBindings['toggle-markdown-preview'];
                        return (
                          <div className="h-full w-full min-h-0 min-w-0 flex flex-col">
                  <div className="flex-1 flex flex-col min-w-0">
                    <div className={`relative ${showDebugPanel ? 'flex-1 min-h-0' : 'flex-1'}`} style={showDebugPanel ? { flex: '1 1 60%' } : undefined}>
                      {isMd && (
                        <button
                          type="button"
                          onClick={() => toggleMarkdownPreview(activeId, ePath)}
                          className="absolute top-2 right-4 z-10 flex items-center gap-1 h-6 px-2 rounded-md text-[11px] text-zinc-400 hover:text-zinc-100 bg-zinc-900/80 hover:bg-zinc-800 border border-white/10"
                          title={`${mdPreview ? 'Show source' : 'Open preview'}${previewChord ? ` (${chordTokens(previewChord).join(IS_MAC ? '' : '+')})` : ''}`}
                        >
                          {mdPreview ? <Code2 size={12} /> : <Eye size={12} />}
                          {mdPreview ? 'Source' : 'Preview'}
                        </button>
                      )}
                      {mdPreview ? (
                        // Pinned to the relative parent: that's a flex-1 without
                        // min-h-0, so `h-full` would grow with the content and
                        // never scroll.
                        <div className="absolute inset-0 overflow-y-auto px-8 py-6">
                          <Markdown text={liveBuffersRef.current[liveKey] ?? eTab.content} className="max-w-[860px] mx-auto" />
                        </div>
                      ) : (
                      <Editor
                        key={ePath}
                        path={monacoRef.current ? monacoRef.current.Uri.file(ePath).toString() : `file://${ePath.split('/').map(encodeURIComponent).join('/')}`}
                        defaultValue={liveBuffersRef.current[liveKey] ?? eTab.content}
                        theme="vs-dark"
                        beforeMount={(monaco) => registerDotenv(monaco)}
                        onMount={(editor, monaco) => {
                          // This tab just became the visible one — keep the
                          // active-editor pointer in sync (drives LSP/debugger
                          // and the focus-mode/anchor logic via derived openFile).
                          if (active.activeEditorPath !== ePath) setActiveEditor(activeId, ePath);
                          handleEditorMount(editor, monaco);
                          if (focusOnMountRef.current === ePath) {
                            focusOnMountRef.current = null;
                            editor.focus();
                          }
                        }}
                        onChange={(value) => {
                          // Ref write (no re-render) preserves unsaved edits
                          // across tab switches; dirty/pin go through state.
                          liveBuffersRef.current[liveKey] = value ?? '';
                          // An external (on-disk) reload sets the model value
                          // programmatically — that's not a user edit, so skip
                          // the dirty toggle (reload() updates baseline itself).
                          if (externalEditRef.current) return;
                          markEditorDirty(activeId, ePath, (value ?? '') !== eTab.content);
                        }}
                        options={{
                          minimap: { enabled: false },
                          fontFamily: MONO_FONT_STACK,
                          fontSize: 13,
                          lineNumbers: 'on',
                          scrollBeyondLastLine: false,
                          wordWrap: 'on',
                          padding: { top: 8 },
                          glyphMargin: true,
                          readOnly: !!eTab.readOnly,
                        }}
                      />
                      )}
                    </div>
                    {showDebugPanel && (
                      <div style={{ flex: '0 0 250px' }} className="min-h-0 overflow-hidden">
                        <DebugPanel
                          serverUrl={serverUrlRef.current || ''}
                          onNavigate={(filePath, line) => handleFileOpen(filePath, line)}
                          onClose={() => setShowDebugPanel(false)}
                          breakpoints={debugBreakpoints}
                          onToggleBreakpoint={(file, line) => {
                            setDebugBreakpoints(prev => {
                              const existing = prev.find(bp => bp.file === file && bp.line === line);
                              if (existing) return prev.map(bp => bp === existing ? { ...bp, enabled: !bp.enabled } : bp);
                              return [...prev, { file, line, enabled: true }];
                            });
                          }}
                        />
                      </div>
                    )}
                  </div>
                          </div>
                        );
                      }
                      case 'mockup': {
                        if (!(openMockup && activeId)) return null;
                        return (
                          <div className="h-full w-full min-h-0 min-w-0 flex flex-col">
                  <MockupPanel
                    name={openMockup.name}
                    html={openMockup.html}
                    inspect={active.mockupInspect}
                    comments={active.mockupComments[openMockup.name] || []}
                    onSetInspect={(next) => updateLocalState(activeId, s => ({ ...s, mockupInspect: next }))}
                    onSetComments={(next) => updateLocalState(activeId, s => ({
                      ...s,
                      mockupComments: { ...s.mockupComments, [openMockup.name]: next },
                    }))}
                    onSendToChat={(md) => {
                      // Fire the message immediately and clear the comment
                      // dots — mirrors handleSend's queue-vs-direct branching
                      // so a feedback round-trip works mid-turn too.
                      if (!clientRef.current) return;
                      const mockupName = openMockup.name;
                      const streamingNow = active.isStreaming;
                      if (streamingNow) {
                        const pendingId = crypto.randomUUID();
                        const pendingMsg = {
                          id: pendingId,
                          role: 'user' as const,
                          content: md,
                          timestamp: Date.now(),
                          isPending: true,
                        };
                        updateLocalState(activeId, s => ({
                          ...s,
                          messages: [...s.messages, pendingMsg],
                          pendingMessages: [...s.pendingMessages, { id: pendingId, text: md }],
                          mockupInspect: false,
                          mockupComments: { ...s.mockupComments, [mockupName]: [] },
                        }));
                      } else {
                        const userMsg = {
                          id: crypto.randomUUID(),
                          role: 'user' as const,
                          content: md,
                          timestamp: Date.now(),
                        };
                        updateLocalState(activeId, s => ({
                          ...s,
                          messages: [...s.messages, userMsg],
                          isStreaming: true,
                          wasInterrupted: false,
                          partialText: '',
                          partialThinking: '',
                          mockupInspect: false,
                          mockupComments: { ...s.mockupComments, [mockupName]: [] },
                        }));
                        clientRef.current.sendMessage(activeId, md);
                      }
                    }}
                    onWriteToChat={(md) => {
                      // Dropdown option: stuff the markdown into the input
                      // field without firing it, leave the dots in place so
                      // the user can keep iterating before they hit Send.
                      setInput(prev => prev ? prev + (prev.endsWith('\n') ? '' : '\n\n') + md : md);
                      updateLocalState(activeId, s => ({ ...s, mockupInspect: false }));
                      inputRef.current?.focus();
                    }}
                    onClose={() => updateLocalState(activeId, s => ({ ...s, openMockup: null, editorFullWidth: false, mockupInspect: false }))}
                    onToggleFullWidth={() => updateLocalState(activeId, s => ({ ...s, editorFullWidth: !s.editorFullWidth }))}
                  />
                          </div>
                        );
                      }
                      case 'browser': {
                        if (!activeId) return null;
                        // Each browser is its own panel tab — the name is
                        // encoded in the tab id. Render that one preview; the
                        // panel chrome owns tab switching, so there's no
                        // in-component strip.
                        const name = tab.id.slice('browser:'.length);
                        const b = active.browsers[name];
                        if (!b) return null;
                        const label = browserLabelFor(activeId, name);
                        const commentsForActive = (active.browserComments[name]?.[b.url]) ?? NO_BROWSER_COMMENTS;
                        return (
                          <div className="h-full w-full min-h-0 min-w-0 flex flex-col">
                    <BrowserPanel
                      label={label}
                      url={b.url}
                      title={b.title}
                      openSeq={b.openSeq}
                      cookieJar={b.cookieJar}
                      inspect={!!active.browserInspect[name]}
                      comments={commentsForActive}
                      // Mounting means this browser's tab is the active one —
                      // keep `activeBrowserName` (focus-mode anchor + chip
                      // highlight) in sync with what's actually visible.
                      onMountFocus={() => updateLocalState(activeId, s => (
                        s.activeBrowserName === name || !s.browsers[name]
                          ? s
                          : { ...s, activeBrowserName: name }
                      ))}
                      onUrlChanged={(nextUrl) => updateLocalState(activeId, s => {
                        const cur = s.browsers[name];
                        if (!cur || cur.url === nextUrl) return s;
                        // Mirror in-page navigation into session state, but
                        // do NOT bump `openSeq` — that signal is reserved for
                        // model-driven `browser_open` calls. Bumping it here
                        // would force the panel's open-effect / reset-effect
                        // to re-fire on every link click.
                        return {
                          ...s,
                          browsers: { ...s.browsers, [name]: { ...cur, url: nextUrl } },
                        };
                      })}
                      onSetInspect={(next) => updateLocalState(activeId, s => ({
                        ...s,
                        browserInspect: { ...s.browserInspect, [name]: next },
                      }))}
                      onSetComments={(next) => updateLocalState(activeId, s => ({
                        ...s,
                        browserComments: {
                          ...s.browserComments,
                          [name]: {
                            ...(s.browserComments[name] ?? {}),
                            [b.url]: next,
                          },
                        },
                      }))}
                      onSendToChat={(md) => {
                        if (!clientRef.current) return;
                        const browserUrl = b.url;
                        const clearedCommentsForName = {
                          ...(active.browserComments[name] ?? {}),
                          [browserUrl]: [],
                        };
                        const streamingNow = active.isStreaming;
                        if (streamingNow) {
                          const pendingId = crypto.randomUUID();
                          const pendingMsg = {
                            id: pendingId,
                            role: 'user' as const,
                            content: md,
                            timestamp: Date.now(),
                            isPending: true,
                          };
                          updateLocalState(activeId, s => ({
                            ...s,
                            messages: [...s.messages, pendingMsg],
                            pendingMessages: [...s.pendingMessages, { id: pendingId, text: md }],
                            browserInspect: { ...s.browserInspect, [name]: false },
                            browserComments: { ...s.browserComments, [name]: clearedCommentsForName },
                          }));
                        } else {
                          const userMsg = {
                            id: crypto.randomUUID(),
                            role: 'user' as const,
                            content: md,
                            timestamp: Date.now(),
                          };
                          updateLocalState(activeId, s => ({
                            ...s,
                            messages: [...s.messages, userMsg],
                            isStreaming: true,
                            wasInterrupted: false,
                            partialText: '',
                            partialThinking: '',
                            browserInspect: { ...s.browserInspect, [name]: false },
                            browserComments: { ...s.browserComments, [name]: clearedCommentsForName },
                          }));
                          clientRef.current.sendMessage(activeId, md);
                        }
                      }}
                      onWriteToChat={(md) => {
                        setInput(prev => prev ? prev + (prev.endsWith('\n') ? '' : '\n\n') + md : md);
                        updateLocalState(activeId, s => ({
                          ...s,
                          browserInspect: { ...s.browserInspect, [name]: false },
                        }));
                        inputRef.current?.focus();
                      }}
                      onClose={() => closeBrowserFully(activeId, name)}
                    />
                          </div>
                        );
                      }
                      case 'requirements': {
                        if (!activeId) return null;
                        return (
                          <RequirementsPanel
                            snapshot={active.requirements}
                            runningIds={active.requirementsRunning}
                            onSetTarget={async (target) => {
                              const snap = await clientRef.current?.setRequirementsTarget(activeId, target);
                              applyRequirementsSnapshot(activeId, snap ?? null);
                            }}
                            onSetState={async (rid, action, reason) => {
                              const snap = await clientRef.current?.setRequirementState(activeId, rid, action, reason);
                              applyRequirementsSnapshot(activeId, snap ?? null);
                            }}
                            onEdit={async (rid, patch) => {
                              const snap = await clientRef.current?.editRequirement(activeId, rid, patch);
                              applyRequirementsSnapshot(activeId, snap ?? null);
                            }}
                            onDelete={async (rid) => {
                              const snap = await clientRef.current?.deleteRequirement(activeId, rid);
                              applyRequirementsSnapshot(activeId, snap ?? null);
                            }}
                            onRun={(ids) => { void runRequirements(activeId, ids); }}
                            onResolveProposal={async (pid, decision) => {
                              const snap = await clientRef.current?.resolveRequirementProposal(activeId, pid, decision);
                              applyRequirementsSnapshot(activeId, snap ?? null);
                            }}
                            onLoadEvents={() => clientRef.current?.fetchRequirementEvents(activeId) ?? Promise.resolve([])}
                            onLoadImage={(path) => clientRef.current?.readFileDataUrl(path) ?? Promise.resolve(null)}
                            onClose={() => updateLocalState(activeId, s => ({ ...s, requirementsOpen: false, editorFullWidth: false }))}
                            onToggleFullWidth={() => updateLocalState(activeId, s => ({ ...s, editorFullWidth: !s.editorFullWidth }))}
                          />
                        );
                      }
                      case 'plan': {
                        if (!(openPlan && activeId)) return null;
                        return (
                          <div className="h-full w-full min-h-0 min-w-0 flex flex-col">
                  <PlanPanel
                    content={openPlan.content}
                    allowedPrompts={openPlan.allowedPrompts}
                    comments={active.planComments}
                    onSetComments={(next) => updateLocalState(activeId, s => ({ ...s, planComments: next }))}
                    onSendToChat={(md) => {
                      // Mirrors MockupPanel.onSendToChat — fire as a queued
                      // message if a turn is in flight, otherwise start a
                      // new turn directly. Always clear comments after.
                      // Additionally: if the pending perm is the ExitPlanMode
                      // we're commenting on, auto-deny it so the agent
                      // unblocks and can refine the plan from our feedback
                      // (mirrors the handleSend auto-deny on stale perms).
                      if (!clientRef.current) return;
                      const pendingPlanReq = active.permRequest && active.permRequest.toolName === 'ExitPlanMode'
                        ? active.permRequest
                        : null;
                      if (pendingPlanReq) {
                        clientRef.current.respondToPermission(activeId, pendingPlanReq.requestId, false);
                      }
                      const streamingNow = active.isStreaming;
                      if (streamingNow) {
                        const pendingId = crypto.randomUUID();
                        const pendingMsg = {
                          id: pendingId,
                          role: 'user' as const,
                          content: md,
                          timestamp: Date.now(),
                          isPending: true,
                        };
                        updateLocalState(activeId, s => ({
                          ...s,
                          messages: [...s.messages, pendingMsg],
                          pendingMessages: [...s.pendingMessages, { id: pendingId, text: md }],
                          planComments: [],
                          permRequest: pendingPlanReq ? null : s.permRequest,
                        }));
                      } else {
                        const userMsg = {
                          id: crypto.randomUUID(),
                          role: 'user' as const,
                          content: md,
                          timestamp: Date.now(),
                        };
                        updateLocalState(activeId, s => ({
                          ...s,
                          messages: [...s.messages, userMsg],
                          isStreaming: true,
                          wasInterrupted: false,
                          partialText: '',
                          partialThinking: '',
                          planComments: [],
                          permRequest: pendingPlanReq ? null : s.permRequest,
                        }));
                        clientRef.current.sendMessage(activeId, md);
                      }
                    }}
                    onWriteToChat={(md) => {
                      setInput(prev => prev ? prev + (prev.endsWith('\n') ? '' : '\n\n') + md : md);
                      inputRef.current?.focus();
                    }}
                    onClose={() => updateLocalState(activeId, s => ({ ...s, openPlan: null, editorFullWidth: false }))}
                    onToggleFullWidth={() => updateLocalState(activeId, s => ({ ...s, editorFullWidth: !s.editorFullWidth }))}
                  />
                          </div>
                        );
                      }
                      case 'plugin': {
                        if (!(pluginDetailOpen)) return null;
                        return (
                          <div className="h-full w-full min-h-0 min-w-0 flex flex-col">
                  <PluginDetailView />
                          </div>
                        );
                      }
                      case 'pr': {
                        if (!(openPR)) return null;
                        return (
                          <div className="h-full w-full min-h-0 min-w-0 flex flex-col">
                  {/* The link's own cwd wins: a PR from the session's second
                      repo can't be read with `gh` from the session's cwd. */}
                  <PRDetail pr={openPR} cwd={openPR.cwd || active.initInfo?.cwd || sessions.find(s => s.id === activeId)?.cwd} onClose={() => setOpenPR(null)} />
                          </div>
                        );
                      }
                      case 'terminal': {
                        if (!(openTerminal && activeId)) return null;
                        return (
                          <div className="h-full w-full min-h-0 min-w-0 flex flex-col">
                  {/* min-h-0, or long output grows this column past the tab
                      instead of scrolling inside the <pre>. */}
                  <div className={`flex-1 flex flex-col min-w-0 min-h-0`}>
                    <div className="flex items-center justify-between px-3 py-1 border-b border-border shrink-0 bg-surface" onDoubleClick={() => activeId && updateLocalState(activeId, s => ({ ...s, editorFullWidth: !s.editorFullWidth }))}>
                      <div className="flex items-center gap-1.5 truncate cursor-default">
                        <span className="text-[10px] text-zinc-500">$</span>
                        <span className="text-[12px] font-mono text-zinc-300 truncate">{openTerminal.terminalCommand}</span>
                        {openTerminal.exitCode === undefined && <span className="w-1.5 h-1.5 rounded-full bg-amber-400 animate-pulse shrink-0" />}
                        {openTerminal.exitCode !== undefined && openTerminal.exitCode === 0 && <span className="text-[10px] text-green-400 shrink-0">exit 0</span>}
                        {openTerminal.exitCode !== undefined && openTerminal.exitCode !== 0 && <span className="text-[10px] text-red-400 shrink-0">exit {openTerminal.exitCode}</span>}
                      </div>
                      <button
                        className="text-zinc-500 hover:text-zinc-200 text-sm px-1 shrink-0"
                        onClick={() => activeId && updateLocalState(activeId, s => ({ ...s, openTerminalId: null }))}
                      >
                        &times;
                      </button>
                    </div>
                    <pre ref={termPanelRef} className="flex-1 overflow-auto px-3 py-2 text-[12px] font-mono text-zinc-400 whitespace-pre-wrap break-all leading-snug m-0 bg-transparent">
                      <AnsiText text={openTerminal.content} />
                      {openTerminal.exitCode === undefined && <span className="inline-block w-1.5 h-3 bg-zinc-500/60 animate-pulse ml-0.5 align-text-bottom" />}
                    </pre>
                  </div>
                          </div>
                        );
                      }
                      case 'diff': {
                        if (!(diffView)) return null;
                        return (
                          <div className="h-full w-full min-h-0 min-w-0 flex flex-col">
                  <div className={`flex-1 flex flex-col min-w-0`}>
                    {/* Review status bar */}
                    {reviewMode && (
                      <div className="flex items-center gap-2 px-3 py-1.5 border-b border-border shrink-0 bg-surface-light">
                        <span className="text-[11px] text-zinc-500">
                          {Object.values(reviewComments).flat().length} comment{Object.values(reviewComments).flat().length !== 1 ? 's' : ''}
                        </span>
                        <span className="flex-1" />
                        <button
                          className="text-[11px] text-zinc-500 hover:text-zinc-300 px-2 py-0.5 rounded hover:bg-surface-lighter transition-colors"
                          onClick={handleExitReview}
                        >
                          Cancel
                        </button>
                        <button
                          className="flex items-center gap-1 text-[11px] bg-green-600 text-white rounded px-2.5 py-0.5 hover:bg-green-500 disabled:opacity-40 transition-colors"
                          disabled={Object.values(reviewComments).flat().length === 0}
                          onClick={handleSubmitReview}
                        >
                          Submit Review &#x25B6;
                        </button>
                      </div>
                    )}
                    {/* File header */}
                    <div className="flex items-center justify-between px-3 py-1 border-b border-border shrink-0 bg-surface" onDoubleClick={() => !reviewMode && activeId && updateLocalState(activeId, s => ({ ...s, editorFullWidth: !s.editorFullWidth }))}>
                      <div className="flex items-center gap-1.5 truncate cursor-default">
                        <span className="text-[10px] shrink-0" style={{ color: '#d6a85f' }}>M</span>
                        <span className="text-[12px] font-mono truncate" style={{ color: '#d6a85f' }}>{diffView.path.split('/').pop()}</span>
                        {explorerRoot && (
                          <span className="text-[10px] text-zinc-600 font-mono truncate ml-1">{diffView.path.slice(explorerRoot.length + 1)}</span>
                        )}
                      </div>
                      <div className="flex items-center gap-1 shrink-0">
                        {!reviewMode && (
                          <>
                            {/* Discard is only offered for work that is still
                                unstaged: with something staged, `git checkout --`
                                would restore from the index and leave the diff
                                the viewer shows partly intact. The vs-main
                                comparison hides it too — there `staged` is not
                                computed and the diff spans commits. */}
                            {changesCompare === 'uncommitted'
                              && gitModified.unstaged.has(diffView.path)
                              && !gitModified.staged.has(diffView.path) && (
                              <button
                                className="text-[11px] text-zinc-500 hover:text-red-400 px-1.5"
                                onClick={() => setDiscardPrompt({ path: diffView.path, untracked: gitModified.untracked.has(diffView.path) })}
                                title="Discard changes to this file"
                              >
                                Discard
                              </button>
                            )}
                            <button
                              className="text-[11px] text-zinc-500 hover:text-zinc-200 px-1.5"
                              onClick={() => { handleFileOpen(diffView.path); }}
                            >
                              Edit
                            </button>
                            <button
                              className="text-zinc-500 hover:text-zinc-200 text-sm px-1"
                              onClick={() => { activeId && updateLocalState(activeId, s => ({ ...s, diffView: null, editorFullWidth: false })); }}
                            >
                              &times;
                            </button>
                          </>
                        )}
                      </div>
                    </div>
                    <div className="flex-1 flex flex-col relative min-h-0">
                      <DiffReview
                        original={diffView.original}
                        modified={diffView.modified}
                        filePath={diffView.path}
                        comments={reviewComments[diffView.path] as ReviewComment[] || []}
                        onAddComment={(comment) => {
                          if (!activeId || !diffView) return;
                          const p = diffView.path;
                          updateLocalState(activeId, s => ({ ...s, reviewComments: { ...s.reviewComments, [p]: [...((s.reviewComments[p] as ReviewComment[]) || []), comment] } }));
                        }}
                        onDeleteComment={(id) => {
                          if (!activeId || !diffView) return;
                          const p = diffView.path;
                          updateLocalState(activeId, s => ({ ...s, reviewComments: { ...s.reviewComments, [p]: ((s.reviewComments[p] as ReviewComment[]) || []).filter(c => c.id !== id) } }));
                        }}
                      />
                      {reviewMode && reviewFiles.length > 1 && (
                        <div className="absolute bottom-4 left-1/2 -translate-x-1/2 flex items-center gap-1 bg-zinc-800/90 backdrop-blur border border-border rounded-lg shadow-lg px-1.5 py-1 z-10">
                          <button
                            className="text-zinc-400 hover:text-white text-[13px] px-2 py-1 rounded hover:bg-zinc-700 disabled:opacity-30 disabled:hover:bg-transparent"
                            disabled={reviewIndex === 0}
                            onClick={() => handleReviewNav(-1)}
                          >
                            &#x25C0;
                          </button>
                          <span className="text-[12px] text-zinc-300 px-1.5 tabular-nums select-none">
                            {reviewIndex + 1} / {reviewFiles.length}
                          </span>
                          <button
                            className="text-zinc-400 hover:text-white text-[13px] px-2 py-1 rounded hover:bg-zinc-700 disabled:opacity-30 disabled:hover:bg-transparent"
                            disabled={reviewIndex === reviewFiles.length - 1}
                            onClick={() => handleReviewNav(1)}
                          >
                            &#x25B6;
                          </button>
                        </div>
                      )}
                    </div>
                  </div>
                          </div>
                        );
                      }
                      default: return null;
                    }
                  };

                  return (
                    <PanelsWorkspace
                      sessionId={wsId}
                      tabs={panelTabs}
                      renderTab={renderPanelTab}
                      onCloseTab={closePanelTab}
                      activeTabRequest={panelFocusReq}
                      suppressFocus={terminalsFocused}
                      onTabDoubleClick={(tabId) => {
                        if (activeId && tabId.startsWith('editor:')) pinEditor(activeId, tabId.slice('editor:'.length));
                      }}
                      renderTabBarExtra={(node) => {
                        // Resources chip lives in the tab strip of the panel that
                        // holds the chat tab — chrome, not floating over messages.
                        if (!activeId || !node.tabIds.includes('chat')) return null;
                        const rp = active.requirements?.progress;
                        const hasRequirements = !!(active.requirements?.target || (rp && rp.total > 0));
                        return (
                          <>
                          {/* Requirements chip — the only way back into the panel
                              after closing it, and the entry point for a session
                              that already had requirements before this reload. */}
                          {hasRequirements && (
                            <button
                              type="button"
                              onClick={() => updateLocalState(activeId, s => ({ ...s, requirementsOpen: !s.requirementsOpen }))}
                              title="Session requirements"
                              className={`inline-flex items-center gap-1.5 h-[22px] pl-1.5 pr-2 rounded-md border text-[11px] font-semibold transition-colors ${
                                active.requirementsOpen
                                  ? 'bg-surface-lighter border-emerald-500 text-zinc-100'
                                  : 'border-transparent text-zinc-400 hover:text-zinc-200 hover:bg-surface-light'
                              }`}
                            >
                              <span className="text-emerald-300">✓</span>
                              <span>Requirements</span>
                              {rp && rp.locked > 0 && (
                                <span className={`text-[9.5px] font-bold rounded-full px-1.5 py-px leading-none ${
                                  rp.complete ? 'text-emerald-300 bg-emerald-500/18' : 'text-zinc-300 bg-white/10'
                                }`}>
                                  {rp.passing}/{rp.locked}
                                </span>
                              )}
                            </button>
                          )}
                          {/* Chat width — compact / standard / full-bleed.
                              Segmented, sitting right before the Resources
                              chip so the two read as one control strip. */}
                          <div className="inline-flex items-center gap-px h-[22px] p-px rounded-md bg-surface-light/40">
                            {CHAT_WIDTH_OPTIONS.map(({ value, label, hint, Icon }) => (
                              <button
                                key={value}
                                type="button"
                                onClick={() => setChatWidth(value)}
                                title={`Chat width: ${label} (${hint})`}
                                aria-label={`Chat width: ${label}`}
                                aria-pressed={chatWidth === value}
                                className={`inline-flex items-center justify-center h-5 w-6 rounded transition-colors ${
                                  chatWidth === value
                                    ? 'bg-surface-lighter text-zinc-100'
                                    : 'text-zinc-500 hover:text-zinc-200 hover:bg-surface-light'
                                }`}
                              >
                                <Icon size={13} />
                              </button>
                            ))}
                          </div>
                          <button
                            type="button"
                            onClick={() => { setResourcesOpen(o => !o); setAgentsOpen(false); }}
                            title="Session resources"
                            className={`inline-flex items-center gap-1.5 h-[22px] pl-1.5 pr-2 rounded-md border text-[11px] font-semibold transition-colors ${
                              resourcesOpen
                                ? 'bg-surface-lighter border-violet-500 text-zinc-100'
                                : 'border-transparent text-zinc-400 hover:text-zinc-200 hover:bg-surface-light'
                            }`}
                          >
                            <LayoutGrid size={13} className="text-violet-300" />
                            <span>Resources</span>
                            {resourceCount > 0 && (
                              <span className="text-[9.5px] font-bold text-violet-300 bg-violet-500/18 rounded-full px-1.5 py-px leading-none">{resourceCount}</span>
                            )}
                          </button>
                          {(() => {
                            // Sub-agents of this session (Claude SDK tasks): a live
                            // count while any runs, the finished total otherwise.
                            const { running, done } = groupTasks(Object.values((activeId && sessionStates[activeId]?.tasks) || {}));
                            const live = running.reduce((n, g) => n + g.tasks.length, 0);
                            return (
                              <button
                                type="button"
                                onClick={() => { setAgentsOpen(o => !o); setResourcesOpen(false); }}
                                title="Sub-agents in this session"
                                className={`inline-flex items-center gap-1.5 h-[22px] pl-1.5 pr-2 rounded-md border text-[11px] font-semibold transition-colors ${
                                  agentsOpen
                                    ? 'bg-surface-lighter border-cyan-500 text-zinc-100'
                                    : 'border-transparent text-zinc-400 hover:text-zinc-200 hover:bg-surface-light'
                                }`}
                              >
                                <Bot size={13} className="text-cyan-300" />
                                <span>Agents</span>
                                {live > 0 ? (
                                  <span className="inline-flex items-center gap-1 text-[9.5px] font-bold text-cyan-300 bg-cyan-500/16 rounded-full px-1.5 py-px leading-none">
                                    <span className="w-[5px] h-[5px] rounded-full bg-cyan-300 animate-pulse" />
                                    {live}
                                  </span>
                                ) : done.length > 0 ? (
                                  <span className="text-[9.5px] font-bold text-zinc-400 bg-white/8 rounded-full px-1.5 py-px leading-none">{done.length}</span>
                                ) : null}
                              </button>
                            );
                          })()}
                          </>
                        );
                      }}
                    />
                  );
                })()}
              </div>

              {/* Terminals dock — portaled here from the chat panel so it spans
                  the full content width at the bottom, below all panels and
                  outside the file explorer (VSCode-style). */}
              <div ref={setTermDockHost} tabIndex={-1} className="shrink-0 flex flex-col min-w-0 outline-none" />

              {/* Permission modal removed — shown inline in chat */}
            </>
            )}
          </div>

          {/* Side Panel: Explorer (cards) — now docked on the RIGHT of the chat
              content. Search lives inside it as a card, Settings moved to the
              titlebar, the old Activity Bar is gone. Hidden in group mode: a
              group tab is selected to compose a new session, but `activeId`
              still points at the last opened session, so the tree would show
              stale files from a possibly-different folder. */}
          {activeNavView === 'sessions' && activeId && !(selectedGroupId && tabGroups[selectedGroupId]) && (
          <FileExplorer
            client={client}
            rootPath={explorerRoot}
            workspaceRoots={workspaceRoots}
            onSelectRoot={(root) => {
              if (!activeId || !activeSession) return;
              setExplorerRootPicks(prev => ({ ...prev, [activeId]: { cwd: activeSession.cwd, root } }));
            }}
            collapsed={explorerCollapsed}
            onToggle={() => setExplorerCollapsed(c => !c)}
            onFileOpen={handleFileOpen}
            onFileDiff={handleFileDiff}
            onFileDiffFullView={handleFileDiffFullView}
            gitModified={gitModified}
            activeFilePath={openFile?.path ?? null}
            activeDiffPath={diffView?.path ?? null}
            changesCompare={changesCompare}
            onChangesCompareChange={setChangesCompare}
            activeSessionId={activeId}
            onOpenTerminal={(command) => {
              const msg = active.messages.findLast(m => m.isTerminal && m.terminalCommand === command);
              if (msg) { if (activeId) updateLocalState(activeId, s => ({ ...s, openTerminalId: msg.id, diffView: null })); }
            }}
            onStartReview={handleStartReview}
            onRefreshGit={refreshGitModified}
            tools={active.initInfo?.tools}
            sessionName={activeSession?.name}
            searchActive={searchActive}
            onSearchActiveChange={setSearchActive}
            requestedTab={tabRequest}
            renderSearchCard={(onClose) => (
              <SearchPanel client={client} rootPath={explorerRoot} onFileOpen={handleFileOpen} onClose={onClose} />
            )}
          />
          )}
          </div>
          </div>
        </div>
        )}

        {/* Status bar */}
        <div className="app-statusbar flex items-center justify-between px-3 h-[22px] bg-[#131418] border-t border-border text-[11px] shrink-0 select-none">
          <div className="flex items-center gap-3">
            {gitBranch && (
              <button ref={branchBtnRef} className="flex items-center gap-1 text-zinc-500 hover:text-zinc-300 transition-colors cursor-pointer z-10" onClick={(e) => { e.stopPropagation(); openBranchMenu(); }}>
                <svg className="w-3 h-3" viewBox="0 0 16 16" fill="currentColor"><path d="M11.75 2.5a.75.75 0 100 1.5.75.75 0 000-1.5zm-2.25.75a2.25 2.25 0 113 2.122V6c0 .73-.593 1.322-1.322 1.322H8.822A1.322 1.322 0 007.5 8.644v1.228a2.251 2.251 0 11-1.5 0V6.128a2.251 2.251 0 111.5 0v.994c0 .045.037.082.082.082h2.596c.045 0 .082-.037.082-.082v-.744A2.25 2.25 0 019.5 3.25zM4.25 12a.75.75 0 100 1.5.75.75 0 000-1.5zM3.5 3.25a.75.75 0 111.5 0 .75.75 0 01-1.5 0z" /></svg>
                {gitBranch}
              </button>
            )}
            {explorerRoot && (
              <span className="text-zinc-600 font-mono truncate max-w-[300px]">
                {explorerRoot.split('/').slice(-3).join('/')}
              </span>
            )}
          </div>
          <div className="flex items-center gap-3">
            {activeId && (
              <span className="flex items-center gap-1 text-zinc-600">
                <span className={`w-1.5 h-1.5 rounded-full ${activeStatus === 'connected' ? 'bg-green-400' : activeStatus === 'connecting' ? 'bg-amber-400' : 'bg-zinc-600'}`} />
                {activeStatus}
              </span>
            )}
            {activeSession?.model && (
              <span className="text-zinc-500">{activeSession.model.replace('claude-', '').replace(/-\d+$/, '')}</span>
            )}
            {activeSession?.permission_mode && activeSession.permission_mode !== 'default' && (
              <span className={`px-1 rounded ${activeSession.permission_mode === 'plan' ? 'text-violet-400 bg-violet-400/10' : activeSession.permission_mode === 'acceptEdits' ? 'text-green-400 bg-green-400/10' : 'text-amber-400 bg-amber-400/10'}`}>
                {activeSession.permission_mode}
              </span>
            )}
            {lspStatus !== 'off' && (
              <span className="relative">
                <button
                  className={`flex items-center gap-1 px-1 rounded text-[11px] cursor-pointer hover:brightness-125 transition-all ${
                    lspStatus === 'running' ? 'text-blue-400 bg-blue-400/10' :
                    lspStatus === 'connecting' ? 'text-amber-400 bg-amber-400/10' :
                    'text-red-400 bg-red-400/10'
                  }`}
                  onClick={() => setLspMenu(m => !m)}
                >
                  <span className={`w-1.5 h-1.5 rounded-full ${
                    lspStatus === 'running' ? 'bg-blue-400' :
                    lspStatus === 'connecting' ? 'bg-amber-400 animate-pulse' :
                    'bg-red-400'
                  }`} />
                  LSP
                </button>
                {lspMenu && (
                  <>
                    <div className="fixed inset-0 z-40" onClick={() => setLspMenu(false)} />
                    <div className="absolute bottom-6 right-0 z-50 bg-[#2a2a2a] border border-border-light rounded-lg shadow-xl py-1 min-w-[140px]">
                      <button
                        className="w-full px-3 py-1.5 text-left text-[12px] text-zinc-300 hover:bg-surface-light transition-colors"
                        onClick={() => { setLspMenu(false); restartLsp(); }}
                      >
                        Restart LSP Server
                      </button>
                      <button
                        className="w-full px-3 py-1.5 text-left text-[12px] text-zinc-300 hover:bg-surface-light transition-colors"
                        onClick={() => {
                          setLspMenu(false);
                          lspClientRef.current?.dispose();
                          lspClientRef.current = null;
                          lspSessionIdRef.current = null;
                          setLspStatus('off');
                        }}
                      >
                        Stop LSP Server
                      </button>
                    </div>
                  </>
                )}
              </span>
            )}
            {active.contextTokens > 0 && (() => {
              const maxTokens = 200000;
              const pct = Math.min((active.contextTokens / maxTokens) * 100, 100);
              const color = pct > 80 ? 'bg-red-400' : pct > 50 ? 'bg-amber-400' : 'bg-green-400';
              const k = (active.contextTokens / 1000).toFixed(0);
              return (
                <span className="flex items-center gap-1.5 text-zinc-600" title={`${active.contextTokens.toLocaleString()} / ${maxTokens.toLocaleString()} tokens`}>
                  <span className="text-[10px]">{k}k</span>
                  <span className="w-16 h-1.5 rounded-full bg-zinc-800 overflow-hidden">
                    <span className={`block h-full rounded-full ${color} transition-all`} style={{ width: `${pct}%` }} />
                  </span>
                </span>
              );
            })()}
          </div>
        </div>

        {/* Branch picker */}
        {branchMenu && (() => {
          const q = branchFilter.toLowerCase();
          const filteredLocal = branchMenu.local.filter(b => !q || b.toLowerCase().includes(q));
          const filteredRemote = branchMenu.remote.filter(b => !q || b.toLowerCase().includes(q));
          const allFiltered = [...filteredLocal, ...filteredRemote];
          const renderBranch = (branch: string, isRemote: boolean) => (
            <button
              key={`${isRemote ? 'r-' : 'l-'}${branch}`}
              className={`w-full text-left px-3 py-1 text-[11px] transition-colors truncate ${branch === branchMenu.current ? 'text-green-400 bg-green-400/5' : 'text-zinc-400 hover:bg-surface-light hover:text-zinc-200'}`}
              onClick={() => doCheckout(branch)}
            >
              {branch === branchMenu.current && <span className="mr-1">&#x2713;</span>}
              {branch}
            </button>
          );
          return (
            <>
              <div className="fixed inset-0 z-40" onClick={() => setBranchMenu(null)} />
              <div className="fixed z-50 bg-surface border border-border-light rounded-lg shadow-xl w-72 overflow-hidden"
                // Opened from the path bar it drops down; from the status bar it rises.
                style={branchMenu.rect.top < window.innerHeight / 2
                  ? { top: branchMenu.rect.bottom + 6, left: branchMenu.rect.left || 10 }
                  : { bottom: 26, left: branchMenu.rect.left || 10 }}>
                <div className="px-2 py-2 border-b border-border">
                  <input
                    ref={branchInputRef}
                    value={branchFilter}
                    onChange={e => setBranchFilter(e.target.value)}
                    onKeyDown={e => { if (e.key === 'Escape') setBranchMenu(null); if (e.key === 'Enter' && allFiltered.length === 1) doCheckout(allFiltered[0]!); }}
                    placeholder="Search branches..."
                    className="w-full bg-surface-light border border-border rounded px-2 py-1 text-[11px] text-zinc-200 placeholder:text-zinc-600 outline-none focus:border-zinc-500"
                  />
                </div>
                <div className="max-h-60 overflow-y-auto py-1">
                  {allFiltered.length === 0 && <p className="text-[11px] text-zinc-600 text-center py-3">No branches found</p>}
                  {filteredLocal.length > 0 && (
                    <>
                      <div className="px-3 py-0.5 text-[9px] text-zinc-600 uppercase tracking-wider">Local</div>
                      {filteredLocal.map(b => renderBranch(b, false))}
                    </>
                  )}
                  {filteredRemote.length > 0 && (
                    <>
                      <div className="px-3 py-0.5 mt-1 text-[9px] text-zinc-600 uppercase tracking-wider">Remote</div>
                      {filteredRemote.map(b => renderBranch(b, true))}
                    </>
                  )}
                </div>
              </div>
            </>
          );
        })()}

        <NewSessionModal
          isOpen={showNewSession}
          client={clientRef.current}
          opencodeAvailable={opencodeInfo?.available ?? false}
          onClose={() => setShowNewSession(false)}
          onCreate={handleCreateSession}
        />
        <KeyboardShortcutsModal
          open={showShortcuts}
          onClose={() => setShowShortcuts(false)}
          overrides={kbOverrides}
          onChange={persistKeybindings}
        />
        <ProjectSettingsModal
          open={projectSettings.open}
          onClose={() => setProjectSettings({ open: false })}
          tabGroups={tabGroups}
          tabGroupMap={tabGroupMap}
          autoGroupSessions={autoGroupSessions}
          groupSessionsByWorktree={groupSessionsByWorktree}
          onToggleGroupByWorktree={handleToggleGroupByWorktree}
          onToggleAutoGroup={handleToggleAutoGroup}
          autoFocusBrowserOnAction={autoFocusBrowserOnAction}
          onToggleAutoFocusBrowserOnAction={handleToggleAutoFocusBrowserOnAction}
          interruptOnSend={interruptOnSend}
          onToggleInterruptOnSend={handleToggleInterruptOnSend}
          colorChatBySession={colorChatBySession}
          onToggleColorChatBySession={handleToggleColorChatBySession}
          tintChatBackground={tintChatBackground}
          onToggleTintChatBackground={handleToggleTintChatBackground}
          showTelegramSession={showTelegramSession}
          onToggleShowTelegramSession={(next) => setPreference('showTelegramSession', next)}
          globalEnvVars={globalEnvVars}
          onChangeGlobalEnvVars={(next) => setGlobalEnvVars(next)}
          client={client}
          claudeModels={claudeModels}
          onDeleteGroup={handleDeleteGroup}
          onPatchGroup={handlePatchGroup}
        />
        <GroupFolderDialog
          open={!!groupFolderEdit && !!tabGroups[groupFolderEdit]}
          groupName={groupFolderEdit ? tabGroups[groupFolderEdit]?.name ?? '' : ''}
          initialPath={groupFolderEdit ? tabGroups[groupFolderEdit]?.cwd ?? '' : ''}
          onCancel={() => setGroupFolderEdit(null)}
          onSave={(path) => {
            if (groupFolderEdit) handlePatchGroup(groupFolderEdit, { cwd: path || undefined });
            setGroupFolderEdit(null);
          }}
        />
        <SkillsModal
          open={showSkills}
          onClose={() => setShowSkills(false)}
          client={client}
          projectRoot={sessions.find(s => s.id === activeId)?.cwd ?? null}
        />
        <MemoryModal
          open={showMemory}
          onClose={() => setShowMemory(false)}
          client={client}
          remotes={remotes}
          remoteStatuses={remoteStatuses}
        />
        <RemoteVersionBanner client={client} remotes={remotes} remoteStatuses={remoteStatuses} />
        <ClaudeUpdateDialog client={client} />
        <ClaudeLoginDialog client={client} remotes={remotes} remoteStatuses={remoteStatuses} />
        <ResumeInterruptedDialog client={client} onOpenSession={handleSelectSession} />
        <CodexImportModal open={showCodexImport} client={client} remotes={remotes} onClose={() => setShowCodexImport(false)} onImported={handleCodexImported} />
        <SessionDeleteToast
          items={pendingDeletes}
          onUndo={undoQuickDelete}
          onDeleteNow={flushQuickDelete}
        />
        {tabContextMenu && (() => {
          const menu = tabContextMenu;
          const closeMenu = () => setTabContextMenu(null);
          return (
            <>
              <div className="fixed inset-0 z-[9998]" onClick={closeMenu} onContextMenu={(e) => { e.preventDefault(); closeMenu(); }} />
              <div
                role="menu"
                className="fixed z-[9999] min-w-[180px] rounded-md border border-border-light bg-surface shadow-2xl overflow-hidden text-[12px]"
                style={{ left: menu.x, top: menu.y }}
              >
                <button
                  type="button"
                  onClick={() => { setRenamingShellId(menu.shellId); closeMenu(); }}
                  className="w-full text-left px-3 py-1.5 text-zinc-200 hover:bg-surface-light flex items-center gap-2"
                >
                  <span className="w-3 h-3 inline-flex items-center justify-center text-zinc-400">
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" className="w-3 h-3"><path d="M11 4H4a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7"/><path d="M18.5 2.5a2.121 2.121 0 0 1 3 3L12 15l-4 1 1-4 9.5-9.5z"/></svg>
                  </span>
                  Rename
                </button>
                <button
                  type="button"
                  onClick={() => {
                    if (!activeId) { closeMenu(); return; }
                    if (menu.running) {
                      try { clientRef.current?.killTerminal(activeId, menu.procId); } catch {}
                    } else {
                      dismissShellPersistent(menu.procId, menu.shellId);
                    }
                    closeMenu();
                  }}
                  className="w-full text-left px-3 py-1.5 text-zinc-200 hover:bg-surface-light flex items-center gap-2"
                >
                  <span className="w-3 h-3 inline-flex items-center justify-center text-zinc-400">
                    <X className="w-3 h-3" />
                  </span>
                  {menu.running ? 'Kill shell' : 'Remove from chat'}
                </button>
              </div>
            </>
          );
        })()}
        <BypassWarningModal
          open={pendingBypassSessionId !== null}
          onCancel={() => setPendingBypassSessionId(null)}
          onConfirm={() => {
            if (pendingBypassSessionId) applyPermissionMode(pendingBypassSessionId, 'bypassPermissions');
            setPendingBypassSessionId(null);
          }}
        />
        <BrowserUrlModal
          open={browserUrlModalOpen}
          onCancel={() => setBrowserUrlModalOpen(false)}
          onConfirm={(rawName, rawUrl) => {
            setBrowserUrlModalOpen(false);
            if (!activeId) return;
            const trimmedName = rawName.trim();
            if (!trimmedName || !BROWSER_NAME_RE.test(trimmedName)) return;
            const trimmed = rawUrl.trim();
            if (!trimmed) return;
            // localhost / loopback / private IPv4 / *.local default to http;
            // everything else gets https. Kept in lockstep with
            // BrowserPanel.coerceUrlScheme.
            let next: string;
            if (/^https?:\/\//i.test(trimmed)) {
              next = trimmed;
            } else {
              const bare = trimmed.replace(/^\/\//, '');
              const host = bare.split('/')[0]!.split('?')[0]!.split('#')[0]!;
              const hostname = host.split(':')[0]!.toLowerCase();
              const isLoopbackOrPrivate =
                hostname === 'localhost' ||
                hostname === '0.0.0.0' ||
                hostname === '127.0.0.1' ||
                hostname.startsWith('127.') ||
                hostname === '::1' ||
                hostname.endsWith('.local') ||
                hostname.endsWith('.localhost') ||
                /^10\./.test(hostname) ||
                /^192\.168\./.test(hostname) ||
                /^172\.(1[6-9]|2\d|3[0-1])\./.test(hostname);
              next = `${isLoopbackOrPrivate ? 'http' : 'https'}://${bare}`;
            }
            try { new URL(next); } catch { return; }
            updateLocalState(activeId, s => ({
              ...s,
              browsers: {
                ...s.browsers,
                [trimmedName]: {
                  url: next,
                  title: trimmedName,
                  openSeq: Date.now(),
                  cookieJar: s.browsers[trimmedName]?.cookieJar ?? 'default',
                },
              },
              activeBrowserName: trimmedName,
              panelFocusTabId: 'browser:' + trimmedName,
              panelFocusSeq: s.panelFocusSeq + 1,
            }));
          }}
        />
        <CommandPalette
          isOpen={showPalette}
          mode={paletteMode}
          onModeChange={setPaletteMode}
          onClose={() => setShowPalette(false)}
          actions={paletteActions}
          fileIndex={fileIndex}
          onFileOpen={handleFileOpen}
          commandChord={kbBindings['command-palette'] ?? undefined}
          filesChord={kbBindings['file-switcher'] ?? undefined}
        />
        <CtrlTabSwitcher
          open={switcher.open}
          sessions={switcher.ids.map(id => sessions.find(s => s.id === id)!).filter(Boolean)}
          selectedIdx={switcher.idx}
          sessionStates={sessionStates}
          sessionLastMessageAt={sessionLastMessageAt}
          tabGroups={sidebarGroups}
          tabGroupMap={mergedGroupMap}
          onSelectIdx={(i) => setSwitcher(s => ({ ...s, idx: i }))}
          onCommit={() => {
            const target = switcher.ids[switcher.idx];
            setSwitcher({ open: false, idx: 0, ids: [] });
            if (target && target !== activeId) handleSelectSession(target);
          }}
          onClose={() => setSwitcher({ open: false, idx: 0, ids: [] })}
        />
        {/* Unsaved changes dialog */}
        {unsavedClosePrompt && (
          <div className="fixed inset-0 z-[100] flex items-center justify-center" onClick={() => setUnsavedClosePrompt(false)}>
            <div className="absolute inset-0 bg-black/50" />
            <div className="relative bg-surface border border-border-light rounded-xl shadow-2xl p-5 max-w-sm w-full" onClick={e => e.stopPropagation()}>
              <h3 className="text-sm font-semibold text-zinc-200 mb-2">Unsaved Changes</h3>
              <p className="text-[13px] text-zinc-400 mb-4">
                Do you want to save changes to <span className="text-zinc-200 font-mono">{openFile?.path.split('/').pop()}</span> before closing?
              </p>
              <div className="flex justify-end gap-2">
                <Button variant="flat" onPress={() => {
                  setUnsavedClosePrompt(false);
                  const p = activeId ? getState(activeId).activeEditorPath : null;
                  if (activeId && p) closeEditor(activeId, p);
                }}>Don't Save</Button>
                <Button variant="flat" onPress={() => setUnsavedClosePrompt(false)}>Cancel</Button>
                <Button onPress={async () => {
                  setUnsavedClosePrompt(false);
                  const p = activeId ? getState(activeId).activeEditorPath : null;
                  await handleSaveFileWrapped();
                  if (activeId && p) closeEditor(activeId, p);
                }}>Save</Button>
              </div>
            </div>
          </div>
        )}

        {/* Save As dialog */}
        {saveAsPrompt && (
          <div className="fixed inset-0 z-[100] flex items-center justify-center" onClick={() => setSaveAsPrompt(null)}>
            <div className="absolute inset-0 bg-black/50" />
            <div className="relative bg-surface border border-border-light rounded-xl shadow-2xl p-5 max-w-md w-full" onClick={e => e.stopPropagation()}>
              <h3 className="text-sm font-semibold text-zinc-200 mb-3">Save As</h3>
              <input
                ref={saveAsInputRef}
                value={saveAsPath}
                onChange={e => setSaveAsPath(e.target.value)}
                onKeyDown={e => { if (e.key === 'Enter') confirmSaveAs(); if (e.key === 'Escape') setSaveAsPrompt(null); }}
                placeholder="/path/to/file.ts"
                className="w-full bg-surface-light border border-border rounded-lg px-3 py-2 text-sm text-zinc-200 font-mono placeholder:text-zinc-600 outline-none focus:border-zinc-500 mb-3"
              />
              <div className="flex justify-end gap-2">
                <Button variant="flat" onPress={() => setSaveAsPrompt(null)}>Cancel</Button>
                <Button onPress={confirmSaveAs} isDisabled={!saveAsPath.trim()}>Save</Button>
              </div>
            </div>
          </div>
        )}

        {discardPrompt && (() => {
          const p = discardPrompt;
          const rel = explorerRoot && p.path.startsWith(explorerRoot) ? p.path.slice(explorerRoot.length + 1) : p.path;
          return (
            <div className="fixed inset-0 z-[100] flex items-center justify-center" onClick={() => setDiscardPrompt(null)}>
              <div className="absolute inset-0 bg-black/50" />
              <div className="relative bg-surface border border-border-light rounded-xl shadow-2xl p-5 max-w-sm w-full" onClick={e => e.stopPropagation()}>
                <h3 className="text-sm font-semibold text-zinc-200 mb-2">Discard Changes</h3>
                <p className="text-[13px] text-zinc-400 mb-4">
                  {p.untracked
                    ? <>This will delete <span className="text-zinc-200 font-mono">{rel}</span> from disk. It is untracked, so this cannot be undone.</>
                    : <>This will throw away all uncommitted changes to <span className="text-zinc-200 font-mono">{rel}</span>. This cannot be undone.</>}
                </p>
                <div className="flex justify-end gap-2">
                  <Button variant="flat" onPress={() => setDiscardPrompt(null)}>Cancel</Button>
                  <Button className="bg-red-600 text-white" onPress={confirmDiscard}>{p.untracked ? 'Delete' : 'Discard'}</Button>
                </div>
              </div>
            </div>
          );
        })()}

        {closingSessionId && (() => {
          const s = sessions.find(s => s.id === closingSessionId);
          return (
            <div className="fixed inset-0 z-[100] flex items-center justify-center" onClick={() => setClosingSessionId(null)}>
              <div className="absolute inset-0 bg-black/50" />
              <div className="relative bg-surface border border-border-light rounded-xl shadow-2xl p-5 max-w-sm w-full" onClick={e => e.stopPropagation()}>
                <h3 className="text-sm font-semibold text-zinc-200 mb-2">Close Session</h3>
                <p className="text-[13px] text-zinc-400 mb-4">
                  This will disconnect and close all running processes for <span className="text-zinc-200">{s?.name || 'this session'}</span>.
                </p>
                <div className="flex justify-end gap-2">
                  <Button variant="flat" onPress={() => setClosingSessionId(null)}>Cancel</Button>
                  <Button className="bg-red-600 text-white" onPress={confirmCloseTab}>Close</Button>
                </div>
              </div>
            </div>
          );
        })()}

        {deleteSessionPrompt && (() => {
          const p = deleteSessionPrompt;
          const dismiss = () => { if (!p.submitting) setDeleteSessionPrompt(null); };
          const hasUncommitted = (p.modifiedCount ?? 0) > 0;
          return (
            <div className="fixed inset-0 z-[100] flex items-center justify-center" onClick={dismiss}>
              <div className="absolute inset-0 bg-black/50" />
              <div className="relative bg-surface border border-border-light rounded-xl shadow-2xl p-5 max-w-md w-full" onClick={e => e.stopPropagation()}>
                {hasUncommitted && (
                  <div className="mb-3 flex items-start gap-2 px-3 py-2 rounded-md bg-amber-500/10 border border-amber-500/30 text-amber-200 text-[12px]">
                    <svg className="w-4 h-4 shrink-0 mt-px" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
                      <path d="M12 9v4M12 17h.01" strokeLinecap="round" />
                      <path d="M10.29 3.86 1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0Z" strokeLinejoin="round" />
                    </svg>
                    <span>
                      This worktree has <span className="font-semibold">{p.modifiedCount} uncommitted change{p.modifiedCount === 1 ? '' : 's'}</span>.
                      {p.deleteWorktree ? ' They will be lost permanently.' : ''}
                    </span>
                  </div>
                )}

                <h3 className="text-sm font-semibold text-zinc-200 mb-2">Delete Session</h3>
                <p className="text-[13px] text-zinc-400 mb-3">
                  Permanently delete <span className="text-zinc-200">{p.name}</span> and its chat history? This cannot be undone.
                </p>

                {p.isWorktree && (
                  <label className="flex items-start gap-2 mb-4 px-3 py-2 rounded-md bg-base/60 border border-border cursor-pointer">
                    <input
                      type="checkbox"
                      className="mt-0.5 accent-red-500"
                      checked={p.deleteWorktree}
                      onChange={e => setDeleteSessionPrompt(prev => prev ? { ...prev, deleteWorktree: e.target.checked } : prev)}
                    />
                    <span className="flex-1 text-[12px]">
                      <span className="text-zinc-200">Also delete the worktree</span>
                      <span className="block text-zinc-500 font-mono truncate" title={p.cwd}>{p.cwd}</span>
                    </span>
                  </label>
                )}

                <div className="flex justify-end gap-2">
                  <Button variant="flat" onPress={dismiss} isDisabled={p.submitting}>Cancel</Button>
                  <Button className="bg-red-600 text-white" onPress={confirmDeleteSession} isDisabled={p.submitting}>
                    {p.submitting ? 'Deleting…' : 'Delete'}
                  </Button>
                </div>
              </div>
            </div>
          );
        })()}

        {deleteGroupPrompt && (() => {
          const p = deleteGroupPrompt;
          const dismiss = () => { if (!p.submitting) setDeleteGroupPrompt(null); };
          const worktreeMembers = p.members.filter(m => m.isWorktree);
          const anyWorktree = worktreeMembers.length > 0;
          const hasUncommitted = (p.modifiedCount ?? 0) > 0;
          return (
            <div className="fixed inset-0 z-[100] flex items-center justify-center" onClick={dismiss}>
              <div className="absolute inset-0 bg-black/50" />
              <div className="relative bg-surface border border-border-light rounded-xl shadow-2xl p-5 max-w-md w-full" onClick={e => e.stopPropagation()}>
                {hasUncommitted && (
                  <div className="mb-3 flex items-start gap-2 px-3 py-2 rounded-md bg-amber-500/10 border border-amber-500/30 text-amber-200 text-[12px]">
                    <svg className="w-4 h-4 shrink-0 mt-px" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
                      <path d="M12 9v4M12 17h.01" strokeLinecap="round" />
                      <path d="M10.29 3.86 1.82 18a2 2 0 0 0 1.71 3h16.94a2 2 0 0 0 1.71-3L13.71 3.86a2 2 0 0 0-3.42 0Z" strokeLinejoin="round" />
                    </svg>
                    <span>
                      Worktrees in this group have <span className="font-semibold">{p.modifiedCount} uncommitted change{p.modifiedCount === 1 ? '' : 's'}</span> in total.
                      {p.deleteWorktrees ? ' They will be lost permanently.' : ''}
                    </span>
                  </div>
                )}

                <h3 className="text-sm font-semibold text-zinc-200 mb-2">Delete Group</h3>
                <p className="text-[13px] text-zinc-400 mb-3">
                  Permanently delete <span className="text-zinc-200">{p.name}</span> and{' '}
                  <span className="text-zinc-200">
                    {p.members.length} session{p.members.length === 1 ? '' : 's'}
                  </span>{' '}
                  inside it? This cannot be undone.
                </p>

                {p.members.length > 0 && (
                  <div className="mb-3 max-h-32 overflow-y-auto rounded-md border border-border bg-base/40 divide-y divide-border">
                    {p.members.map(m => (
                      <div key={m.id} className="px-3 py-1.5 text-[12px] flex items-center gap-2">
                        <span className="text-zinc-300 truncate">{m.name}</span>
                        {m.isWorktree && (
                          <span className="ml-auto text-[10px] text-amber-400/80 font-mono shrink-0">worktree</span>
                        )}
                      </div>
                    ))}
                  </div>
                )}

                {anyWorktree && (
                  <label className="flex items-start gap-2 mb-4 px-3 py-2 rounded-md bg-base/60 border border-border cursor-pointer">
                    <input
                      type="checkbox"
                      className="mt-0.5 accent-red-500"
                      checked={p.deleteWorktrees}
                      onChange={e => setDeleteGroupPrompt(prev => prev ? { ...prev, deleteWorktrees: e.target.checked } : prev)}
                    />
                    <span className="flex-1 text-[12px]">
                      <span className="text-zinc-200">
                        Also delete {worktreeMembers.length} worktree{worktreeMembers.length === 1 ? '' : 's'}
                      </span>
                      <span className="block text-zinc-500">
                        Removes the underlying git worktree directory for each session.
                      </span>
                    </span>
                  </label>
                )}

                <div className="flex justify-end gap-2">
                  <Button variant="flat" onPress={dismiss} isDisabled={p.submitting}>Cancel</Button>
                  <Button className="bg-red-600 text-white" onPress={confirmDeleteGroup} isDisabled={p.submitting}>
                    {p.submitting ? 'Deleting…' : 'Delete'}
                  </Button>
                </div>
              </div>
            </div>
          );
        })()}

        {autoGroupPrompt && (() => {
          const p = autoGroupPrompt;
          const created = p.groups.filter(g => !g.exists).length;
          const dismiss = () => { if (!p.submitting) setAutoGroupPrompt(null); };
          return (
            <div className="fixed inset-0 z-[100] flex items-center justify-center" onClick={dismiss}>
              <div className="absolute inset-0 bg-black/50" />
              <div className="relative bg-surface border border-border-light rounded-xl shadow-2xl p-5 max-w-md w-full" onClick={e => e.stopPropagation()}>
                <h3 className="text-sm font-semibold text-zinc-200 mb-2">Auto-group loose sessions</h3>

                {p.error ? (
                  <p className="text-[13px] text-red-300 mb-4">{p.error}</p>
                ) : p.submitting && !p.groups.length ? (
                  <p className="text-[13px] text-zinc-400 mb-4">Working out the plan…</p>
                ) : !p.moved ? (
                  <p className="text-[13px] text-zinc-400 mb-4">
                    Nothing to do — every session is already in a group.
                  </p>
                ) : (
                  <>
                    <p className="text-[13px] text-zinc-400 mb-3">
                      File <span className="text-zinc-200">{p.moved} loose session{p.moved === 1 ? '' : 's'}</span>{' '}
                      into {p.groups.length} group{p.groups.length === 1 ? '' : 's'}
                      {created > 0 && <> ({created} new)</>}. This cannot be undone.
                    </p>
                    <div className="mb-4 max-h-48 overflow-y-auto rounded-md border border-border bg-base/40 divide-y divide-border">
                      {p.groups.map(g => (
                        <div key={g.name} className="px-3 py-1.5 text-[12px] flex items-center gap-2">
                          <span className="text-zinc-300 truncate">{g.name}</span>
                          {!g.exists && (
                            <span className="text-[10px] text-emerald-400/80 shrink-0">new</span>
                          )}
                          <span className="ml-auto text-zinc-500 shrink-0">{g.sessionIds.length}</span>
                        </div>
                      ))}
                    </div>
                  </>
                )}

                <div className="flex justify-end gap-2">
                  <Button variant="flat" onPress={dismiss} isDisabled={p.submitting}>
                    {p.moved && !p.error ? 'Cancel' : 'Close'}
                  </Button>
                  {!!p.moved && !p.error && (
                    <Button className="bg-indigo-600 text-white" onPress={confirmAutoGroup} isDisabled={p.submitting}>
                      {p.submitting ? 'Grouping…' : 'Group them'}
                    </Button>
                  )}
                </div>
              </div>
            </div>
          );
        })()}

        {restoreSessionId && restoreCommands.length > 0 && (
          <div className="fixed inset-0 z-[100] flex items-center justify-center" onClick={dismissRestore}>
            <div className="absolute inset-0 bg-black/50" />
            <div className="relative bg-surface border border-border-light rounded-xl shadow-2xl p-5 max-w-sm w-full" onClick={e => e.stopPropagation()}>
              <h3 className="text-sm font-semibold text-zinc-200 mb-2">Restore Processes</h3>
              <p className="text-[13px] text-zinc-400 mb-3">
                This session had running processes. Restore them?
              </p>
              <div className="space-y-1 mb-4">
                {restoreCommands.map((cmd, i) => (
                  <div key={i} className="flex items-center gap-2 px-3 py-1.5 rounded bg-surface-light text-[12px] font-mono text-green-400">
                    <span className="text-zinc-500">$</span> {cmd}
                  </div>
                ))}
              </div>
              <div className="flex justify-end gap-2">
                <Button variant="flat" onPress={dismissRestore}>Dismiss</Button>
                <Button className="bg-green-600 text-white" onPress={confirmRestore}>Restore</Button>
              </div>
            </div>
          </div>
        )}
      </div>
      {addFolderDraftId && (() => {
        const draft = pendingSessions.find(s => s.id === addFolderDraftId);
        const project = projectDefs[draftProjectMap[addFolderDraftId] ?? ''];
        if (!draft || !project) return null;
        return (
          <ProjectAddFolderModal
            project={{ name: project.name, color: project.color ? GROUP_HEX_COLOR[project.color] : undefined }}
            hosts={[{ id: null, name: 'Local', color: '#71717a' }, ...remotes.map(r => ({ id: r.id, name: r.name || r.id, color: r.color ?? undefined }))]}
            initialHost={draft.remoteId ?? null}
            existing={project.folders}
            client={client}
            onClose={() => setAddFolderDraftId(null)}
            onAdd={(folder) => {
              addFolderToDraftProject(addFolderDraftId, folder);
              setAddFolderDraftId(null);
            }}
          />
        );
      })()}
      {projectDialog !== null && (() => {
        const editing = projectDialog ? projectDefs[projectDialog] : undefined;
        return (
          <ProjectDialog
            key={projectDialog || 'new'}
            isNew={!editing}
            project={editing ?? { name: '', folders: activeSession && activeSession.cwd
              ? [{ path: repoRootOfWorktreeCwd(activeSession.cwd) ?? activeSession.cwd, remoteId: activeSession.remoteId ?? null }]
              : [] }}
            client={client}
            remotes={remotes}
            suggestions={projectFolderSuggestions}
            orgSuggestions={[...new Set(inboxItems.filter(i => i.source === 'pr').map(i => String(i.context.repo ?? '').split('/')[0]).filter(Boolean))]}
            slack={{ status: editing ? slackConnections[editing.id] : undefined, legacy: slackConnections.default, manifest: slackManifest }}
            onClose={() => setProjectDialog(null)}
            onSave={(draft) => {
              const id = editing?.id ?? crypto.randomUUID();
              const prev = storedProjects[id];
              writeStoredProjects({
                ...storedProjects,
                [id]: {
                  id, name: draft.name, color: draft.color, folders: toStoredFolders(draft.folders),
                  ...(draft.githubOrgs?.length ? { githubOrgs: draft.githubOrgs } : {}),
                  updatedAt: Date.now(), ...(prev?.fp ? { fp: prev.fp } : {}),
                },
              });
              if (!editing) setActiveProjectId(id);
              setProjectDialog(null);
            }}
            onDelete={editing ? () => {
              // A tombstone, so the deletion reaches the other hosts too.
              const prev = storedProjects[editing.id]!;
              writeStoredProjects({ ...storedProjects, [editing.id]: { ...prev, deleted: true, updatedAt: Date.now() } });
              if (activeProjectId === editing.id) setActiveProjectId(null);
              setProjectDialog(null);
            } : undefined}
          />
        );
      })()}
    </Providers>
  );
}

/** Keeps the embedded BrowserView alive (and bounds-pinned) while the
 *  chat-focus layout is active and there's no `BrowserPanel` chrome to host
 *  it. The anchor div fills the focus content area so when the user flips
 *  back to standard layout — at which point the panel chrome mounts and
 *  takes over — the webview snaps cleanly into the right pane instead of
 *  being stuck at stale or zero bounds. The webview itself is hidden here
 *  (`visible: false`) so it doesn't render over the focus grid. */
