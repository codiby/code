/**
 * The panel the side key opens (android/…/assist/AssistActivity.kt): a card
 * over whatever app is on screen that listens, sends what you said to the
 * hub's agent and shows its reply as it streams.
 *
 * Each press is a temporary session, like the direct chat. "Open in app"
 * keeps it and opens it in the full app.
 */

import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import {
  ActivityIndicator,
  Animated,
  BackHandler,
  DeviceEventEmitter,
  Easing,
  NativeModules,
  KeyboardAvoidingView,
  Pressable,
  ScrollView,
  StatusBar,
  Text,
  TextInput,
  useWindowDimensions,
  View,
} from 'react-native';
import { SafeAreaProvider, useSafeAreaInsets } from 'react-native-safe-area-context';

import { DIRECT_TTL_MS } from '../api/directChat';
import { savedDirectChoice } from '../api/directChoice';
import { sendMessage } from '../api/messages';
import { fetchUserHome } from '../api/providers';
import { createSession, keepSession } from '../api/sessions';
import { SocketProvider } from '../api/SocketProvider';
import type { ChatMessage, PermissionRequest } from '../api/types';
import { useSessionSocket } from '../api/useSessionSocket';
import { Markdown } from '../components/Markdown';
import { ServerConfigProvider, useServers } from '../config/ServerConfigContext';
import { useIsDark } from '../theme';
import { applyThemePreference, loadThemePreference } from '../themePreference';
import {
  CheckIcon,
  CloseIcon,
  FingerprintIcon,
  KeyboardIcon,
  MicIcon,
  OpenIcon,
  ScreenIcon,
  SendIcon,
} from './icons';
import { describeApproval, describeToolUse } from './toolLabels';
import {
  ensureMicPermission,
  isSilence,
  listen,
  loadVoiceSettings,
  speak,
  stopSpeaking,
  type Listening,
} from '../voice/engines';

loadThemePreference().then(applyThemePreference);

interface AssistNative {
  close(): void;
  openInApp(url: string): void;
  isLocked(): Promise<boolean>;
  /** Fingerprint or PIN over the panel; true once the phone is unlocked. */
  unlock(): Promise<boolean>;
  /** The app under the panel when it opened, if the assistant got its screen. */
  screenApp(): Promise<string | null>;
}

const native = NativeModules.CodibyAssist as AssistNative | undefined;

/**
 * Over the lock screen (Settings → Use while locked), whatever acts for the
 * owner waits for their fingerprint; unlocked, it goes straight through.
 */
async function unlockedOrAsk(): Promise<boolean> {
  if (!native || !(await native.isLocked().catch(() => false))) {
    return true;
  }
  return native.unlock().catch(() => false);
}

function close() {
  native?.close();
}

export default function AssistApp() {
  return (
    <SafeAreaProvider>
      <StatusBar barStyle="light-content" />
      <ServerConfigProvider>
        <SocketProvider>
          <AssistPanel />
        </SocketProvider>
      </ServerConfigProvider>
    </SafeAreaProvider>
  );
}

/** How long a microphone that opened by itself waits for the first word. */
const FOLLOW_UP_SILENCE_MS = 8_000;

type Phase = 'starting' | 'listening' | 'sending' | 'answering' | 'done' | 'error';

interface Chat {
  readonly serverId: string;
  readonly sessionId: string;
}

export function AssistPanel() {
  const dark = useIsDark();
  const insets = useSafeAreaInsets();
  const { height } = useWindowDimensions();
  const { servers, routes, hub } = useServers();
  const [phase, setPhase] = useState<Phase>('starting');
  const [heard, setHeard] = useState('');
  const [partial, setPartial] = useState('');
  const [reply, setReply] = useState('');
  const [error, setError] = useState('');
  const [chat, setChat] = useState<Chat | null>(null);
  const [typed, setTyped] = useState('');
  /** What the agent waits on the owner to approve, answered here. */
  const [permission, setPermission] = useState<PermissionRequest | null>(null);
  const [responding, setResponding] = useState(false);
  /** What the agent did this turn, one plain line per tool; the last may still run. */
  const [steps, setSteps] = useState<Step[]>([]);
  /** What it set on the phone this turn (a timer, an alarm), shown as a row. */
  const [results, setResults] = useState<Result[]>([]);
  const [speaking, setSpeaking] = useState(false);
  const [typing, setTyping] = useState(false);
  const [locked, setLocked] = useState(false);
  /** The app it can see under the panel ("Chrome"), from the assistant's screen. */
  const [screenApp, setScreenApp] = useState<string | null>(null);
  const listening = useRef<Listening | null>(null);
  /** false once the panel is gone: a late engine start is cancelled. */
  const alive = useRef(true);
  /** The last question was spoken: its answer is read aloud (Settings → Read replies aloud). */
  const spoken = useRef(false);
  const replyRef = useRef('');
  replyRef.current = reply;
  const level = useRef(new Animated.Value(0)).current;
  const enter = useRef(new Animated.Value(0)).current;
  const agent = servers.find(s => s.agent);
  const route = agent ? routes[agent.id] : undefined;
  const routeRef = useRef(route);
  routeRef.current = route;
  const chatRef = useRef(chat);
  chatRef.current = chat;

  useEffect(() => {
    native?.screenApp().then(setScreenApp).catch(() => undefined);
  }, []);

  useEffect(() => {
    Animated.timing(enter, {
      toValue: 1,
      duration: 280,
      easing: Easing.bezier(0.05, 0.7, 0.1, 1),
      useNativeDriver: true,
    }).start();
  }, [enter]);

  useEffect(() => {
    const sub = BackHandler.addEventListener('hardwareBackPress', () => {
      listening.current?.cancel();
      close();
      return true;
    });
    return () => sub.remove();
  }, []);

  /**
   * The session on the hub's agent, opened once per panel. It starts as soon
   * as the agent is reachable, while the user is still talking, so the agent's
   * process is up by the time there is something to send.
   */
  const opening = useRef<Promise<Chat> | null>(null);
  const openChat = useCallback((): Promise<Chat> => {
    if (opening.current) {
      return opening.current;
    }
    const target = routeRef.current;
    if (!agent || !target?.baseUrl) {
      return Promise.reject(new Error('The hub agent is offline. Try again in a moment.'));
    }
    const promise = (async () => {
      const [home, choice] = await Promise.all([
        fetchUserHome(target.baseUrl, target.token),
        savedDirectChoice(),
      ]);
      const session = await createSession(target.baseUrl, target.token, agent.id, {
        cwd: home,
        name: 'Voice',
        provider: choice.provider,
        model: choice.model,
        disposableTtlMs: DIRECT_TTL_MS,
      });
      const current = { serverId: agent.id, sessionId: session.id };
      chatRef.current = current;
      setChat(current);
      return current;
    })();
    opening.current = promise;
    // A failed open is retried on send.
    promise.catch(() => {
      if (opening.current === promise) {
        opening.current = null;
      }
    });
    return promise;
  }, [agent]);

  useEffect(() => {
    if (agent && route?.baseUrl) {
      openChat().catch(() => undefined);
    }
  }, [agent, route?.baseUrl, openChat]);

  const ask = useCallback(
    async (text: string) => {
      const target = routeRef.current;
      if (!target?.baseUrl) {
        throw new Error('The hub agent is offline. Try again in a moment.');
      }
      setPhase('sending');
      const current = await openChat();
      setReply('');
      setSteps([]);
      setResults([]);
      await sendMessage(target.baseUrl, current.sessionId, target.token, text, []);
      setPhase('answering');
    },
    [openChat],
  );

  /**
   * `followUp`: opened on its own after a reply was read aloud. Nobody may be
   * there to answer, so silence closes the microphone without an error.
   */
  const startListening = useCallback(async (followUp = false) => {
    stopSpeaking();
    setSpeaking(false);
    setTyping(false);
    setError('');
    setPartial('');
    setHeard('');
    setPhase('starting');
    if (!(await ensureMicPermission())) {
      setError('Codiby needs the microphone to hear you.');
      setPhase('error');
      return;
    }
    const settings = await loadVoiceSettings();
    if (!alive.current) {
      return;
    }
    let finished = false;
    let silence: ReturnType<typeof setTimeout> | undefined;
    const giveUp = () => {
      finished = true;
      clearTimeout(silence);
      listening.current = null;
      level.setValue(0);
      setPartial('');
      setPhase('done');
    };
    try {
      const handle = await listen(settings, hub, {
        onReady: () => setPhase(current => (current === 'starting' ? 'listening' : current)),
        onPartial: text => {
          clearTimeout(silence);
          setPartial(text);
          setPhase(current => (current === 'starting' ? 'listening' : current));
        },
        onLevel: value =>
          Animated.timing(level, {
            toValue: Math.min(1, value),
            duration: 90,
            useNativeDriver: true,
          }).start(),
        onFinal: text => {
          if (finished) {
            return;
          }
          const said = text.trim();
          if (followUp && !said) {
            giveUp();
            return;
          }
          finished = true;
          clearTimeout(silence);
          listening.current = null;
          level.setValue(0);
          setPartial('');
          if (!said) {
            setError("I didn't catch that.");
            setPhase('error');
            return;
          }
          setHeard(said);
          spoken.current = true;
          ask(said).catch(e => {
            setError(e instanceof Error ? e.message : String(e));
            setPhase('error');
          });
        },
        onError: message => {
          if (finished) {
            return;
          }
          if (followUp && isSilence(message)) {
            giveUp();
            return;
          }
          finished = true;
          clearTimeout(silence);
          listening.current = null;
          level.setValue(0);
          setError(message);
          setPhase('error');
        },
      });
      // Closed while the engine was starting: it would keep the microphone
      // open with no panel, and the next panel would have to cut it off.
      if (!alive.current) {
        handle.cancel();
        return;
      }
      if (finished) {
        return;
      }
      listening.current = handle;
      // Deepgram waits for speech forever, Android's recognizer a few seconds.
      if (followUp) {
        silence = setTimeout(() => {
          if (!finished && listening.current === handle) {
            handle.cancel();
            giveUp();
          }
        }, FOLLOW_UP_SILENCE_MS);
      }
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
      setPhase('error');
    }
  }, [ask, hub, level]);
  const startListeningRef = useRef(startListening);
  startListeningRef.current = startListening;

  // Listen at once: the phone's recognizer needs nothing from the hub, and
  // Deepgram only the saved hub (for its key), not the host list. The agent
  // route is read when there is something to send.
  const started = useRef(false);
  useEffect(() => {
    if (started.current) {
      return;
    }
    let cancelled = false;
    loadVoiceSettings().then(settings => {
      if (cancelled || started.current || (settings.engine === 'deepgram' && !hub)) {
        return;
      }
      started.current = true;
      startListening();
    });
    return () => {
      cancelled = true;
    };
  }, [hub, startListening]);

  useEffect(
    () => () => {
      alive.current = false;
      listening.current?.cancel();
      stopSpeaking();
    },
    [],
  );

  const { respondPermission } = useSessionSocket({
    serverId: chat?.serverId ?? '',
    sessionId: chat?.sessionId ?? '',
    enabled: chat !== null,
    onPartialText: text => setReply(text),
    onPartialThinking: () => undefined,
    // Only what the agent says is shown; a tool call becomes one line of
    // what it is doing, and its result and the reasoning are left out.
    onMessage: (message: ChatMessage) => {
      if (message.role !== 'assistant' || message.isThinking || message.isToolResult) {
        return;
      }
      if (message.toolName) {
        const label = describeToolUse(message.toolName, message.toolInput);
        setSteps(current => [...current.map(step => ({ ...step, done: true })), { id: message.id, label, done: false }]);
        const result = resultOf(message.toolName, message.toolInput);
        if (result) {
          setResults(current => [...current.filter(r => r.kind !== result.kind), result]);
        }
      } else if (message.content.trim()) {
        setReply(message.content);
        setSteps(current => current.map(step => ({ ...step, done: true })));
      }
    },
    onPermission: request => {
      setPermission(request);
      setResponding(false);
      if (request) {
        native?.isLocked().then(setLocked).catch(() => undefined);
      }
    },
    onStatus: status => {
      if (status === 'turn_complete' && spoken.current && replyRef.current.trim()) {
        const said = replyRef.current;
        loadVoiceSettings().then(settings => {
          if (settings.speak && alive.current) {
            setSpeaking(true);
            // Read to the end: the turn is the owner's again. Cut short (the
            // side key, typing, closing), whoever cut it decides what is next.
            speak(said, settings.language).then(finished => {
              if (!alive.current) {
                return;
              }
              setSpeaking(false);
              if (finished && !listening.current) {
                startListeningRef.current(true);
              }
            });
          }
        });
      }
      if (status === 'turn_complete' || status === 'interrupted') {
        setSteps(current => current.map(step => ({ ...step, done: true })));
        setPhase(current => (current === 'answering' ? 'done' : current));
      }
    },
  });

  const openInApp = async () => {
    if (!(await unlockedOrAsk())) {
      return;
    }
    listening.current?.cancel();
    const current = chatRef.current;
    const target = routeRef.current;
    if (!current || !target?.baseUrl) {
      native?.openInApp('codiby://assist');
      return;
    }
    await keepSession(target.baseUrl, target.token, current.sessionId, heard.slice(0, 60) || 'Voice').catch(
      () => undefined,
    );
    native?.openInApp(
      `codiby://open?host=${encodeURIComponent(current.serverId)}&session=${encodeURIComponent(current.sessionId)}`,
    );
  };

  // Typing takes over from the microphone.
  const startTyping = () => {
    stopSpeaking();
    if (listening.current) {
      listening.current.cancel();
      listening.current = null;
      level.setValue(0);
      setPartial('');
      setPhase('done');
    }
  };

  const sendTyped = () => {
    const text = typed.trim();
    if (!text || phase === 'sending') {
      return;
    }
    setTyped('');
    setTyping(false);
    setError('');
    setHeard(text);
    spoken.current = false;
    ask(text).catch(e => {
      setError(e instanceof Error ? e.message : String(e));
      setPhase('error');
    });
  };

  // The side key again while the panel is up (AssistActivity.onNewIntent),
  // as a walkie-talkie: talk again, or, mid-sentence, send what was said.
  const pushToTalk = useRef(() => {});
  pushToTalk.current = () => {
    if (phase === 'listening') {
      listening.current?.stop();
    } else if (phase !== 'starting' && phase !== 'sending') {
      startListening();
    }
  };
  useEffect(() => {
    const sub = DeviceEventEmitter.addListener('codibyAssist', (event: { type?: string }) => {
      if (event?.type === 'again') {
        pushToTalk.current();
      }
    });
    return () => sub.remove();
  }, []);

  const micTap = () => {
    if (phase === 'listening') {
      listening.current?.stop();
      return;
    }
    if (phase === 'starting' || phase === 'sending') {
      return;
    }
    startListening();
  };

  const c = dark ? DARK : LIGHT;
  const translate = enter.interpolate({ inputRange: [0, 1], outputRange: [200, 0] });
  const asked = phase !== 'starting' && phase !== 'listening' && !!heard;
  const running = steps.length > 0 && !steps[steps.length - 1]!.done;

  const status: { label: string; color?: string; rec?: boolean } | null = permission
    ? { label: 'Needs approval', color: c.warn }
    : phase === 'starting'
      ? { label: 'Getting ready' }
      : phase === 'listening'
        ? { label: 'Listening', rec: true }
        : phase === 'sending'
          ? { label: 'Sending' }
          : phase === 'answering'
            ? { label: 'Working' }
            : speaking
              ? { label: 'Speaking' }
              : null;

  const closePanel = () => {
    listening.current?.cancel();
    close();
  };

  return (
    <KeyboardAvoidingView behavior="padding" style={{ flex: 1, justifyContent: 'flex-end' }}>
      <Pressable
        accessibilityLabel="Close"
        style={{ position: 'absolute', top: 0, left: 0, right: 0, bottom: 0 }}
        onPress={closePanel}
      />
      <Animated.View
        style={{
          transform: [{ translateY: translate }],
          opacity: enter,
          marginHorizontal: 8,
          marginBottom: insets.bottom + 8,
          borderRadius: 20,
          borderWidth: 1,
          borderColor: c.line,
          backgroundColor: c.card,
          paddingHorizontal: 12,
          paddingTop: 12,
          paddingBottom: 6,
          elevation: 10,
          shadowColor: '#000',
          shadowOpacity: 0.18,
          shadowRadius: 20,
        }}
      >
        {/* Who, what it can see, and what it is doing. */}
        <View style={{ flexDirection: 'row', alignItems: 'center', marginBottom: 6 }}>
          <Text style={{ flex: 1, fontSize: 11, fontWeight: '600', color: c.text3 }}>Codiby</Text>
          {screenApp ? (
            <View
              style={{
                flexDirection: 'row',
                alignItems: 'center',
                gap: 4,
                paddingRight: status ? 6 : 0,
                marginRight: status ? 6 : 0,
                borderRightWidth: status ? 1 : 0,
                borderRightColor: c.line,
              }}
            >
              <ScreenIcon color={c.text3} />
              <Text style={{ fontSize: 11, color: c.text3 }}>{screenApp}</Text>
            </View>
          ) : null}
          {status ? (
            <View style={{ flexDirection: 'row', alignItems: 'center', gap: 5 }}>
              {status.rec ? <View style={{ width: 6, height: 6, borderRadius: 3, backgroundColor: '#e5484d' }} /> : null}
              <Text style={{ fontSize: 11, color: status.color ?? c.text3 }}>{status.label}</Text>
            </View>
          ) : null}
        </View>

        {asked ? (
          <Text numberOfLines={1} style={{ fontSize: 12, color: c.text3, marginBottom: 8 }}>
            {heard}
          </Text>
        ) : (
          <Text style={{ fontSize: 15, lineHeight: 20, fontWeight: '500', color: c.text, minHeight: 20 }}>
            {heard}
            {heard && partial ? ' ' : ''}
            <Text style={{ color: c.text3 }}>{partial || (heard ? '' : phase === 'listening' ? 'Speak now' : '')}</Text>
          </Text>
        )}

        {permission ? (
          <ApprovalCard
            request={permission}
            busy={responding}
            locked={locked}
            colors={c}
            onRespond={async allow => {
              setResponding(true);
              // Allowing from the lock screen takes the fingerprint; denying
              // gives the agent nothing, so it never asks.
              if (allow && !(await unlockedOrAsk())) {
                setResponding(false);
                return;
              }
              // The bridge answers with permission_cancelled, which clears it.
              if (!respondPermission(permission.requestId, allow)) {
                setResponding(false);
              }
            }}
          />
        ) : (
          <>
            {reply ? (
              <ScrollView style={{ flexGrow: 0, maxHeight: height * 0.42 }}>
                <Markdown text={reply} />
              </ScrollView>
            ) : null}
            {/* The steps while there is no answer yet; after it, only the one still running. */}
            {(reply ? steps.filter(step => !step.done).slice(-1) : steps.slice(-2)).map(step => (
              <View key={step.id} style={{ flexDirection: 'row', alignItems: 'center', gap: 8, marginTop: 6 }}>
                <View style={{ width: 14, alignItems: 'center' }}>
                  {step.done ? <CheckIcon color={c.ok} /> : <ActivityIndicator size={11} color={c.text2} />}
                </View>
                <Text numberOfLines={1} style={{ flex: 1, fontSize: 12.5, color: step.done ? c.text : c.text2 }}>
                  {step.label}
                </Text>
              </View>
            ))}
            {phase === 'answering' && !reply && !running && steps.length === 0 ? (
              <Text style={{ fontSize: 12.5, color: c.text2, marginTop: 2 }}>Thinking…</Text>
            ) : null}
            {results.map(result => (
              <ResultRow key={result.kind} result={result} colors={c} />
            ))}
          </>
        )}

        {error ? <Text style={{ fontSize: 12.5, color: '#e5484d', marginTop: 6 }}>{error}</Text> : null}

        {typing ? (
          <View
            style={{
              flexDirection: 'row',
              alignItems: 'center',
              marginTop: 8,
              minHeight: 36,
              borderRadius: 18,
              borderWidth: 1,
              borderColor: c.line,
              paddingLeft: 12,
              paddingRight: 4,
            }}
          >
            <TextInput
              autoFocus
              value={typed}
              onChangeText={setTyped}
              onFocus={startTyping}
              onSubmitEditing={sendTyped}
              placeholder="Message"
              placeholderTextColor={c.text3}
              returnKeyType="send"
              submitBehavior="submit"
              multiline
              style={{ flex: 1, color: c.text, fontSize: 14, maxHeight: 96, paddingVertical: 6 }}
            />
            <Pressable
              accessibilityLabel="Send"
              onPress={sendTyped}
              disabled={!typed.trim()}
              style={{
                width: 28,
                height: 28,
                borderRadius: 14,
                alignItems: 'center',
                justifyContent: 'center',
                backgroundColor: typed.trim() ? c.accent : c.fill,
              }}
            >
              <SendIcon color={typed.trim() ? '#ffffff' : c.text3} />
            </Pressable>
          </View>
        ) : null}

        <View style={{ flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', marginTop: 8 }}>
          {chat && phase === 'done' && !typing ? (
            <IconButton label="Open in app" onPress={openInApp}>
              <OpenIcon color={c.text2} />
            </IconButton>
          ) : (
            <IconButton label="Type" onPress={() => setTyping(value => !value)}>
              <KeyboardIcon color={typing ? c.accent : c.text2} />
            </IconButton>
          )}
          <Pressable
            accessibilityLabel={phase === 'listening' ? 'Stop listening' : 'Talk'}
            onPress={micTap}
            style={{
              width: 40,
              height: 40,
              borderRadius: 20,
              alignItems: 'center',
              justifyContent: 'center',
              backgroundColor: phase === 'listening' ? c.accent : c.fill,
            }}
          >
            {phase === 'listening' ? (
              <LevelMeter level={level} />
            ) : phase === 'starting' || phase === 'sending' ? (
              <ActivityIndicator size={14} color={c.text2} />
            ) : (
              <MicIcon color={c.text} />
            )}
          </Pressable>
          <IconButton label="Close" onPress={closePanel}>
            <CloseIcon color={c.text2} />
          </IconButton>
        </View>
      </Animated.View>
    </KeyboardAvoidingView>
  );
}

// ---------------------------------------------------------------------------
// Pieces
// ---------------------------------------------------------------------------

const LIGHT = {
  card: '#ffffff',
  text: '#111318',
  text2: '#5b6170',
  text3: '#8b909c',
  line: '#e6e8ec',
  fill: '#f2f3f5',
  accent: '#2f5bea',
  warn: '#b45309',
  ok: '#2f9e5a',
};
const DARK: typeof LIGHT = {
  card: '#1d1f24',
  text: '#f2f3f5',
  text2: '#a6abb6',
  text3: '#7c818c',
  line: '#2e3138',
  fill: '#2a2d33',
  accent: '#7b9bff',
  warn: '#f5b454',
  ok: '#5fcf8a',
};
type Colors = typeof LIGHT;

interface Step {
  readonly id: string;
  readonly label: string;
  readonly done: boolean;
}

type Result =
  | { readonly kind: 'timer'; readonly label: string; readonly endsAt: number }
  | { readonly kind: 'alarm'; readonly label: string; readonly at: string };

/** What a phone tool set, worth keeping in view (core mcp/phone-tools.ts). */
function resultOf(toolName: string, input: Record<string, unknown> | null): Result | null {
  const args = input ?? {};
  const label = typeof args.label === 'string' ? args.label : '';
  if (toolName.endsWith('phone_timer_set') && typeof args.seconds === 'number') {
    return { kind: 'timer', label, endsAt: Date.now() + args.seconds * 1000 };
  }
  if (toolName.endsWith('phone_alarm_set') && typeof args.hour === 'number') {
    const minutes = typeof args.minutes === 'number' ? args.minutes : 0;
    return { kind: 'alarm', label, at: `${args.hour}:${String(minutes).padStart(2, '0')}` };
  }
  return null;
}

function ResultRow({ result, colors: c }: { result: Result; colors: Colors }) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    if (result.kind !== 'timer') {
      return;
    }
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [result.kind]);
  const value =
    result.kind === 'timer'
      ? (() => {
          const left = Math.max(0, Math.round((result.endsAt - now) / 1000));
          const h = Math.floor(left / 3600);
          const m = Math.floor((left % 3600) / 60);
          const sec = String(left % 60).padStart(2, '0');
          return h ? `${h}:${String(m).padStart(2, '0')}:${sec}` : `${m}:${sec}`;
        })()
      : result.at;
  return (
    <View
      style={{
        flexDirection: 'row',
        alignItems: 'center',
        gap: 8,
        marginTop: 8,
        paddingHorizontal: 10,
        paddingVertical: 7,
        borderRadius: 10,
        backgroundColor: c.fill,
      }}
    >
      <Text style={{ fontSize: 12.5, fontWeight: '600', color: c.text, fontVariant: ['tabular-nums'] }}>{value}</Text>
      <Text numberOfLines={1} style={{ flex: 1, fontSize: 12.5, color: c.text2 }}>
        {result.kind === 'timer' ? 'Timer' : 'Alarm'}
        {result.label ? ` · ${result.label}` : ''}
      </Text>
    </View>
  );
}

/** An approval in plain words: the question, what exactly, and two answers. */
function ApprovalCard({
  request,
  busy,
  locked,
  colors: c,
  onRespond,
}: {
  request: PermissionRequest;
  busy: boolean;
  locked: boolean;
  colors: Colors;
  onRespond: (allow: boolean) => void;
}) {
  const { title, detail } = describeApproval(request.toolName, request.input);
  return (
    <View style={{ marginTop: 2 }}>
      <Text style={{ fontSize: 14, fontWeight: '600', color: c.text, marginBottom: 6 }}>{title}</Text>
      {detail ? (
        <Text
          numberOfLines={4}
          style={{ fontSize: 13, lineHeight: 18, color: c.text, backgroundColor: c.fill, borderRadius: 10, paddingHorizontal: 10, paddingVertical: 7 }}
        >
          {detail}
        </Text>
      ) : null}
      {locked ? <Text style={{ fontSize: 11, color: c.text3, marginTop: 5 }}>Fingerprint required while locked</Text> : null}
      <View style={{ flexDirection: 'row', gap: 6, marginTop: 10, marginBottom: 2 }}>
        <Pressable
          accessibilityRole="button"
          disabled={busy}
          onPress={() => onRespond(false)}
          style={{ flex: 1, height: 34, borderRadius: 17, alignItems: 'center', justifyContent: 'center', backgroundColor: c.fill, opacity: busy ? 0.5 : 1 }}
        >
          <Text style={{ fontSize: 13, fontWeight: '600', color: c.text }}>Deny</Text>
        </Pressable>
        <Pressable
          accessibilityRole="button"
          disabled={busy}
          onPress={() => onRespond(true)}
          style={{
            flex: 1,
            height: 34,
            borderRadius: 17,
            flexDirection: 'row',
            gap: 6,
            alignItems: 'center',
            justifyContent: 'center',
            backgroundColor: c.accent,
            opacity: busy ? 0.5 : 1,
          }}
        >
          {locked ? <FingerprintIcon color="#ffffff" /> : null}
          <Text style={{ fontSize: 13, fontWeight: '600', color: '#ffffff' }}>Allow</Text>
        </Pressable>
      </View>
    </View>
  );
}

function IconButton({ label, onPress, children }: { label: string; onPress: () => void; children: ReactNode }) {
  return (
    <Pressable
      accessibilityLabel={label}
      onPress={onPress}
      hitSlop={6}
      style={{ width: 32, height: 32, borderRadius: 16, alignItems: 'center', justifyContent: 'center' }}
    >
      {children}
    </Pressable>
  );
}

/** Three bars that follow the microphone level, inside the mic button. */
function LevelMeter({ level }: { level: Animated.Value }) {
  const bar = (min: number) => ({
    width: 2.5,
    height: 11,
    borderRadius: 2,
    backgroundColor: '#ffffff',
    transform: [{ scaleY: level.interpolate({ inputRange: [0, 1], outputRange: [min, 1] }) }],
  });
  return (
    <View style={{ flexDirection: 'row', alignItems: 'center', gap: 2 }}>
      <Animated.View style={bar(0.3)} />
      <Animated.View style={bar(0.45)} />
      <Animated.View style={bar(0.3)} />
    </View>
  );
}
