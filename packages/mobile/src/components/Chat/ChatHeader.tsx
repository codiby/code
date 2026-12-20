import { useMemo, useRef, useState, type ReactNode } from 'react';
import {
  Animated,
  Modal,
  PanResponder,
  Pressable,
  ScrollView,
  Text,
  View,
} from 'react-native';

import type { SessionSummary } from '../../api/types';
import type { SpacePalette } from '../../lib/spacePalette';
import type { Space } from '../../lib/spaces';
import { useInk } from '../../theme';
import { ChevronDownIcon, MoreIcon } from '../SessionList/icons';
import { SessionLine } from '../Spaces/SessionLine';
import { DOT } from '../Spaces/surfaces';
import { BackIcon } from './icons';

/** How far the title has to travel to change session. */
const SWITCH_AT = 60;
const MAX_RECENT = 8;

export interface ChatHeaderProps {
  readonly session: SessionSummary;
  readonly name: string;
  /** `waiting`, `working`… `null` while nothing is going on. */
  readonly state: 'waiting' | 'working' | null;
  /** Read aloud and shown while it is not the usual: syncing, offline. */
  readonly status: string;
  readonly space: Space | null;
  readonly palette: SpacePalette;
  readonly topInset: number;
  readonly bottomInset: number;
  /** Open sessions, the one you last wrote in first. */
  readonly recents: readonly SessionSummary[];
  readonly spaceOf: (session: SessionSummary) => Space | null;
  /** The card follows the finger while the title is dragged. */
  readonly cardX: Animated.Value;
  readonly width: number;
  readonly actions?: ReactNode;
  readonly onBack: () => void;
  readonly onOpenInfo?: () => void;
  /** `from`: the side the next conversation comes in from. */
  readonly onSwitch?: (session: SessionSummary, from: 'left' | 'right') => void;
}

/**
 * One line. The title is also how you move between conversations: tap it for
 * the recent ones, or drag it sideways to the one before, like Alt+Tab.
 */
export function ChatHeader({
  session,
  name,
  state,
  status,
  space,
  palette,
  topInset,
  bottomInset,
  recents,
  spaceOf,
  cardX,
  width,
  actions,
  onBack,
  onOpenInfo,
  onSwitch,
}: ChatHeaderProps) {
  const ink = useInk();
  const [isOpen, setIsOpen] = useState(false);
  const canSwitch = onSwitch !== undefined;

  const index = recents.findIndex(item => item.key === session.key);
  const neighbours = {
    older: recents[index + 1],
    newer: index > 0 ? recents[index - 1] : undefined,
    onSwitch,
    width,
  };
  const latest = useRef(neighbours);
  latest.current = neighbours;

  const responder = useMemo(() => {
    const settle = () =>
      Animated.spring(cardX, {
        toValue: 0,
        useNativeDriver: true,
        speed: 28,
        bounciness: 0,
      }).start();
    return PanResponder.create({
      onMoveShouldSetPanResponder: (_, { dx, dy }) =>
        latest.current.onSwitch !== undefined &&
        Math.abs(dx) > 10 &&
        Math.abs(dx) > Math.abs(dy) * 1.5,
      onPanResponderMove: (_, { dx }) => {
        const target = dx < 0 ? latest.current.older : latest.current.newer;
        // Sin nadie de ese lado, la tarjeta se resiste en vez de irse.
        cardX.setValue(target === undefined ? dx * 0.2 : dx);
      },
      onPanResponderRelease: (_, { dx }) => {
        const { older, newer, onSwitch: go, width: full } = latest.current;
        const target = dx < 0 ? older : newer;
        if (Math.abs(dx) < SWITCH_AT || target === undefined || go === undefined) {
          settle();
          return;
        }
        Animated.timing(cardX, {
          toValue: dx < 0 ? -full : full,
          duration: 140,
          useNativeDriver: true,
        }).start(() => go(target, dx < 0 ? 'right' : 'left'));
      },
      onPanResponderTerminate: settle,
    });
  }, [cardX]);

  return (
    <View
      style={{ paddingTop: topInset }}
      {...responder.panHandlers}
      className="flex-row items-center px-1 pb-0.5"
    >
      <Pressable
        accessibilityRole="button"
        accessibilityLabel="Back"
        onPress={onBack}
        className="h-10 w-10 items-center justify-center rounded-full active:bg-slate-500/15"
      >
        <BackIcon size={19} color={ink('#0f172a')} />
      </Pressable>
      <Pressable
        accessibilityRole="button"
        accessibilityLabel={`${name}, ${status}`}
        accessibilityHint={canSwitch ? 'Shows recent sessions' : undefined}
        disabled={!canSwitch}
        onPress={() => setIsOpen(true)}
        className="h-10 min-w-0 flex-1 flex-row items-center gap-1.5 active:opacity-60"
      >
        <View
          style={
            state === null
              ? { borderColor: ink('#94a3b8') }
              : { backgroundColor: DOT[state], borderColor: DOT[state] }
          }
          className="h-[7px] w-[7px] rounded-full border-[1.5px]"
        />
        <Text
          numberOfLines={1}
          className="min-w-0 shrink text-[14px] font-semibold tracking-[-0.2px] text-slate-900"
        >
          {name}
        </Text>
        {canSwitch ? <ChevronDownIcon size={14} color={ink('#64748b')} /> : null}
      </Pressable>
      {space !== null ? (
        <Text
          numberOfLines={1}
          style={{ color: palette.accentInk }}
          className="max-w-[110px] px-1.5 text-[11px]"
        >
          {space.name}
        </Text>
      ) : null}
      {actions}
      {onOpenInfo !== undefined ? (
        <Pressable
          accessibilityRole="button"
          accessibilityLabel="View session info"
          onPress={onOpenInfo}
          className="h-10 w-9 items-center justify-center rounded-full active:bg-slate-500/15"
        >
          <MoreIcon size={18} color={ink('#475569')} />
        </Pressable>
      ) : null}

      {isOpen ? (
        <Modal
          visible
          transparent
          animationType="slide"
          onRequestClose={() => setIsOpen(false)}
        >
          <Pressable
            accessibilityRole="button"
            accessibilityLabel="Close"
            onPress={() => setIsOpen(false)}
            className="flex-1 bg-black/45"
          />
          <View
            style={{ paddingBottom: bottomInset + 12 }}
            className="rounded-t-[22px] bg-dock px-2.5 pt-4"
          >
            <Text className="px-2 pb-2 text-[14px] font-semibold text-slate-900">
              Recent
            </Text>
            <ScrollView className="max-h-[420px] grow-0">
              {recents
                .filter(item => item.key !== session.key)
                .slice(0, MAX_RECENT)
                .map(item => (
                  <SessionLine
                    key={item.key}
                    session={item}
                    variant="recent"
                    space={spaceOf(item)}
                    isWorking={item.isRunning}
                    onPress={target => {
                      setIsOpen(false);
                      onSwitch?.(target, 'right');
                    }}
                  />
                ))}
            </ScrollView>
          </View>
        </Modal>
      ) : null}
    </View>
  );
}
