import Svg, { Path, Rect } from 'react-native-svg';

interface IconProps {
  readonly size?: number;
  readonly color: string;
}

const line = { fill: 'none', strokeLinecap: 'round', strokeLinejoin: 'round' } as const;

export function KeyboardIcon({ size = 18, color }: IconProps) {
  return (
    <Svg width={size} height={size} viewBox="0 0 24 24">
      <Rect x={2.5} y={6} width={19} height={12} rx={2} stroke={color} strokeWidth={1.8} {...line} />
      <Path d="M6 10h.01M9.5 10h.01M13 10h.01M16.5 10h.01M7 14h10" stroke={color} strokeWidth={1.8} {...line} />
    </Svg>
  );
}

export function MicIcon({ size = 17, color }: IconProps) {
  return (
    <Svg width={size} height={size} viewBox="0 0 24 24">
      <Rect x={9} y={3} width={6} height={11} rx={3} stroke={color} strokeWidth={1.8} {...line} />
      <Path d="M5 11a7 7 0 0014 0M12 18v3" stroke={color} strokeWidth={1.8} {...line} />
    </Svg>
  );
}

export function CloseIcon({ size = 16, color }: IconProps) {
  return (
    <Svg width={size} height={size} viewBox="0 0 24 24">
      <Path d="M6 6l12 12M18 6L6 18" stroke={color} strokeWidth={2} {...line} />
    </Svg>
  );
}

export function OpenIcon({ size = 16, color }: IconProps) {
  return (
    <Svg width={size} height={size} viewBox="0 0 24 24">
      <Path d="M14 4h6v6M10 14L20 4M20 14v6H4V4h6" stroke={color} strokeWidth={1.8} {...line} />
    </Svg>
  );
}

export function CheckIcon({ size = 12, color }: IconProps) {
  return (
    <Svg width={size} height={size} viewBox="0 0 24 24">
      <Path d="M5 12l5 5L19 7" stroke={color} strokeWidth={3} {...line} />
    </Svg>
  );
}

export function ScreenIcon({ size = 11, color }: IconProps) {
  return (
    <Svg width={size} height={size} viewBox="0 0 24 24">
      <Rect x={3} y={4} width={18} height={16} rx={2} stroke={color} strokeWidth={2.2} {...line} />
      <Path d="M3 9h18" stroke={color} strokeWidth={2.2} {...line} />
    </Svg>
  );
}

export function SendIcon({ size = 14, color }: IconProps) {
  return (
    <Svg width={size} height={size} viewBox="0 0 24 24">
      <Path d="M12 19V5M5 12l7-7 7 7" stroke={color} strokeWidth={2.4} {...line} />
    </Svg>
  );
}

export function FingerprintIcon({ size = 14, color }: IconProps) {
  return (
    <Svg width={size} height={size} viewBox="0 0 24 24">
      <Path
        d="M12 11v4M8.5 7.5A5 5 0 0117 11v2M7 11a5 5 0 001 3M12 3a8 8 0 018 8M4 13v-2a8 8 0 012-5.3M9.5 21a12 12 0 01-1.5-6v-4a4 4 0 018 0"
        stroke={color}
        strokeWidth={1.9}
        {...line}
      />
    </Svg>
  );
}
