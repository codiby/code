/**
 * Voice input, two engines behind one contract (Settings → Voice):
 *
 * - `android`: the phone's speech recognizer (Google, on the device when it
 *   can). Free, no setup.
 * - `deepgram`: the desktop's engine. The phone streams PCM16 straight to
 *   Deepgram with the key the hub hands enrolled devices (`GET /hub/voice`);
 *   no audio goes through the hub or a host.
 *
 * `listen()` starts the microphone and reports partial text, the sound level
 * and, once the user stops talking, the final text.
 */

import AsyncStorage from '@react-native-async-storage/async-storage';
import {
  NativeEventEmitter,
  NativeModules,
  PermissionsAndroid,
  Platform,
} from 'react-native';

import { requestJson } from '../api/client';
import { speakable } from './speakable';

export { speakable };
import type { HubConfig } from '../config/hub';

export type VoiceEngine = 'android' | 'deepgram';
export const VOICE_ENGINE_KEY = 'codiby.voice-engine';
export const VOICE_LANGUAGE_KEY = 'codiby.voice-language';
export const VOICE_SPEAK_KEY = 'codiby.voice-speak';
const SAMPLE_RATE = 16_000;

export interface VoiceSettings {
  readonly engine: VoiceEngine;
  /** BCP-47, e.g. `es-MX`. Empty: the phone's language (Android) or Deepgram's `multi`. */
  readonly language: string;
  /** Read the agent's reply aloud when the question was spoken. */
  readonly speak: boolean;
}

export async function loadVoiceSettings(): Promise<VoiceSettings> {
  const [engine, language, speak] = await Promise.all([
    AsyncStorage.getItem(VOICE_ENGINE_KEY).catch(() => null),
    AsyncStorage.getItem(VOICE_LANGUAGE_KEY).catch(() => null),
    AsyncStorage.getItem(VOICE_SPEAK_KEY).catch(() => null),
  ]);
  return { engine: engine === 'deepgram' ? 'deepgram' : 'android', language: language ?? '', speak: speak !== '0' };
}

export async function saveVoiceSettings(settings: VoiceSettings): Promise<void> {
  await AsyncStorage.setItem(VOICE_ENGINE_KEY, settings.engine);
  await AsyncStorage.setItem(VOICE_LANGUAGE_KEY, settings.language);
  await AsyncStorage.setItem(VOICE_SPEAK_KEY, settings.speak ? '1' : '0');
}

export interface ListenCallbacks {
  onPartial(text: string): void;
  /** The user stopped talking; `text` may be empty. */
  onFinal(text: string): void;
  /** 0..1, for the listening animation. */
  onLevel(level: number): void;
  /** The engine hears from now on: words said before this are lost. */
  onReady?(): void;
  onError(message: string): void;
}

export interface Listening {
  /** Stop now and deliver what was heard. */
  stop(): void;
  /** Stop and drop it. */
  cancel(): void;
}

export async function ensureMicPermission(): Promise<boolean> {
  if (Platform.OS !== 'android') {
    return true;
  }
  const result = await PermissionsAndroid.request(PermissionsAndroid.PERMISSIONS.RECORD_AUDIO);
  return result === PermissionsAndroid.RESULTS.GRANTED;
}

export function listen(settings: VoiceSettings, hub: HubConfig | null, cb: ListenCallbacks): Promise<Listening> {
  return settings.engine === 'deepgram' ? listenDeepgram(settings, hub, cb) : listenAndroid(settings, cb);
}

// ---------------------------------------------------------------------------
// Android recognizer
// ---------------------------------------------------------------------------

const ANDROID_ERRORS: Record<number, string> = {
  1: 'Network timeout',
  2: 'Network error',
  3: 'Audio error',
  5: 'Recognizer error',
  6: 'No speech heard',
  7: 'Nothing recognized',
  8: 'Recognizer busy',
  9: 'Microphone permission missing',
  11: 'The speech service disconnected. Try again.',
  12: 'This language is not supported by the phone',
  13: "This language isn't downloaded on the phone",
};

/** The engine heard nobody, as opposed to something going wrong. */
export function isSilence(message: string): boolean {
  return message === ANDROID_ERRORS[6] || message === ANDROID_ERRORS[7];
}

async function listenAndroid(settings: VoiceSettings, cb: ListenCallbacks): Promise<Listening> {
  const native = NativeModules.CodibySpeech as
    | { start(language: string | null): Promise<void>; stop(): void; cancel(): void }
    | undefined;
  if (!native) {
    throw new Error('Speech recognition is not available in this build');
  }
  const emitter = new NativeEventEmitter(NativeModules.CodibySpeech);
  let done = false;
  let last = '';
  const finish = (text: string) => {
    if (done) {
      return;
    }
    done = true;
    sub.remove();
    cb.onFinal(text);
  };
  const sub = emitter.addListener('codibySpeech', (raw: object) => {
    const e = raw as { type: string; text?: string; level?: number; code?: number };
    if (e.type === 'ready') {
      cb.onReady?.();
    } else if (e.type === 'partial' && e.text) {
      last = e.text;
      cb.onPartial(e.text);
    } else if (e.type === 'final') {
      finish(e.text || last);
    } else if (e.type === 'level') {
      // RMS dB arrives roughly in -2..10.
      cb.onLevel(Math.max(0, Math.min(1, ((e.level ?? 0) + 2) / 12)));
    } else if (e.type === 'error') {
      if ((e.code === 6 || e.code === 7) && last) {
        finish(last);
        return;
      }
      done = true;
      sub.remove();
      cb.onError(ANDROID_ERRORS[e.code ?? 0] ?? `Recognizer error ${e.code}`);
    }
  });
  await native.start(settings.language || null);
  return {
    stop: () => native.stop(),
    cancel: () => {
      done = true;
      sub.remove();
      native.cancel();
    },
  };
}

// ---------------------------------------------------------------------------
// Deepgram, straight from the phone
// ---------------------------------------------------------------------------

interface DeepgramConfig {
  apiKey: string;
  model: string;
  language: string;
}

let deepgramCache: { at: number; config: DeepgramConfig } | null = null;

async function deepgramConfig(hub: HubConfig | null): Promise<DeepgramConfig> {
  if (deepgramCache && Date.now() - deepgramCache.at < 10 * 60_000) {
    return deepgramCache.config;
  }
  if (!hub) {
    throw new Error('Not connected to a hub');
  }
  const body = await requestJson(hub.url, '/hub/voice', b => b as { deepgram: DeepgramConfig | null }, hub.token);
  if (!body.deepgram) {
    throw new Error('The hub has no Deepgram key (CODIBY_DEEPGRAM_API_KEY)');
  }
  deepgramCache = { at: Date.now(), config: body.deepgram };
  return body.deepgram;
}

const b64 = globalThis as unknown as { atob(s: string): string };

function bytesOf(base64: string): ArrayBuffer {
  const binary = b64.atob(base64);
  const out = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    out[i] = binary.charCodeAt(i);
  }
  return out.buffer;
}

/** Joins finalized segments with the interim one still being spoken. */
export function joinTranscript(finals: string[], interim: string): string {
  return [...finals, interim].map(s => s.trim()).filter(Boolean).join(' ');
}

async function listenDeepgram(settings: VoiceSettings, hub: HubConfig | null, cb: ListenCallbacks): Promise<Listening> {
  const mic = NativeModules.CodibyMic as { start(rate: number): Promise<void>; stop(): void } | undefined;
  if (!mic) {
    throw new Error('Microphone capture is not available in this build');
  }
  const config = await deepgramConfig(hub);
  const params = new URLSearchParams({
    model: config.model,
    language: settings.language || config.language,
    encoding: 'linear16',
    sample_rate: String(SAMPLE_RATE),
    channels: '1',
    interim_results: 'true',
    smart_format: 'true',
    punctuate: 'true',
    endpointing: '400',
    utterance_end_ms: '1200',
    vad_events: 'true',
  });
  const RNWebSocket = WebSocket as unknown as new (url: string, protocols?: string[]) => WebSocket;
  // Deepgram takes the key as the WebSocket protocol (`token, <key>`).
  const ws = new RNWebSocket(`wss://api.deepgram.com/v1/listen?${params}`, ['token', config.apiKey]);
  const finals: string[] = [];
  let interim = '';
  let done = false;
  const emitter = new NativeEventEmitter(NativeModules.CodibyMic);
  let sub: { remove(): void } | null = null;

  const stopMic = () => {
    sub?.remove();
    sub = null;
    mic.stop();
  };
  const finish = () => {
    if (done) {
      return;
    }
    done = true;
    stopMic();
    try {
      ws.send(JSON.stringify({ type: 'CloseStream' }));
    } catch {
      // Already closed.
    }
    setTimeout(() => ws.close(), 300);
    cb.onFinal(joinTranscript(finals, interim));
  };

  ws.onmessage = event => {
    let m: {
      type?: string;
      is_final?: boolean;
      speech_final?: boolean;
      channel?: { alternatives?: { transcript?: string }[] };
    };
    try {
      m = JSON.parse(String(event.data));
    } catch {
      return;
    }
    if (m.type === 'Results') {
      const text = m.channel?.alternatives?.[0]?.transcript ?? '';
      if (m.is_final) {
        if (text) {
          finals.push(text);
        }
        interim = '';
      } else {
        interim = text;
      }
      cb.onPartial(joinTranscript(finals, interim));
      if (m.speech_final && finals.length) {
        finish();
      }
    } else if (m.type === 'UtteranceEnd' && (finals.length || interim)) {
      finish();
    }
  };
  ws.onerror = () => {
    if (!done) {
      done = true;
      stopMic();
      cb.onError('Could not reach Deepgram');
    }
  };
  ws.onclose = () => {
    if (!done) {
      finish();
    }
  };

  await new Promise<void>((resolve, reject) => {
    ws.onopen = () => resolve();
    setTimeout(() => reject(new Error('Deepgram did not answer')), 8_000);
  });
  sub = emitter.addListener('codibyMic', (raw: object) => {
    const e = raw as { type: string; data?: string; level?: number };
    if (e.type === 'data' && e.data && ws.readyState === WebSocket.OPEN) {
      ws.send(bytesOf(e.data));
      cb.onLevel(Math.min(1, (e.level ?? 0) * 8));
    }
  });
  await mic.start(SAMPLE_RATE);
  cb.onReady?.();
  return {
    stop: finish,
    cancel: () => {
      done = true;
      stopMic();
      ws.close();
    },
  };
}

// ---------------------------------------------------------------------------
// Reading replies aloud
// ---------------------------------------------------------------------------

const tts = NativeModules.CodibyTts as
  | { speak(text: string, language: string | null): Promise<boolean>; stop(): void }
  | undefined;

/** Resolves when it was read to the end (true) or stopped (false). */
export function speak(text: string, language: string): Promise<boolean> {
  const said = speakable(text);
  if (!tts || !said) {
    return Promise.resolve(false);
  }
  return tts.speak(said, language || null).catch(() => false);
}

export function stopSpeaking(): void {
  tts?.stop();
}
