import type { ProjectDef, TabGroup } from '../src/api/preferences';
import type { SessionSummary } from '../src/api/types';
import { ownText } from '../src/lib/ownText';
import { withReplies } from '../src/lib/messageReply';
import { formatAge } from '../src/lib/format';
import {
  buildSpaces,
  clearable,
  inboxRows,
  INBOX_KEY,
  HUB_KEY,
  NO_PROJECT_KEY,
  projectOf,
  spaceRows,
  type Row,
  type Signals,
  type SpaceInput,
} from '../src/lib/spaces';

jest.mock('@react-native-async-storage/async-storage', () => ({
  getItem: jest.fn(async () => null),
  setItem: jest.fn(async () => undefined),
}));
import { isUnread } from '../src/lib/seen';

const HOUR = 3_600_000;
const NOW = 1_800_000_000_000;

const session = (id: string, hoursAgo: number, more: Partial<SessionSummary> = {}) =>
  ({
    id,
    key: `mac:${id}`,
    serverId: 'mac',
    name: id,
    cwd: '/src/app',
    folder: 'app',
    updatedAt: NOW - hoursAgo * HOUR,
    lastSentAt: NOW - hoursAgo * HOUR,
    isOpen: true,
    isRunning: false,
    provider: 'claude',
    ...more,
  }) as SessionSummary;

const only = (...ids: string[]) => (item: SessionSummary) => ids.includes(item.id);
const signals = (more: Partial<Signals> = {}): Signals => ({
  isWaiting: only(),
  isWorking: only(),
  isUnread: only(),
  hasDraft: only(),
  ...more,
});
/** `Pinned` / `  name` — the list as it reads on screen. */
const read = (rows: Row[]) =>
  rows.map(row =>
    row.kind === 'section'
      ? `# ${row.title}${row.clear ? ` (clear ${row.clear})` : ''}`
      : row.kind === 'session'
        ? `${'  '.repeat(row.depth)}${row.session.id}${row.variant === 'line' ? '' : ` [${row.variant}]`}`
        : row.kind === 'group'
          ? `${'  '.repeat(row.depth)}${row.title}/ ${row.count}${row.state ? ` ${row.state}` : ''}`
          : row.kind === 'fold'
            ? `+ ${row.count} ${row.key}`
            : `(${row.text})`,
  );

test('the Inbox lists each session once: waiting first, then where you last wrote', () => {
  const rows = inboxRows(
    [
      // Its agent just spoke, but you wrote there hours ago.
      session('busy', 5, { updatedAt: NOW }),
      session('mine', 1),
      session('blocked', 0.1),
    ],
    signals({ isWaiting: only('blocked') }),
    undefined,
    { now: NOW },
  );
  expect(read(rows)).toEqual([
    '# Needs you',
    'blocked [need]',
    '# Continue',
    'mine [latest]',
    'busy [recent]',
  ]);
});

test('the Inbox folds what you have not written in for a day', () => {
  const all = [
    session('today', 3),
    session('old', 30),
    session('older', 90),
    session('old-unread', 50),
  ];
  const live = signals({ isUnread: only('old-unread') });
  const list = (isOlderOpen: boolean, from = all) =>
    read(inboxRows(from, live, undefined, { isOlderOpen, now: NOW }));
  expect(list(false)).toEqual([
    '# Continue',
    'today [latest]',
    'old-unread [recent]',
    '+ 2 older',
  ]);
  expect(list(true).slice(-2)).toEqual(['old [recent]', 'older [recent]']);
  // After a few days away there is still something to go back to.
  expect(list(false, [session('old', 30), session('older', 90)])).toEqual([
    '# Continue',
    'old [latest]',
    '+ 1 older',
  ]);
});

test('a temporary chat stays out of Continue, but still asks when it needs you', () => {
  const chats = [session('work', 2), session('talk', 1), session('asking', 3)];
  const rows = inboxRows(
    chats,
    signals({ isWaiting: only('asking') }),
    only('talk', 'asking'),
    { now: NOW },
  );
  expect(read(rows)).toEqual(['# Needs you', 'asking [need]', '# Continue', 'work [latest]']);
});

test('the Hub is the last Space, and only there while it has chats', () => {
  const keys = (used: string[]) =>
    buildSpaces([], new Set(used), {}, INBOX_KEY).map(item => item.key);
  expect(keys([HUB_KEY, NO_PROJECT_KEY])).toEqual([INBOX_KEY, NO_PROJECT_KEY, HUB_KEY]);
  expect(keys([NO_PROJECT_KEY])).toEqual([INBOX_KEY, NO_PROJECT_KEY]);
});

test('without anything waiting the Inbox starts at Continue', () => {
  expect(read(inboxRows([session('a', 1)], signals(), undefined, { now: NOW }))[0]).toBe('# Continue');
  expect(inboxRows([], signals())).toEqual([]);
});

const group = (id: string, parentId: string | null = null): TabGroup => ({
  id,
  name: id.split('/').pop()!,
  color: 'green',
  parentId,
});
const input = (more: Partial<SpaceInput>): SpaceInput => ({
  sessions: [],
  groups: [],
  groupBySession: {},
  pinnedIds: [],
  pinnedGroups: [],
  expandedGroups: new Set(),
  isOlderOpen: false,
  now: NOW,
  ...more,
});

test('a Space reads pinned, folders, today and then what went quiet', () => {
  const data = input({
    sessions: [
      session('pin-old', 90),
      session('pin-new', 90),
      session('review', 2),
      session('deep', 3),
      session('today', 4),
      session('idle', 5),
      session('old', 40),
      session('old-draft', 50),
    ],
    groups: [group('team'), group('team/sub', 'team')],
    groupBySession: { 'mac:review': 'team', 'mac:deep': 'team/sub' },
    pinnedIds: ['mac:pin-old', 'mac:pin-new'],
    expandedGroups: new Set(['team', 'team/sub']),
  });
  const live = signals({
    isWorking: only('today', 'deep'),
    hasDraft: only('old-draft'),
  });
  expect(read(spaceRows(data, live))).toEqual([
    '# Pinned',
    'pin-new',
    'pin-old',
    'team/ 2 working',
    '  sub/ 1 working',
    '    deep',
    '  review',
    '# Today (clear 1)',
    'today',
    'idle',
    // A draft keeps it in sight however old it is.
    'old-draft',
    '+ 1 older',
  ]);
  // Clear never touches what is working, has a draft, or is folded away.
  expect(clearable(data, live).map(item => item.id)).toEqual(['idle']);
});

test('a Space that lives whole in one group reads by its subgroups', () => {
  const rows = spaceRows(
    input({
      sessions: [session('a', 1), session('b', 2)],
      groups: [group('up'), group('up/qa', 'up'), group('up/dev', 'up')],
      groupBySession: { 'mac:a': 'up/qa', 'mac:b': 'up/dev' },
    }),
    signals(),
  );
  expect(read(rows).slice(0, 3)).toEqual(['# Pinned', 'qa/ 1', 'dev/ 1']);
});

const project = (id: string, path: string, hostId: string, color = 'blue'): ProjectDef => ({
  id,
  name: id,
  color,
  folders: [{ path, hostId }],
  updatedAt: 1,
});

test('a project is its folders on their machine; the innermost one wins', () => {
  const defs = [project('home', '/src', 'h1'), project('app', '/src/app', 'h1')];
  expect(projectOf('/src/app/pkg', 'h1', defs)).toBe('app');
  expect(projectOf('/src/apple', 'h1', defs)).toBe('home');
  expect(projectOf('/src/app', 'h2', defs)).toBeNull();
});

test('Spaces start at the Inbox and skip empty projects, except the open one', () => {
  const defs = [
    project('zeta', '/z', 'h'),
    project('alpha', '/a', 'h', ''),
    project('empty', '/e', 'h'),
  ];
  const used = new Set(['zeta', 'alpha', NO_PROJECT_KEY]);
  const keys = (current: string) =>
    buildSpaces(defs, used, { zeta: 'rose' }, current).map(item => item.key);
  expect(keys(INBOX_KEY)).toEqual([INBOX_KEY, 'alpha', 'zeta', NO_PROJECT_KEY]);
  expect(keys('empty')).toContain('empty');
  const built = buildSpaces(defs, used, { zeta: 'rose' }, INBOX_KEY);
  // The colour picked on the phone wins; a project without one still gets one.
  expect(built.map(item => item.swatch)).toEqual([null, 'violet', 'rose', 'slate']);
});

test('unread is the agent talking after your last message and your last look', () => {
  const seen = { since: 100, at: { k: 300 } };
  const at = (key: string, updatedAt: number, lastSentAt = 0) =>
    isUnread(seen, { key, updatedAt, lastSentAt });
  expect(at('k', 301)).toBe(true);
  expect(at('k', 300)).toBe(false);
  expect(at('k', 301, 301)).toBe(false);
  expect(at('other', 90)).toBe(false);
  expect(at('other', 110)).toBe(true);
});

test('your message reads without the quotes around it', () => {
  const quote = { id: 'm', role: 'assistant' as const, text: 'q'.repeat(400) };
  const sent = withReplies('fix\n  this', [quote]);
  expect(ownText(sent)).toBe('fix this');
  // The bridge keeps only the start: a cut quote says nothing.
  expect(ownText(sent.slice(0, 300))).toBe('');
});

test('ages are short', () => {
  expect([0.5, 12, 180, 60 * 24 * 2].map(m => formatAge(NOW - m * 60_000, NOW))).toEqual([
    'now',
    '12m',
    '3h',
    '2d',
  ]);
});
