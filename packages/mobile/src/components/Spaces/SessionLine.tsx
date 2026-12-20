import { memo } from 'react';
import { Pressable, Text, View } from 'react-native';

import type { SessionSummary } from '../../api/types';
import { formatAge } from '../../lib/format';
import { paletteFor, withAlpha } from '../../lib/spacePalette';
import type { Row, Space } from '../../lib/spaces';
import { useIsDark } from '../../theme';
import { DOT, surfaces } from './surfaces';

export interface SessionLineProps {
  readonly session: SessionSummary;
  readonly variant: Extract<Row, { kind: 'session' }>['variant'];
  readonly depth?: number;
  /** Where it belongs; named on the rows that mix Spaces. */
  readonly space: Space | null;
  /** Tool waiting for your approval. */
  readonly pendingTool?: string | null;
  readonly isWorking?: boolean;
  /** Tool running right now, when known. */
  readonly activity?: string | null;
  readonly isUnread?: boolean;
  readonly draft?: string;
  /** Last readable message, when your own is not known. */
  readonly preview?: string;
  /** Its machine, named only where the list mixes several. */
  readonly serverName?: string | null;
  readonly isOffline?: boolean;
  readonly isSelected?: boolean;
  readonly onPress: (session: SessionSummary) => void;
  readonly onLongPress?: (session: SessionSummary) => void;
}

/**
 * A session in any list. The second line has to be earned: something is
 * happening, you left a draft, or —in the Inbox— what you last asked.
 */
export const SessionLine = memo(function SessionLineView({
  session,
  variant,
  depth = 0,
  space,
  pendingTool = null,
  isWorking = false,
  activity = null,
  isUnread = false,
  draft,
  preview,
  serverName = null,
  isOffline = false,
  isSelected = false,
  onPress,
  onLongPress,
}: SessionLineProps) {
  const dark = useIsDark();
  const surface = surfaces(dark);
  const palette = paletteFor(space?.swatch ?? null, dark);
  const isWaiting = !isOffline && pendingTool !== null;
  const isInbox = variant !== 'line';
  const isLatest = variant === 'latest';

  const status = isOffline
    ? `Can't reach ${serverName ?? 'the host'}`
    : isWaiting
      ? `Needs permission · ${pendingTool}`
      : isWorking
        ? activity !== null
          ? `Working · ${activity}`
          : 'Working…'
        : null;
  const hasDraft = draft !== undefined && draft.trim().length > 0;
  const said = hasDraft
    ? `Draft: ${draft.replace(/\s+/g, ' ').trim()}`
    : session.lastSentText
      ? `You: ${session.lastSentText}`
      : preview ?? null;
  const second = isInbox
    ? variant === 'need'
      ? status
      : said ?? status
    : status ?? (hasDraft || isUnread ? (hasDraft ? said : preview ?? null) : null);
  const isQuiet =
    !isInbox && !isWaiting && !isWorking && !isUnread && !hasDraft;

  const dot = isWaiting
    ? { backgroundColor: DOT.waiting, borderColor: DOT.waiting }
    : isOffline
      ? { borderColor: surface.edge }
      : isWorking || isUnread
        ? { backgroundColor: DOT.working, borderColor: DOT.working }
        : { borderColor: withAlpha('#8c8c97', 0.7) };

  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={`Session ${session.name}${
        isWaiting
          ? ', needs permission'
          : isWorking
            ? ', working'
            : isUnread
              ? ', unread'
              : ''
      }`}
      accessibilityState={{ selected: isSelected }}
      accessibilityHint={onLongPress ? 'Long-press for more actions' : undefined}
      onPress={() => onPress(session)}
      onLongPress={onLongPress ? () => onLongPress(session) : undefined}
      delayLongPress={350}
      style={[
        { marginLeft: depth * 18 },
        isLatest
          ? {
              backgroundColor: surface.tile,
              borderColor: withAlpha(palette.accent, 0.34),
            }
          : null,
        isSelected ? { backgroundColor: surface.press } : null,
      ]}
      className={
        isLatest
          ? 'mb-2 mt-1 flex-row gap-2.5 rounded-[15px] border px-3 py-3 active:opacity-70'
          : 'min-h-11 flex-row items-center gap-2.5 rounded-xl px-2 py-2 active:bg-slate-500/15'
      }
    >
      <View
        style={dot}
        className={`h-[7px] w-[7px] rounded-full border-[1.5px] ${isLatest ? 'mt-[6px]' : ''}`}
      />
      <View className="min-w-0 flex-1">
        <Text
          numberOfLines={1}
          className={`tracking-[-0.1px] ${isLatest ? 'text-[14.5px] font-medium' : 'text-[13.5px]'} ${
            isUnread ? 'font-semibold' : ''
          } ${
            isOffline
              ? 'text-slate-500'
              : isQuiet
                ? 'text-slate-700'
                : 'text-slate-900'
          }`}
        >
          {session.name}
        </Text>
        {second !== null && second.length > 0 ? (
          <Text
            numberOfLines={isLatest ? 2 : 1}
            className={`mt-0.5 leading-4 ${isLatest ? 'text-[12.5px] text-slate-700' : 'text-[11.5px]'} ${
              second === status && isWaiting
                ? 'text-amber-700'
                : isLatest
                  ? ''
                  : 'text-slate-600'
            }`}
          >
            {second}
          </Text>
        ) : null}
        {isLatest && status !== null && second !== status ? (
          <Text numberOfLines={1} className="mt-1 text-[11.5px] text-slate-600">
            {status}
          </Text>
        ) : null}
      </View>
      <View className="shrink-0 items-end">
        <Text className="text-[10.5px] text-slate-500">
          {!isInbox && serverName !== null && !isOffline ? `${serverName} · ` : ''}
          {formatAge(variant === 'need' ? session.updatedAt : session.lastSentAt)}
        </Text>
        {isInbox && space !== null ? (
          <Text
            numberOfLines={1}
            style={{ color: palette.accentInk }}
            className="max-w-[110px] text-[11px]"
          >
            {space.name}
          </Text>
        ) : null}
      </View>
    </Pressable>
  );
});
