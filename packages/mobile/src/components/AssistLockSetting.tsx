import { useEffect, useState } from 'react';
import { NativeModules, Switch, Text, View } from 'react-native';

interface LockNative {
  getWhenLocked(): Promise<boolean>;
  setWhenLocked(enabled: boolean): Promise<void>;
}

const native = NativeModules.CodibyAssist as LockNative | undefined;

/**
 * Settings → Phone assistant: the side key opens the panel over the lock
 * screen too. Approvals and "Open in app" then ask for the fingerprint first
 * (src/assist/AssistApp.tsx).
 */
export function AssistLockSetting() {
  const [enabled, setEnabled] = useState<boolean | null>(null);
  useEffect(() => {
    native?.getWhenLocked().then(setEnabled).catch(() => setEnabled(false));
  }, []);
  if (!native || enabled === null) {
    return null;
  }
  return (
    <View className="mt-3 flex-row items-center gap-3">
      <View className="flex-1">
        <Text className="text-sm font-semibold text-slate-800">Use while locked</Text>
        <Text className="mt-0.5 text-xs leading-5 text-slate-500">
          The side key opens Codiby over the lock screen. Allowing a tool or
          opening the app asks for your fingerprint first.
        </Text>
      </View>
      <Switch
        accessibilityLabel="Use while locked"
        value={enabled}
        onValueChange={next => {
          setEnabled(next);
          native.setWhenLocked(next).catch(() => setEnabled(!next));
        }}
      />
    </View>
  );
}
