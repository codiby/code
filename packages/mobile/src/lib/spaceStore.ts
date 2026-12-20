import AsyncStorage from '@react-native-async-storage/async-storage';
import { useSyncExternalStore } from 'react';

import type { SessionSummary } from '../api/types';
import type { Swatch } from './spacePalette';
import { SWATCHES } from './spacePalette';
import type { Space } from './spaces';

/**
 * What the Home works out and the chat also needs: which Space a session
 * belongs to (its name and colour) and where you last wrote. The Home stays
 * mounted behind the chat, so this is always up to date.
 */
interface SpaceState {
  /** Colour picked on this phone, over the project's own. */
  readonly tints: Readonly<Record<string, Swatch>>;
  readonly spaceBySession: Readonly<Record<string, Space>>;
  /** Open sessions, the one you last wrote in first. */
  readonly recents: readonly SessionSummary[];
}

const TINTS_KEY = 'codiby.space-tints.v1';

let state: SpaceState = { tints: {}, spaceBySession: {}, recents: [] };
const listeners = new Set<() => void>();

function set(change: Partial<SpaceState>) {
  state = { ...state, ...change };
  listeners.forEach(listener => listener());
}

AsyncStorage.getItem(TINTS_KEY)
  .then(raw => {
    const saved: unknown = JSON.parse(raw ?? 'null');
    if (typeof saved !== 'object' || saved === null) {
      return;
    }
    const known = new Set<string>(SWATCHES.map(swatch => swatch.id));
    const tints = Object.fromEntries(
      Object.entries(saved).filter(([, value]) => known.has(String(value))),
    ) as Record<string, Swatch>;
    set({ tints: { ...tints, ...state.tints } });
  })
  .catch(() => undefined);

export function setSpaceTint(spaceKey: string, swatch: Swatch): void {
  set({ tints: { ...state.tints, [spaceKey]: swatch } });
  AsyncStorage.setItem(TINTS_KEY, JSON.stringify(state.tints)).catch(
    () => undefined,
  );
}

export function publishSpaces(
  spaceBySession: Record<string, Space>,
  recents: readonly SessionSummary[],
): void {
  set({ spaceBySession, recents });
}

export function useSpaceStore(): SpaceState {
  return useSyncExternalStore(
    listener => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => state,
  );
}
