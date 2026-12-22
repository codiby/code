import { useCallback, useEffect, useRef, useState } from 'react';

import { RECONNECTED, useSockets } from './SocketProvider';
import { fetchNotebook } from './notebook';
import type { NotebookBlock } from '../lib/notebook';

export interface LiveNotebook {
  readonly blocks: readonly NotebookBlock[];
  readonly canUndoAgent: boolean;
  readonly repoUrl: string | null;
  /** The agent changed it since the user last looked (the header's dot). */
  readonly unseen: boolean;
  /** Blocks the agent just touched, with when: they light up for a moment. */
  readonly touched: ReadonlyMap<string, number>;
  /** The block the agent is heading to right now, if any. */
  readonly pointing: string | null;
  readonly markSeen: () => void;
  readonly reload: () => void;
}

const REFETCH_DEBOUNCE_MS = 120;

/**
 * The session's notebook, kept live. Fetched once, then re-fetched (debounced)
 * on every `notebook_update` frame; `notebook_presence` frames say which blocks
 * the agent is pointing at and touched. The phone reads plain blocks rather
 * than merging Yjs updates itself: a notebook is small and this keeps yjs out
 * of the bundle.
 */
export function useNotebook(serverId: string, baseUrl: string, token: string, sessionId: string): LiveNotebook {
  const { addListener } = useSockets();
  const [blocks, setBlocks] = useState<readonly NotebookBlock[]>([]);
  const [canUndoAgent, setCanUndoAgent] = useState(false);
  const [repoUrl, setRepoUrl] = useState<string | null>(null);
  const [unseen, setUnseen] = useState(false);
  const [touched, setTouched] = useState<ReadonlyMap<string, number>>(new Map());
  const [pointing, setPointing] = useState<string | null>(null);
  const [nonce, setNonce] = useState(0);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const reload = useCallback(() => setNonce(n => n + 1), []);

  useEffect(() => {
    if (baseUrl.length === 0) {
      return;
    }
    let cancelled = false;
    fetchNotebook(baseUrl, token, sessionId)
      .then(nb => {
        if (!cancelled) {
          setBlocks(nb.blocks);
          setCanUndoAgent(nb.canUndoAgent);
          setRepoUrl(nb.repoUrl);
        }
      })
      .catch(() => {
        // An older bridge has no notebook route: no notebook, no button.
      });
    return () => {
      cancelled = true;
    };
  }, [baseUrl, token, sessionId, nonce]);

  useEffect(
    () =>
      addListener((from, frame) => {
        if (from !== serverId) {
          return;
        }
        if (frame.type === RECONNECTED) {
          reload();
          return;
        }
        if (frame.sessionId !== sessionId) {
          return;
        }
        if (frame.type === 'notebook_update') {
          if (timer.current !== null) {
            clearTimeout(timer.current);
          }
          timer.current = setTimeout(reload, REFETCH_DEBOUNCE_MS);
          if (typeof frame.origin === 'string' && frame.origin.startsWith('agent')) {
            setUnseen(true);
          }
          return;
        }
        if (frame.type === 'notebook_presence') {
          const ids = Array.isArray(frame.blocks) ? frame.blocks.filter((b): b is string => typeof b === 'string') : [];
          if (frame.phase === 'point') {
            setPointing(ids[0] ?? null);
          } else if (frame.phase === 'done') {
            setPointing(null);
          } else {
            const now = Date.now();
            setTouched(current => {
              const next = new Map(current);
              ids.forEach(id => next.set(id, now));
              return next;
            });
          }
        }
      }),
    [addListener, serverId, sessionId, reload],
  );

  useEffect(() => () => {
    if (timer.current !== null) {
      clearTimeout(timer.current);
    }
  }, []);

  const markSeen = useCallback(() => setUnseen(false), []);

  return { blocks, canUndoAgent, repoUrl, unseen, touched, pointing, markSeen, reload };
}
