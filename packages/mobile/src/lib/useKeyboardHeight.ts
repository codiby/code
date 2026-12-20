import { useEffect } from 'react';
import { Keyboard } from 'react-native';
import {
  useAnimatedKeyboard,
  useDerivedValue,
  useSharedValue,
  withDelay,
  withTiming,
  type SharedValue,
} from 'react-native-reanimated';
import { useSafeAreaInsets } from 'react-native-safe-area-context';

/**
 * The keyboard's height from the bottom of the screen, navigation bar included.
 *
 * Reanimated follows the keyboard frame by frame, but it listens to the first
 * window the app had and never moves to another: when Android recreates the
 * activity while the process lives on, it reads 0 for good and the composer
 * stays under the keyboard. React Native's own events come from the window on
 * screen, so they cover that case. They start a little later on purpose: while
 * Reanimated works, its value is the one that leads.
 */
export function useKeyboardHeight(): SharedValue<number> {
  const { bottom } = useSafeAreaInsets();
  const tracked = useAnimatedKeyboard().height;
  const reported = useSharedValue(0);

  useEffect(() => {
    const show = Keyboard.addListener('keyboardDidShow', event => {
      // The event leaves the navigation bar out.
      const height = event.endCoordinates.height + bottom;
      reported.value = withDelay(90, withTiming(height, { duration: 180 }));
    });
    const hide = Keyboard.addListener('keyboardDidHide', () => {
      reported.value = withTiming(0, { duration: 160 });
    });
    return () => {
      show.remove();
      hide.remove();
    };
  }, [bottom, reported]);

  return useDerivedValue(() => Math.max(tracked.value, reported.value));
}
