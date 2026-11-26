/**
 * Chat composer — input area for a single Claude session.
 *
 * Owns no host state: input, paste buffer, streaming flag, permission
 * request, supported-models list, session metadata, etc. all flow in via
 * props. That makes it safe to mount one instance per pane in the focus-
 * mode layout — each composer is bound to its own `sessionId` and so the
 * "agent is thinking" ambient animation can be visible in every pane.
 *
 * Internally the composer owns:
 *   - inputRef / history navigation refs (one focused textarea at a time);
 *   - the slash-command and file-mention pickers (called as hooks here so
 *     each instance gets its own picker state — `useSlashCommands` and
 *     `useFileMention` keyed on this pane's input string);
 *   - selection completion handlers for slash and file-mention (they only
 *     manipulate this pane's input via `onChangeInput`).
 */
import { useEffect, useRef, useState } from 'react';
import type { MessageReply } from '../lib/message-reply';
import { ReplyQuote } from './ReplyQuote';
import { jumpToReply, setHotReply } from './ReplyHighlights';
import { useCodexModels, codexEfforts } from '../lib/codex-models';
import { File as FileIcon, Folder as FolderIcon, Plus as PlusIcon, Send as SendIcon } from 'lucide-react';
import { CompactionIndicator } from './CompactionIndicator';
import { Button, Select, SelectTrigger, SelectValue, SelectPopover, SelectIndicator, ListBox, ListBoxItem } from '@heroui/react';
import { SlashCommandList, useSlashCommands } from './SlashCommandPicker';
import { FileMentionList, useFileMention } from './FileMentionPicker';
import {
  type EditResult,
  fenceEnter,
  insertText,
  isInsideCodeFence,
  wrapCodeBlock,
  wrapSelection,
} from '../lib/composer-markdown';
import { detectLanguage, displayLang, extForLang, isLikelyCode } from '../lib/detect-language';
import { getCaret } from '../lib/contenteditable';
import { RichInput } from './RichInput';
import { useFileIndex, type FileEntry } from '../lib/fuzzy-file-search';
import type { ConnectionStatus, ClaudeClient } from '../lib/claude-client';
import { VoiceModeButton } from './VoiceModeButton';
import { FILE_REFERENCE_MIME } from '../lib/file-reference-dnd';
import { getNative } from '../lib/native';
import { defaultModelLabel } from '../lib/default-models';

export type PastedImage = { media_type: string; data: string; preview: string };
/** A dropped non-image file (or folder): referenced by path, never inlined. */
export type AttachedFile = { name: string; path: string; badge: string };

const ALLOWED_IMAGE_TYPES = new Set(['image/jpeg', 'image/png', 'image/gif', 'image/webp']);
const MAX_IMAGE_BYTES = 10 * 1024 * 1024;
// Uploads only happen when a file has no usable local path (web UI, remote
// session); the bridge buffers the multipart body whole.
const MAX_UPLOAD_BYTES = 100 * 1024 * 1024;

function imageType(file: File): string {
  if (file.type) return file.type;
  const ext = file.name.split('.').pop()?.toLowerCase();
  if (ext === 'jpg' || ext === 'jpeg') return 'image/jpeg';
  if (ext === 'png') return 'image/png';
  if (ext === 'gif') return 'image/gif';
  if (ext === 'webp') return 'image/webp';
  return '';
}

function readImage(file: File, media_type: string): Promise<PastedImage> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const preview = String(reader.result || '');
      const comma = preview.indexOf(',');
      if (comma < 0) { reject(new Error('Invalid image data')); return; }
      resolve({ media_type, data: preview.slice(comma + 1), preview });
    };
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(file);
  });
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

// The path sits inside `<…>` so spaces and parentheses ("report (1).pdf")
// survive link parsing — both in Markdown.tsx and in the server's read grant.
function fileBadge(name: string, sub: string, path: string): string {
  return `[${name.replace(/[[\]]/g, '')} · ${sub}](codiby-file:<${path}>)`;
}

type DroppedFile = { file: File; isDir: boolean };

// Must run synchronously inside the drop handler: the DataTransfer is emptied
// as soon as the event returns.
function droppedFiles(dt: DataTransfer): DroppedFile[] {
  const out: DroppedFile[] = [];
  for (const item of Array.from(dt.items)) {
    if (item.kind !== 'file') continue;
    const file = item.getAsFile();
    if (file) out.push({ file, isDir: !!item.webkitGetAsEntry()?.isDirectory });
  }
  return out;
}

interface ActiveLike {
  isStreaming: boolean;
  isCompacting?: boolean;
  permRequest: unknown;
  inputHistory: string[];
  supportedModels?: { id: string; label: string; description?: string }[];
  queuedMessages?: { id: string }[];
}

interface ActiveSessionLike {
  remoteId?: string | null;
  model?: string | null;
  provider_default_model?: string | null;
  permission_mode?: string;
  /** Reasoning-effort level; null/absent → provider default. */
  effort?: string | null;
  provider?: string;
}

/** Reasoning effort levels supported by Claude and OpenCode model variants. */
const EFFORT_OPTIONS = [
  { id: 'low', label: 'Low' },
  { id: 'medium', label: 'Medium' },
  { id: 'high', label: 'High' },
  { id: 'xhigh', label: 'X-High' },
  { id: 'max', label: 'Max' },
] as const;

const PERMISSION_MODE_ITEMS = [
  { id: 'default', label: 'Default' },
  { id: 'acceptEdits', label: 'Accept Edits' },
  { id: 'plan', label: 'Plan' },
  { id: 'bypassPermissions', label: 'Bypass All' },
] as const;

/** Selector entry that saves the current mode as the one new sessions start
 *  in, instead of switching this session's mode. */
const SET_DEFAULT_MODE_KEY = '__set-default-mode__';

/** Model selector entry that saves the current model as the one new
 *  sessions start on, instead of switching this session's model. */
const SET_DEFAULT_MODEL_KEY = '__set-default-model__';

/** Bars lit on the effort chip, so the level reads at a glance without the
 *  label. Unknown/provider-specific ids fall back to none. */
const EFFORT_BARS: Record<string, number> = { minimal: 1, low: 1, medium: 2, high: 3, xhigh: 4, max: 4 };

function EffortBars({ level }: { level: number }) {
  return (
    <span aria-hidden className="inline-flex items-end gap-[2px] h-[11px] shrink-0">
      {[4, 6, 9, 11].map((h, i) => (
        <i key={i} style={{ height: h }} className={`w-[3px] rounded-[1px] ${i < level ? 'bg-violet-400' : 'bg-zinc-700'}`} />
      ))}
    </span>
  );
}

/** Mark beside the model name: the provider's brand colour. */
const PROVIDER_MARK: Record<string, string> = { claude: '#d97757', codex: '#10a37f', opencode: '#8b8b94' };

/** Streaming indicator for the light theme: a comet that orbits the composer
 *  outline at constant speed. The tail is TAIL short segments running the same
 *  animation a few ms behind the head, each fainter and thinner, so it fades
 *  out along the path (SVG strokes can't take a gradient along their length). */
const COMET_TAIL = 15;
function ComposerComet() {
  return (
    <svg aria-hidden className="composer-comet">
      {Array.from({ length: COMET_TAIL }, (_, i) => COMET_TAIL - 1 - i).map(i => {
        const k = i / (COMET_TAIL - 1);
        return (
          <rect
            key={i}
            pathLength={100}
            style={{
              opacity: Math.pow(1 - k, 1.6),
              strokeWidth: 2.2 - 1.2 * k,
              stroke: i === 0 ? undefined : k < 0.5 ? '#7c5ce6' : '#a78bfa',
              // Negative delay = already i*45ms behind the head on first paint.
              animationDelay: i === 0 ? '0s' : `${i * 0.045 - 3.2}s`,
            }}
          />
        );
      })}
    </svg>
  );
}

function permissionModeLabel(mode: string): string {
  return PERMISSION_MODE_ITEMS.find(m => m.id === mode)?.label ?? mode;
}

interface OpencodeInfoLike {
  models?: { id: string; providerName: string; label: string }[];
}

interface Props {
  /** Identifier of the session this composer renders for. Currently only
   *  surfaced for keying/forwarding — handlers (onSend, onChangeInput, …)
   *  are pre-bound by the host. */
  sessionId: string;
  /** True when this is the only composer on screen (standard mode) or when
   *  this pane has keyboard focus. Drives `autoFocus` so we don't fight
   *  over the cursor when several panes mount at once. */
  autoFocus?: boolean;

  input: string;
  /** Pending quotes (Reply on a message or a selection). They all go out,
   *  each with its note, in the next message. */
  replies?: readonly MessageReply[];
  onChangeReplies?: (next: (prev: MessageReply[]) => MessageReply[]) => void;
  /** The thread, so clicking a quote can scroll to it. */
  getThread?: () => HTMLElement | null;
  onChangeInput: (val: string | ((prev: string) => string)) => void;
  pastedImages: PastedImage[];
  onChangePastedImages: (
    val: PastedImage[] | ((prev: PastedImage[]) => PastedImage[]),
  ) => void;
  /** Non-image files dropped into the composer. Without a setter the composer
   *  accepts images only (e.g. the group composer, before a session exists). */
  attachedFiles?: AttachedFile[];
  onChangeAttachedFiles?: (
    val: AttachedFile[] | ((prev: AttachedFile[]) => AttachedFile[]),
  ) => void;

  active: ActiveLike;
  activeSession?: ActiveSessionLike;
  connectionStatus: ConnectionStatus;
  opencodeInfo: OpencodeInfoLike | null;
  /** Shared snapshot of the Claude Agent SDK's supportedModels() — used as a
   *  cross-session fallback when this session hasn't yet reported its own
   *  list (e.g. just spawned). The SDK is the single source of truth: there
   *  is no hardcoded backup. Empty until the bridge has seen at least one
   *  Claude session boot since the cache was created. */
  claudeModels: { id: string; label: string; description?: string }[];
  /** The user's `/default` model for this session's provider and host, if
   *  any. Only feeds the `Default (…)` label; the bridge applies it. */
  defaultModel?: string;
  /** Mode new sessions on this session's host start in. Marks that entry in
   *  the permission selector; the bridge applies it. */
  defaultPermissionMode?: string;
  /** Make `mode` the one new sessions start in. Hides the selector's
   *  "Use for new sessions" entry when absent. */
  onSetDefaultPermissionMode?: (mode: string) => void;
  /** Make `model` the `/default` for this session's provider and host.
   *  Hides the model selector's "Use for new sessions" entry when absent. */
  onSetDefaultModel?: (model: string) => void;

  /** Slash commands available for this session (builtins + SDK-published).
   *  Computed in the host because it depends on `initInfo` shape. */
  slashCommands: string[];
  /** Used by the file-mention picker. The composer calls `useFileIndex`
   *  itself when given a client + cwd so each pane has its own index. */
  client: ClaudeClient | null;
  cwd: string | null;

  onSend: (opts?: { queue?: boolean }) => void;
  submitting?: boolean;
  onInterrupt: () => void;
  onSelectModel: (modelId: string) => void;
  onSelectPermissionMode: (mode: string) => void;
  /** Change the reasoning effort. Empty string → provider default. */
  onSelectEffort?: (effort: string) => void;
  /** Optional callback fired when the textarea gains focus — host uses this
   *  to mirror "focused pane" → "active session". */
  onFocus?: () => void;
  /** Register a `codeBlock → badge` substitution for the next send. Used when a
   *  large paste is saved to a file: the composer shows the block, but the sent
   *  message swaps it for a file-reference badge (see ChatApp.handleSend). */
  onRegisterSnippet?: (block: string, badge: string) => void;
  /** Tailwind max-width for the composer column, so it lines up with whatever
   *  width the chat thread is using. Defaults to the historical `max-w-4xl`. */
  widthClass?: string;
}

export function ChatComposer(props: Props) {
  const {
    input, onChangeInput, pastedImages, onChangePastedImages,
    attachedFiles = [], onChangeAttachedFiles,
    active, activeSession, connectionStatus, opencodeInfo, claudeModels, defaultModel,
    defaultPermissionMode = 'default', onSetDefaultPermissionMode, onSetDefaultModel,
    slashCommands, client, cwd,
    onSend, submitting = false, onInterrupt, onSelectModel, onSelectPermissionMode, onSelectEffort, onFocus,
    onRegisterSnippet, autoFocus, widthClass = 'max-w-4xl',
  } = props;

  // Per-pane refs. Hooks live here (not in the host) so each composer
  // instance has independent slash / file-mention picker state.
  const inputRef = useRef<HTMLTextAreaElement | null>(null);
  const editorRef = useRef<HTMLDivElement | null>(null);
  // A new quote takes the cursor, so the note is typed right away.
  const replies = props.replies ?? [];
  const noteRefs = useRef<(HTMLInputElement | null)[]>([]);
  const replyCountRef = useRef(replies.length);
  useEffect(() => {
    if (replies.length > replyCountRef.current) noteRefs.current[replies.length - 1]?.focus();
    replyCountRef.current = replies.length;
  }, [replies.length]);
  useEffect(() => () => setHotReply(null), []);
  const removeReply = (i: number) => {
    setHotReply(null);
    props.onChangeReplies?.(prev => prev.filter((_, j) => j !== i));
    editorRef.current?.focus();
  };
  const historyIdxRef = useRef(-1);
  const historyDraftRef = useRef('');
  const dropDepthRef = useRef(0);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const [dragKind, setDragKind] = useState<'file-reference' | 'files' | null>(null);
  const [attachError, setAttachError] = useState<string | null>(null);

  // Double-ESC to interrupt. First ESC arms; second within the window calls
  // onInterrupt. The armed state drives the visual hint below the composer.
  const [escArmed, setEscArmed] = useState(false);
  const escTimerRef = useRef<number | null>(null);
  const ESC_WINDOW_MS = 1500;
  const armEsc = () => {
    setEscArmed(true);
    if (escTimerRef.current !== null) window.clearTimeout(escTimerRef.current);
    escTimerRef.current = window.setTimeout(() => {
      setEscArmed(false);
      escTimerRef.current = null;
    }, ESC_WINDOW_MS);
  };
  const disarmEsc = () => {
    if (escTimerRef.current !== null) {
      window.clearTimeout(escTimerRef.current);
      escTimerRef.current = null;
    }
    setEscArmed(false);
  };

  const fileIndex: FileEntry[] = useFileIndex(client, cwd);
  const slash = useSlashCommands(input, slashCommands);
  const fileMention = useFileMention(input, fileIndex, client, cwd);

  // In-place syntax highlighting (Slack-style): a backdrop layer renders the
  // tinted/tokenised draft directly behind a transparent textarea. The two must
  // stay glyph-aligned, so the backdrop mirrors the textarea's typography and
  // its scroll offset.
  // Programmatic edits (formatting shortcuts, history) stash the desired caret
  // here; RichInput restores it right after `input` re-renders.
  const desiredCaretRef = useRef<{ start: number; end: number } | null>(null);
  const applyEdit = (r: EditResult) => {
    desiredCaretRef.current = { start: r.selectionStart, end: r.selectionEnd };
    onChangeInput(r.text);
  };
  // Current selection as character offsets into `input` (chat-mode editor).
  const caret = (): { start: number; end: number } => {
    const el = editorRef.current;
    return (el && getCaret(el)) || { start: input.length, end: input.length };
  };

  // ---- Paste-as-code -------------------------------------------------------
  // Medium snippets get wrapped in a fenced block inline; large ones are saved
  // to a file (~/.codiby/<sid>/<uuid>) and referenced by a badge so they don't
  // flood the chat. Prose pastes fall through to the browser's default.
  const SNIPPET_FILE_LINES = 30;
  const SNIPPET_FILE_BYTES = 10_000;

  // Drop `snippet` at the current caret, ensuring it sits on its own line(s).
  // Caret lands just after it (or after a trailing space when nothing follows).
  const insertSnippet = (start: number, end: number, snippet: string) => {
    const before = input.slice(0, start);
    const after = input.slice(end);
    const nlB = before && !before.endsWith('\n') ? '\n' : '';
    const nlA = after && !after.startsWith('\n') ? '\n' : '';
    const piece = nlB + snippet + (after ? nlA : ' ');
    const caret = (before + nlB + snippet).length + (after ? 0 : 1);
    applyEdit({ text: before + piece + after, selectionStart: caret, selectionEnd: caret });
  };

  const fenceFor = (text: string, lang: string) => '```' + (lang || '') + '\n' + text + '\n```';

  // Large paste: the code is saved to a file in the background, but the composer
  // still shows the full code block. We register a `block → badge` mapping so
  // that at send time the block is swapped for a file-reference badge — the
  // agent gets the path, not 200 lines of inline code.
  const registerSnippet = async (block: string, text: string, lang: string, lineCount: number) => {
    const ext = extForLang(lang);
    const res = await client!.saveSnippet(props.sessionId, text, ext);
    if (!res) return; // save failed → block stays inline (full code is sent)
    const kb = (text.length / 1024).toFixed(1);
    const name = `snippet-${res.uuid.slice(0, 6)}${ext ? '.' + ext : ''}`;
    const sub = `${lang ? displayLang(lang) + ' · ' : ''}${lineCount} lines · ${kb} KB`;
    onRegisterSnippet?.(block, `[${name} · ${sub}](codiby-snippet:${res.path})`);
  };

  const handleCodePaste = (raw: string) => {
    const { start, end } = caret();
    const text = raw.replace(/\n+$/, '');
    const lang = detectLanguage(text);
    const lineCount = text.split('\n').length;
    const block = fenceFor(text, lang);
    // Always show the code block in the composer.
    insertSnippet(start, end, block);
    // If it's large, save it to a file and remember to swap it for a badge on send.
    const isLarge = lineCount > SNIPPET_FILE_LINES || text.length > SNIPPET_FILE_BYTES;
    if (isLarge && client && props.sessionId && onRegisterSnippet) {
      void registerSnippet(block, text, lang, lineCount);
    }
  };

  // Selection completion — slash command picker → "/cmd " prefix.
  const handleSlashSelect = (cmd: string) => {
    onChangeInput(`/${cmd} `);
  };
  // File-mention picker → substitute `@query` with `@relpath[/]`.
  const handleFileMentionSelect = (
    file: { name: string; path: string; rel: string; type?: 'file' | 'dir' },
  ) => {
    const before = input.slice(0, fileMention.atIdx);
    const suffix = file.type === 'dir' ? '/' : '';
    onChangeInput(`${before}@${file.rel}${suffix} `);
  };

  const isTerminalMode = input.startsWith('>');
  const cmdText = isTerminalMode ? input.slice(1).replace(/^ /, '') : input;
  const streaming = active.isStreaming;

  // Chat-mode key handling on the contenteditable editor. Selection comes from
  // `caret()` (character offsets), and edits go through `applyEdit`.
  const handleChatKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (e.key === 'Escape' && replies.length && !slash.isActive && !fileMention.isActive) {
      e.preventDefault();
      e.stopPropagation();
      removeReply(replies.length - 1);
      return;
    }
    const mod = e.metaKey || e.ctrlKey;
    // Wrap selection: Mod+E inline `code`, Mod+Shift+E ``` block.
    if (mod && (e.key === 'e' || e.key === 'E')) {
      e.preventDefault();
      const c = caret();
      applyEdit(e.shiftKey ? wrapCodeBlock(input, c.start, c.end) : wrapSelection(input, c.start, c.end, '`', '`'));
      return;
    }
    // Type a backtick over a selection → wrap it.
    if (e.key === '`' && !mod) {
      const c = caret();
      if (c.start !== c.end) { e.preventDefault(); applyEdit(wrapSelection(input, c.start, c.end, '`', '`')); return; }
    }
    // Tab indents inside a fence.
    if (e.key === 'Tab' && !mod && !slash.isActive && !fileMention.isActive) {
      const c = caret();
      if (isInsideCodeFence(input, c.start)) { e.preventDefault(); applyEdit(insertText(input, c.start, c.end, '  ')); return; }
    }
    // Double-ESC interrupt while streaming.
    if (e.key === 'Escape' && streaming && !slash.isActive && !fileMention.isActive) {
      e.preventDefault();
      if (escArmed) { disarmEsc(); onInterrupt(); } else { armEsc(); }
      return;
    }
    // History: Up at the very start, Down at the very end.
    if (e.key === 'ArrowUp' && !e.shiftKey && !slash.isActive && !fileMention.isActive) {
      const c = caret();
      if (c.start === 0 && c.end === 0) {
        e.preventDefault();
        const hist = active.inputHistory;
        if (hist.length === 0) return;
        if (historyIdxRef.current === -1) historyDraftRef.current = input;
        const ni = historyIdxRef.current === -1 ? hist.length - 1 : Math.max(0, historyIdxRef.current - 1);
        historyIdxRef.current = ni;
        onChangeInput(hist[ni]!);
        return;
      }
    }
    if (e.key === 'ArrowDown' && !e.shiftKey && !slash.isActive && !fileMention.isActive) {
      const c = caret();
      if (c.start === input.length && c.end === input.length) {
        e.preventDefault();
        const hist = active.inputHistory;
        if (historyIdxRef.current === -1) return;
        const ni = historyIdxRef.current + 1;
        if (ni >= hist.length) { historyIdxRef.current = -1; onChangeInput(historyDraftRef.current); }
        else { historyIdxRef.current = ni; onChangeInput(hist[ni]!); }
        return;
      }
    }
    if (fileMention.isActive) fileMention.onKeyDown(e as unknown as React.KeyboardEvent<HTMLTextAreaElement>, handleFileMentionSelect);
    else slash.onKeyDown(e as unknown as React.KeyboardEvent<HTMLTextAreaElement>, handleSlashSelect);
    // Enter: break/auto-close inside a fence, otherwise send.
    // Cmd/Ctrl+Enter or Alt/Option+Enter sends queued without interrupting the
    // active turn (even when `interruptOnSend` is on). Shift+Enter stays a
    // native line break.
    if (e.key === 'Enter' && !e.shiftKey && !slash.isActive && !fileMention.isActive) {
      const queueOnly = mod || e.altKey;
      if (!queueOnly) {
        const c = caret();
        const edit = fenceEnter(input, c.start, c.end);
        if (edit) { e.preventDefault(); applyEdit(edit); return; }
      }
      e.preventDefault();
      onSend(queueOnly ? { queue: true } : undefined);
    }
  };

  const handleChatPaste = (e: React.ClipboardEvent<HTMLDivElement>) => {
    const items = e.clipboardData?.items;
    let hadImage = false;
    if (items) {
      for (const item of items) {
        if (item.type.startsWith('image/')) {
          hadImage = true;
          e.preventDefault();
          const file = item.getAsFile();
          if (!file) continue;
          const reader = new FileReader();
          reader.onload = () => {
            const dataUrl = reader.result as string;
            const [header, data] = dataUrl.split(',');
            const media_type = header!.match(/:(.*?);/)?.[1] || 'image/png';
            onChangePastedImages(prev => [...prev, { media_type, data: data!, preview: dataUrl }]);
          };
          reader.readAsDataURL(file);
        }
      }
    }
    if (hadImage) return;
    const pasted = e.clipboardData?.getData('text') ?? '';
    if (!pasted.trim()) return;
    // Always handle the paste ourselves so contenteditable never injects rich
    // HTML: code is wrapped/offloaded, prose is inserted as plain text.
    e.preventDefault();
    if (isLikelyCode(pasted)) handleCodePaste(pasted);
    else document.execCommand('insertText', false, pasted);
  };

  // Images the model can see go inline; everything else (binaries, PDFs,
  // oversized images, folders) is attached by path. The badge in the sent
  // message is what grants the agent read access on the bridge.
  const addDroppedFiles = async (dropped: DroppedFile[]) => {
    setAttachError(null);
    const images: PastedImage[] = [];
    const attached: AttachedFile[] = [];
    const rejected: string[] = [];
    // A path on this machine only helps a bridge on this machine; remote
    // sessions and the plain web UI upload the bytes instead.
    const native = activeSession?.remoteId ? null : getNative();
    for (const { file, isDir } of dropped) {
      const media_type = isDir ? '' : imageType(file);
      if (ALLOWED_IMAGE_TYPES.has(media_type) && file.size <= MAX_IMAGE_BYTES) {
        try {
          images.push(await readImage(file, media_type));
          continue;
        } catch {
          // Unreadable as an image — fall through and attach it by path.
        }
      }
      if (!onChangeAttachedFiles) {
        rejected.push(ALLOWED_IMAGE_TYPES.has(media_type) ? `${file.name} exceeds 10 MB` : `${file.name} is not a supported image`);
        continue;
      }
      let path = native?.getPathForFile?.(file) ?? '';
      if (!path) {
        if (isDir) { rejected.push(`${file.name}: folders can only be attached from the desktop app`); continue; }
        if (file.size > MAX_UPLOAD_BYTES) { rejected.push(`${file.name} exceeds 100 MB`); continue; }
        path = (await client?.uploadSessionFile(props.sessionId, file))?.path ?? '';
        if (!path) { rejected.push(`Could not upload ${file.name}`); continue; }
      }
      if (isDir) path = path.replace(/\/*$/, '/');
      attached.push({ name: file.name, path, badge: fileBadge(file.name, isDir ? 'folder' : formatBytes(file.size), path) });
    }
    if (images.length) onChangePastedImages(prev => [...prev, ...images]);
    if (attached.length) {
      onChangeAttachedFiles?.(prev => [...prev.filter(f => !attached.some(a => a.path === f.path)), ...attached]);
    }
    if (rejected.length) setAttachError(rejected[0]!);
  };

  const dragKindFor = (e: React.DragEvent): 'file-reference' | 'files' | null => {
    const types = Array.from(e.dataTransfer.types);
    if (types.includes(FILE_REFERENCE_MIME)) return 'file-reference';
    return types.includes('Files') ? 'files' : null;
  };
  const handleDragEnter = (e: React.DragEvent<HTMLDivElement>) => {
    const kind = dragKindFor(e);
    if (!kind) return;
    e.preventDefault();
    dropDepthRef.current += 1;
    setDragKind(kind);
  };
  const handleDragOver = (e: React.DragEvent<HTMLDivElement>) => {
    if (!dragKindFor(e)) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = 'copy';
  };
  const handleDragLeave = (e: React.DragEvent<HTMLDivElement>) => {
    if (!dragKindFor(e)) return;
    dropDepthRef.current = Math.max(0, dropDepthRef.current - 1);
    if (dropDepthRef.current === 0) setDragKind(null);
  };
  const handleDrop = (e: React.DragEvent<HTMLDivElement>) => {
    const kind = dragKindFor(e);
    if (!kind) return;
    e.preventDefault();
    dropDepthRef.current = 0;
    setDragKind(null);
    if (kind === 'file-reference') {
      const referencePath = e.dataTransfer.getData(FILE_REFERENCE_MIME);
      if (!referencePath) return;
      const selection = caret();
      applyEdit(insertText(input, selection.start, selection.end, `@${referencePath} `));
      return;
    }
    void addDroppedFiles(droppedFiles(e.dataTransfer));
  };

  const handleTerminalKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === 'Backspace' && !cmdText) { e.preventDefault(); onChangeInput(''); return; }
    if (e.key === 'Escape' && streaming) {
      e.preventDefault();
      if (escArmed) { disarmEsc(); onInterrupt(); } else { armEsc(); }
      return;
    }
    const el = e.currentTarget;
    if (e.key === 'ArrowUp' && !e.shiftKey && el.selectionStart === 0 && el.selectionEnd === 0) {
      e.preventDefault();
      const hist = active.inputHistory;
      if (hist.length === 0) return;
      if (historyIdxRef.current === -1) historyDraftRef.current = input;
      const ni = historyIdxRef.current === -1 ? hist.length - 1 : Math.max(0, historyIdxRef.current - 1);
      historyIdxRef.current = ni;
      onChangeInput(hist[ni]!);
      return;
    }
    if (e.key === 'ArrowDown' && !e.shiftKey && el.selectionStart === el.value.length) {
      e.preventDefault();
      const hist = active.inputHistory;
      if (historyIdxRef.current === -1) return;
      const ni = historyIdxRef.current + 1;
      if (ni >= hist.length) { historyIdxRef.current = -1; onChangeInput(historyDraftRef.current); }
      else { historyIdxRef.current = ni; onChangeInput(hist[ni]!); }
      return;
    }
    if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); onSend(); }
  };
  const refs = input.match(/@[\w.\/\-:]+/g);
  const isOpenCode = activeSession?.provider === 'opencode';
  const isClaude = (activeSession?.provider ?? 'claude') === 'claude';
  const isCodex = activeSession?.provider === 'codex';
  const codex = useCodexModels(client, isCodex, activeSession?.remoteId);
  const effortChoices = isCodex ? codexEfforts(codex.info, activeSession?.model) : EFFORT_OPTIONS;
  const supportsEffort = isClaude || isOpenCode || isCodex;
  const ocModels = isOpenCode ? (opencodeInfo?.models ?? null) : undefined;
  const ocLoading = isOpenCode && opencodeInfo === null;
  // Prefer this session's own SDK-reported list once it lands, then fall
  // back to the cross-session cache. Both come from the Agent SDK — there
  // is no hardcoded list anywhere.
  const modelChoices = isClaude
    ? (active.supportedModels?.length ? active.supportedModels : claudeModels)
    : (isCodex && codex.info?.models.length ? codex.info.models : active.supportedModels ?? (activeSession?.model ? [{ id: activeSession.model, label: activeSession.model }] : []));
  const modelChoicesForLabel = isOpenCode ? (ocModels ?? []) : modelChoices;
  // "Default (Opus 5.5)": what a session left on Default actually runs.
  const resolvedDefault = defaultModelLabel(defaultModel, modelChoicesForLabel, activeSession?.provider_default_model);
  const defaultLabel = resolvedDefault ? `Default (${resolvedDefault})` : 'Default';
  // The concrete model this session is pinned to, if any — '' means it
  // follows Default, so there's nothing to save as the new-sessions default.
  const currentModelId = activeSession?.model || '';
  const currentModelLabel = currentModelId ? defaultModelLabel(currentModelId, modelChoicesForLabel) ?? currentModelId : null;
  // Terminal commands can't be queued offline (they run on the live pane), so
  // they still require a live connection. Chat messages, however, can be
  // composed while the session is closed — they're staged with a "sending"
  // loader and delivered when the remote session reconnects.
  const sendDisabled = submitting || (isTerminalMode
    ? !cmdText.trim() || connectionStatus !== 'connected'
    : !input.trim() && pastedImages.length === 0 && attachedFiles.length === 0);
  const currentPermissionMode = activeSession?.permission_mode || 'default';
  const triggerCls =
    'min-h-0 h-7 py-0 pl-2.5 pr-7 gap-1.5 items-center rounded-[9px] bg-transparent hover:bg-white/5 data-[hovered]:bg-white/5 text-[12px] font-medium text-zinc-400 hover:text-zinc-200 border-0 shadow-none transition-colors whitespace-nowrap overflow-hidden';
  // Bypass skips every approval, so its chip carries a warning tint.
  const permTriggerCls = currentPermissionMode === 'bypassPermissions'
    ? triggerCls.replace('bg-transparent hover:bg-white/5 data-[hovered]:bg-white/5', 'bg-red-500/10 hover:bg-red-500/15 data-[hovered]:bg-red-500/15')
        .replace('text-zinc-400 hover:text-zinc-200', 'text-red-300 hover:text-red-200')
    : triggerCls;
  const effortBars = EFFORT_BARS[activeSession?.effort ?? ''] ?? 0;
  const providerMark = PROVIDER_MARK[activeSession?.provider ?? 'claude'];

  return (
    <div className="p-3 shrink-0 relative">
      <div className={`${widthClass} mx-auto relative`}>
        {slash.isActive && (
          <SlashCommandList
            filtered={slash.filtered}
            selectedIndex={slash.selectedIndex}
            onSelect={handleSlashSelect}
            onHover={() => {}}
          />
        )}
        {fileMention.isActive && (
          <FileMentionList
            results={fileMention.results}
            selectedIndex={fileMention.selectedIndex}
            onSelect={handleFileMentionSelect}
          />
        )}
        {/* Double-ESC interrupt hint — fades in for ESC_WINDOW_MS after the
            first ESC while streaming, instructing the user to press again. */}
        <div
          aria-live="polite"
          className={`pointer-events-none absolute left-1/2 -top-2 -translate-x-1/2 -translate-y-full z-50 transition-opacity duration-150 ${
            escArmed && streaming ? 'opacity-100' : 'opacity-0'
          }`}
        >
          <div className="bg-zinc-900/95 border border-amber-500/40 text-amber-300 text-[11px] px-2.5 py-1 rounded-full shadow-lg whitespace-nowrap">
            Press <kbd className="font-mono px-1 py-0.5 rounded bg-zinc-800 border border-zinc-700 text-amber-200">Esc</kbd> again to {(active.queuedMessages?.length ?? 0) > 0 ? 'interrupt & send queued' : 'stop'}
          </div>
        </div>
        <div className="relative">
          <CompactionIndicator active={!!active.isCompacting && active.isStreaming} />
          {/* Ambient color spots — four point-lights bouncing in pairs.
              Clipped to the composer's rounded bounds. Fades in while
              the session is streaming. */}
          {active.isStreaming && !active.permRequest && (
            <div
              aria-hidden
              className="absolute inset-0 overflow-hidden pointer-events-none"
              style={{ borderRadius: isTerminalMode ? '1rem' : '18px' }}
            >
              <span className="composer-spot composer-spot--b1" />
              <span className="composer-spot composer-spot--b3" />
              <span className="composer-spot composer-spot--b4" />
              <span className="composer-spot composer-spot--b5" />
            </div>
          )}
          <div
            onDragEnter={handleDragEnter}
            onDragOver={handleDragOver}
            onDragLeave={handleDragLeave}
            onDrop={handleDrop}
            className={`relative transition-colors ${
              isTerminalMode
                ? 'rounded-2xl border shadow-lg shadow-black/30 bg-[#141414] border-green-900/50 focus-within:border-green-700/60'
                : 'composer-glass-frame bg-[rgba(28,28,33,0.6)]'
            }`}
            style={isTerminalMode ? undefined : {
              backdropFilter: 'blur(28px) saturate(180%)',
              WebkitBackdropFilter: 'blur(28px) saturate(180%)',
            }}
            >
            {dragKind && (
              <div className="absolute inset-0 z-20 flex items-center justify-center rounded-[18px] border-2 border-dashed border-violet-400/70 bg-violet-500/10 text-sm font-medium text-violet-200 pointer-events-none">
                {dragKind === 'file-reference' ? 'Drop to mention file' : 'Drop files to attach'}
              </div>
            )}
            {!isTerminalMode && replies.length > 0 && (
              <div className="px-3 pt-3" aria-label={replies.length > 1 ? `Replying to ${replies.length} quotes` : 'Replying to a message'}>
                {replies.length > 1 && (
                  <div className="mb-1.5 flex items-center justify-between text-[11px] text-zinc-500">
                    <span>{replies.length} quotes · sent together in one message</span>
                    <button type="button" className="hover:text-zinc-200"
                      onClick={() => { setHotReply(null); props.onChangeReplies?.(() => []); editorRef.current?.focus(); }}>
                      Discard all
                    </button>
                  </div>
                )}
                <div className="flex max-h-60 flex-col gap-1.5 overflow-y-auto">
                  {replies.map((reply, i) => (
                    <ReplyQuote
                      key={`${reply.id}:${reply.text}`}
                      ref={el => { noteRefs.current[i] = el; }}
                      reply={reply}
                      index={replies.length > 1 ? i : undefined}
                      onCancel={() => removeReply(i)}
                      onNoteChange={note => props.onChangeReplies?.(prev => prev.map((r, j) => j === i ? { ...r, note } : r))}
                      onNoteDone={() => editorRef.current?.focus()}
                      onHover={on => setHotReply(on ? i : null)}
                      onJump={props.getThread ? () => jumpToReply(props.getThread!(), reply) : undefined}
                    />
                  ))}
                </div>
              </div>
            )}
            {refs && refs.length > 0 && (
              <div className="flex flex-wrap gap-1.5 px-3 pt-2.5">
                {refs.map((ref, i) => (
                  <span
                    key={i}
                    className="inline-flex items-center gap-1 px-2 py-0.5 rounded bg-surface-light text-[11px] font-mono text-amber-400/80 border border-border-light"
                  >
                    {ref}
                    <button
                      className="text-zinc-500 hover:text-zinc-300 ml-0.5"
                      onClick={() => onChangeInput(prev => prev.replace(ref, '').replace(/  +/g, ' ').trim())}
                    >
                      &times;
                    </button>
                  </span>
                ))}
              </div>
            )}

            {pastedImages.length > 0 && (
              <div className="flex gap-2 px-3 pt-2.5 flex-wrap">
                {pastedImages.map((img, i) => (
                  <div key={i} className="relative group">
                    <img src={img.preview} alt="" className="h-16 rounded border border-border object-cover" />
                    <button
                      className="absolute -top-1.5 -right-1.5 w-4 h-4 rounded-full bg-zinc-700 text-zinc-300 text-[10px] flex items-center justify-center opacity-0 group-hover:opacity-100 transition-opacity hover:bg-red-600"
                      onClick={() => onChangePastedImages(prev => prev.filter((_, j) => j !== i))}
                    >
                      &times;
                    </button>
                  </div>
                ))}
              </div>
            )}

            {attachedFiles.length > 0 && (
              <div className="flex gap-1.5 px-3 pt-2.5 flex-wrap">
                {attachedFiles.map(f => (
                  <span
                    key={f.path}
                    title={f.path}
                    className="inline-flex items-center gap-1.5 max-w-[16rem] px-2 py-0.5 rounded bg-surface-light text-[11px] text-zinc-300 border border-border-light"
                  >
                    {f.path.endsWith('/')
                      ? <FolderIcon className="w-3 h-3 shrink-0 text-indigo-300" />
                      : <FileIcon className="w-3 h-3 shrink-0 text-indigo-300" />}
                    <span className="truncate font-mono">{f.name}</span>
                    <button
                      aria-label={`Remove ${f.name}`}
                      className="text-zinc-500 hover:text-zinc-300 ml-0.5"
                      onClick={() => onChangeAttachedFiles?.(prev => prev.filter(x => x.path !== f.path))}
                    >
                      &times;
                    </button>
                  </span>
                ))}
              </div>
            )}

            {attachError && (
              <div role="alert" className="px-3 pt-2.5 text-xs text-amber-300">{attachError}</div>
            )}

            <div className="flex items-start px-4 pt-3.5 pb-1">
              {isTerminalMode ? (
                <>
                  <span className="text-green-500 text-sm font-mono pr-1 py-0.5 select-none shrink-0">&gt;</span>
                  <textarea
                    ref={inputRef}
                    value={cmdText}
                    onChange={(e) => { const v = e.target.value; onChangeInput(v ? `> ${v}` : '> '); }}
                    onFocus={onFocus}
                    disabled={connectionStatus !== 'connected'}
                    placeholder="command..."
                    onKeyDown={handleTerminalKeyDown}
                    autoFocus={autoFocus}
                    rows={1}
                    className="flex-1 w-full p-0 bg-transparent border-0 outline-none resize-none text-[14px] leading-6 font-mono text-green-300 placeholder:text-zinc-500 disabled:opacity-50"
                    style={{ minHeight: 24, maxHeight: 200 }}
                    onInput={(e) => {
                      const el = e.currentTarget;
                      el.style.height = 'auto';
                      el.style.height = Math.min(el.scrollHeight, 200) + 'px';
                    }}
                  />
                </>
              ) : (
                <RichInput
                  ref={editorRef}
                  value={input}
                  onChange={(t) => onChangeInput(t)}
                  desiredCaretRef={desiredCaretRef}
                  onFocus={onFocus}
                  autoFocus={autoFocus}
                  placeholder={
                    connectionStatus !== 'connected'
                      ? 'Session offline — message will send on reconnect…'
                      : streaming
                        ? 'Send a follow-up (⌘↵ to queue)…'
                        : 'Send a message...'
                  }
                  onKeyDown={handleChatKeyDown}
                  onPaste={handleChatPaste}
                  className="rc-editor cm-highlight flex-1 w-full text-[14px] leading-6 text-zinc-200 outline-none break-words"
                />
              )}
            </div>

            {isCodex && (codex.loading || codex.info?.error) && <p role={codex.info?.error ? 'alert' : 'status'} className="px-3 text-xs text-zinc-400">{codex.loading ? 'Loading Codex models…' : codex.info?.error}</p>}
            <div className="flex items-center gap-1 px-2 pb-2 pt-1.5">
              {!isTerminalMode && (
                <>
                  <button
                    type="button"
                    onClick={() => fileInputRef.current?.click()}
                    aria-label="Attach files"
                    title="Attach files"
                    className="w-7 h-7 mr-0.5 shrink-0 rounded-full border border-border-light flex items-center justify-center text-zinc-400 hover:text-zinc-200 hover:bg-white/5 transition-colors"
                  >
                    <PlusIcon className="w-3.5 h-3.5" />
                  </button>
                  <input
                    ref={fileInputRef}
                    type="file"
                    multiple
                    hidden
                    onChange={e => {
                      const picked = Array.from(e.target.files ?? []);
                      e.target.value = '';
                      if (picked.length) void addDroppedFiles(picked.map(file => ({ file, isDir: false })));
                    }}
                  />
                </>
              )}
              <Select
                aria-label="Model"
                selectedKey={currentModelId || 'default'}
                onSelectionChange={(key) => {
                  // Not a model: saves the current one as the default and
                  // leaves the selection where it was.
                  if (key === SET_DEFAULT_MODEL_KEY) {
                    if (currentModelId) onSetDefaultModel?.(currentModelId);
                    return;
                  }
                  const modelId = key === 'default' ? '' : String(key);
                  onSelectModel(modelId);
                }}
                className={`w-auto ${isOpenCode ? 'max-w-56' : 'max-w-48'}`}
                isDisabled={ocLoading || codex.loading}
              >
                <SelectTrigger className={triggerCls}>
                  {providerMark && <span aria-hidden className="w-3 h-3 rounded-[4px] shrink-0" style={{ background: providerMark }} />}
                  <SelectValue className="min-w-0 flex-1 truncate" />
                  <SelectIndicator className="size-3.5 shrink-0" />
                </SelectTrigger>
                <SelectPopover>
                  <ListBox>
                    <ListBoxItem key="default" id="default" textValue={defaultLabel}><span className="text-xs">{defaultLabel}</span></ListBoxItem>
                    {isOpenCode
                      ? (ocModels ?? []).map(m => (
                          <ListBoxItem key={m.id} id={m.id} textValue={`${m.providerName} ${m.label}`}>
                            <span className="text-xs">
                              <span className="text-zinc-500">{m.providerName}</span>{' '}
                              {m.label}
                            </span>
                          </ListBoxItem>
                        ))
                      : modelChoices.filter(m => m.id !== 'default').map(m => (
                          <ListBoxItem key={m.id} id={m.id} textValue={m.label}>
                            <span className="text-xs">{m.label}</span>
                          </ListBoxItem>
                        ))}
                    {onSetDefaultModel && (
                      <ListBoxItem key={SET_DEFAULT_MODEL_KEY} id={SET_DEFAULT_MODEL_KEY} textValue="New sessions" className="border-t border-white/5 mt-1 pt-1.5">
                        <span className="text-xs text-zinc-400">
                          {currentModelId
                            ? `Use ${currentModelLabel} for new sessions`
                            : `New sessions: ${resolvedDefault ?? 'Default'}`}
                        </span>
                      </ListBoxItem>
                    )}
                  </ListBox>
                </SelectPopover>
              </Select>

              {supportsEffort && onSelectEffort && (
                <Select
                  aria-label="Effort"
                  selectedKey={activeSession?.effort || 'default'}
                  onSelectionChange={(key) => {
                    onSelectEffort(key === 'default' ? '' : String(key));
                  }}
                  className="w-auto"
                >
                  <SelectTrigger className={triggerCls}>
                    {effortBars > 0 && <EffortBars level={effortBars} />}
                    <SelectValue className="min-w-0 flex-1 truncate" />
                    <SelectIndicator className="size-3.5 shrink-0" />
                  </SelectTrigger>
                  <SelectPopover>
                    <ListBox>
                      <ListBoxItem key="default" id="default" textValue="Effort"><span className="text-xs">Effort</span></ListBoxItem>
                      {effortChoices.map(o => (
                        <ListBoxItem key={o.id} id={o.id} textValue={o.label}>
                          <span className="text-xs">{o.label}</span>
                        </ListBoxItem>
                      ))}
                    </ListBox>
                  </SelectPopover>
                </Select>
              )}

              <Select
                aria-label="Permission mode"
                selectedKey={currentPermissionMode}
                onSelectionChange={(key) => {
                  // Not a mode: saves the current one as the default and
                  // leaves the selection where it was.
                  if (key === SET_DEFAULT_MODE_KEY) {
                    onSetDefaultPermissionMode?.(currentPermissionMode);
                    return;
                  }
                  onSelectPermissionMode(String(key));
                }}
                className="w-auto"
              >
                <SelectTrigger className={permTriggerCls}>
                  <SelectValue className="min-w-0 flex-1 truncate" />
                  <SelectIndicator className="size-3.5 shrink-0" />
                </SelectTrigger>
                <SelectPopover>
                  <ListBox>
                    {PERMISSION_MODE_ITEMS.map(m => (
                      <ListBoxItem key={m.id} id={m.id} textValue={m.label}>
                        <span className="text-xs">{m.label}</span>
                      </ListBoxItem>
                    ))}
                    {onSetDefaultPermissionMode && (
                      <ListBoxItem key={SET_DEFAULT_MODE_KEY} id={SET_DEFAULT_MODE_KEY} textValue="New sessions" className="border-t border-white/5 mt-1 pt-1.5">
                        <span className="text-xs text-zinc-400">
                          {currentPermissionMode === defaultPermissionMode
                            ? `New sessions: ${permissionModeLabel(defaultPermissionMode)}`
                            : `Use ${permissionModeLabel(currentPermissionMode)} for new sessions`}
                        </span>
                      </ListBoxItem>
                    )}
                  </ListBox>
                </SelectPopover>
              </Select>

              <div className="flex-1" />

              {!isTerminalMode && <VoiceModeButton client={client} sessionId={props.sessionId} />}

              {streaming && (
                <button
                  type="button"
                  onClick={onInterrupt}
                  aria-label="Stop"
                  title="Stop (Esc Esc)"
                  className="w-[30px] h-[30px] shrink-0 rounded-full bg-zinc-100 hover:bg-zinc-300 flex items-center justify-center transition-colors"
                >
                  <span aria-hidden className="w-[9px] h-[9px] rounded-[2px] bg-zinc-900" />
                </button>
              )}

              <Button
                isIconOnly
                onPress={() => onSend()}
                isDisabled={sendDisabled}
                aria-label={isTerminalMode ? 'Run' : (streaming ? 'Queue message' : 'Send message')}
                className={`rounded-full w-[30px] h-[30px] min-w-[30px] min-h-0 p-0 flex items-center justify-center transition-colors disabled:bg-surface-light disabled:text-zinc-600 ${
                  isTerminalMode
                    ? 'bg-green-600 hover:bg-green-500 text-white'
                    : 'composer-send bg-[#ececef] text-[#07070a] hover:bg-white'
                }`}
              >
                <SendIcon className="w-4 h-4" />
              </Button>
            </div>
          </div>
          {/* Painted over the frame (the light theme's frame is opaque white,
              which would hide anything layered behind it like the spots). */}
          {active.isStreaming && !active.permRequest && !isTerminalMode && <ComposerComet />}
        </div>
      </div>
    </div>
  );
}
