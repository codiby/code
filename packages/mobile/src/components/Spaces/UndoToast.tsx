import { useEffect, useRef } from 'react';
import { Pressable, Text } from 'react-native';
import Animated, { FadeInDown, FadeOutDown } from 'react-native-reanimated';

import { useIsDark } from '../../theme';
import { surfaces } from './surfaces';

const VISIBLE_MS = 6_000;

export function UndoToast({
  text,
  accent,
  bottomInset,
  onUndo,
  onGone,
}: {
  readonly text: string;
  readonly accent: string;
  readonly bottomInset: number;
  readonly onUndo: () => void;
  readonly onGone: () => void;
}) {
  const surface = surfaces(useIsDark());
  const gone = useRef(onGone);
  gone.current = onGone;
  useEffect(() => {
    const timer = setTimeout(() => gone.current(), VISIBLE_MS);
    return () => clearTimeout(timer);
  }, [text]);
  return (
    <Animated.View
      entering={FadeInDown.duration(180)}
      exiting={FadeOutDown.duration(140)}
      accessibilityLiveRegion="polite"
      style={{ bottom: bottomInset + 22, borderColor: surface.edge }}
      className="absolute left-2.5 right-[84px] h-11 flex-row items-center rounded-[22px] border bg-dock pl-4"
    >
      <Text className="flex-1 text-[12.5px] text-slate-900">{text}</Text>
      <Pressable
        accessibilityRole="button"
        onPress={onUndo}
        className="h-full justify-center px-4 active:opacity-60"
      >
        <Text style={{ color: accent }} className="text-[12.5px] font-semibold">
          Undo
        </Text>
      </Pressable>
    </Animated.View>
  );
}
