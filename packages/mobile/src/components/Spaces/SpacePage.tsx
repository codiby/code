import { useMemo } from 'react';
import { FlatList, Pressable, Text, View } from 'react-native';
import { Gesture, GestureDetector } from 'react-native-gesture-handler';
import {
  runOnJS,
  useSharedValue,
  withTiming,
  type SharedValue,
} from 'react-native-reanimated';
import type { ReactElement } from 'react';

import { colorHex } from '../../config/servers';
import type { Row } from '../../lib/spaces';
import { useInk, useIsDark } from '../../theme';
import { PinIcon } from '../SessionList/icons';
import { ChevronRightIcon, ClockIcon, FolderIcon } from './icons';
import { PULL_TO_SEARCH } from './SearchBar';
import { DOT, surfaces } from './surfaces';

export interface SpacePageProps {
  readonly rows: readonly Row[];
  readonly width: number;
  readonly renderSession: (
    row: Extract<Row, { kind: 'session' }>,
  ) => ReactElement;
  readonly onToggleGroup: (key: string) => void;
  readonly onPinGroup: (key: string) => void;
  readonly onToggleFold: (key: 'older' | 'archived') => void;
  readonly onClear: () => void;
  /** How far the list is being pulled down past its start. */
  readonly pull: SharedValue<number>;
  readonly canPull: boolean;
  /** Pulled far enough and let go. */
  readonly onPulled: () => void;
  readonly empty: string;
  /** Free space after the last row, for what floats over the list. */
  readonly bottomSpace: number;
}

/** Los nombres de color de los grupos del escritorio, que son más que los de host. */
const GROUP_COLORS: Record<string, string> = {
  green: '#15803d',
  violet: '#7c3aed',
  pink: '#be185d',
  amber: '#b45309',
  red: '#be123c',
  blue: '#1d4ed8',
  cyan: '#0e7490',
  slate: '#64748b',
};

const keyOf = (row: Row) => `${row.kind}:${row.key}`;

export function SpacePage({
  rows,
  width,
  renderSession,
  onToggleGroup,
  onPinGroup,
  onToggleFold,
  onClear,
  pull,
  canPull,
  onPulled,
  empty,
  bottomSpace,
}: SpacePageProps) {
  const ink = useInk();
  const surface = surfaces(useIsDark());

  const offset = useSharedValue(0);
  const fromStart = useSharedValue(false);
  // Junto al desplazamiento nativo y no en su lugar: solo cuenta si el dedo
  // bajó con la lista ya en su inicio.
  const gesture = useMemo(
    () =>
      Gesture.Simultaneous(
        Gesture.Pan()
          .enabled(canPull)
          .activeOffsetY(12)
          .failOffsetX([-16, 16])
          .onBegin(() => {
            fromStart.value = offset.value <= 0;
          })
          .onUpdate(event => {
            if (fromStart.value) {
              pull.value = Math.max(0, event.translationY);
            }
          })
          .onEnd(() => {
            if (fromStart.value && pull.value >= PULL_TO_SEARCH) {
              runOnJS(onPulled)();
            }
          })
          .onFinalize(() => {
            pull.value = withTiming(0, { duration: 160 });
          }),
        Gesture.Native(),
      ),
    [canPull, fromStart, offset, pull, onPulled],
  );

  const render = (row: Row, index: number): ReactElement => {
    switch (row.kind) {
      case 'session':
        return renderSession(row);
      case 'section':
        return (
          <View
            className={`min-h-[30px] flex-row items-center gap-2 px-1.5 ${
              index > 0 ? 'mt-3' : ''
            }`}
          >
            <Text
              accessibilityRole="header"
              className="text-[11px] font-medium text-slate-500"
            >
              {row.title}
            </Text>
            <View
              style={{ backgroundColor: surface.divider }}
              className="h-px flex-1"
            />
            {row.clear !== undefined ? (
              <Pressable
                accessibilityRole="button"
                accessibilityLabel={`Archive ${row.clear} idle ${
                  row.clear === 1 ? 'session' : 'sessions'
                }`}
                hitSlop={10}
                onPress={onClear}
                className="active:opacity-60"
              >
                <Text className="text-[11px] font-medium text-slate-600">
                  Clear
                </Text>
              </Pressable>
            ) : null}
          </View>
        );
      case 'group':
        return (
          <Pressable
            accessibilityRole="button"
            accessibilityLabel={`${row.title}, ${row.count} ${
              row.count === 1 ? 'session' : 'sessions'
            }${row.isPinned ? ', pinned' : ''}`}
            accessibilityState={{ expanded: row.isOpen }}
            accessibilityHint={
              row.isPinned ? 'Long-press to unpin' : 'Long-press to pin'
            }
            onPress={() => onToggleGroup(row.groupKey)}
            onLongPress={() => onPinGroup(row.groupKey)}
            delayLongPress={350}
            style={{ marginLeft: row.depth * 18 }}
            className="min-h-11 flex-row items-center gap-2.5 rounded-xl px-1.5 py-2 active:bg-slate-500/15"
          >
            <FolderIcon
              size={16}
              color={ink(GROUP_COLORS[row.color] ?? colorHex(row.color))}
            />
            <Text
              numberOfLines={1}
              className="min-w-0 shrink text-[13.5px] font-medium text-slate-900"
            >
              {row.title}
            </Text>
            {row.isPinned ? <PinIcon size={11} color={ink('#64748b')} /> : null}
            <View className="flex-1" />
            {row.state !== null ? (
              <View
                style={{ backgroundColor: DOT[row.state] }}
                className="h-1.5 w-1.5 rounded-full"
              />
            ) : null}
            <Text className="text-[10.5px] text-slate-500">{row.count}</Text>
            <View className={row.isOpen ? 'rotate-90' : ''}>
              <ChevronRightIcon size={13} color={ink('#64748b')} />
            </View>
          </Pressable>
        );
      case 'fold': {
        const label =
          row.key === 'older'
            ? `${row.count} older, untouched for a day or more`
            : row.count === null
            ? 'Archived'
            : `${row.count} archived`;
        return (
          <Pressable
            accessibilityRole="button"
            accessibilityLabel={label}
            accessibilityState={{ expanded: row.isOpen }}
            onPress={() => onToggleFold(row.key)}
            className="min-h-11 flex-row items-center gap-2.5 rounded-xl px-1.5 py-2 active:bg-slate-500/15"
          >
            <ClockIcon size={14} color={ink('#64748b')} />
            <Text className="flex-1 text-[11.5px] text-slate-600">{label}</Text>
            <View className={row.isOpen ? 'rotate-90' : ''}>
              <ChevronRightIcon size={13} color={ink('#64748b')} />
            </View>
          </Pressable>
        );
      }
      default:
        return (
          <Text className="px-2 py-2 text-[11.5px] text-slate-500">
            {row.text}
          </Text>
        );
    }
  };

  return (
    <GestureDetector gesture={gesture}>
      <FlatList
        data={rows as Row[]}
        keyExtractor={keyOf}
        renderItem={({ item, index }) => render(item, index)}
        style={{ width }}
        contentContainerClassName="grow px-2.5"
        contentContainerStyle={{ paddingBottom: bottomSpace }}
        onScroll={event => {
          offset.value = event.nativeEvent.contentOffset.y;
        }}
        scrollEventThrottle={16}
        keyboardShouldPersistTaps="handled"
        ListEmptyComponent={
          <Text className="px-6 py-16 text-center text-sm text-slate-500">
            {empty}
          </Text>
        }
      />
    </GestureDetector>
  );
}
