import { StyleSheet } from 'react-native';
import Animated, {
  useAnimatedStyle,
  type SharedValue,
} from 'react-native-reanimated';

import type { SpacePalette } from '../../lib/spacePalette';

const gradient = (palette: SpacePalette) =>
  `linear-gradient(155deg, ${palette.from} 0%, ${palette.to} 78%)`;

function Layer({
  palette,
  index,
  width,
  scrollX,
}: {
  readonly palette: SpacePalette;
  readonly index: number;
  readonly width: number;
  readonly scrollX: SharedValue<number>;
}) {
  // Cada capa tapa a la anterior conforme entra: con dos a media opacidad el
  // fondo se transparentaba y el color se apagaba a mitad del gesto.
  const style = useAnimatedStyle(() => ({
    opacity:
      index === 0
        ? 1
        : Math.max(0, Math.min(1, scrollX.value / width - (index - 1))),
  }));
  return (
    <Animated.View
      pointerEvents="none"
      style={[StyleSheet.absoluteFill, { backgroundImage: gradient(palette) }, style]}
    />
  );
}

/** The colour of the Space on screen; halfway through a swipe, half of each. */
export function SpaceBackdrop({
  palettes,
  width,
  scrollX,
}: {
  readonly palettes: readonly SpacePalette[];
  readonly width: number;
  readonly scrollX: SharedValue<number>;
}) {
  return (
    <>
      {palettes.map((palette, index) => (
        <Layer
          key={index}
          palette={palette}
          index={index}
          width={width}
          scrollX={scrollX}
        />
      ))}
    </>
  );
}
