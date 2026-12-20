import { useEffect } from 'react';
import { Pressable, Text, TextInput, View } from 'react-native';
import Animated, {
  useAnimatedStyle,
  useSharedValue,
  withTiming,
  type SharedValue,
} from 'react-native-reanimated';

import { useInk, useIsDark } from '../../theme';
import { SearchIcon } from '../SessionList/icons';
import { surfaces } from './surfaces';

const HEIGHT = 50;
/** The bar trails the finger, so the pull feels like it weighs something. */
const DRAG = 0.6;
/** How far to pull for the search to open on release: the bar is all out. */
export const PULL_TO_SEARCH = HEIGHT / DRAG;

export interface SearchBarProps {
  readonly pull: SharedValue<number>;
  readonly isOpen: boolean;
  readonly query: string;
  readonly onChange: (query: string) => void;
  readonly onSubmit: () => void;
  readonly onClose: () => void;
}

/**
 * The search field the pull uncovers, like Telegram's. Letting go leaves it
 * right there, focused; only the list under it gives way to the results.
 */
export function SearchBar({
  pull,
  isOpen,
  query,
  onChange,
  onSubmit,
  onClose,
}: SearchBarProps) {
  const ink = useInk();
  const surface = surfaces(useIsDark());
  const open = useSharedValue(0);
  useEffect(() => {
    // Al abrir ya está toda fuera: animarla la haría encogerse y volver.
    open.value = isOpen ? 1 : withTiming(0, { duration: 160 });
  }, [isOpen, open]);
  const style = useAnimatedStyle(() => {
    const height = Math.max(
      open.value * HEIGHT,
      Math.min(HEIGHT, pull.value * DRAG),
    );
    return { height, opacity: height / HEIGHT };
  });

  return (
    <Animated.View
      style={style}
      pointerEvents={isOpen ? 'auto' : 'none'}
      accessibilityElementsHidden={!isOpen}
      importantForAccessibility={isOpen ? 'auto' : 'no-hide-descendants'}
      className="flex-row items-end overflow-hidden px-2.5 pb-1"
    >
      <View
        style={{ backgroundColor: surface.tile, borderColor: surface.edge }}
        className="h-[42px] flex-1 flex-row items-center gap-2.5 rounded-[21px] border pl-4 pr-3"
      >
        <SearchIcon size={16} color={ink('#64748b')} />
        {isOpen ? (
          <TextInput
            value={query}
            onChangeText={onChange}
            autoFocus
            autoCorrect={false}
            placeholder="Jump or run…"
            placeholderTextColor={ink('#64748b')}
            accessibilityLabel="Jump or run"
            returnKeyType="go"
            onSubmitEditing={onSubmit}
            className="h-full flex-1 p-0 text-[13.5px] text-slate-900"
          />
        ) : (
          <Text className="flex-1 text-[13.5px] text-slate-600">
            Jump or run…
          </Text>
        )}
      </View>
      {isOpen ? (
        <Pressable
          accessibilityRole="button"
          accessibilityLabel="Close search"
          onPress={onClose}
          className="h-[42px] justify-center pl-3 pr-1.5 active:opacity-60"
        >
          <Text className="text-[13.5px] font-medium text-slate-600">
            Cancel
          </Text>
        </Pressable>
      ) : null}
    </Animated.View>
  );
}
