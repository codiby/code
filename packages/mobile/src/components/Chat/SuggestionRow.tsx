import { Pressable, ScrollView, Text, View } from 'react-native';

import type { Suggestion } from '../../api/suggestions';

export interface SuggestionRowProps {
  readonly suggestions: Suggestion[];
  /** Toque simple: se envía tal cual. */
  readonly onSend: (text: string) => void;
  /** Toque largo: se mete en el input para editarla antes. */
  readonly onEdit: (text: string) => void;
}

/**
 * Fila de respuestas sugeridas sobre el composer.
 *
 * El orden llega fijo desde el bridge —continuar, cuestionar, redirigir— y no
 * se reordena aquí: la posición es lo que permite tocar sin leer cuando ya te
 * acostumbraste.
 */
export function SuggestionRow({ suggestions, onSend, onEdit }: SuggestionRowProps) {
  if (suggestions.length === 0) {
    return null;
  }

  return (
    <View pointerEvents="box-none">
      <ScrollView
        horizontal
        showsHorizontalScrollIndicator={false}
        keyboardShouldPersistTaps="handled"
        contentContainerClassName="gap-2 px-3 pb-2"
      >
        {suggestions.map(suggestion => (
          <Pressable
            key={suggestion.kind}
            accessibilityRole="button"
            accessibilityLabel={`Send: ${suggestion.text}`}
            accessibilityHint="Long-press to edit it before sending"
            onPress={() => onSend(suggestion.text)}
            onLongPress={() => onEdit(suggestion.text)}
            delayLongPress={300}
            className="rounded-full border border-slate-500/20 bg-white/60 px-3 py-[7px] active:opacity-60"
          >
            <Text className="text-[12px] font-medium text-slate-700">
              {suggestion.text}
            </Text>
          </Pressable>
        ))}
      </ScrollView>
    </View>
  );
}
