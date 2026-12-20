import AsyncStorage from '@react-native-async-storage/async-storage';
import { useEffect, useRef, useState } from 'react';
import {
  ActivityIndicator,
  Alert,
  Animated,
  KeyboardAvoidingView,
  Pressable,
  Text,
  TextInput,
  View,
} from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';

import {
  DIRECT_TTL_MS,
  directHandoff,
  loadDirectContext,
  parseDirectRecommendation,
  type DirectContext,
  type DirectRecommendation,
} from '../api/directChat';
import { invalidateHome } from '../api/home';
import { LATEST_SEQ, fetchMessages, sendMessage } from '../api/messages';
import { readMessages, writeMessages } from '../api/messageStore';
import { PROVIDERS, type ProviderName } from '../api/providers';
import { DIRECT_MODEL_KEY, DIRECT_PROVIDER_KEY, savedDirectChoice } from '../api/directChoice';
import {
  createSession,
  deleteSession,
  fetchSessions,
  keepSession,
  setSessionStatus,
} from '../api/sessions';
import type { ChatMessage, MessageImage, SessionSummary } from '../api/types';
import { BackIcon, Composer, ControlChip, OptionSheet, SparkIcon } from '../components/Chat';
import { useServers } from '../config/ServerConfigContext';
import { modelName } from '../lib/modelName';
import { paletteFor } from '../lib/spacePalette';
import { HUB_SWATCH } from '../lib/spaces';
import { ChatIcon } from '../components/GlassTabBar';
import { ModelPicker } from '../components/ModelPicker';
import { useInk, useIsDark } from '../theme';
import { NewSessionSheet, type NewSessionSheetProps } from './NewSessionSheet';
import { SessionChatScreen } from './SessionChatScreen';
import type { OpenSessionOptions } from '../App';

/** Cuánto se espera la precarga del destino antes de animar sin ella. */
const PREFETCH_TIMEOUT_MS = 1_500;
/** Encabezado y tarjeta se transforman; luego `App` funde el destino encima. */
const MORPH_MS = 220;

const sleep = (ms: number) => new Promise<null>(resolve => setTimeout(() => resolve(null), ms));

const AGENT_NAMES: Record<ProviderName, string> = {
  claude: 'Claude',
  codex: 'Codex',
  opencode: 'OpenCode',
  antigravity: 'Antigravity',
};

interface ChatScreenProps {
  readonly onOpenSession: (
    session: SessionSummary,
    options?: OpenSessionOptions,
  ) => void;
  readonly onBack: () => void;
  /** Written in the Home's bar: sent as soon as the agent can take it. */
  readonly initialPrompt?: string;
}


async function savedProvider() {
  return (await savedDirectChoice()).provider;
}

interface StartedChat {
  readonly session: SessionSummary;
  readonly context: DirectContext;
}

/**
 * El agente decide y la app ejecuta: una ruta válida al cerrar el turno se
 * aplica sola. La tarjeta solo queda como respaldo si ese envío falla.
 */
function Destination({
  messages,
  context,
  busy,
  failed,
  hereServerId,
  morph,
  onAuto,
  onDeliver,
  onContinue,
  onNew,
}: {
  /** 0 → 1 mientras el chat se funde en el destino: la tarjeta se desvanece. */
  morph: Animated.Value;
  onDeliver: (
    recommendation: DirectRecommendation,
    messages: ChatMessage[],
  ) => Promise<boolean>;
  messages: ChatMessage[];
  context: DirectContext;
  busy: boolean;
  /** IDs de respuestas cuya ruta automática ya falló una vez. */
  failed: ReadonlySet<string>;
  /** Host del chat temporal: donde se queda una ruta «here». */
  hereServerId: string;
  onAuto: (
    messageId: string,
    recommendation: DirectRecommendation,
    messages: ChatMessage[],
  ) => void;
  onContinue: (
    session: SessionSummary,
    messages: ChatMessage[],
  ) => Promise<void>;
  onNew: (
    recommendation: DirectRecommendation | null,
    messages: ChatMessage[],
  ) => void;
}) {
  const ink = useInk();
  const [showOthers, setShowOthers] = useState(false);
  const [query, setQuery] = useState('');
  // Una nueva respuesta invalida la propuesta anterior, incluso si no trae ruta.
  const last = [...messages]
    .reverse()
    .find(
      m =>
        m.role === 'assistant' &&
        !m.toolName &&
        !m.isToolResult &&
        !m.isThinking,
    );
  const recommendation = last
    ? parseDirectRecommendation(last.content, context)
    : null;
  const autoId = recommendation && last ? last.id : null;
  useEffect(() => {
    if (autoId && recommendation) {
      onAuto(autoId, recommendation, messages);
    }
    // Solo una respuesta nueva dispara el ruteo; `onAuto` evita repetirlo.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [autoId]);
  if (!last) {
    return null;
  }
  const routing = !!autoId && !failed.has(autoId);
  const serverId =
    recommendation?.kind === 'continue'
      ? recommendation.session.serverId
      : recommendation?.kind === 'new'
      ? recommendation.serverId
      : hereServerId;
  const host = context.hosts.find(h => h.id === serverId);
  const title =
    recommendation?.kind === 'continue'
      ? recommendation.session.name
      : recommendation?.title;
  return (
    <Animated.View
      style={{
        opacity: morph.interpolate({ inputRange: [0, 1], outputRange: [1, 0] }),
        transform: [
          {
            scale: morph.interpolate({
              inputRange: [0, 1],
              outputRange: [1, 0.97],
            }),
          },
        ],
      }}
      className="mx-4 my-3"
    >
      {recommendation ? (
        <View className="overflow-hidden rounded-[20px] bg-slate-100">
          <View className="flex-row items-center gap-2 px-3.5 pt-3">
            <SparkIcon size={14} color={ink('#475569')} />
            <Text className="flex-1 text-[11px] font-semibold text-slate-500">
              {recommendation.kind === 'continue'
                ? 'Continue conversation'
                : recommendation.kind === 'here'
                ? 'Keep this conversation'
                : 'New conversation'}
            </Text>
            <Text className="text-[11px] font-semibold text-accent">
              {routing ? 'Moving your request…' : 'Could not move it'}
            </Text>
          </View>
          <View className="px-3.5 pb-3.5 pt-2">
            <Text className="text-[14.5px] font-semibold tracking-[-0.3px] text-slate-900">
              {title}
            </Text>
            <Text className="mt-0.5 text-[12px] text-slate-500">
              {host?.name}
              {recommendation.kind === 'continue'
                ? ` · ${recommendation.session.folder}`
                : recommendation.kind === 'new'
                ? ` · ${recommendation.cwd}`
                : ''}
            </Text>
            <Text className="my-2.5 text-[12.8px] leading-[18px] text-slate-500">
              {recommendation.reason}
            </Text>
            <Pressable
              accessibilityRole="button"
              disabled={busy}
              onPress={() => onDeliver(recommendation, messages)}
              className="h-11 flex-row items-center justify-center gap-2 rounded-[22px] bg-accent px-4 active:opacity-80"
            >
              {busy ? <ActivityIndicator size="small" color={ink('#ffffff')} /> : null}
              <Text className="text-[13px] font-semibold text-on-accent">
                {routing
                  ? recommendation.kind === 'continue'
                    ? 'Continuing here…'
                    : recommendation.kind === 'here'
                    ? 'Saving this conversation…'
                    : `Creating on ${host?.name ?? 'this host'}…`
                  : recommendation.kind === 'new'
                  ? `Create on ${host?.name ?? 'this host'} →`
                  : 'Try again →'}
              </Text>
            </Pressable>
            {recommendation.kind === 'continue' ? (
              <Pressable
                accessibilityRole="button"
                disabled={busy}
                onPress={() => onNew(recommendation, messages)}
                className="mt-2 h-11 items-center justify-center rounded-[22px] bg-white"
              >
                <Text className="text-[12px] font-medium text-slate-600">
                  ＋ Create a new conversation
                </Text>
              </Pressable>
            ) : null}
          </View>
        </View>
      ) : (
        <Pressable
          accessibilityRole="button"
          disabled={busy}
          onPress={() => onNew(null, messages)}
          className="h-11 items-center justify-center rounded-[22px] bg-slate-100"
        >
          <Text className="text-center text-[12px] font-medium text-slate-600">
            Create a conversation with this request
          </Text>
        </Pressable>
      )}
      <Pressable
        accessibilityRole="button"
        onPress={() => setShowOthers(!showOthers)}
        className="min-h-11 items-center justify-center p-3"
      >
        <Text className="text-[11px] text-slate-500">
          {showOthers ? 'Hide conversations' : 'Choose another conversation'}
        </Text>
      </Pressable>
      {showOthers ? (
        <View className="rounded-[20px] bg-slate-100 p-3">
          <TextInput
            value={query}
            onChangeText={setQuery}
            placeholder="Search conversations or projects"
            placeholderTextColor={ink('#94a3b8')}
            accessibilityLabel="Search for another conversation"
            className="mb-2 rounded-[20px] bg-white px-3.5 py-2.5 text-[13.5px] text-slate-900"
          />
          {context.sessions
            .filter(s =>
              `${s.name} ${s.cwd}`.toLowerCase().includes(query.toLowerCase()),
            )
            .slice(0, 15)
            .map(s => (
              <Pressable
                key={s.key}
                accessibilityRole="button"
                disabled={busy}
                onPress={() => onContinue(s, messages)}
                className="border-b border-slate-200 py-3"
              >
                <Text className="text-[14px] font-medium tracking-[-0.2px] text-slate-900">
                  {s.name}
                </Text>
                <Text className="mt-0.5 text-[11.5px] text-slate-500">
                  {context.hosts.find(h => h.id === s.serverId)?.name} ·{' '}
                  {s.folder}
                </Text>
              </Pressable>
            ))}
        </View>
      ) : null}
      <Text className="mt-2 text-center text-[10px] leading-4 text-slate-400">
        The agent decides: it moves your request to another conversation, or
        keeps this one.
      </Text>
    </Animated.View>
  );
}

export function ChatScreen({
  onOpenSession,
  onBack,
  initialPrompt = '',
}: ChatScreenProps) {
  const ink = useInk();
  const palette = paletteFor(HUB_SWATCH, useIsDark());
  const insets = useSafeAreaInsets();
  const [headerHeight, setHeaderHeight] = useState(insets.top + 72);
  const { servers, routes, isLoaded } = useServers();
  const [chat, setChat] = useState<StartedChat | null>(null);
  // Se retiene si el primer envío falla: reintentar no crea otra sesión.
  const started = useRef<StartedChat | null>(null);
  const busyRef = useRef(false);
  const [busy, setBusy] = useState(false);
  const [stage, setStage] = useState('');
  const [sheet, setSheet] = useState<'agent' | 'model' | null>(null);
  const [initial, setInitial] = useState<NewSessionSheetProps['initial']>();
  const attempted = useRef(new Set<string>());
  const createdNew = useRef(new Map<string, SessionSummary>());
  const [failed, setFailed] = useState<ReadonlySet<string>>(new Set());
  /** El destino al que se está fundiendo el chat; cambia el encabezado. */
  const [fusing, setFusing] = useState<SessionSummary | null>(null);
  const morph = useRef(new Animated.Value(0)).current;
  const reachable = servers.filter(s => !!routes[s.id]?.baseUrl);
  // The conversation always runs on the hub's agent bridge, which reaches
  // the other hosts with its own tools.
  const agentHost = servers.find(s => s.agent);
  const selected = agentHost && routes[agentHost.id]?.baseUrl ? agentHost : undefined;
  const [provider, setProvider] = useState<ProviderName>('claude');
  const [model, setModel] = useState<string | null>(null);
  /** The saved agent and model are known: what is sent now uses them. */
  const [isChoiceReady, setIsChoiceReady] = useState(false);
  const [promptError, setPromptError] = useState('');
  useEffect(() => {
    savedDirectChoice().then(choice => {
      setProvider(choice.provider);
      setModel(choice.model);
      setIsChoiceReady(true);
    });
  }, []);
  const agentRoute = agentHost ? routes[agentHost.id] : undefined;
  const offered = PROVIDERS.filter(p => !agentHost?.providers?.length || agentHost.providers.includes(p));
  const chooseProvider = (next: ProviderName) => {
    setProvider(next);
    setModel(null);
    AsyncStorage.setItem(DIRECT_PROVIDER_KEY, next).catch(() => undefined);
    AsyncStorage.removeItem(DIRECT_MODEL_KEY).catch(() => undefined);
  };
  const chooseModel = (next: string | null) => {
    setModel(next);
    if (next) {
      AsyncStorage.setItem(DIRECT_MODEL_KEY, next).catch(() => undefined);
    } else {
      AsyncStorage.removeItem(DIRECT_MODEL_KEY).catch(() => undefined);
    }
  };

  /**
   * Opens the temporary session on the hub's agent. The hub agent finds
   * sessions and hosts with its own tools; only its folder is needed.
   */
  const openAgentChat = async (): Promise<StartedChat> => {
    if (!selected) {
      throw new Error('The hub agent is offline. Try again in a moment.');
    }
    const targets = [selected].map(s => ({
      id: s.id,
      name: s.name,
      baseUrl: routes[s.id]!.baseUrl,
      token: routes[s.id]!.token,
    }));
    const context = await loadDirectContext(targets, '');
    const host = context.hosts.find(h => h.id === selected.id);
    if (!host?.home) {
      throw new Error("Could not read the host's folder. Try again.");
    }
    const session = await createSession(host.baseUrl, host.token, host.id, {
      cwd: host.home,
      name: 'Direct chat',
      provider,
      model,
      disposableTtlMs: DIRECT_TTL_MS,
    });
    return { session, context };
  };

  // Opened ahead, while the user writes: starting the agent's process takes
  // most of a second, and the first message no longer waits for it.
  const warm = useRef<{ key: string; chat: Promise<StartedChat | null> } | null>(null);
  const warmKey = selected ? `${selected.id}|${provider}|${model ?? ''}` : '';
  const openAgentChatRef = useRef(openAgentChat);
  openAgentChatRef.current = openAgentChat;
  useEffect(() => {
    if (!warmKey || chat || started.current || warm.current?.key === warmKey) {
      return;
    }
    const previous = warm.current;
    warm.current = { key: warmKey, chat: openAgentChatRef.current().catch(() => null) };
    // A choice changed before anything was sent: drop the one opened for it.
    previous?.chat.then(old => {
      const route = old ? routes[old.session.serverId] : undefined;
      if (old && route?.baseUrl) {
        deleteSession(route.baseUrl, route.token, old.session.id).catch(() => undefined);
      }
    });
  }, [warmKey, chat, routes]);

  const start = async (text: string, images: MessageImage[]) => {
    if (busyRef.current) {
      throw new Error('Wait for the current send to finish');
    }
    if (!selected) {
      throw new Error(
        agentHost
          ? 'The hub agent is offline. Try again in a moment.'
          : 'The hub has no agent yet. Turn it on in the hub (CODIBY_HUB_AGENT=1).',
      );
    }
    busyRef.current = true;
    setBusy(true);
    try {
      let pending = started.current;
      if (!pending) {
        setStage('Opening your agent…');
        const ready = warm.current?.key === warmKey ? await warm.current.chat : null;
        warm.current = null;
        pending = ready ?? (await openAgentChat());
        started.current = pending;
        invalidateHome();
      }
      const route = routes[pending.session.serverId];
      if (!route?.baseUrl) {
        throw new Error("The temporary chat's host isn't responding");
      }
      setStage('Sending your request…');
      await sendMessage(
        route.baseUrl,
        pending.session.id,
        route.token,
        // Plain text: the hub agent's own steering (core provider/hub-agent.ts)
        // decides where the work goes.
        text,
        images,
      );
      setChat(pending);
    } finally {
      busyRef.current = false;
      setBusy(false);
      setStage('');
    }
  };

  // What came from the Home's bar goes out on its own, once. Until then (or if
  // it fails) it sits in the composer, so nothing written is ever lost.
  const promptSent = useRef(false);
  const startRef = useRef(start);
  startRef.current = start;
  const canSendPrompt =
    initialPrompt.length > 0 && isLoaded && isChoiceReady && selected !== undefined;
  useEffect(() => {
    if (!canSendPrompt || promptSent.current) {
      return;
    }
    promptSent.current = true;
    startRef
      .current(initialPrompt, [])
      .catch((cause: unknown) =>
        setPromptError(cause instanceof Error ? cause.message : 'Could not send'),
      );
  }, [canSendPrompt, initialPrompt]);

  /**
   * El chat temporal ya entregó su petición: se elimina, no se archiva —todo
   * lo que tenía viaja al destino—. Va en segundo plano; un fallo al borrarlo
   * no debe repetir el envío, y de todos modos caduca solo en 1 h.
   */
  const dropTemporary = () => {
    const pending = started.current;
    started.current = null;
    if (!pending) {
      return;
    }
    const route = routes[pending.session.serverId];
    if (route?.baseUrl) {
      deleteSession(route.baseUrl, route.token, pending.session.id)
        .catch(() => undefined)
        .finally(invalidateHome);
    }
  };

  const finish = (session: SessionSummary) => {
    dropTemporary();
    setChat(null);
    setInitial(undefined);
    invalidateHome();
    onOpenSession(session);
  };

  /**
   * «Fusión en sitio»: el historial del destino queda en caché antes de
   * animar, el encabezado y la tarjeta se transforman, y `App` funde el
   * destino encima sin deslizarlo. El destino envía la petición él mismo,
   * así que la animación nunca espera a la red y un fallo se reintenta con
   * la burbuja de siempre.
   *
   * El chat directo no se limpia aquí: seguiría pintándose debajo del
   * fundido. Se desmonta cuando `App` cambia de pestaña al terminar.
   */
  const fuseInto = async (
    session: SessionSummary,
    route: { baseUrl: string; token: string },
    handoff: { text: string; images: MessageImage[] },
  ) => {
    if (readMessages(session.key) === null) {
      const page = await Promise.race([
        fetchMessages(route.baseUrl, session.id, route.token, LATEST_SEQ).catch(
          () => null,
        ),
        sleep(PREFETCH_TIMEOUT_MS),
      ]);
      if (page !== null) {
        writeMessages(session.key, page.messages, page.hasMore);
      }
    }
    setFusing(session);
    await new Promise<void>(resolve =>
      Animated.timing(morph, {
        toValue: 1,
        duration: MORPH_MS,
        useNativeDriver: true,
      }).start(() => resolve()),
    );
    dropTemporary();
    invalidateHome();
    onOpenSession(session, {
      inPlace: true,
      handoff: { ...handoff, note: 'Moved here from Direct chat' },
    });
  };

  /**
   * El chat temporal ya hizo el trabajo: se conserva tal cual —mismo agente,
   * mismo historial— y se abre como una sesión normal, sin archivarlo.
   */
  const keepHere = async (temp: SessionSummary, title: string) => {
    const route = routes[temp.serverId];
    if (!route?.baseUrl) {
      throw new Error("The conversation's host isn't responding");
    }
    await keepSession(route.baseUrl, route.token, temp.id, title);
    // El agente pudo cambiar de carpeta con `ui_set_working_directory`.
    const fresh = await fetchSessions(route.baseUrl, route.token, temp.serverId)
      .then(list => list.find(s => s.id === temp.id))
      .catch(() => undefined);
    started.current = null;
    finish(fresh ?? { ...temp, name: title, disposableTtlMs: null });
  };

  /** Lleva la petición al destino. Sin chat temporal vivo no hay qué mover. */
  const deliver = async (
    recommendation: DirectRecommendation,
    messages: ChatMessage[],
  ): Promise<boolean> => {
    if (busyRef.current || !started.current) {
      return false;
    }
    busyRef.current = true;
    setBusy(true);
    try {
      if (recommendation.kind === 'here') {
        await keepHere(started.current.session, recommendation.title);
        return true;
      }
      const destinationId =
        recommendation.kind === 'continue'
          ? recommendation.session.serverId
          : recommendation.serverId;
      const route = routes[destinationId];
      if (!route?.baseUrl) {
        throw new Error("The destination's host isn't responding");
      }
      const handoff = directHandoff(messages);
      let session: SessionSummary;
      if (recommendation.kind === 'continue') {
        session = { ...recommendation.session, isOpen: true };
        if (!recommendation.session.isOpen) {
          await setSessionStatus(
            route.baseUrl,
            route.token,
            session.id,
            'open',
          );
        }
      } else {
        // Si el primer envío falla, el reintento reusa la sesión ya creada.
        const key = `${destinationId}\n${recommendation.cwd}\n${recommendation.title}`;
        session =
          createdNew.current.get(key) ??
          (await createSession(route.baseUrl, route.token, destinationId, {
            cwd: recommendation.cwd,
            name: recommendation.title,
            provider: await savedProvider(),
            model: null,
          }));
        createdNew.current.set(key, session);
      }
      createdNew.current.clear();
      await fuseInto(session, route, {
        text: handoff.text,
        images: handoff.images ?? [],
      });
      return true;
    } catch (error) {
      Alert.alert(
        recommendation.kind === 'continue'
          ? 'Could not continue'
          : recommendation.kind === 'here'
          ? 'Could not keep the conversation'
          : 'Could not create the conversation',
        error instanceof Error ? error.message : 'Try again',
      );
      return false;
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };

  /** La decisión del agente se ejecuta una sola vez por respuesta. */
  const autoRoute = (
    messageId: string,
    recommendation: DirectRecommendation,
    messages: ChatMessage[],
  ) => {
    if (attempted.current.has(messageId)) {
      return;
    }
    attempted.current.add(messageId);
    deliver(recommendation, messages).then(ok => {
      if (!ok) {
        setFailed(current => new Set(current).add(messageId));
      }
    });
  };

  const continueIn = async (
    session: SessionSummary,
    messages: ChatMessage[],
  ) => {
    await deliver({ kind: 'continue', session, reason: '' }, messages);
  };

  const newConversation = (
    recommendation: DirectRecommendation | null,
    messages: ChatMessage[],
  ) => {
    if (busyRef.current || !chat) {
      return;
    }
    const session =
      recommendation?.kind === 'continue' ? recommendation.session : null;
    const id =
      recommendation?.kind === 'new'
        ? recommendation.serverId
        : session?.serverId ?? chat.session.serverId;
    const home = chat.context.hosts.find(h => h.id === id)?.home ?? '';
    const handoff = directHandoff(messages);
    setInitial({
      serverId: id,
      cwd:
        recommendation?.kind === 'new'
          ? recommendation.cwd
          : session?.cwd ?? home,
      name: recommendation?.kind === 'new' ? recommendation.title : '',
      ...handoff,
    });
  };

  const controls = (
    <View className="min-w-0 flex-1 flex-row items-center justify-between">
      <ControlChip
        text={AGENT_NAMES[provider]}
        label={`Agent: ${AGENT_NAMES[provider]}`}
        disabled={busy}
        onPress={() => setSheet('agent')}
      />
      <ControlChip
        text={model === null ? 'Default' : modelName(model)}
        label={`Model: ${model ?? 'default'}`}
        disabled={busy}
        onPress={() => setSheet('model')}
      />
    </View>
  );
  const header = (
    <View
      style={{ paddingTop: insets.top }}
      onLayout={event => setHeaderHeight(event.nativeEvent.layout.height)}
      className="flex-row items-center px-1 pb-0.5"
    >
      <Pressable
        accessibilityRole="button"
        accessibilityLabel="Back to conversations"
        onPress={onBack}
        className="h-10 w-10 items-center justify-center rounded-full active:bg-slate-500/15"
      >
        <BackIcon size={19} color={ink('#0f172a')} />
      </Pressable>
      <View className="h-10 flex-1 justify-center">
        <Animated.View
          style={{
            opacity: morph.interpolate({ inputRange: [0, 0.5, 1], outputRange: [1, 0, 0] }),
          }}
        >
          <Text className="text-[14px] font-semibold tracking-[-0.2px] text-slate-900">
            Hub
          </Text>
        </Animated.View>
        {fusing !== null ? (
          // El nombre del destino entra donde estaba «Direct»: es lo que hace
          // que el cambio se lea como la misma conversación que sigue.
          <Animated.View
            style={{
              opacity: morph.interpolate({ inputRange: [0, 0.5, 1], outputRange: [0, 0, 1] }),
              transform: [
                {
                  translateY: morph.interpolate({
                    inputRange: [0.5, 1],
                    outputRange: [4, 0],
                    extrapolate: 'clamp',
                  }),
                },
              ],
            }}
            className="absolute inset-0 justify-center"
          >
            <Text
              numberOfLines={1}
              className="text-[14px] font-semibold tracking-[-0.2px] text-slate-900"
            >
              {fusing.name}
            </Text>
          </Animated.View>
        ) : null}
      </View>
    </View>
  );

  return (
    <View
      style={{
        backgroundColor: palette.to,
        backgroundImage: `linear-gradient(155deg, ${palette.from} 0%, ${palette.to} 78%)`,
      }}
      className="flex-1"
    >
      {chat ? (
        <SessionChatScreen
          key={chat.session.key}
          session={chat.session}
          onClose={onBack}
          directChat={{
            header,
            busy,
            renderDestination: messages => (
              <Destination
                messages={messages}
                context={chat.context}
                busy={busy}
                failed={failed}
                hereServerId={chat.session.serverId}
                morph={morph}
                onAuto={autoRoute}
                onDeliver={deliver}
                onContinue={continueIn}
                onNew={newConversation}
              />
            ),
          }}
        />
      ) : (
        <>
          {header}
          <View className="flex-1" style={{ paddingBottom: insets.bottom }}>
            <KeyboardAvoidingView
              behavior="padding"
              keyboardVerticalOffset={headerHeight}
              className="flex-1"
            >
              {/* La misma tarjeta de cualquier conversación, aún vacía. */}
              <View className="mx-[5px] flex-1 items-center justify-center overflow-hidden rounded-[18px] border border-slate-500/20 bg-white px-8">
                {busy ? (
                  <ActivityIndicator
                    accessibilityLabel={stage}
                    color={ink('#64748b')}
                  />
                ) : promptError.length > 0 ? (
                  <Text className="text-center text-[13px] leading-5 text-rose-700">
                    {promptError}
                  </Text>
                ) : isLoaded && !reachable.length ? (
                  <Text className="text-center text-[13px] leading-5 text-amber-700">
                    No host is responding. Check the connections in Settings.
                  </Text>
                ) : (
                  <>
                    <ChatIcon size={26} color={palette.accentInk} />
                    <Text className="mt-3 text-center text-[17px] font-medium tracking-[-0.3px] text-slate-900">
                      What's on your mind?
                    </Text>
                  </>
                )}
              </View>
              <View className="h-1.5" />
              <Composer
                onSend={start}
                initialText={initialPrompt}
                accent={palette}
                disabled={busy || !isLoaded || !reachable.length}
                placeholder="What do you want to do?"
                context={controls}
              />
            </KeyboardAvoidingView>
          </View>
        </>
      )}
      <OptionSheet
        visible={sheet === 'agent'}
        options={offered.map(id => ({ id, label: AGENT_NAMES[id] }))}
        current={provider}
        onSelect={chooseProvider}
        onClose={() => setSheet(null)}
      />
      <ModelPicker
        visible={sheet === 'model'}
        baseUrl={agentRoute?.baseUrl ?? ''}
        token={agentRoute?.token ?? ''}
        provider={provider}
        current={model}
        onSelect={next => {
          setSheet(null);
          chooseModel(next);
        }}
        onClose={() => setSheet(null)}
      />
      <NewSessionSheet
        visible={initial !== undefined}
        sessions={chat?.context.sessions ?? []}
        initial={initial}
        onCancel={() => setInitial(undefined)}
        onCreated={finish}
      />
    </View>
  );
}
