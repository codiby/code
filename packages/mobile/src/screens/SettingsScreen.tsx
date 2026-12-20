import Clipboard from '@react-native-clipboard/clipboard';
import { useEffect, useRef, useState } from 'react';
import { Alert, Linking, Platform, Pressable, Text, View } from 'react-native';

import { ExecApprovals } from '../components/ExecApprovals';
import { HostCard } from '../components/HostCard';
import { PhoneAccessSection } from '../components/PhoneAccessSection';
import { AssistLockSetting } from '../components/AssistLockSetting';
import { PhoneToolsSection } from '../components/PhoneToolsSection';
import { UsageIndicator } from '../components/UsageIndicator';
import { VoiceSection } from '../components/VoiceSection';
import {
  loadThemePreference,
  saveThemePreference,
  type ThemePreference,
} from '../themePreference';
import { useServers } from '../config/ServerConfigContext';
import { setupCommand } from '../config/hub';
import type { ServerEntry } from '../config/servers';
import { ScreenLayout } from './ScreenLayout';
import { RenameHostSheet } from './RenameHostSheet';
import { HostQueueSheet } from './HostQueueSheet';

/** Fuera del JSX: un literal ahí dentro dispara `no-inline-styles`. */
const MONO = { fontFamily: 'monospace' } as const;

const THEMES: [ThemePreference, string][] = [
  ['system', 'System'],
  ['light', 'Light'],
  ['dark', 'Dark'],
];

export interface SettingsScreenProps {
  readonly onBack?: () => void;
}

export function SettingsScreen({ onBack }: SettingsScreenProps) {
  const {
    servers,
    routes,
    hub,
    hubError,
    refreshRoutes,
    createHostCode,
    renameHost,
    removeHost,
    signOut,
  } = useServers();
  const [renaming, setRenaming] = useState<ServerEntry | null>(null);
  const [queueOf, setQueueOf] = useState<ServerEntry | null>(null);
  const [hostCode, setHostCode] = useState<{ code: string; expiresAt: number } | null>(null);
  const [isBusy, setIsBusy] = useState(false);
  const [theme, setTheme] = useState<ThemePreference>('system');
  useEffect(() => {
    loadThemePreference().then(setTheme);
  }, []);
  const chooseTheme = (value: ThemePreference) => {
    setTheme(value);
    saveThemePreference(value);
  };
  // The code did its job once its host shows up.
  const hostCount = servers.length;
  const seenCount = useRef(hostCount);
  useEffect(() => {
    if (hostCount > seenCount.current) {
      setHostCode(null);
    }
    seenCount.current = hostCount;
  }, [hostCount]);
  const connected = servers.filter(server =>
    Boolean(routes[server.id]?.baseUrl),
  ).length;

  const addHost = async () => {
    if (isBusy) {
      return;
    }
    setIsBusy(true);
    try {
      setHostCode(await createHostCode());
    } catch (error) {
      Alert.alert('Could not create a code', error instanceof Error ? error.message : 'Try again.');
    } finally {
      setIsBusy(false);
    }
  };

  const hostActions = (server: ServerEntry) => {
    Alert.alert(server.name || 'Host', undefined, [
      { text: 'Queue', onPress: () => setQueueOf(server) },
      { text: 'Rename', onPress: () => setRenaming(server) },
      {
        text: 'Remove',
        style: 'destructive',
        onPress: () =>
          Alert.alert(
            'Remove host',
            `${server.name || 'This host'} will be unlinked from the hub. Its conversations stay on the machine; run codiby --setup there to link it again.`,
            [
              { text: 'Cancel', style: 'cancel' },
              {
                text: 'Remove',
                style: 'destructive',
                onPress: () => {
                  removeHost(server.id).catch(() =>
                    Alert.alert('Could not remove the host', 'Try again.'),
                  );
                },
              },
            ],
          ),
      },
      { text: 'Cancel', style: 'cancel' },
    ]);
  };

  const confirmSignOut = () => {
    Alert.alert(
      'Leave this hub',
      'This phone forgets the hub and its hosts. To come back you need a new code from the hub or another enrolled device.',
      [
        { text: 'Cancel', style: 'cancel' },
        { text: 'Leave', style: 'destructive', onPress: () => signOut() },
      ],
    );
  };

  const command = hub && hostCode ? setupCommand(hub.url, hostCode.code) : '';

  return (
    <>
      <ScreenLayout title="Settings" onBack={onBack} actions={<UsageIndicator />}>
        <Text className="mb-4 text-xs leading-5 text-slate-500">
          Every machine reaches this phone through your hub
          {hub ? ` (${hub.url.replace(/^https?:\/\//, '')})` : ''}. Hosts link
          themselves with codiby --setup.
        </Text>
        <ExecApprovals />
        <View className="mb-2 flex-row items-center justify-between">
          <Text className="text-[11px] font-semibold uppercase tracking-widest text-slate-500">
            Hosts
          </Text>
          <Text className="text-[11px] text-slate-400">
            {connected} of {servers.length} online
          </Text>
        </View>
        {hubError ? (
          <Text className="mb-2 text-xs text-rose-600">
            The hub is not answering: {hubError}
          </Text>
        ) : null}
        {servers.map(server => (
          <HostCard
            key={server.id}
            server={server}
            route={routes[server.id]}
            onPress={() => hostActions(server)}
          />
        ))}
        {hostCode ? (
          <View className="mb-3 rounded-[20px] bg-slate-100 p-4">
            <Text className="text-[11px] font-semibold uppercase tracking-widest text-slate-500">
              Host code · valid 10 minutes, once
            </Text>
            <Text selectable className="mt-1 text-2xl font-bold tracking-[3px] text-slate-900">
              {hostCode.code}
            </Text>
            <Text className="mt-2 text-xs leading-5 text-slate-500">
              On the new machine, run:
            </Text>
            <Text selectable style={MONO} className="mt-1 text-[11.5px] text-slate-800">
              {command}
            </Text>
            <Pressable
              accessibilityRole="button"
              onPress={() => Clipboard.setString(command)}
              className="mt-3 h-9 items-center justify-center rounded-[18px] bg-white active:opacity-70"
            >
              <Text className="text-xs font-semibold text-slate-600">Copy command</Text>
            </Pressable>
          </View>
        ) : null}
        <Pressable
          accessibilityRole="button"
          accessibilityLabel="Add host"
          onPress={addHost}
          className="mb-3 h-11 items-center justify-center rounded-[22px] border border-dashed border-slate-300 px-3 active:bg-slate-100"
        >
          <Text className="text-xs font-semibold text-slate-600">
            {isBusy ? 'Creating code…' : '＋ Add host'}
          </Text>
        </Pressable>
        <Pressable
          accessibilityRole="button"
          onPress={refreshRoutes}
          className="h-11 items-center justify-center rounded-[22px] bg-slate-100 px-3 active:opacity-70"
        >
          <Text className="text-xs font-semibold text-slate-600">
            Refresh hosts
          </Text>
        </Pressable>
        <Text className="mb-2 mt-7 text-[11px] font-semibold uppercase tracking-widest text-slate-500">
          Appearance
        </Text>
        <View className="flex-row rounded-[22px] bg-slate-100 p-1">
          {THEMES.map(([value, label]) => (
            <Pressable
              key={value}
              accessibilityRole="button"
              accessibilityState={{ selected: theme === value }}
              accessibilityLabel={`${label} theme`}
              onPress={() => chooseTheme(value)}
              className={`h-9 flex-1 items-center justify-center rounded-[18px] ${
                theme === value ? 'bg-tint' : ''
              }`}
            >
              <Text
                className={`text-[12.5px] font-semibold ${
                  theme === value ? 'text-accent' : 'text-slate-500'
                }`}
              >
                {label}
              </Text>
            </Pressable>
          ))}
        </View>
        <PhoneAccessSection />
        {Platform.OS === 'android' ? (
          <>
            <Text className="mb-2 mt-7 text-[11px] font-semibold uppercase tracking-widest text-slate-500">
              Phone assistant
            </Text>
            <Text className="mb-3 text-xs leading-5 text-slate-500">
              Make Codiby your digital assistant: holding the side key opens a
              voice panel over any app that talks to your hub's agent. Pick
              Codiby under Digital assistant app.
            </Text>
            <Pressable
              accessibilityRole="button"
              onPress={() => {
                Linking.sendIntent('android.settings.VOICE_INPUT_SETTINGS').catch(() =>
                  Linking.sendIntent('android.settings.MANAGE_DEFAULT_APPS_SETTINGS').catch(() => Linking.openSettings()),
                );
              }}
              className="h-11 items-center justify-center rounded-[22px] bg-slate-100 px-3 active:opacity-70"
            >
              <Text className="text-xs font-semibold text-slate-600">Choose the assistant app</Text>
            </Pressable>
            <AssistLockSetting />
            <VoiceSection />
            <PhoneToolsSection />
          </>
        ) : null}
        <Pressable
          accessibilityRole="button"
          onPress={confirmSignOut}
          className="mt-7 h-11 items-center justify-center rounded-[22px] px-3 active:bg-rose-50"
        >
          <Text className="text-xs font-semibold text-rose-600">Leave this hub</Text>
        </Pressable>
      </ScreenLayout>
      <HostQueueSheet server={queueOf} onClose={() => setQueueOf(null)} />
      <RenameHostSheet
        server={renaming}
        onClose={() => setRenaming(null)}
        onSave={async name => {
          if (renaming) {
            await renameHost(renaming.id, name);
          }
          setRenaming(null);
        }}
      />
    </>
  );
}
