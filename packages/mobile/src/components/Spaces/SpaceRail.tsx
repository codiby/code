import {
  useEffect,
  useMemo,
  useRef,
  useState,
  type ComponentRef,
} from 'react';
import { Pressable, ScrollView, StyleSheet, Text, View } from 'react-native';
import Animated, {
  interpolateColor,
  useAnimatedStyle,
  type SharedValue,
} from 'react-native-reanimated';

import { withAlpha, type SpacePalette } from '../../lib/spacePalette';
import { HUB_KEY, INBOX_KEY, type Space } from '../../lib/spaces';
import { useInk } from '../../theme';
import { AgentIcon, ChatIcon } from '../GlassTabBar';
import { InboxIcon, SlidersIcon } from './icons';
import { DOT } from './surfaces';

export type SpaceActivity = 'waiting' | 'working' | null;

const COLLAPSED = 34;
const GAP = 2;
const STEP = COLLAPSED + GAP;
const PADDING = 12;
/** Lower than a finger: `hitSlop` makes up for it. */
const HEIGHT = 28;

const styles = StyleSheet.create({
  tab: { height: HEIGHT, overflow: 'hidden' },
  // Alto fijo y ancho de sobra: se mide el nombre entero aunque la pestaña,
  // que lo recorta, esté cerrada.
  content: { height: HEIGHT, width: 400 },
  pill: {
    position: 'absolute',
    left: 0,
    top: 0,
    height: HEIGHT,
    borderRadius: HEIGHT / 2,
  },
  dot: { position: 'absolute', top: 1, right: 3 },
});

/** How open a tab is: 1 on its Space, 0 from the next one on. */
function openness(scroll: number, width: number, index: number): number {
  'worklet';
  return Math.max(0, 1 - Math.abs(scroll / width - index));
}

interface TabProps {
  readonly space: Space;
  readonly palette: SpacePalette;
  readonly index: number;
  readonly width: number;
  readonly scrollX: SharedValue<number>;
  readonly isActive: boolean;
  readonly activity: SpaceActivity;
  /** Width with the name in view. */
  readonly openWidth: number;
  readonly onPress: () => void;
  readonly onOpenWidth: (width: number) => void;
}

/**
 * Cerrada es la inicial; abierta, el nombre. El fondo no es suyo: es un solo
 * pill que viaja por debajo de todas (`Pill`).
 */
function Tab({
  space,
  palette,
  index,
  width,
  scrollX,
  isActive,
  activity,
  openWidth,
  onPress,
  onOpenWidth,
}: TabProps) {
  const ink = useInk();
  const [lead, setLead] = useState(0);
  const [label, setLabel] = useState(0);
  const isInbox = space.key === INBOX_KEY;
  /** The two that are not a project go by an icon, not an initial. */
  const Icon = isInbox ? InboxIcon : space.key === HUB_KEY ? ChatIcon : null;
  const color = isActive ? ink('#0f172a') : ink('#64748b');

  const report = useRef(onOpenWidth);
  report.current = onOpenWidth;
  useEffect(() => {
    if (lead > 0 && label > 0) {
      report.current(Math.ceil(PADDING * 2 + lead + label));
    }
  }, [lead, label]);

  const tabStyle = useAnimatedStyle(
    () => ({
      width:
        COLLAPSED +
        (openWidth - COLLAPSED) * openness(scrollX.value, width, index),
    }),
    [openWidth, width, index],
  );
  const contentStyle = useAnimatedStyle(() => {
    const rest = (COLLAPSED - lead) / 2;
    return {
      transform: [
        {
          translateX:
            rest + (PADDING - rest) * openness(scrollX.value, width, index),
        },
      ],
    };
  }, [lead, width, index]);
  // Al cuadrado: a mitad de camino los dos nombres están casi apagados y no se
  // leen uno encima del otro dentro del mismo pill.
  const labelStyle = useAnimatedStyle(
    () => ({ opacity: openness(scrollX.value, width, index) ** 2 }),
    [width, index],
  );
  const dotStyle = useAnimatedStyle(
    () => ({ opacity: 1 - openness(scrollX.value, width, index) }),
    [width, index],
  );

  return (
    <Pressable
      accessibilityRole="tab"
      accessibilityLabel={`${space.name}${
        activity === 'waiting'
          ? ', needs you'
          : activity === 'working'
            ? ', working'
            : ''
      }`}
      accessibilityHint={
        isActive && !isInbox ? 'Opens the options of this Space' : undefined
      }
      accessibilityState={{ selected: isActive }}
      hitSlop={{ top: 8, bottom: 8 }}
      onPress={onPress}
    >
      <Animated.View style={[styles.tab, tabStyle]}>
        <Animated.View
          style={[styles.content, contentStyle]}
          className="flex-row items-center"
        >
          <View onLayout={event => setLead(event.nativeEvent.layout.width)}>
            {Icon !== null ? (
              <Icon size={16} color={isActive ? palette.accentInk : color} />
            ) : (
              <Text style={{ color }} className="text-[13.5px] font-medium">
                {space.name.slice(0, 1)}
              </Text>
            )}
          </View>
          <Animated.View
            style={labelStyle}
            onLayout={event => setLabel(event.nativeEvent.layout.width)}
          >
            <Text
              numberOfLines={1}
              style={{ color }}
              className={`max-w-[190px] text-[13.5px] font-medium ${Icon !== null ? 'pl-1.5' : ''}`}
            >
              {Icon !== null ? space.name : space.name.slice(1)}
            </Text>
          </Animated.View>
        </Animated.View>
        {activity !== null ? (
          <Animated.View
            style={[styles.dot, { backgroundColor: DOT[activity] }, dotStyle]}
            className="h-1.5 w-1.5 rounded-full"
          />
        ) : null}
      </Animated.View>
    </Pressable>
  );
}

/**
 * The one pill. It keeps its size and travels with the swipe; only its width
 * eases from one name's to the next. Closed tabs all measure the same, so tab
 * `n` always rests at `n` steps from the left.
 */
function Pill({
  widths,
  colors,
  width,
  scrollX,
}: {
  readonly widths: readonly number[];
  readonly colors: readonly string[];
  readonly width: number;
  readonly scrollX: SharedValue<number>;
}) {
  const style = useAnimatedStyle(() => {
    const last = widths.length - 1;
    const at = Math.max(0, Math.min(last, scrollX.value / width));
    const from = Math.floor(at);
    const to = Math.min(last, from + 1);
    const part = at - from;
    return {
      width: widths[from]! + (widths[to]! - widths[from]!) * part,
      transform: [{ translateX: at * STEP }],
      backgroundColor:
        from === to
          ? colors[from]!
          : interpolateColor(part, [0, 1], [colors[from]!, colors[to]!]),
    };
  }, [widths, colors, width]);
  return <Animated.View pointerEvents="none" style={[styles.pill, style]} />;
}

export interface SpaceRailProps {
  readonly spaces: readonly Space[];
  readonly palettes: readonly SpacePalette[];
  readonly activity: Readonly<Record<string, SpaceActivity>>;
  readonly current: number;
  readonly width: number;
  readonly scrollX: SharedValue<number>;
  readonly isAgentOnline: boolean;
  readonly onSelect: (index: number) => void;
  readonly onOpenAgent: () => void;
  readonly onOpenSettings: () => void;
}

/** The whole header: the Spaces, and the two screens that are not one. */
export function SpaceRail({
  spaces,
  palettes,
  activity,
  current,
  width,
  scrollX,
  isAgentOnline,
  onSelect,
  onOpenAgent,
  onOpenSettings,
}: SpaceRailProps) {
  const ink = useInk();
  const scroller = useRef<ComponentRef<typeof ScrollView>>(null);
  const railWidth = useRef(0);
  /** Space key → width of its tab with the name in view. */
  const [openWidths, setOpenWidths] = useState<Readonly<Record<string, number>>>({});
  const widths = useMemo(
    () => spaces.map(space => openWidths[space.key] ?? COLLAPSED),
    [spaces, openWidths],
  );
  const colors = useMemo(
    () => palettes.map(palette => withAlpha(palette.accent, 0.24)),
    [palettes],
  );

  // Con muchos proyectos la fila no cabe: el abierto se deja siempre a la vista.
  const openWidth = widths[current] ?? COLLAPSED;
  useEffect(() => {
    const center = current * STEP + openWidth / 2 - railWidth.current / 2;
    scroller.current?.scrollTo({ x: Math.max(0, center), animated: true });
  }, [current, openWidth]);

  return (
    <View className="h-10 flex-row items-center pl-2.5 pr-1.5">
      <ScrollView
        ref={scroller}
        horizontal
        showsHorizontalScrollIndicator={false}
        accessibilityRole="tablist"
        onLayout={event => {
          railWidth.current = event.nativeEvent.layout.width;
        }}
        className="flex-1"
        contentContainerClassName="items-center pr-2"
      >
        <View style={{ gap: GAP }} className="flex-row">
          <Pill widths={widths} colors={colors} width={width} scrollX={scrollX} />
          {spaces.map((space, index) => (
            <Tab
              key={space.key}
              space={space}
              palette={palettes[index]!}
              index={index}
              width={width}
              scrollX={scrollX}
              isActive={index === current}
              activity={activity[space.key] ?? null}
              openWidth={widths[index]!}
              onPress={() => onSelect(index)}
              onOpenWidth={value =>
                setOpenWidths(known =>
                  known[space.key] === value
                    ? known
                    : { ...known, [space.key]: value },
                )
              }
            />
          ))}
        </View>
      </ScrollView>
      <Pressable
        accessibilityRole="button"
        accessibilityLabel={isAgentOnline ? 'Agent, online' : 'Agent'}
        onPress={onOpenAgent}
        className="h-10 w-10 items-center justify-center rounded-full active:bg-slate-500/15"
      >
        <AgentIcon size={17} color={ink('#64748b')} />
        {isAgentOnline ? (
          <View
            style={{ backgroundColor: DOT.working }}
            className="absolute right-[7px] top-2 h-1.5 w-1.5 rounded-full"
          />
        ) : null}
      </Pressable>
      <Pressable
        accessibilityRole="button"
        accessibilityLabel="Settings"
        onPress={onOpenSettings}
        className="h-10 w-10 items-center justify-center rounded-full active:bg-slate-500/15"
      >
        <SlidersIcon size={17} color={ink('#64748b')} />
      </Pressable>
    </View>
  );
}
