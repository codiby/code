import { Modal, Pressable, Text, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';

export interface Option<T extends string> {
  readonly id: T;
  readonly label: string;
  readonly description?: string;
  /** Text colour class of the label. */
  readonly tone?: string;
}

/** The list a composer control opens: one tap picks and closes. */
export function OptionSheet<T extends string>({
  visible,
  options,
  current,
  onSelect,
  onClose,
}: {
  readonly visible: boolean;
  readonly options: readonly Option<T>[];
  readonly current: T;
  readonly onSelect: (id: T) => void;
  readonly onClose: () => void;
}) {
  const insets = useSafeAreaInsets();
  return (
    <Modal
      visible={visible}
      transparent
      animationType="slide"
      onRequestClose={onClose}
    >
      <Pressable
        accessibilityRole="button"
        accessibilityLabel="Close options"
        onPress={onClose}
        className="flex-1 bg-black/45"
      />
      <View
        style={{ paddingBottom: insets.bottom + 12 }}
        className="gap-0.5 rounded-t-[22px] bg-dock px-2.5 pt-3"
      >
        {options.map(option => (
          <Pressable
            key={option.id}
            accessibilityRole="button"
            accessibilityState={{ selected: option.id === current }}
            onPress={() => {
              onClose();
              onSelect(option.id);
            }}
            className={`min-h-11 justify-center rounded-xl px-3 py-2 active:bg-slate-500/15 ${
              option.id === current ? 'bg-slate-500/15' : ''
            }`}
          >
            <Text
              className={`text-[13.5px] font-medium ${option.tone ?? 'text-slate-900'}`}
            >
              {option.label}
            </Text>
            {option.description !== undefined ? (
              <Text className="mt-0.5 text-[11.5px] text-slate-600">
                {option.description}
              </Text>
            ) : null}
          </Pressable>
        ))}
      </View>
    </Modal>
  );
}
