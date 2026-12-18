/**
 * The panel the side key opens (android/…/assist/AssistActivity.kt): a card
 * over whatever app is on screen that listens, sends what you said to the
 * hub's agent and shows its reply as it streams.
 *
 * Each press is a temporary session, like the direct chat. "Open in app"
 * keeps it and opens it in the full app.
 */

import { useCallback, useEffect, useRef, useState } from 'react';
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
import { describeApproval, describeToolUse } from './toolLabels';
import {
  ensureMicPermission,
  joinTranscript,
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

type Phase = 'starting' | 'listening' | 'sending' | 'answering' | 'done' | 'error';

interface Chat {
  readonly serverId: string;
  readonly sessionId: string;
}

export function AssistPanel() {
  const dark = useIsDark();
  const insets = useSafeAreaInsets();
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
  /** What the agent is doing with a tool right now, in plain words. */
  const [activity, setActivity] = useState('');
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
      await sendMessage(target.baseUrl, current.sessionId, target.token, text, []);
      setPhase('answering');
    },
    [openChat],
  );

  const startListening = useCallback(async () => {
    stopSpeaking();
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
    try {
      const handle = await listen(settings, hub, {
        onReady: () => setPhase(current => (current === 'starting' ? 'listening' : current)),
        onPartial: text => {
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
          finished = true;
          listening.current = null;
          level.setValue(0);
          const said = text.trim();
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
          finished = true;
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
      listening.current = handle;
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
      setPhase('error');
    }
  }, [ask, hub, level]);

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
    onPartialText: text => {
      setReply(text);
      setActivity('');
    },
    onPartialThinking: () => undefined,
    // Only what the agent says is shown; a tool call becomes one line of
    // what it is doing, and its result and the reasoning are left out.
    onMessage: (message: ChatMessage) => {
      if (message.role !== 'assistant' || message.isThinking || message.isToolResult) {
        return;
      }
      if (message.toolName) {
        setActivity(describeToolUse(message.toolName, message.toolInput));
      } else if (message.content.trim()) {
        setReply(message.content);
        setActivity('');
      }
    },
    onPermission: request => {
      setPermission(request);
      setResponding(false);
    },
    onStatus: status => {
      if (status === 'turn_complete' && spoken.current && replyRef.current.trim()) {
        const said = replyRef.current;
        loadVoiceSettings().then(settings => {
          if (settings.speak && alive.current) {
            speak(said, settings.language);
          }
        });
      }
      if (status === 'turn_complete' || status === 'interrupted') {
        setActivity('');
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

  const card = dark ? '#1c1c1f' : '#ffffff';
  const text = dark ? '#f2f2f3' : '#18181b';
  const muted = dark ? '#a1a1aa' : '#71717a';
  const accent = '#7c5cff';
  const translate = enter.interpolate({ inputRange: [0, 1], outputRange: [260, 0] });
  const ring = level.interpolate({ inputRange: [0, 1], outputRange: [1, 1.9] });
  const ringOpacity = level.interpolate({ inputRange: [0, 1], outputRange: [0.18, 0.45] });

  const status =
    phase === 'starting'
      ? 'Getting ready…'
      : phase === 'listening'
        ? partial
          ? ''
          : 'Listening…'
        : phase === 'sending'
          ? 'Sending…'
          : phase === 'answering' && activity
            ? `${activity}…`
            : phase === 'answering' && !reply
              ? 'Thinking…'
              : '';

  return (
    <KeyboardAvoidingView behavior="padding" style={{ flex: 1, justifyContent: 'flex-end' }}>
      <Pressable
        accessibilityLabel="Close"
        style={{ position: 'absolute', top: 0, left: 0, right: 0, bottom: 0 }}
        onPress={() => {
          listening.current?.cancel();
          close();
        }}
      />
      <Animated.View
        style={{
          transform: [{ translateY: translate }],
          opacity: enter,
          marginHorizontal: 10,
          marginBottom: insets.bottom + 10,
          borderRadius: 28,
          backgroundColor: card,
          paddingHorizontal: 20,
          paddingTop: 18,
          paddingBottom: 16,
          maxHeight: '72%',
          elevation: 18,
          shadowColor: '#000',
          shadowOpacity: 0.3,
          shadowRadius: 24,
        }}
      >
        {heard || partial ? (
          <Text style={{ color: heard ? muted : text, fontSize: heard ? 15 : 20, marginBottom: 10 }}>
            {joinTranscript(heard ? [heard] : [], partial)}
          </Text>
        ) : null}
        {permission ? (
          <ApprovalCard
            request={permission}
            busy={responding}
            dark={dark}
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
        ) : null}
        {reply ? (
          <ScrollView style={{ flexGrow: 0 }} contentContainerStyle={{ paddingBottom: 6 }}>
            <Markdown text={reply} />
          </ScrollView>
        ) : null}
        {status ? <Text style={{ color: muted, fontSize: 16, marginBottom: 8 }}>{status}</Text> : null}
        {error ? <Text style={{ color: '#ef4444', fontSize: 15, marginBottom: 8 }}>{error}</Text> : null}

        <View
          style={{
            flexDirection: 'row',
            alignItems: 'center',
            marginTop: 8,
            borderRadius: 22,
            backgroundColor: dark ? '#2a2a30' : '#f1f0f5',
            paddingLeft: 16,
            paddingRight: 6,
          }}
        >
          <TextInput
            value={typed}
            onChangeText={setTyped}
            onFocus={startTyping}
            onSubmitEditing={sendTyped}
            placeholder="Type a message"
            placeholderTextColor={muted}
            returnKeyType="send"
            submitBehavior="submit"
            multiline
            style={{ flex: 1, color: text, fontSize: 16, maxHeight: 120, paddingVertical: 10 }}
          />
          {typed.trim() ? (
            <Pressable
              accessibilityLabel="Send"
              onPress={sendTyped}
              hitSlop={8}
              style={{
                width: 34,
                height: 34,
                borderRadius: 17,
                backgroundColor: accent,
                alignItems: 'center',
                justifyContent: 'center',
              }}
            >
              <Text style={{ color: '#ffffff', fontSize: 18, fontWeight: '700', marginTop: -2 }}>↑</Text>
            </Pressable>
          ) : null}
        </View>

        <View style={{ flexDirection: 'row', alignItems: 'center', marginTop: 8 }}>
          <Pressable onPress={openInApp} hitSlop={10} style={{ flex: 1 }}>
            <Text style={{ color: accent, fontSize: 14, fontWeight: '600' }}>Open in app</Text>
          </Pressable>
          <Pressable
            accessibilityLabel={phase === 'listening' ? 'Stop listening' : 'Talk'}
            onPress={micTap}
            style={{ width: 64, height: 64, alignItems: 'center', justifyContent: 'center' }}
          >
            {phase === 'listening' ? (
              <Animated.View
                style={{
                  position: 'absolute',
                  width: 52,
                  height: 52,
                  borderRadius: 26,
                  backgroundColor: accent,
                  opacity: ringOpacity,
                  transform: [{ scale: ring }],
                }}
              />
            ) : null}
            <View
              style={{
                width: 52,
                height: 52,
                borderRadius: 26,
                backgroundColor: phase === 'listening' ? accent : dark ? '#2a2a30' : '#f1f0f5',
                alignItems: 'center',
                justifyContent: 'center',
              }}
            >
              {phase === 'starting' || phase === 'sending' ? (
                <ActivityIndicator color={phase === 'sending' ? accent : muted} />
              ) : (
                <MicGlyph color={phase === 'listening' ? '#ffffff' : accent} />
              )}
            </View>
          </Pressable>
          <View style={{ flex: 1, alignItems: 'flex-end' }}>
            <Pressable
              hitSlop={10}
              onPress={() => {
                listening.current?.cancel();
                close();
              }}
            >
              <Text style={{ color: muted, fontSize: 14 }}>Close</Text>
            </Pressable>
          </View>
        </View>
      </Animated.View>
    </KeyboardAvoidingView>
  );
}

/** An approval in plain words, with the two answers side by side. */
function ApprovalCard({
  request,
  busy,
  dark,
  onRespond,
}: {
  request: PermissionRequest;
  busy: boolean;
  dark: boolean;
  onRespond: (allow: boolean) => void;
}) {
  const { title, detail } = describeApproval(request.toolName, request.input);
  const text = dark ? '#f2f2f3' : '#18181b';
  const muted = dark ? '#a1a1aa' : '#71717a';
  return (
    <View
      style={{
        marginBottom: 12,
        borderRadius: 18,
        padding: 14,
        backgroundColor: dark ? '#2a2618' : '#fff8e6',
      }}
    >
      <Text style={{ color: text, fontSize: 16, fontWeight: '600' }}>{title}</Text>
      {detail ? (
        <Text numberOfLines={4} style={{ color: muted, fontSize: 14, marginTop: 4 }}>
          {detail}
        </Text>
      ) : null}
      <View style={{ flexDirection: 'row', gap: 10, marginTop: 12 }}>
        <Pressable
          accessibilityRole="button"
          disabled={busy}
          onPress={() => onRespond(false)}
          style={{
            flex: 1,
            height: 42,
            borderRadius: 21,
            alignItems: 'center',
            justifyContent: 'center',
            backgroundColor: dark ? '#34343a' : '#ececf1',
            opacity: busy ? 0.5 : 1,
          }}
        >
          <Text style={{ color: text, fontSize: 15, fontWeight: '600' }}>Deny</Text>
        </Pressable>
        <Pressable
          accessibilityRole="button"
          disabled={busy}
          onPress={() => onRespond(true)}
          style={{
            flex: 1,
            height: 42,
            borderRadius: 21,
            alignItems: 'center',
            justifyContent: 'center',
            backgroundColor: '#7c5cff',
            opacity: busy ? 0.5 : 1,
          }}
        >
          <Text style={{ color: '#ffffff', fontSize: 15, fontWeight: '600' }}>Allow</Text>
        </Pressable>
      </View>
    </View>
  );
}

/** A microphone drawn with views: no icon font in this bundle. */
function MicGlyph({ color }: { color: string }) {
  return (
    <View style={{ alignItems: 'center' }}>
      <View style={{ width: 10, height: 16, borderRadius: 5, backgroundColor: color }} />
      <View
        style={{
          width: 16,
          height: 9,
          marginTop: -5,
          borderBottomLeftRadius: 8,
          borderBottomRightRadius: 8,
          borderWidth: 2,
          borderTopWidth: 0,
          borderColor: color,
        }}
      />
      <View style={{ width: 2, height: 3, backgroundColor: color }} />
    </View>
  );
}
