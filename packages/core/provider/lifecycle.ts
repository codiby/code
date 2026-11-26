/**
 * Session lifecycle — spawns a ProviderSession for the given `Session` using
 * the registered adapter, wires bridge events, and attaches the handle.
 */

import { getProvider } from './registry';
import { clearPendingDecisionsForSession, createBridgeEvents } from './bridge';
import { randomUUID } from 'crypto';
import { addMessage, getSessionState, healOrphanedToolUses, markSessionActivity, updateSessionState } from '../session/state';
import type { BridgeDeps } from './bridge';
import { buildSessionSdkMcpServer } from './sdk-tools';
import { loadExternalMcpServers } from '../mcp/mcp-config';
import { loadPreferences } from '../session/storage';
import { effectiveModel } from './default-model';
import { startSessionWatcher } from '../session/watcher';
import { remoteViewerSystemPrompt } from '../network/remote-viewer';
import { sharedMemoryPrompt } from './shared-memory';
import { agentSystemPrompt } from '../agent/prompt';
import { additionalDirsFor, spawnCwdFor, workspacePrompt } from '../session/workspace';
import type { Session } from '../types';
import type { EffortLevel, McpServerSpec, PermissionMode, SpawnOptions } from './types';

// Wired lazily from index.ts to avoid circular imports.
let bridgeDeps: BridgeDeps | null = null;

export function setBridgeDeps(deps: BridgeDeps): void {
  bridgeDeps = deps;
}

export function startProviderSession(session: Session, port: number, resumeSessionId?: string | null): void {
  if (!bridgeDeps) {
    throw new Error('Provider bridge not initialized — call setBridgeDeps() first.');
  }

  const adapter = getProvider(session.provider || 'claude');

  const externalMcpServers = loadExternalMcpServers(session.cwd).servers;
  const mcpServers: Record<string, McpServerSpec> = {
    ...externalMcpServers,
    'codiby-code': {
      // Streamable HTTP — matches WebStandardStreamableHTTPServerTransport
      // on the server side. Previously set to `sse`, which made the native
      // Claude CLI open a classic SSE stream and silently never finish the
      // MCP handshake (no `tools/list` request → tools never surfaced).
      type: 'http',
      url: `http://localhost:${port}/mcp`,
      headers: { 'x-session-id': session.id },
      // ExitPlanMode (and any other tool here that hands control back) stays
      // open for exactly as long as the user takes to answer. The provider's
      // default per-call timeout is a minute or so, after which the agent gets
      // an error and retries — which is how a single plan turned into a stream
      // of approval cards. A day is effectively "no deadline" while still
      // letting a genuinely wedged call die eventually.
      timeoutMs: 24 * 60 * 60 * 1000,
    },
    // In-process SDK tools — run inside the bridge with access to session
    // state and the WebSocket broadcaster (no HTTP hop).
    'codiby-code-sdk': {
      type: 'sdk',
      server: buildSessionSdkMcpServer(session.id, {
        broadcastToSession: bridgeDeps.broadcastToSession,
        sendBrowserRequest: bridgeDeps.sendBrowserRequest,
        broadcastSessionList: bridgeDeps.broadcastSessionList,
        loadPreferences,
      }),
    },
  };

  const permissionMode: PermissionMode = (session.permissionMode as PermissionMode) || 'default';

  // The working directory can move mid-session; a resume still has to start
  // where the conversation lives. See session/workspace.ts.
  const spawnCwd = spawnCwdFor(session, !!resumeSessionId);
  if (!resumeSessionId || !session.providerCwd) session.providerCwd = spawnCwd;

  const opts: SpawnOptions = {
    sessionId: session.id,
    cwd: spawnCwd,
    additionalDirectories: additionalDirsFor(session, spawnCwd),
    model: effectiveModel(session),
    permissionMode,
    effort: (session.effort as EffortLevel | null) ?? null,
    resumeSessionId: resumeSessionId ?? null,
    forkSession: !!resumeSessionId && !!session.forkPending,
    mcpServers,
    // Null unless the user's browser is on another machine, in which case the
    // agent has to be told that the dev servers it starts here are unreachable
    // from there without `ui_forward_port`. Also records what the provider was
    // told, so a viewer that moves mid-session gets a turn-level reminder.
    // The shared-memory block carries the other agents' memory files, which
    // this provider would never load on its own.
    extraSystemPrompt: [
      // Persona, profile and memory — the agent session only (agent/prompt.ts).
      agentSystemPrompt(session),
      remoteViewerSystemPrompt(session.id),
      sharedMemoryPrompt(session.provider, session.cwd),
      workspacePrompt(session, spawnCwd),
    ].filter(Boolean).join('\n\n') || null,
  };

  session.runtimeStatus = 'starting';
  session.ready = false;
  markSessionActivity(session.id);
  // Bump the generation BEFORE creating the bridge so the bridge's
  // captured `gen` reflects the new provider. A late-firing `onExit`
  // from a previous provider (e.g. when the user restarts the session
  // and the old Claude process takes a moment to die) will see a
  // different `session.providerSessionGen` and skip its state
  // mutations — preventing it from clobbering the new providerSession
  // and runtimeStatus. See `createBridgeEvents` in bridge.ts.
  session.providerSessionGen += 1;
  // close() does not guarantee an onExit before the replacement starts, and
  // the old generation's late exit is deliberately ignored. Settle its turn
  // here so an effort change/restart cannot inherit a permanent busy state.
  const previousState = getSessionState(session.id);
  if (previousState.isStreaming || previousState.isCompacting || previousState.partialText || previousState.partialThinking || previousState.permRequest || previousState.queuedMessages.length > 0) {
    clearPendingDecisionsForSession(session.id, 'Session restarting');
    for (const [content, isThinking] of [[previousState.partialThinking, true], [previousState.partialText, false]] as const) {
      if (!content?.trim()) continue;
      const message = { id: randomUUID(), role: 'assistant' as const, content, timestamp: Date.now(), isThinking };
      if (addMessage(session.id, message)) {
        bridgeDeps.broadcastToSession(session.id, { type: 'message', sessionId: session.id, message });
      }
    }
    const hadQueued = previousState.queuedMessages.length > 0;
    updateSessionState(session.id, state => ({
      ...state, isStreaming: false, isCompacting: false, partialText: '', partialThinking: '',
      permRequest: null, queuedMessages: [], wasInterrupted: true,
    }));
    if (hadQueued) {
      bridgeDeps.broadcastToSession(session.id, { type: 'queue_updated', sessionId: session.id, queue: [] });
    }
    for (const message of healOrphanedToolUses(session.id, 'Session restarted.')) {
      bridgeDeps.broadcastToSession(session.id, { type: 'message', sessionId: session.id, message });
    }
    bridgeDeps.broadcastToSession(session.id, { type: 'partial_thinking', sessionId: session.id, text: '' });
    bridgeDeps.broadcastToSession(session.id, { type: 'partial_text', sessionId: session.id, text: '' });
    bridgeDeps.broadcastToSession(session.id, { type: 'status', sessionId: session.id, status: 'interrupted' });
  }
  session.providerSession = adapter.spawn(opts, createBridgeEvents(session, bridgeDeps));

  // The claude CLI (via the SDK's stdin/stdout pipe) doesn't emit its `system
  // init` message until it receives a user prompt — so waiting for `onInit`
  // would leave the UI stuck on "Waiting for connection" until the user types.
  // The process is up and able to accept writes the moment spawn() returns, so
  // flip to connected immediately. `onInit` will still populate initInfo when
  // the first real turn starts.
  session.runtimeStatus = 'running';
  session.ready = true;
  bridgeDeps.broadcastToSession(session.id, { type: 'status', sessionId: session.id, status: 'connected' });
  bridgeDeps.broadcastSessionList();

  // Watch the session's workspace and stream file/folder changes to the
  // frontend. Idempotent across restarts; skipped for remote sessions (their
  // cwd lives on the remote host, not on this machine).
  if (!session.remoteId) {
    startSessionWatcher(session.id, session.cwd, bridgeDeps.broadcastToSession);
  }
}
