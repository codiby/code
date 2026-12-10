/**
 * Provider handoff. A session moved to another provider (`POST
 * /sessions/:id/provider`) starts a fresh runtime — one provider can't resume
 * another's conversation — so the new one gets the transcript so far in its
 * system prompt instead. Only user and assistant text goes in, newest first
 * until the budget runs out, then printed oldest first. Once the new provider
 * reports its own conversation id, resumes carry this context and the block is
 * no longer needed (bridge.ts clears `handoffPending`).
 */

import { loadMessages } from '../session/storage';

/** Characters of transcript handed over; about 10k tokens. */
const BUDGET_CHARS = 40_000;
/** Per-message cap, so one long answer doesn't use the whole budget. */
const MAX_MESSAGE_CHARS = 6_000;

interface StoredMessage { role?: unknown; content?: unknown; isThinking?: unknown }

/** The handoff block for `messages`, or null when there is no conversation. */
export function buildHandoffPrompt(messages: unknown[], fromProvider: string | null, budget = BUDGET_CHARS): string | null {
  const picked: string[] = [];
  let used = 0;
  let dropped = 0;
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i] as StoredMessage;
    if ((m.role !== 'user' && m.role !== 'assistant') || m.isThinking) continue;
    if (typeof m.content !== 'string' || !m.content.trim()) continue;
    let text = m.content.trim();
    if (text.length > MAX_MESSAGE_CHARS) text = `${text.slice(0, MAX_MESSAGE_CHARS)}\n…(cut)`;
    const entry = `**${m.role === 'user' ? 'User' : 'Assistant'}:**\n${text}`;
    if (used + entry.length > budget) {
      dropped = messages.slice(0, i + 1).filter((x) => {
        const r = (x as StoredMessage).role;
        return r === 'user' || r === 'assistant';
      }).length;
      break;
    }
    picked.push(entry);
    used += entry.length;
  }
  if (picked.length === 0) return null;
  picked.reverse();
  const from = fromProvider ? ` with ${fromProvider}` : '';
  const head = [
    '## Conversation so far',
    '',
    `This session was moved to you from another agent${from}. You do not have its tool results or files in context, only the messages below. Continue from where it left off; re-read files before relying on what was said about them.`,
    dropped > 0 ? `\n(${dropped} earlier messages are not shown.)` : '',
  ].join('\n');
  return `${head}\n\n${picked.join('\n\n')}`;
}

/** The block for a session that was just switched, from its stored transcript. */
export function handoffPrompt(sessionId: string, fromProvider: string | null): string | null {
  return buildHandoffPrompt(loadMessages(sessionId), fromProvider);
}
