import { useEffect, useState } from 'react';
import { Pressable, Switch, Text, TextInput, View } from 'react-native';

import {
  loadVoiceSettings,
  saveVoiceSettings,
  type VoiceEngine,
  type VoiceSettings,
} from '../voice/engines';

const ENGINES: { key: VoiceEngine; label: string; note: string }[] = [
  { key: 'android', label: 'Android', note: "The phone's own recognizer. Free, works offline on most phones." },
  {
    key: 'deepgram',
    label: 'Deepgram',
    note: "The desktop app's engine, straight from the phone with your hub's key.",
  },
];

/** Settings → Voice: which engine the assistant panel listens with. */
export function VoiceSection() {
  const [settings, setSettings] = useState<VoiceSettings | null>(null);
  useEffect(() => {
    loadVoiceSettings().then(setSettings);
  }, []);
  if (!settings) {
    return null;
  }
  const update = (next: VoiceSettings) => {
    setSettings(next);
    saveVoiceSettings(next).catch(() => undefined);
  };
  const current = ENGINES.find(e => e.key === settings.engine)!;
  return (
    <>
      <Text className="mb-2 mt-7 text-[11px] font-semibold uppercase tracking-widest text-slate-500">
        Voice
      </Text>
      <View className="flex-row gap-2">
        {ENGINES.map(engine => {
          const on = engine.key === settings.engine;
          return (
            <Pressable
              key={engine.key}
              accessibilityRole="button"
              accessibilityState={{ selected: on }}
              onPress={() => update({ ...settings, engine: engine.key })}
              className={`h-10 flex-1 items-center justify-center rounded-[20px] ${on ? 'bg-violet-600' : 'bg-slate-100'} active:opacity-70`}
            >
              <Text className={`text-xs font-semibold ${on ? 'text-white' : 'text-slate-600'}`}>{engine.label}</Text>
            </Pressable>
          );
        })}
      </View>
      <Text className="mb-3 mt-2 text-xs leading-5 text-slate-500">{current.note}</Text>
      <TextInput
        value={settings.language}
        onChangeText={language => update({ ...settings, language: language.trim() })}
        placeholder={settings.engine === 'deepgram' ? 'Language (empty: any)' : "Language (empty: the phone's)"}
        autoCapitalize="none"
        autoCorrect={false}
        className="h-11 rounded-[22px] bg-slate-100 px-4 text-sm text-slate-800"
        placeholderTextColor="#94a3b8"
      />
      <Text className="mt-2 text-xs leading-5 text-slate-500">For example es-MX or en-US.</Text>
      <View className="mt-3 flex-row items-center gap-3">
        <View className="flex-1">
          <Text className="text-sm font-semibold text-slate-800">Read replies aloud</Text>
          <Text className="mt-0.5 text-xs leading-5 text-slate-500">
            When you speak to the assistant panel, it answers out loud too.
          </Text>
        </View>
        <Switch
          accessibilityLabel="Read replies aloud"
          value={settings.speak}
          onValueChange={value => update({ ...settings, speak: value })}
        />
      </View>
    </>
  );
}
