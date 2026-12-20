import AsyncStorage from '@react-native-async-storage/async-storage';
import { useSyncExternalStore } from 'react';

/**
 * Which sessions finished since you last looked. Only this phone knows what
 * you opened here, so it lives on the phone.
 */
const KEY = 'codiby.seen.v1';
const MAX_ENTRIES = 300;

export interface Seen {
  /** First run: whatever happened before it does not count as unread. */
  readonly since: number;
  readonly at: Readonly<Record<string, number>>;
}

let state: Seen = { since: Date.now(), at: {} };
const listeners = new Set<() => void>();

const save = () => {
  AsyncStorage.setItem(KEY, JSON.stringify(state)).catch(() => undefined);
};

AsyncStorage.getItem(KEY)
  .then(raw => {
    const saved = JSON.parse(raw ?? 'null') as Partial<Seen> | null;
    if (typeof saved?.since === 'number' && typeof saved.at === 'object') {
      state = { since: saved.since, at: { ...saved.at, ...state.at } };
      listeners.forEach(listener => listener());
    } else {
      save();
    }
  })
  .catch(() => undefined);

export function markSeen(sessionKey: string, at: number = Date.now()): void {
  if ((state.at[sessionKey] ?? 0) >= at) {
    return;
  }
  const entries = Object.entries({ ...state.at, [sessionKey]: at });
  state = {
    ...state,
    at: Object.fromEntries(
      entries.length > MAX_ENTRIES
        ? entries.sort((a, b) => b[1] - a[1]).slice(0, MAX_ENTRIES)
        : entries,
    ),
  };
  listeners.forEach(listener => listener());
  save();
}

/** The agent said something after your last message and your last look. */
export function isUnread(
  seen: Seen,
  session: {
    readonly key: string;
    readonly updatedAt: number;
    readonly lastSentAt: number;
  },
): boolean {
  return (
    session.updatedAt >
    Math.max(seen.at[session.key] ?? seen.since, session.lastSentAt)
  );
}

export function useSeen(): Seen {
  return useSyncExternalStore(
    listener => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => state,
  );
}
