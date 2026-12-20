import { useCallback, useEffect, useRef, useState } from 'react';
import {
  ActivityIndicator,
  KeyboardAvoidingView,
  PermissionsAndroid,
  Platform,
  Pressable,
  ScrollView,
  Text,
  TextInput,
  View,
} from 'react-native';
import { Camera, CameraType } from 'react-native-camera-kit';
import { useSafeAreaInsets } from 'react-native-safe-area-context';

import { useServers } from '../config/ServerConfigContext';
import { normalizeCode, normalizeHubUrl, parseEnrollmentLink } from '../config/hub';
import { useInk } from '../theme';

/** Fuera del JSX: un literal ahí dentro dispara `no-inline-styles`. */
const CAMERA_BOX = { width: '100%', aspectRatio: 1 } as const;

function deviceName(): string {
  const model = (Platform.constants as { Model?: string }).Model;
  return model ? `${model}` : 'Android';
}

type CameraState = 'asking' | 'ready' | 'denied';

/**
 * Primer arranque: el teléfono todavía no conoce ningún hub. Se enrola
 * escaneando el QR que el hub imprime al arrancar (o el que muestra otro
 * dispositivo ya enrolado). Escribir la dirección y el código es el respaldo
 * para cuando la cámara no sirve.
 */
export function EnrollScreen() {
  const ink = useInk();
  const insets = useSafeAreaInsets();
  const { enroll, pendingLink, clearPendingLink } = useServers();
  const [camera, setCamera] = useState<CameraState>('asking');
  const [manual, setManual] = useState(false);
  const [url, setUrl] = useState('');
  const [code, setCode] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [isBusy, setIsBusy] = useState(false);
  const busy = useRef(false);

  useEffect(() => {
    if (Platform.OS !== 'android') {
      setCamera('ready');
      return;
    }
    PermissionsAndroid.request(PermissionsAndroid.PERMISSIONS.CAMERA)
      .then(result => setCamera(result === PermissionsAndroid.RESULTS.GRANTED ? 'ready' : 'denied'))
      .catch(() => setCamera('denied'));
  }, []);

  const submit = useCallback(
    async (input: { url: string; code: string }) => {
      if (busy.current) {
        return;
      }
      busy.current = true;
      setIsBusy(true);
      setError(null);
      try {
        await enroll({ ...input, name: deviceName() });
      } catch (err) {
        setError(err instanceof Error ? err.message : 'Could not enroll. Try again.');
        setUrl(input.url);
        setCode(input.code);
      } finally {
        busy.current = false;
        setIsBusy(false);
      }
    },
    [enroll],
  );

  // A `codiby://hub?…` link opened the app (the system camera read the QR).
  useEffect(() => {
    if (pendingLink) {
      clearPendingLink();
      submit(pendingLink);
    }
  }, [pendingLink, clearPendingLink, submit]);

  const onScan = (text: string) => {
    const link = parseEnrollmentLink(text);
    if (link) {
      submit(link);
    } else if (!isBusy) {
      setError('That QR is not a Codiby hub code.');
    }
  };

  const submitManual = () => {
    const hubUrl = normalizeHubUrl(url);
    const normalized = normalizeCode(code);
    if (!hubUrl || !normalized) {
      setError('Enter the hub address and its 8-character code.');
      return;
    }
    submit({ url: hubUrl, code: normalized });
  };

  return (
    <KeyboardAvoidingView behavior="padding" className="flex-1 bg-white">
      <ScrollView
        contentContainerStyle={{ paddingTop: insets.top + 28, paddingBottom: insets.bottom + 24 }}
        keyboardShouldPersistTaps="handled"
        className="px-6"
      >
        <Text className="text-[26px] font-bold tracking-[-0.6px] text-slate-900">
          Connect to your hub
        </Text>
        <Text className="mt-2 text-[13px] leading-5 text-slate-500">
          Scan the QR your Codiby hub printed when it started (or run codiby
          --setup on it), or one shown by a phone that is already connected.
        </Text>

        {!manual ? (
          <View className="mt-6 overflow-hidden rounded-[24px] bg-slate-900">
            {camera === 'ready' ? (
              <View style={CAMERA_BOX}>
                <Camera
                  style={CAMERA_BOX}
                  cameraType={CameraType.Back}
                  scanBarcode
                  showFrame
                  onReadCode={event => onScan(event.nativeEvent.codeStringValue)}
                />
              </View>
            ) : (
              <View style={CAMERA_BOX} className="items-center justify-center px-8">
                {camera === 'asking' ? (
                  <ActivityIndicator color={ink('#e2e8f0')} />
                ) : (
                  <Text className="text-center text-[13px] leading-5 text-slate-200">
                    The camera is off for Codiby. Allow it in the system
                    settings, or type the code instead.
                  </Text>
                )}
              </View>
            )}
          </View>
        ) : (
          <View className="mt-6">
            <Text className="mb-1.5 text-[10.5px] font-semibold uppercase tracking-wide text-slate-500">
              Hub address
            </Text>
            <TextInput
              value={url}
              onChangeText={setUrl}
              accessibilityLabel="Hub address"
              placeholder="hub.example.com"
              placeholderTextColor={ink('#94a3b8')}
              autoCapitalize="none"
              autoCorrect={false}
              keyboardType="url"
              className="rounded-[16px] bg-slate-100 px-4 py-3 text-[14px] text-slate-900"
            />
            <Text className="mb-1.5 mt-4 text-[10.5px] font-semibold uppercase tracking-wide text-slate-500">
              Code
            </Text>
            <TextInput
              value={code}
              onChangeText={setCode}
              accessibilityLabel="Code"
              placeholder="ABCD-EFGH"
              placeholderTextColor={ink('#94a3b8')}
              autoCapitalize="characters"
              autoCorrect={false}
              onSubmitEditing={submitManual}
              className="rounded-[16px] bg-slate-100 px-4 py-3 text-[16px] tracking-[2px] text-slate-900"
            />
            <Pressable
              accessibilityRole="button"
              onPress={submitManual}
              disabled={isBusy}
              className="mt-5 h-12 items-center justify-center rounded-[24px] bg-slate-900 active:opacity-80"
            >
              <Text className="text-sm font-semibold text-slate-50">Connect</Text>
            </Pressable>
          </View>
        )}

        {isBusy ? (
          <View className="mt-5 flex-row items-center gap-2">
            <ActivityIndicator size="small" color={ink('#64748b')} />
            <Text className="text-[13px] text-slate-500">Connecting to the hub…</Text>
          </View>
        ) : null}
        {error ? <Text className="mt-4 text-[13px] leading-5 text-rose-600">{error}</Text> : null}

        <Pressable
          accessibilityRole="button"
          onPress={() => {
            setManual(m => !m);
            setError(null);
          }}
          className="mt-6 items-center py-2"
        >
          <Text className="text-[13px] font-semibold text-slate-600">
            {manual ? 'Scan the QR instead' : 'Type the code instead'}
          </Text>
        </Pressable>
      </ScrollView>
    </KeyboardAvoidingView>
  );
}
