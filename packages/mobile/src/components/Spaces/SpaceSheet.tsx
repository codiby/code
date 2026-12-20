import { ActivityIndicator, Modal, Pressable, Text, View } from 'react-native';

import { SWATCHES, type Swatch } from '../../lib/spacePalette';
import type { Space } from '../../lib/spaces';
import { useInk, useIsDark } from '../../theme';
import { CheckIcon } from '../Chat/icons';
import { surfaces } from './surfaces';

export interface SpaceSheetProps {
  /** `null` = closed. */
  readonly space: Space | null;
  /** Ungrouped sessions that could be filed by folder. */
  readonly loose: number;
  readonly isWorking: boolean;
  readonly bottomInset: number;
  readonly onTint: (swatch: Swatch) => void;
  readonly onAutoGroup: () => void;
  readonly onClose: () => void;
}

/** Options of a Space, from tapping the one that is already open. */
export function SpaceSheet({
  space,
  loose,
  isWorking,
  bottomInset,
  onTint,
  onAutoGroup,
  onClose,
}: SpaceSheetProps) {
  const ink = useInk();
  const surface = surfaces(useIsDark());
  return (
    <Modal
      visible={space !== null}
      transparent
      animationType="slide"
      onRequestClose={onClose}
    >
      <Pressable
        accessibilityRole="button"
        accessibilityLabel="Close"
        onPress={onClose}
        className="flex-1 bg-black/45"
      />
      <View
        style={{ paddingBottom: bottomInset + 16 }}
        className="rounded-t-[22px] bg-dock px-4 pt-4"
      >
        <Text className="mb-2.5 text-[14px] font-semibold text-slate-900">
          {`Color for ${space?.name ?? ''}`}
        </Text>
        <View className="flex-row gap-1.5">
          {SWATCHES.map(swatch => (
            <Pressable
              key={swatch.id}
              accessibilityRole="button"
              accessibilityLabel={swatch.label}
              accessibilityState={{ selected: space?.swatch === swatch.id }}
              onPress={() => onTint(swatch.id)}
              style={{ backgroundColor: swatch.hex }}
              className="h-10 flex-1 items-center justify-center rounded-xl active:opacity-70"
            >
              {space?.swatch === swatch.id ? (
                <CheckIcon size={16} color="#ffffff" />
              ) : null}
            </Pressable>
          ))}
        </View>
        {loose > 0 ? (
          <Pressable
            accessibilityRole="button"
            disabled={isWorking}
            onPress={onAutoGroup}
            style={{ backgroundColor: surface.tile, borderColor: surface.edge }}
            className="mt-3 min-h-11 flex-row items-center justify-between rounded-xl border px-3 active:opacity-70"
          >
            <Text className="text-[13.5px] text-slate-900">
              {`Sort ${loose} ungrouped ${loose === 1 ? 'session' : 'sessions'} by folder`}
            </Text>
            {isWorking ? (
              <ActivityIndicator size="small" color={ink('#64748b')} />
            ) : null}
          </Pressable>
        ) : null}
      </View>
    </Modal>
  );
}
