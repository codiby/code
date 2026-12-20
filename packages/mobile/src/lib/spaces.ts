import type { ProjectDef, TabGroup } from '../api/preferences';
import type { SessionSummary } from '../api/types';
import { isWithin } from './groupTree';
import { fold } from './text';
import { fallbackSwatch, toSwatch, type Swatch } from './spacePalette';

/**
 * Spaces: how the Home is divided. The first one is the Inbox —what needs you
 * and where you last wrote, from every project— and then one per desktop
 * project. A project is a list of folders on one or more machines, not a
 * folder: two repos of the same product live in the same Space.
 */
export const INBOX_KEY = '__inbox';
/** Sessions outside every project, like the desktop's section. */
export const NO_PROJECT_KEY = '__none';
/** Chats with the hub and any other temporary one: last, and out of the way. */
export const HUB_KEY = '__hub';
export const HUB_SWATCH: Swatch = 'violet';

export interface Space {
  readonly key: string;
  readonly name: string;
  readonly swatch: Swatch | null;
}

const trimSlash = (path: string) =>
  path.length > 1 ? path.replace(/[\\/]+$/, '') : path;

/**
 * El proyecto de una sesión, con la regla del escritorio (`project-scope`):
 * corre dentro de una de sus carpetas, en la máquina de esa carpeta. Si dos
 * encajan, gana la carpeta más larga: un proyecto anidado manda sobre el que
 * lo rodea (`~/src/codiby` dentro de `~/`).
 */
export function projectOf(
  cwd: string,
  hostId: string | null,
  defs: readonly ProjectDef[],
): string | null {
  const path = trimSlash(cwd);
  if (path.length === 0 || hostId === null) {
    return null;
  }
  let best: { id: string; length: number } | null = null;
  for (const def of defs) {
    for (const folder of def.folders) {
      if (folder.hostId !== hostId) {
        continue;
      }
      const inside =
        path === folder.path ||
        path.startsWith(`${folder.path}/`) ||
        path.startsWith(`${folder.path}\\`);
      if (inside && (best === null || folder.path.length > best.length)) {
        best = { id: def.id, length: folder.path.length };
      }
    }
  }
  return best?.id ?? null;
}

/**
 * The row of Spaces. Projects with nothing open stay out, except the one on
 * screen: archiving its last session must not move you somewhere else.
 */
export function buildSpaces(
  defs: readonly ProjectDef[],
  /** Space key of every open session. */
  used: ReadonlySet<string>,
  tints: Readonly<Record<string, Swatch>>,
  current: string,
): Space[] {
  const sorted = [...defs].sort((a, b) => a.name.localeCompare(b.name));
  const spaces: Space[] = [{ key: INBOX_KEY, name: 'Inbox', swatch: null }];
  sorted.forEach((def, index) => {
    if (used.has(def.id) || def.id === current) {
      spaces.push({
        key: def.id,
        name: def.name,
        swatch: tints[def.id] ?? toSwatch(def.color) ?? fallbackSwatch(index),
      });
    }
  });
  if (used.has(NO_PROJECT_KEY) || current === NO_PROJECT_KEY) {
    spaces.push({
      key: NO_PROJECT_KEY,
      name: sorted.length === 0 ? 'Sessions' : 'No project',
      swatch: tints[NO_PROJECT_KEY] ?? 'slate',
    });
  }
  if (used.has(HUB_KEY) || current === HUB_KEY) {
    spaces.push({ key: HUB_KEY, name: 'Hub', swatch: tints[HUB_KEY] ?? HUB_SWATCH });
  }
  return spaces;
}

export type Row =
  | {
      readonly kind: 'section';
      readonly key: string;
      readonly title: string;
      /** The `Clear` button: how many sessions it would archive. */
      readonly clear?: number;
    }
  | {
      readonly kind: 'session';
      readonly key: string;
      readonly session: SessionSummary;
      /**
       * `need` says what it waits for, `latest` is the big card of the last
       * one you wrote in, `recent` shows your message, `line` is a Space row.
       */
      readonly variant: 'need' | 'latest' | 'recent' | 'line';
      readonly depth: number;
    }
  | {
      readonly kind: 'group';
      readonly key: string;
      readonly groupKey: string;
      readonly title: string;
      readonly color: string;
      readonly count: number;
      readonly isOpen: boolean;
      readonly isPinned: boolean;
      readonly depth: number;
      readonly state: 'waiting' | 'working' | null;
    }
  | {
      readonly kind: 'fold';
      readonly key: 'older' | 'archived';
      /** `null`: archived ones are counted once they are fetched. */
      readonly count: number | null;
      readonly isOpen: boolean;
    }
  | { readonly kind: 'note'; readonly key: string; readonly text: string };

/** What the live socket and the phone know about a session. */
export interface Signals {
  readonly isWaiting: (session: SessionSummary) => boolean;
  readonly isWorking: (session: SessionSummary) => boolean;
  readonly isUnread: (session: SessionSummary) => boolean;
  readonly hasDraft: (session: SessionSummary) => boolean;
}

const DAY_MS = 24 * 60 * 60 * 1000;

const bySent = (a: SessionSummary, b: SessionSummary) =>
  b.lastSentAt - a.lastSentAt;

/**
 * Each session appears once: waiting on you beats being recent. `Continue` is
 * ordered by when *you* last wrote, so agents working on their own never push
 * down the session you were in.
 */
export function inboxRows(
  sessions: readonly SessionSummary[],
  signals: Signals,
  /** A temporary chat: it shows here only while it waits on you. */
  isTemporary: (session: SessionSummary) => boolean = () => false,
  { isOlderOpen = false, now = Date.now() } = {},
): Row[] {
  const rows: Row[] = [];
  const waiting = sessions
    .filter(signals.isWaiting)
    .sort((a, b) => b.updatedAt - a.updatedAt);
  if (waiting.length > 0) {
    rows.push({ kind: 'section', key: 'needs', title: 'Needs you' });
    for (const session of waiting) {
      rows.push({ kind: 'session', key: session.key, session, variant: 'need', depth: 0 });
    }
  }
  const recent = sessions
    .filter(session => !signals.isWaiting(session) && !isTemporary(session))
    .sort(bySent);
  // What you have not written in for a day folds away, unless something is
  // going on in it. The last one you wrote in always stays in sight.
  const isOld = (session: SessionSummary, index: number) =>
    index > 0 &&
    session.lastSentAt < now - DAY_MS &&
    !isActive(session, signals);
  const older = recent.filter(isOld);
  const fresh = recent.filter((session, index) => !isOld(session, index));
  if (fresh.length > 0) {
    rows.push({ kind: 'section', key: 'continue', title: 'Continue' });
    fresh.forEach((session, index) =>
      rows.push({
        kind: 'session',
        key: session.key,
        session,
        variant: index === 0 ? 'latest' : 'recent',
        depth: 0,
      }),
    );
  }
  if (older.length > 0) {
    rows.push({ kind: 'fold', key: 'older', count: older.length, isOpen: isOlderOpen });
    if (isOlderOpen) {
      for (const session of older) {
        rows.push({ kind: 'session', key: session.key, session, variant: 'recent', depth: 0 });
      }
    }
  }
  return rows;
}

export interface SpaceInput {
  readonly sessions: readonly SessionSummary[];
  readonly groups: readonly TabGroup[];
  /** Session key → group key (`padre/hijo`). */
  readonly groupBySession: Readonly<Record<string, string>>;
  /** Session keys in pin order: the last one pinned goes first. */
  readonly pinnedIds: readonly string[];
  readonly pinnedGroups: readonly string[];
  readonly expandedGroups: ReadonlySet<string>;
  readonly isOlderOpen: boolean;
  readonly now: number;
}

/**
 * If every session hangs from one group, that level says nothing: a project
 * that lives whole inside «utilityprofit» reads by its subgroups.
 */
function sharedLevel(keys: readonly (string | undefined)[]): string | null {
  let level: string | null = null;
  while (keys.length > 0) {
    const prefix: string | null = level;
    if (keys.some(key => key === undefined || key === prefix)) {
      return level;
    }
    const heads: Set<string> = new Set(
      keys.map((key): string => {
        const rest: string = prefix === null ? key! : key!.slice(prefix.length + 1);
        const head = rest.split('/')[0]!;
        return prefix === null ? head : `${prefix}/${head}`;
      }),
    );
    if (heads.size !== 1) {
      return level;
    }
    level = [...heads][0]!;
  }
  return level;
}

/** Idle sessions of Today that `Clear` archives. */
export function clearable(input: SpaceInput, signals: Signals): SessionSummary[] {
  return splitSpace(input, signals).today.filter(
    session => !isActive(session, signals),
  );
}

function isActive(session: SessionSummary, signals: Signals): boolean {
  return (
    signals.isWaiting(session) ||
    signals.isWorking(session) ||
    signals.isUnread(session) ||
    signals.hasDraft(session)
  );
}

function splitSpace(input: SpaceInput, signals: Signals) {
  const pinRank = new Map(input.pinnedIds.map((key, index) => [key, index]));
  const pinned = input.sessions
    .filter(session => pinRank.has(session.key))
    .sort((a, b) => pinRank.get(b.key)! - pinRank.get(a.key)!);
  const rest = input.sessions.filter(session => !pinRank.has(session.key)).sort(bySent);
  const level = sharedLevel(rest.map(session => input.groupBySession[session.key]));
  const grouped = new Map<string, SessionSummary[]>();
  const loose: SessionSummary[] = [];
  for (const session of rest) {
    const key = input.groupBySession[session.key];
    if (key === undefined || key === level) {
      loose.push(session);
    } else {
      grouped.set(key, [...(grouped.get(key) ?? []), session]);
    }
  }
  const isOld = (session: SessionSummary) =>
    Math.max(session.lastSentAt, session.updatedAt) < input.now - DAY_MS &&
    !isActive(session, signals);
  return {
    level,
    pinned,
    grouped,
    today: loose.filter(session => !isOld(session)),
    older: loose.filter(isOld),
  };
}

/** One Space: Pinned and its folders, then Today, then what went quiet. */
export function spaceRows(input: SpaceInput, signals: Signals): Row[] {
  const { level, pinned, grouped, today, older } = splitSpace(input, signals);
  const rows: Row[] = [];
  const line = (session: SessionSummary, depth: number): Row => ({
    kind: 'session',
    key: session.key,
    session,
    variant: 'line',
    depth,
  });

  const meta = new Map(input.groups.map(group => [group.id, group]));
  const under = (key: string) =>
    [...grouped.entries()]
      .filter(([other]) => isWithin(other, key))
      .flatMap(([, sessions]) => sessions);
  const childrenOf = (parent: string | null): string[] => {
    const heads = new Set<string>();
    for (const key of grouped.keys()) {
      if (parent !== null && (key === parent || !isWithin(key, parent))) {
        continue;
      }
      const rest = parent === null ? key : key.slice(parent.length + 1);
      const head = rest.split('/')[0]!;
      heads.add(parent === null ? head : `${parent}/${head}`);
    }
    const order = (key: string) => {
      const rank = input.pinnedGroups.indexOf(key);
      return rank === -1 ? Infinity : rank;
    };
    const latest = (key: string) =>
      under(key).reduce((max, session) => Math.max(max, session.lastSentAt), 0);
    return [...heads].sort((a, b) => {
      const ra = order(a);
      const rb = order(b);
      return ra === rb ? latest(b) - latest(a) : ra - rb;
    });
  };
  const addGroup = (key: string, depth: number) => {
    const sessions = under(key);
    const isOpen = input.expandedGroups.has(key);
    rows.push({
      kind: 'group',
      key: `group:${key}`,
      groupKey: key,
      title: meta.get(key)?.name ?? key.split('/').pop() ?? key,
      color: meta.get(key)?.color ?? 'slate',
      count: sessions.length,
      isOpen,
      isPinned: input.pinnedGroups.includes(key),
      depth,
      state: sessions.some(signals.isWaiting)
        ? 'waiting'
        : sessions.some(signals.isWorking)
          ? 'working'
          : null,
    });
    if (isOpen) {
      childrenOf(key).forEach(child => addGroup(child, depth + 1));
      (grouped.get(key) ?? []).forEach(session => rows.push(line(session, depth + 1)));
    }
  };

  const folders = childrenOf(level);
  if (pinned.length > 0 || folders.length > 0) {
    rows.push({ kind: 'section', key: 'pinned', title: 'Pinned' });
    pinned.forEach(session => rows.push(line(session, 0)));
    folders.forEach(key => addGroup(key, 0));
  }
  const idle = today.filter(session => !isActive(session, signals)).length;
  rows.push({
    kind: 'section',
    key: 'today',
    title: 'Today',
    ...(idle > 0 ? { clear: idle } : {}),
  });
  if (today.length === 0) {
    rows.push({ kind: 'note', key: 'today-empty', text: 'Nothing loose today.' });
  }
  today.forEach(session => rows.push(line(session, 0)));
  if (older.length > 0) {
    rows.push({
      kind: 'fold',
      key: 'older',
      count: older.length,
      isOpen: input.isOlderOpen,
    });
    if (input.isOlderOpen) {
      older.forEach(session => rows.push(line(session, 1)));
    }
  }
  return rows;
}

/**
 * What the search shows for `query`: sessions by name or folder, then Spaces.
 * Nothing until something is written — the list it covers was already there.
 */
export function search(
  query: string,
  sessions: readonly SessionSummary[],
  spaces: readonly Space[],
): { readonly sessions: SessionSummary[]; readonly spaces: Space[] } {
  const words = fold(query.trim()).split(/\s+/).filter(Boolean);
  if (words.length === 0) {
    return { sessions: [], spaces: [] };
  }
  const matches = (value: string) =>
    words.every(word => fold(value).includes(word));
  return {
    sessions: sessions
      .filter(session => matches(`${session.name} ${session.folder}`))
      .slice(0, 12),
    spaces: spaces.filter(space => matches(space.name)).slice(0, 3),
  };
}
