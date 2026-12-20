import type { ReactElement } from 'react';
import { Pressable, ScrollView, Text, View } from 'react-native';
import Animated, { useAnimatedStyle } from 'react-native-reanimated';

import type { SessionSummary } from '../../api/types';
import type { Space } from '../../lib/spaces';
import { useKeyboardHeight } from '../../lib/useKeyboardHeight';
import { useInk } from '../../theme';
import { ChatIcon } from '../GlassTabBar';
import { FolderIcon } from './icons';
import { useOverlayBack } from './useOverlayBack';

export interface SearchResultsProps {
  readonly query: string;
  readonly sessions: readonly SessionSummary[];
  readonly spaces: readonly Space[];
  readonly bottomInset: number;
  readonly renderSession: (session: SessionSummary) => ReactElement;
  readonly onSpace: (key: string) => void;
  /** The hub finds the right session or starts one. Empty just opens it. */
  readonly onAsk: (text: string) => void;
  readonly onClose: () => void;
}

/** Takes the place of the list while the search is open, and nothing else. */
export function SearchResults({
  query,
  sessions,
  spaces,
  bottomInset,
  renderSession,
  onSpace,
  onAsk,
  onClose,
}: SearchResultsProps) {
  const ink = useInk();
  const text = query.trim();
  const keyboard = useKeyboardHeight();
  const lift = useAnimatedStyle(() => ({
    paddingBottom: Math.max(keyboard.value, bottomInset),
  }));
  useOverlayBack(true, onClose);

  return (
    <Animated.View style={lift} className="absolute inset-0">
      <ScrollView
        keyboardShouldPersistTaps="handled"
        className="flex-1"
        contentContainerClassName="px-2.5 pb-3 pt-1"
      >
        {sessions.map(renderSession)}
        {spaces.map(space => (
          <Pressable
            key={space.key}
            accessibilityRole="button"
            accessibilityLabel={`Go to ${space.name}`}
            onPress={() => onSpace(space.key)}
            className="min-h-11 flex-row items-center gap-2.5 rounded-xl px-1.5 active:bg-slate-500/15"
          >
            <FolderIcon size={16} color={ink('#64748b')} />
            <Text className="text-[13.5px] text-slate-900">
              Go to {space.name}
            </Text>
          </Pressable>
        ))}
        <Pressable
          accessibilityRole="button"
          accessibilityLabel={
            text.length > 0 ? `Ask the hub: ${text}` : 'Ask the hub'
          }
          onPress={() => onAsk(text)}
          className="min-h-11 flex-row items-center gap-2.5 rounded-xl px-1.5 py-2 active:bg-slate-500/15"
        >
          <ChatIcon size={16} color={ink('#64748b')} />
          <View className="min-w-0 flex-1">
            <Text numberOfLines={1} className="text-[13.5px] text-slate-900">
              {text.length > 0 ? text : 'Ask the hub'}
            </Text>
            <Text numberOfLines={1} className="text-[11.5px] text-slate-600">
              {text.length > 0
                ? 'Ask the hub: finds the right session or starts one'
                : 'Finds the right session or starts one'}
            </Text>
          </View>
        </Pressable>
      </ScrollView>
    </Animated.View>
  );
}
