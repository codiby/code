import { Pressable } from 'react-native';
import Animated, {
  interpolateColor,
  useAnimatedStyle,
  type SharedValue,
} from 'react-native-reanimated';

import { ChatIcon } from '../GlassTabBar';

/** Diameter plus its margin: what a list leaves free at the end. */
export const HUB_BUTTON_CLEARANCE = 84;

const SHADOW = { boxShadow: '0px 6px 16px rgba(0, 0, 0, 0.28)' } as const;

/** The one thing always within thumb reach: talk to the hub. */
export function HubButton({
  colors,
  width,
  scrollX,
  bottomInset,
  onPress,
}: {
  /** One per Space: the deep tones, dark enough for a white icon. */
  readonly colors: readonly string[];
  readonly width: number;
  readonly scrollX: SharedValue<number>;
  readonly bottomInset: number;
  readonly onPress: () => void;
}) {
  // `interpolateColor` necesita dos puntos; con un solo Space se repite.
  const range = colors.length > 1 ? [...colors] : [colors[0]!, colors[0]!];
  const stops = range.map((_, index) => index);
  const style = useAnimatedStyle(() => ({
    backgroundColor: interpolateColor(scrollX.value / width, stops, range),
  }));
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel="Chat with the hub"
      onPress={onPress}
      style={{ bottom: bottomInset + 16 }}
      className="absolute right-4 active:opacity-80"
    >
      <Animated.View
        style={[SHADOW, style]}
        className="h-14 w-14 items-center justify-center rounded-full"
      >
        <ChatIcon size={23} color="#ffffff" />
      </Animated.View>
    </Pressable>
  );
}
