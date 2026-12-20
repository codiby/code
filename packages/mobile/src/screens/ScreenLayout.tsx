import { Pressable, ScrollView, Text, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';

import type { ReactNode } from 'react';

import { BackIcon } from '../components/Chat/icons';
import { useInk } from '../theme';

export interface ScreenLayoutProps {
  readonly title: string;
  readonly children: ReactNode;
  /** Without it there is no way back to show. */
  readonly onBack?: () => void;
  /** Right side of the title. */
  readonly actions?: ReactNode;
}

export function ScreenLayout({
  title,
  children,
  onBack,
  actions,
}: ScreenLayoutProps) {
  const ink = useInk();
  const insets = useSafeAreaInsets();

  return (
    <View className="flex-1 bg-white">
      <ScrollView
        contentContainerStyle={{
          paddingTop: insets.top,
          paddingBottom: insets.bottom + 24,
        }}
        className="px-4"
      >
        <View className="mb-2 h-11 flex-row items-center">
          {onBack !== undefined ? (
            <Pressable
              accessibilityRole="button"
              accessibilityLabel="Back"
              onPress={onBack}
              className="-ml-3 h-10 w-10 items-center justify-center rounded-full active:bg-slate-100"
            >
              <BackIcon size={19} color={ink('#0f172a')} />
            </Pressable>
          ) : null}
          <Text className="flex-1 text-[18px] font-semibold tracking-[-0.4px] text-slate-900">
            {title}
          </Text>
          {actions}
        </View>
        {children}
      </ScrollView>
    </View>
  );
}
