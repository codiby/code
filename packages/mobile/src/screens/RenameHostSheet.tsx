import { useEffect, useState } from 'react';
import { KeyboardAvoidingView, Modal, Pressable, Text, TextInput, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';

import type { ServerEntry } from '../config/servers';
import { useInk } from '../theme';

export interface RenameHostSheetProps {
  readonly server: ServerEntry | null;
  readonly onClose: () => void;
  readonly onSave: (name: string) => Promise<void>;
}

/** Cambia el nombre con que el hub muestra un host; es lo único editable. */
export function RenameHostSheet({ server, onClose, onSave }: RenameHostSheetProps) {
  const ink = useInk();
  const insets = useSafeAreaInsets();
  const [name, setName] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [isBusy, setIsBusy] = useState(false);

  useEffect(() => {
    setName(server?.name ?? '');
    setError(null);
  }, [server]);

  const save = async () => {
    const trimmed = name.trim();
    if (!trimmed || isBusy) {
      return;
    }
    setIsBusy(true);
    setError(null);
    try {
      await onSave(trimmed);
    } catch {
      setError('Could not rename the host. Try again.');
    } finally {
      setIsBusy(false);
    }
  };

  return (
    <Modal visible={server !== null} transparent animationType="slide" onRequestClose={onClose}>
      <KeyboardAvoidingView behavior="padding" className="flex-1 justify-end">
        <Pressable accessibilityRole="button" accessibilityLabel="Close" onPress={onClose} className="flex-1 bg-black/45" />
        <View style={{ paddingBottom: insets.bottom + 18 }} className="rounded-t-3xl bg-white px-5 pt-2">
          <View className="mx-auto mb-3 h-1 w-9 rounded-full bg-slate-300" />
          <Text className="text-[15px] font-bold text-slate-900">Rename host</Text>
          <TextInput
            value={name}
            onChangeText={setName}
            accessibilityLabel="Host name"
            autoFocus
            onSubmitEditing={save}
            placeholderTextColor={ink('#94a3b8')}
            className="mt-3 rounded-[16px] bg-slate-100 px-4 py-3 text-[14px] text-slate-900"
          />
          {error ? <Text className="mt-2 text-xs text-rose-600">{error}</Text> : null}
          <Pressable
            accessibilityRole="button"
            onPress={save}
            disabled={isBusy || !name.trim()}
            className="mt-4 h-11 items-center justify-center rounded-[22px] bg-slate-900 active:opacity-80"
          >
            <Text className="text-sm font-semibold text-slate-50">{isBusy ? 'Saving…' : 'Save'}</Text>
          </Pressable>
        </View>
      </KeyboardAvoidingView>
    </Modal>
  );
}
