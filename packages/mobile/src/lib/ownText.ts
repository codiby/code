import { readReplies } from './messageReply';

/**
 * One line of a message you sent, for the lists: without the quotes or the
 * context the app wraps around it. Empty when nothing readable is left, e.g.
 * a long quote the bridge cut in half.
 */
export function ownText(content: string): string {
  const { text } = readReplies(content.split('<codiby-direct-context>')[0]!);
  return text.trimStart().startsWith('<codiby-')
    ? ''
    : text.replace(/\s+/g, ' ').trim().slice(0, 160);
}
