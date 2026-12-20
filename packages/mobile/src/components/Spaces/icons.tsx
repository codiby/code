import Svg, { Circle, Path } from 'react-native-svg';

import type { TabIconProps } from '../GlassTabBar';

/** Trazos de Lucide (ISC), como los del resto de la app. */
function Stroke({
  size,
  color,
  children,
}: TabIconProps & { children: React.ReactNode }) {
  return (
    <Svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke={color}
      strokeWidth={1.8}
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      {children}
    </Svg>
  );
}

export function InboxIcon(props: TabIconProps) {
  return (
    <Stroke {...props}>
      <Path d="M22 12h-6l-2 3h-4l-2-3H2" />
      <Path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z" />
    </Stroke>
  );
}

export function FolderIcon(props: TabIconProps) {
  return (
    <Stroke {...props}>
      <Path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z" />
    </Stroke>
  );
}

export function ClockIcon(props: TabIconProps) {
  return (
    <Stroke {...props}>
      <Circle cx={12} cy={12} r={10} />
      <Path d="M12 6v6l4 2" />
    </Stroke>
  );
}

export function ChevronRightIcon(props: TabIconProps) {
  return (
    <Stroke {...props}>
      <Path d="m9 18 6-6-6-6" />
    </Stroke>
  );
}

/** `settings-2`: two sliders, quieter than a gear next to the Spaces. */
export function SlidersIcon(props: TabIconProps) {
  return (
    <Stroke {...props}>
      <Path d="M20 7h-9M14 17H5" />
      <Circle cx={17} cy={17} r={3} />
      <Circle cx={7} cy={7} r={3} />
    </Stroke>
  );
}
