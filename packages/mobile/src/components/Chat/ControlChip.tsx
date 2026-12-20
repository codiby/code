import { Pressable, Text } from 'react-native';

import { useInk } from '../../theme';
import { ChevronDownIcon } from '../SessionList/icons';

/** A setting in the composer's bottom row: its value, and a tap to change it. */
export function ControlChip({
  text,
  label,
  tone = 'text-slate-600',
  disabled = false,
  onPress,
}: {
  readonly text: string;
  readonly label: string;
  readonly tone?: string;
  readonly disabled?: boolean;
  readonly onPress: () => void;
}) {
  const ink = useInk();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={label}
      accessibilityState={{ disabled }}
      disabled={disabled}
      hitSlop={{ top: 6, bottom: 6 }}
      onPress={onPress}
      className="h-8 min-w-0 shrink flex-row items-center gap-0.5 rounded-full px-2 active:bg-slate-500/15"
    >
      <Text numberOfLines={1} className={`shrink text-[12.5px] font-medium ${tone}`}>
        {text}
      </Text>
      {disabled ? null : <ChevronDownIcon size={13} color={ink('#64748b')} />}
    </Pressable>
  );
}
