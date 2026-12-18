import { useCallback, useEffect, useState } from 'react';
import { AppState, Linking, NativeModules, PermissionsAndroid, Platform, Pressable, Text, View } from 'react-native';

/**
 * Settings → Phone tools: the Android permissions the agents' phone tools
 * use (android/…/agent/PhoneTools.kt). Each tool reports a missing one with a
 * pointer here; nothing is asked from the lock screen or mid-conversation.
 */
const GROUPS: { label: string; permissions: string[] }[] = [
  { label: 'Calendar', permissions: ['android.permission.READ_CALENDAR', 'android.permission.WRITE_CALENDAR'] },
  { label: 'Contacts', permissions: ['android.permission.READ_CONTACTS'] },
  { label: 'Calls', permissions: ['android.permission.CALL_PHONE'] },
  { label: 'Text messages', permissions: ['android.permission.SEND_SMS'] },
  { label: 'Location', permissions: ['android.permission.ACCESS_FINE_LOCATION', 'android.permission.ACCESS_COARSE_LOCATION'] },
];

interface DndNative {
  dndAllowed(): Promise<boolean>;
}

export function PhoneToolsSection() {
  const [granted, setGranted] = useState<Record<string, boolean>>({});
  const [dnd, setDnd] = useState<boolean | null>(null);

  const refresh = useCallback(async () => {
    const next: Record<string, boolean> = {};
    for (const group of GROUPS) {
      const all = await Promise.all(
        group.permissions.map(p => PermissionsAndroid.check(p as never).catch(() => false)),
      );
      next[group.label] = all.every(Boolean);
    }
    setGranted(next);
    const native = NativeModules.CodibyAssist as DndNative | undefined;
    setDnd(native ? await native.dndAllowed().catch(() => null) : null);
  }, []);

  useEffect(() => {
    refresh();
    // Back from the system's Do Not Disturb page: read it again.
    const sub = AppState.addEventListener('change', state => state === 'active' && refresh());
    return () => sub.remove();
  }, [refresh]);

  if (Platform.OS !== 'android') {
    return null;
  }
  const missing = GROUPS.filter(g => !granted[g.label]);

  return (
    <>
      <Text className="mb-2 mt-7 text-[11px] font-semibold uppercase tracking-widest text-slate-500">Phone tools</Text>
      <Text className="mb-3 text-xs leading-5 text-slate-500">
        What the hub's agent can do on this phone: timers, alarms, calendar, contacts, calls and texts, location,
        music, volume, flashlight and Do Not Disturb. Calls and texts always ask you first. Needs Phone access on.
      </Text>
      <View className="mb-3 flex-row flex-wrap gap-2">
        {GROUPS.map(group => (
          <View
            key={group.label}
            className={`rounded-full px-3 py-1 ${granted[group.label] ? 'bg-emerald-100' : 'bg-slate-100'}`}
          >
            <Text className={`text-xs ${granted[group.label] ? 'text-emerald-700' : 'text-slate-500'}`}>
              {granted[group.label] ? '✓ ' : ''}
              {group.label}
            </Text>
          </View>
        ))}
        <View className={`rounded-full px-3 py-1 ${dnd ? 'bg-emerald-100' : 'bg-slate-100'}`}>
          <Text className={`text-xs ${dnd ? 'text-emerald-700' : 'text-slate-500'}`}>
            {dnd ? '✓ ' : ''}Do Not Disturb
          </Text>
        </View>
      </View>
      {missing.length ? (
        <Pressable
          accessibilityRole="button"
          onPress={async () => {
            await PermissionsAndroid.requestMultiple(missing.flatMap(g => g.permissions) as never[]).catch(() => undefined);
            refresh();
          }}
          className="mb-2 h-11 items-center justify-center rounded-[22px] bg-slate-100 px-3 active:opacity-70"
        >
          <Text className="text-xs font-semibold text-slate-600">Grant permissions</Text>
        </Pressable>
      ) : null}
      {dnd === false ? (
        <Pressable
          accessibilityRole="button"
          onPress={() =>
            Linking.sendIntent('android.settings.NOTIFICATION_POLICY_ACCESS_SETTINGS').catch(() => Linking.openSettings())
          }
          className="mb-2 h-11 items-center justify-center rounded-[22px] bg-slate-100 px-3 active:opacity-70"
        >
          <Text className="text-xs font-semibold text-slate-600">Allow Do Not Disturb</Text>
        </Pressable>
      ) : null}
      <Text className="text-xs leading-5 text-slate-500">
        For "what does this say?", turn on Use text from screen (and Use screenshot) under Settings → Apps → Default
        apps → Digital assistant app.
      </Text>
    </>
  );
}
