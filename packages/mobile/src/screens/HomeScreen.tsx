import AsyncStorage from '@react-native-async-storage/async-storage';
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactElement,
} from 'react';
import {
  ActivityIndicator,
  Alert,
  Pressable,
  Text,
  useWindowDimensions,
  View,
} from 'react-native';
import Animated, {
  useAnimatedRef,
  useAnimatedScrollHandler,
  useSharedValue,
} from 'react-native-reanimated';
import { useSafeAreaInsets } from 'react-native-safe-area-context';

import { planAutoGroup } from '../api/autoGroup';
import { fetchArchived, fetchHome, invalidateHome } from '../api/home';
import {
  loadHomeSnapshot,
  peekHomeSnapshot,
  saveHomeSnapshot,
  type HomeSnapshot,
} from '../api/homeSnapshot';
import {
  applyGrouping,
  moveSessionsToGroup,
  savePinned,
  savePinnedGroups,
  type GroupAssignment,
  type ProjectDef,
  type TabGroup,
} from '../api/preferences';
import {
  deleteSession,
  fetchAllSessions,
  parseSessionList,
  renameSession,
  setSessionStatus,
} from '../api/sessions';
import type { SessionSummary } from '../api/types';
import { useLiveSessions, type LiveTarget } from '../api/useLiveSessions';
import { usePrefetchChats } from '../api/usePrefetchChats';
import { useRequest } from '../api/useRequest';
import { useSessionPreviews } from '../api/useSessionPreviews';
import {
  ArchiveIcon,
  CloseIcon,
  MoveToGroupIcon,
  PinIcon,
  RenameDialog,
  RenameIcon,
  TrashIcon,
} from '../components/SessionList';
import {
  HUB_BUTTON_CLEARANCE,
  HubButton,
  SearchBar,
  SearchResults,
  SessionLine,
  SpaceBackdrop,
  SpacePage,
  SpaceRail,
  SpaceSheet,
  UndoToast,
  type SpaceActivity,
} from '../components/Spaces';
import { useServers } from '../config/ServerConfigContext';
import type { Drafts } from '../lib/drafts';
import {
  foreignEntries,
  groupKeys,
  keyedGroups,
  resolveGroups,
  type ServerGroupMap,
} from '../lib/groupTree';
import { isUnread, useSeen } from '../lib/seen';
import { paletteFor } from '../lib/spacePalette';
import {
  buildSpaces,
  clearable,
  HUB_KEY,
  inboxRows,
  INBOX_KEY,
  NO_PROJECT_KEY,
  projectOf,
  search,
  spaceRows,
  type Row,
  type Signals,
  type Space,
  type SpaceInput,
} from '../lib/spaces';
import { publishSpaces, setSpaceTint, useSpaceStore } from '../lib/spaceStore';
import { useInk, useIsDark } from '../theme';
import { MoveToGroupSheet } from './MoveToGroupSheet';
import { ServerSheet } from './ServerSheet';

export interface HomeScreenProps {
  readonly onOpenSession: (session: SessionSummary) => void;
  readonly drafts: Drafts;
  /** The direct chat; with text, that text is already sent. */
  readonly onOpenDirect: (text: string) => void;
  readonly onOpenAgent: () => void;
  readonly onOpenSettings: () => void;
}

/** Fuera del JSX por `no-inline-styles`. */
const HIDDEN = { opacity: 0 } as const;

/** Dónde guarda el teléfono los últimos proyectos, para pintarlos al abrir. */
const PROJECT_DEFS_KEY = 'codiby.project-defs';

/** Qué carpetas dejaste abiertas. Es de este teléfono, no del proyecto. */
const EXPANDED_KEY = 'codiby.expanded-groups';

/**
 * Dónde guardaba el teléfono los grupos anclados antes de que pasaran al
 * bridge (`pinnedGroupIds`). Solo se lee una vez, para migrarlos.
 */
const LEGACY_PINNED_GROUPS_KEY = 'codiby.pinned-groups';

/** Lo que cada máquina respondió, para traducir claves de grupo a sus ids. */
interface ServerGroups {
  readonly baseUrl: string;
  readonly token: string;
  readonly groups: TabGroup[];
}

/** Ids de UNA máquina para una lista de claves de grupo, en ese orden. */
function idsForKeys(server: ServerGroups, keys: string[]): string[] {
  const byKey = new Map<string, string[]>();
  for (const [id, key] of groupKeys(server.groups)) {
    byKey.set(key, [...(byKey.get(key) ?? []), id]);
  }
  return keys.flatMap(key => byKey.get(key) ?? []);
}

/**
 * The Home: one page per Space, side by side. The first is the Inbox.
 *
 * Spaces are the desktop's projects, so everything here —folders, pins, which
 * session belongs where— comes from each machine's bridge and is the same on
 * every device. Only colours, open folders and what you have read are local.
 */
export function HomeScreen({
  onOpenSession,
  drafts,
  onOpenDirect,
  onOpenAgent,
  onOpenSettings,
}: HomeScreenProps) {
  const ink = useInk();
  const dark = useIsDark();
  const { width } = useWindowDimensions();
  const { servers, routes, isLoaded, refreshRoutes } = useServers();
  const insets = useSafeAreaInsets();
  const seen = useSeen();
  const { tints } = useSpaceStore();

  // Multiselección: el arreglo es la fuente de verdad, y estar vacío es lo
  // que define «no hay modo selección».
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [isWorking, setIsWorking] = useState(false);
  const [isRenaming, setIsRenaming] = useState(false);
  const [isMoving, setIsMoving] = useState(false);
  const [showServers, setShowServers] = useState(false);
  const [isSearching, setIsSearching] = useState(false);
  const [query, setQuery] = useState('');
  const closeSearch = useCallback(() => {
    setIsSearching(false);
    setQuery('');
  }, []);
  const [isSpaceOpen, setIsSpaceOpen] = useState(false);
  /** The Space on screen. */
  const [spaceKey, setSpaceKey] = useState(INBOX_KEY);
  /** Pages already drawn; the rest wait until you get near them. */
  const [visited, setVisited] = useState<readonly string[]>([INBOX_KEY]);
  const [expanded, setExpanded] = useState<readonly string[]>([]);
  const [olderOpen, setOlderOpen] = useState<readonly string[]>([]);
  /** The Space whose archived sessions are unfolded. */
  const [archivedOpen, setArchivedOpen] = useState<string | null>(null);
  const [cleared, setCleared] = useState<SessionSummary[]>([]);
  /** Archived here and not yet confirmed by the bridge. */
  const [hidden, setHidden] = useState<ReadonlySet<string>>(new Set());
  /** `null` hasta que algún bridge los mande. */
  const [projectDefs, setProjectDefs] = useState<ProjectDef[] | null>(null);
  /** serverId → identidad de su máquina, para casar carpetas de proyecto. */
  const [hostByServer, setHostByServer] = useState<
    Record<string, string | null>
  >({});
  /**
   * Grupos anclados, **en orden de anclaje**: la posición en el arreglo es el
   * dato, no un adorno. Cada bridge guarda los suyos; aquí van por nombre
   * normalizado, igual que `groups`.
   */
  const [pinnedGroups, setPinnedGroups] = useState<string[]>([]);
  const [serverGroups, setServerGroups] = useState<ServerGroups[]>([]);
  const [pinnedIds, setPinnedIds] = useState<string[]>([]);
  const [groups, setGroups] = useState<TabGroup[]>([]);
  const [serverMaps, setServerMaps] = useState<ServerGroupMap[]>([]);
  const prefsSeq = useRef(0);
  /** Si ya llegaron las preferencias de verdad: la foto no las pisa. */
  const hasLivePrefs = useRef(false);
  /**
   * Lo que enseñó el Home la última vez. `undefined` mientras se lee (unos
   * milisegundos), `null` si no había nada guardado.
   */
  const [snapshot, setSnapshot] = useState<HomeSnapshot | null | undefined>(
    peekHomeSnapshot,
  );

  useEffect(() => {
    let cancelled = false;
    loadHomeSnapshot().then(saved => {
      if (cancelled) {
        return;
      }
      setSnapshot(saved);
      if (saved !== null && !hasLivePrefs.current) {
        setGroups(saved.groups);
        setServerMaps(saved.serverMaps);
        setPinnedIds(saved.pinnedIds);
        setPinnedGroups(saved.pinnedGroups);
      }
    });
    return () => {
      cancelled = true;
    };
  }, []);

  /** Servidores con ruta viva, que son a los que tiene sentido preguntar. */
  const reachable = useMemo(
    () =>
      servers
        .map(server => routes[server.id])
        .filter(
          (route): route is NonNullable<typeof route> =>
            route !== undefined && route.baseUrl.length > 0,
        ),
    [servers, routes],
  );

  const reachableKey = reachable
    .map(route => `${route.server.id}|${route.baseUrl}`)
    .join(';');

  const load = useCallback(
    () =>
      fetchAllSessions(
        reachable.map(route => ({
          id: route.server.id,
          baseUrl: route.baseUrl,
          token: route.token,
        })),
        (baseUrl, token, serverId) =>
          fetchHome(baseUrl, token, serverId).then(home => home.sessions),
      ),
    // `reachableKey` resume lo que de verdad cambia la petición; `reachable`
    // se recrea en cada render y reharía la carga sin parar.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [reachableKey],
  );

  const { state, refresh: refreshList } = useRequest(
    load,
    isLoaded && reachable.length > 0,
  );

  /** Recargar tras un cambio no puede reutilizar la respuesta de antes. */
  const refresh = useCallback(() => {
    invalidateHome();
    refreshList();
  }, [refreshList]);

  /**
   * Cada bridge guarda sus propias preferencias, así que hay que preguntarle a
   * todos y fundir.
   *
   * Los grupos se funden por **nombre**, no por id: cada máquina crea sus
   * grupos por su cuenta, así que «utilityprofit» tiene un UUID distinto en
   * cada una y fundir por id dejaba dos chips con el mismo nombre. El id
   * sintético que se usa aquí es el propio nombre normalizado, así que el
   * filtro por grupo sigue funcionando sin cambios.
   */
  const loadPreferences = useCallback(() => {
    if (!isLoaded || reachable.length === 0) {
      return;
    }
    const seq = ++prefsSeq.current;
    const hostIds: Record<string, string | null> = {};
    Promise.all(
      reachable.map(route =>
        // Misma petición que la lista (`fetchHome` la comparte): una sola
        // ida y vuelta por máquina trae las dos cosas.
        fetchHome(route.baseUrl, route.token, route.server.id)
          .then(home => {
            hostIds[route.server.id] = home.hostId;
            return home.preferences;
          })
          .catch(() => null),
      ),
    ).then(results => {
      // Se recarga tras cada refresco de la lista: una respuesta lenta de una
      // carga vieja no puede pisar a una más nueva.
      if (seq !== prefsSeq.current) {
        return;
      }
      // `results` va en el mismo orden que `reachable`, así que el índice dice
      // de qué servidor viene cada bloque de preferencias.
      const serverIdAt = (index: number) => reachable[index]?.server.id ?? '';
      const byName = new Map<string, TabGroup>();
      /** id original de cada servidor → clave compartida por nombre. */
      const idToKey = new Map<string, string>();
      const pinned: string[] = [];
      const pinnedGroupKeys: string[] = [];
      let hasServerPins = false;
      const answered: ServerGroups[] = [];

      // Primera pasada: todos los grupos de todas las máquinas. Tiene que
      // completarse antes de traducir las sesiones, porque una sesión de un
      // servidor puede apuntar a un grupo que solo se vio en otro.
      for (const [index, prefs] of results.entries()) {
        if (prefs === null) {
          continue;
        }
        const serverId = serverIdAt(index);
        for (const [id, key] of groupKeys(prefs.groups)) {
          idToKey.set(id, key);
        }
        for (const group of keyedGroups(prefs.groups)) {
          // Gana el primero en aparecer: el color es cosmético y no vale la
          // pena resolver el conflicto cuando dos máquinas lo tienen distinto.
          if (!byName.has(group.id)) {
            byName.set(group.id, group);
          }
        }
        pinned.push(...prefs.pinnedIds.map(id => `${serverId}:${id}`));
        answered.push({
          baseUrl: reachable[index]?.baseUrl ?? '',
          token: reachable[index]?.token ?? '',
          groups: prefs.groups,
        });
      }

      // Anclados en el orden de la primera máquina que los tenga; las demás
      // solo añaden los que falten.
      for (const prefs of results) {
        if (prefs === null || prefs.pinnedGroupIds === null) {
          continue;
        }
        hasServerPins = true;
        for (const id of prefs.pinnedGroupIds) {
          const key = idToKey.get(id);
          if (key !== undefined && !pinnedGroupKeys.includes(key)) {
            pinnedGroupKeys.push(key);
          }
        }
      }

      // Cada mapa se guarda con su máquina y sin cruzarlo todavía con las
      // sesiones: el escritorio guarda aquí también las de sus remotos, y cuál
      // manda se decide en `resolveGroups`, cuando ya se sabe de quién es cada
      // sesión.
      const maps: ServerGroupMap[] = [];
      for (const [index, prefs] of results.entries()) {
        if (prefs === null) {
          continue;
        }
        const map: Record<string, string> = {};
        for (const [sessionId, groupId] of Object.entries(
          prefs.groupBySession,
        )) {
          const key = idToKey.get(groupId);
          if (key !== undefined) {
            map[sessionId] = key;
          }
        }
        maps.push({ serverId: serverIdAt(index), map });
      }

      // Proyectos: cada máquina guarda una copia de los suyos; gana la versión
      // más nueva de cada uno.
      const projectById = new Map<string, ProjectDef>();
      let sawProjects = false;
      for (const prefs of results) {
        if (prefs === null || prefs.projects === null) {
          continue;
        }
        sawProjects = true;
        for (const def of prefs.projects) {
          const known = projectById.get(def.id);
          if (known === undefined || def.updatedAt > known.updatedAt) {
            projectById.set(def.id, def);
          }
        }
      }
      if (sawProjects) {
        setProjectDefs([...projectById.values()]);
      }
      setHostByServer(current => ({ ...current, ...hostIds }));

      hasLivePrefs.current = true;
      setGroups([...byName.values()]);
      setServerMaps(maps);
      setPinnedIds(pinned);
      setServerGroups(answered);

      if (hasServerPins) {
        setPinnedGroups(pinnedGroupKeys);
        return;
      }
      // Ningún bridge guardó anclados todavía: subir los que el teléfono tenía
      // en local, una sola vez.
      AsyncStorage.getItem(LEGACY_PINNED_GROUPS_KEY)
        .then(raw => {
          const legacy: unknown = JSON.parse(raw ?? 'null');
          if (!Array.isArray(legacy)) {
            return;
          }
          const keys = legacy.filter(
            (key): key is string => typeof key === 'string',
          );
          setPinnedGroups(keys);
          return Promise.all(
            answered.map(server =>
              savePinnedGroups(
                server.baseUrl,
                server.token,
                idsForKeys(server, keys),
              ),
            ),
          ).then(() => AsyncStorage.removeItem(LEGACY_PINNED_GROUPS_KEY));
        })
        .catch(() => {
          // Se reintenta en la próxima carga: la clave local sigue ahí.
        });
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [reachableKey, isLoaded]);

  // Las preferencias se vuelven a pedir cada vez que llega la lista (al abrir,
  // al tirar para refrescar y cuando el socket avisa de un cambio): sin eso, lo
  // que se agrupaba en el escritorio no llegaba al teléfono hasta reiniciarlo.
  useEffect(loadPreferences, [loadPreferences, state.data]);

  useEffect(() => {
    AsyncStorage.getItem(EXPANDED_KEY)
      .then(raw => {
        const saved: unknown = JSON.parse(raw ?? 'null');
        if (Array.isArray(saved)) {
          setExpanded(saved.filter((key): key is string => typeof key === 'string'));
        }
      })
      .catch(() => undefined);
  }, []);

  const toggleGroup = useCallback((key: string) => {
    setExpanded(current => {
      const next = current.includes(key)
        ? current.filter(other => other !== key)
        : [...current, key];
      AsyncStorage.setItem(EXPANDED_KEY, JSON.stringify(next)).catch(
        () => undefined,
      );
      return next;
    });
  }, []);

  /**
   * Anclar añade al final: el que ancles ahora queda debajo de los que ya
   * estaban, que es lo que uno espera al ir anclando de uno en uno.
   *
   * Cada máquina recibe solo los ids de sus grupos. Una que no respondió en la
   * última carga no está en `serverGroups` y conserva lo que tenía, así que una
   * desconexión pasajera no le borra los anclados.
   */
  const toggleGroupPin = useCallback(
    (key: string) => {
      const next = pinnedGroups.includes(key)
        ? pinnedGroups.filter(other => other !== key)
        : [...pinnedGroups, key];
      setPinnedGroups(next);
      for (const server of serverGroups) {
        savePinnedGroups(
          server.baseUrl,
          server.token,
          idsForKeys(server, next),
        ).catch(() => {
          // Perderlo solo cuesta que la próxima carga lo muestre sin anclar.
        });
      }
    },
    [pinnedGroups, serverGroups],
  );

  // Mientras la red no contesta se pinta la foto: la lista de la última vez es
  // mejor que una pantalla vacía, y la red corrige en cuanto llega.
  const fetched = useMemo(
    () => state.data?.sessions ?? snapshot?.sessions ?? [],
    [state.data, snapshot],
  );

  /**
   * Listas que el bridge empujó por el socket después de la última lectura.
   * Mandan sobre lo leído de esa máquina hasta la próxima lectura completa.
   */
  const [pushed, setPushed] = useState<Record<string, SessionSummary[]>>({});
  useEffect(() => setPushed({}), [state.data]);

  const onSessionList = useCallback((serverId: string, list: unknown[]) => {
    try {
      // Un bridge anterior al filtro empuja también las archivadas.
      const sessions = parseSessionList(list, serverId).filter(
        item => item.isOpen,
      );
      setPushed(current => ({ ...current, [serverId]: sessions }));
    } catch {
      // Una trama rara no tumba la lista: se queda la última buena.
    }
  }, []);

  /**
   * Las archivadas llegan a petición: se piden al desplegarlas, y otra vez
   * tras cada recarga mientras siga abierta. `null` hasta la primera respuesta.
   */
  const [archivedList, setArchivedList] = useState<SessionSummary[] | null>(null);
  const [archivedFailed, setArchivedFailed] = useState(false);
  const isShowingArchived = archivedOpen !== null;
  useEffect(() => {
    if (!isShowingArchived || !isLoaded || reachable.length === 0) {
      return;
    }
    let cancelled = false;
    Promise.all(
      reachable.map(route =>
        fetchArchived(route.baseUrl, route.token, route.server.id).catch(
          () => null,
        ),
      ),
    ).then(lists => {
      if (cancelled) {
        return;
      }
      const answered = lists.filter(list => list !== null);
      setArchivedFailed(answered.length === 0);
      if (answered.length > 0) {
        setArchivedList(answered.flat());
      }
    });
    return () => {
      cancelled = true;
    };
    // `reachableKey` resume `reachable`, que se recrea en cada render.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isShowingArchived, isLoaded, reachableKey, state.data]);

  const openSessions = useMemo(() => {
    const pushedIds = Object.keys(pushed);
    if (pushedIds.length === 0) {
      return fetched;
    }
    return [
      ...fetched.filter(item => !pushedIds.includes(item.serverId)),
      ...pushedIds.flatMap(id => pushed[id] ?? []),
    ];
  }, [fetched, pushed]);

  /** Activas y, si ya se pidieron, archivadas. Manda la activa si está en las dos. */
  const rawAll = useMemo(() => {
    if (archivedList === null) {
      return openSessions;
    }
    const openKeys = new Set(openSessions.map(item => item.key));
    return [
      ...openSessions,
      ...archivedList.filter(item => !openKeys.has(item.key)),
    ];
  }, [openSessions, archivedList]);

  /** Un socket por servidor, vigilando solo sus sesiones activas. */
  const liveTargets = useMemo<LiveTarget[]>(
    () =>
      reachable.map(route => ({
        id: route.server.id,
        sessionIds: rawAll
          .filter(item => item.serverId === route.server.id && item.isOpen)
          .map(item => item.id),
      })),
    [reachable, rawAll],
  );

  const live = useLiveSessions(
    liveTargets,
    isLoaded && state.data !== null,
    refresh,
    onSessionList,
  );

  /**
   * La lista con la hora de cada sesión al día. Un mensaje por el socket la
   * sube a su sitio sin pedir nada a la red.
   */
  const all = useMemo(
    () =>
      rawAll.map(item => {
        const at = live[item.key]?.lastAt ?? null;
        const sentAt = live[item.key]?.lastSentAt ?? null;
        const updatedAt = at !== null && at > item.updatedAt ? at : item.updatedAt;
        const lastSentAt =
          sentAt !== null && sentAt > item.lastSentAt ? sentAt : item.lastSentAt;
        return updatedAt === item.updatedAt && lastSentAt === item.lastSentAt
          ? item
          : { ...item, updatedAt, lastSentAt };
      }),
    [rawAll, live],
  );
  const failedIds = useMemo(() => state.data?.failed ?? [], [state.data]);

  const groupBySession = useMemo(
    () => resolveGroups(all, serverMaps),
    [all, serverMaps],
  );

  /** clave de sesión → id de su proyecto (las que no son de ninguno, fuera). */
  const projectBySession = useMemo(() => {
    const out: Record<string, string> = {};
    if (projectDefs === null) {
      return out;
    }
    for (const item of all) {
      const id = projectOf(item.cwd, hostByServer[item.serverId] ?? null, projectDefs);
      if (id !== null) {
        out[item.key] = id;
      }
    }
    return out;
  }, [all, projectDefs, hostByServer]);

  /** Los proyectos ya llegaron y se sabe la máquina de cada servidor. */
  const canScope =
    projectDefs !== null &&
    Object.values(hostByServer).some(hostId => hostId !== null);

  // Los proyectos se recuerdan para que el título salga bien al abrir, antes
  // de que conteste la red.
  useEffect(() => {
    AsyncStorage.getItem(PROJECT_DEFS_KEY)
      .then(raw => {
        const saved = JSON.parse(raw ?? 'null') as {
          defs?: unknown;
          hosts?: unknown;
        } | null;
        if (Array.isArray(saved?.defs)) {
          setProjectDefs(current => current ?? (saved.defs as ProjectDef[]));
        }
        if (saved?.hosts !== null && typeof saved?.hosts === 'object') {
          setHostByServer(current => ({
            ...(saved.hosts as Record<string, string | null>),
            ...current,
          }));
        }
      })
      .catch(() => undefined);
  }, []);
  useEffect(() => {
    if (projectDefs !== null) {
      AsyncStorage.setItem(
        PROJECT_DEFS_KEY,
        JSON.stringify({ defs: projectDefs, hosts: hostByServer }),
      ).catch(() => undefined);
    }
  }, [projectDefs, hostByServer]);

  /** Open sessions, the one you last wrote in first. */
  const open = useMemo(
    () =>
      all
        .filter(session => session.isOpen && !hidden.has(session.key))
        .sort((a, b) => b.lastSentAt - a.lastSentAt),
    [all, hidden],
  );

  // Solo se ocultan hasta que el bridge lo confirma: si una archivada vuelve a
  // abrirse después (otro dispositivo, un mensaje nuevo), tiene que verse.
  useEffect(() => {
    setHidden(keys => {
      const stillOpen = all.filter(item => item.isOpen && keys.has(item.key));
      return stillOpen.length === keys.size
        ? keys
        : new Set(stillOpen.map(item => item.key));
    });
  }, [all]);

  /** The hub's own chats, plus temporary ones on any machine. */
  const isHubChat = useCallback(
    (session: SessionSummary) =>
      Boolean(session.disposableTtlMs) ||
      // Bridges that do not send the lifetime still file them in this folder.
      groupBySession[session.key] === 'disposables' ||
      servers.some(server => server.agent && server.id === session.serverId),
    [groupBySession, servers],
  );
  const spaceKeyOf = useCallback(
    (session: SessionSummary) =>
      isHubChat(session)
        ? HUB_KEY
        : (canScope ? projectBySession[session.key] : undefined) ??
          NO_PROJECT_KEY,
    [canScope, projectBySession, isHubChat],
  );

  const spaces = useMemo(
    () =>
      buildSpaces(
        canScope ? projectDefs ?? [] : [],
        new Set(open.map(spaceKeyOf)),
        tints,
        spaceKey,
      ),
    [canScope, projectDefs, open, spaceKeyOf, tints, spaceKey],
  );
  const palettes = useMemo(
    () => spaces.map(space => paletteFor(space.swatch, dark)),
    [spaces, dark],
  );
  const current = Math.max(
    0,
    spaces.findIndex(space => space.key === spaceKey),
  );
  const space = spaces[current]!;

  const spaceBySession = useMemo(() => {
    const byKey = new Map(spaces.map(entry => [entry.key, entry]));
    const out: Record<string, Space> = {};
    for (const session of all) {
      const found = byKey.get(spaceKeyOf(session));
      if (found !== undefined) {
        out[session.key] = found;
      }
    }
    return out;
  }, [spaces, all, spaceKeyOf]);

  // El chat las necesita para su color y para saltar entre las recientes.
  useEffect(
    () =>
      publishSpaces(
        spaceBySession,
        open.filter(session => !isHubChat(session)),
      ),
    [spaceBySession, open, isHubChat],
  );

  const scrollX = useSharedValue(0);
  const pull = useSharedValue(0);
  const openSearch = useCallback(() => setIsSearching(true), []);
  const hubColors = useMemo(
    () => spaces.map(entry => paletteFor(entry.swatch, false).accent),
    [spaces],
  );
  const pager = useAnimatedRef<Animated.ScrollView>();
  const onScroll = useAnimatedScrollHandler(event => {
    scrollX.value = event.contentOffset.x;
  });

  const show = useCallback((key: string) => {
    setSpaceKey(key);
    setIsSearching(false);
    setQuery('');
    setVisited(seenPages =>
      seenPages.includes(key) ? seenPages : [...seenPages, key],
    );
  }, []);
  const goTo = useCallback(
    (index: number, animated = true) => {
      const target = spaces[index];
      if (target !== undefined) {
        show(target.key);
        pager.current?.scrollTo({ x: index * width, animated });
      }
    },
    [spaces, show, pager, width],
  );
  // Si aparece o se va un proyecto antes del que miras, o gira la pantalla, la
  // página cambia de sitio: se sigue en el mismo Space, sin animación.
  const placed = useRef({ current, width });
  useEffect(() => {
    const previous = placed.current;
    placed.current = { current, width };
    if (previous.width !== width || Math.round(scrollX.value / width) !== current) {
      if (previous.width !== width || previous.current !== current) {
        requestAnimationFrame(() =>
          pager.current?.scrollTo({
            x: current * width,
            animated: previous.width === width,
          }),
        );
      }
    }
  }, [current, width, pager, scrollX]);

  const isOfflineOf = useCallback(
    (session: SessionSummary) =>
      (routes[session.serverId]?.baseUrl.length ?? 0) === 0,
    [routes],
  );
  const signals = useMemo<Signals>(
    () => ({
      isWaiting: session =>
        !isOfflineOf(session) && Boolean(live[session.key]?.pendingTool),
      isWorking: session =>
        !isOfflineOf(session) &&
        (live[session.key]?.isStreaming === true || session.isRunning),
      isUnread: session =>
        live[session.key]?.isStreaming !== true && isUnread(seen, session),
      hasDraft: session => (drafts[session.key] ?? '').trim().length > 0,
    }),
    [live, isOfflineOf, seen, drafts],
  );

  const inputOf = useCallback(
    (key: string): SpaceInput => ({
      sessions: open.filter(session => spaceKeyOf(session) === key),
      groups,
      // One flat list: the folder they are filed in says nothing there.
      groupBySession: key === HUB_KEY ? {} : groupBySession,
      pinnedIds,
      pinnedGroups,
      expandedGroups: new Set(expanded),
      isOlderOpen: olderOpen.includes(key),
      now: Date.now(),
    }),
    [open, spaceKeyOf, groups, groupBySession, pinnedIds, pinnedGroups, expanded, olderOpen],
  );

  const pages = useMemo(
    () =>
      spaces.map((entry, index): Row[] | null => {
        // Con diez proyectos, montar todas las listas de golpe se nota.
        if (Math.abs(index - current) > 1 && !visited.includes(entry.key)) {
          return null;
        }
        if (entry.key === INBOX_KEY) {
          return inboxRows(open, signals, isHubChat, {
            isOlderOpen: olderOpen.includes(INBOX_KEY),
          });
        }
        const rows = spaceRows(inputOf(entry.key), signals);
        const isArchivedOpen = archivedOpen === entry.key;
        const archived = isArchivedOpen
          ? all.filter(item => !item.isOpen && spaceKeyOf(item) === entry.key)
          : [];
        rows.push({
          kind: 'fold',
          key: 'archived',
          count: isArchivedOpen && archivedList !== null ? archived.length : null,
          isOpen: isArchivedOpen,
        });
        if (isArchivedOpen && archivedList === null) {
          rows.push({
            kind: 'note',
            key: 'archived-state',
            text: archivedFailed
              ? 'Could not load archived sessions.'
              : 'Loading archived sessions…',
          });
        }
        for (const session of archived) {
          rows.push({ kind: 'session', key: session.key, session, variant: 'line', depth: 1 });
        }
        return rows;
      }),
    [spaces, current, visited, open, signals, inputOf, archivedOpen, archivedList, archivedFailed, all, spaceKeyOf, isHubChat, olderOpen],
  );

  const activity = useMemo(() => {
    const out: Record<string, SpaceActivity> = {};
    for (const session of open) {
      const key = spaceKeyOf(session);
      if (signals.isWaiting(session)) {
        out[key] = 'waiting';
        out[INBOX_KEY] = 'waiting';
      } else if (key !== HUB_KEY && signals.isWorking(session)) {
        out[key] = out[key] ?? 'working';
      }
    }
    return out;
  }, [open, spaceKeyOf, signals]);

  const selectedSessions = useMemo(
    () => all.filter(session => selectedIds.includes(session.key)),
    [all, selectedIds],
  );

  const toggleSelection = useCallback((session: SessionSummary) => {
    setSelectedIds(chosen =>
      chosen.includes(session.key)
        ? chosen.filter(key => key !== session.key)
        : [...chosen, session.key],
    );
  }, []);

  /** Agrupa las elegidas por servidor: cada una va a su propio bridge. */
  const forEachSelected = useCallback(
    (
      action: (baseUrl: string, token: string, id: string) => Promise<unknown>,
    ) =>
      Promise.all(
        selectedSessions.map(session => {
          const route = routes[session.serverId];
          if (route === undefined || route.baseUrl.length === 0) {
            return Promise.resolve();
          }
          return action(route.baseUrl, route.token, session.id);
        }),
      ),
    [selectedSessions, routes],
  );

  const togglePin = useCallback(() => {
    const [only] = selectedIds;
    const session = selectedSessions[0];
    if (only === undefined || session === undefined) {
      return;
    }
    const route = routes[session.serverId];
    if (route === undefined || route.baseUrl.length === 0) {
      return;
    }
    const next = pinnedIds.includes(only)
      ? pinnedIds.filter(id => id !== only)
      : [...pinnedIds, only];

    setPinnedIds(next);
    setSelectedIds([]);
    // Solo se mandan los anclados de ese servidor: si no, le escribiríamos
    // ids de otras máquinas en sus preferencias.
    // De vuelta a ids crudos y solo los de ese servidor: la clave compuesta
    // es interna de la app, el bridge guarda los suyos.
    const own = next
      .filter(key => key.startsWith(`${session.serverId}:`))
      .map(key => key.slice(session.serverId.length + 1));
    savePinned(route.baseUrl, route.token, own).catch(() => {
      loadPreferences();
    });
  }, [selectedIds, selectedSessions, pinnedIds, routes, loadPreferences]);

  /** Si todas las elegidas ya están archivadas, la acción es desarchivar. */
  const allArchived =
    selectedSessions.length > 0 && selectedSessions.every(s => !s.isOpen);

  const applyArchive = useCallback(() => {
    const nextStatus = allArchived ? 'open' : 'archived';
    setIsWorking(true);
    forEachSelected((baseUrl, token, id) =>
      setSessionStatus(baseUrl, token, id, nextStatus),
    )
      .catch(() => undefined)
      .finally(() => {
        setIsWorking(false);
        setSelectedIds([]);
        refresh();
      });
  }, [allArchived, forEachSelected, refresh]);

  const applyRename = useCallback(
    (name: string) => {
      setIsWorking(true);
      forEachSelected((baseUrl, token, id) =>
        renameSession(baseUrl, token, id, name),
      )
        .catch(() => undefined)
        .finally(() => {
          setIsWorking(false);
          setIsRenaming(false);
          setSelectedIds([]);
          refresh();
        });
    },
    [forEachSelected, refresh],
  );

  /**
   * Una escritura por máquina: los grupos son de cada bridge, así que mover
   * sesiones de dos servidores son dos peticiones, cada una con los ids que esa
   * máquina conoce.
   */
  const applyMove = useCallback(
    (name: string | null, color: string) => {
      const byServer = new Map<string, string[]>();
      for (const session of selectedSessions) {
        const owned = byServer.get(session.serverId);
        if (owned === undefined) {
          byServer.set(session.serverId, [session.id]);
        } else {
          owned.push(session.id);
        }
      }

      // Lo que otra máquina guardó para estas sesiones (el escritorio anota ahí
      // las de sus remotos) manda sobre el dueño: si no se borra, el cambio se
      // escribe pero nadie lo ve.
      const stale = foreignEntries(selectedSessions, all, serverMaps);

      setIsWorking(true);
      Promise.all([
        ...[...byServer.entries()].map(async ([serverId, ids]) => {
          const route = routes[serverId];
          if (route === undefined || route.baseUrl.length === 0) {
            return serverId;
          }
          try {
            await moveSessionsToGroup(route.baseUrl, route.token, ids, name, color);
            return null;
          } catch {
            return serverId;
          }
        }),
        ...[...stale.entries()].map(async ([serverId, ids]) => {
          const route = routes[serverId];
          if (route === undefined || route.baseUrl.length === 0) {
            return serverId;
          }
          try {
            await moveSessionsToGroup(route.baseUrl, route.token, ids, null, '');
            return null;
          } catch {
            return serverId;
          }
        }),
      ]).then(results => {
        setIsWorking(false);
        setIsMoving(false);
        setSelectedIds([]);
        refresh();
        loadPreferences();

        // Se mueve lo que se pueda y se dice qué no: fallar entero por una
        // máquina caída sería peor que mover la mitad.
        const failed = results.filter((id): id is string => id !== null);
        if (failed.length > 0) {
          const names = failed
            .map(id => servers.find(server => server.id === id)?.name ?? id)
            .join(', ');
          Alert.alert(
            'Only some sessions were moved',
            `Could not write to ${names}. Their sessions stayed where they were.`,
          );
        }
      });
    },
    [selectedSessions, all, serverMaps, routes, servers, refresh, loadPreferences],
  );

  /** Clear archives what is idle in Today, and Undo brings it back. */
  const setStatusOf = useCallback(
    (sessions: readonly SessionSummary[], status: 'open' | 'archived') =>
      Promise.all(
        sessions.map(async session => {
          const route = routes[session.serverId];
          if (route === undefined || route.baseUrl.length === 0) {
            return false;
          }
          try {
            await setSessionStatus(route.baseUrl, route.token, session.id, status);
            return true;
          } catch {
            return false;
          }
        }),
      ).then(results => results.filter(done => !done).length),
    [routes],
  );
  /** Takes rows out of the list, or puts them back, without waiting. */
  const hide = useCallback((sessions: readonly SessionSummary[], on: boolean) => {
    setHidden(currentHidden => {
      const next = new Set(currentHidden);
      sessions.forEach(session =>
        on ? next.add(session.key) : next.delete(session.key),
      );
      return next;
    });
  }, []);
  const clearToday = useCallback(() => {
    const targets = clearable(inputOf(spaceKey), signals).filter(
      session => !isOfflineOf(session),
    );
    if (targets.length === 0) {
      return;
    }
    hide(targets, true);
    setCleared(targets);
    setStatusOf(targets, 'archived').then(failed => {
      if (failed > 0) {
        hide(targets, false);
        Alert.alert(
          'Some sessions were not archived',
          `${failed} of ${targets.length} stayed open. Try again.`,
        );
      }
      refresh();
    });
  }, [inputOf, spaceKey, signals, isOfflineOf, hide, setStatusOf, refresh]);
  const undoClear = useCallback(() => {
    const targets = cleared;
    setCleared([]);
    hide(targets, false);
    setStatusOf(targets, 'open').then(failed => {
      if (failed > 0) {
        Alert.alert(
          'Some sessions are still archived',
          `${failed} of ${targets.length} could not be restored. They are under Archived.`,
        );
      }
      refresh();
    });
  }, [cleared, hide, setStatusOf, refresh]);

  /** Qué haría «Auto agrupar» con lo abierto en el Space que se ve. */
  const inSpace = useMemo(
    () =>
      space.key === INBOX_KEY || space.key === HUB_KEY
        ? []
        : open.filter(session => spaceKeyOf(session) === space.key),
    [open, spaceKeyOf, space.key],
  );
  const plan = useMemo(
    () => planAutoGroup(inSpace, groupBySession, groups),
    [inSpace, groupBySession, groups],
  );

  const applyAutoGroup = useCallback(() => {
    // Una escritura por máquina, con los grupos que a esa máquina le tocan.
    const byServer = new Map<string, GroupAssignment[]>();
    for (const group of plan.groups) {
      const ids = new Map<string, string[]>();
      for (const session of group.sessions) {
        const owned = ids.get(session.serverId);
        if (owned === undefined) {
          ids.set(session.serverId, [session.id]);
        } else {
          owned.push(session.id);
        }
      }
      for (const [serverId, sessionIds] of ids) {
        const bucket = byServer.get(serverId);
        const assignment = { name: group.name, sessionIds };
        if (bucket === undefined) {
          byServer.set(serverId, [assignment]);
        } else {
          bucket.push(assignment);
        }
      }
    }

    setIsWorking(true);
    Promise.all(
      [...byServer.entries()].map(async ([serverId, assignments]) => {
        const route = routes[serverId];
        if (route === undefined || route.baseUrl.length === 0) {
          return serverId;
        }
        try {
          await applyGrouping(route.baseUrl, route.token, assignments);
          return null;
        } catch {
          return serverId;
        }
      }),
    ).then(results => {
      setIsWorking(false);
      setIsSpaceOpen(false);
      refresh();
      loadPreferences();

      const failed = results.filter((id): id is string => id !== null);
      if (failed.length > 0) {
        const names = failed
          .map(id => servers.find(server => server.id === id)?.name ?? id)
          .join(', ');
        Alert.alert(
          'Only some sessions were grouped',
          `Could not write to ${names}. Their sessions stayed ungrouped.`,
        );
      }
    });
  }, [plan, routes, servers, refresh, loadPreferences]);

  /**
   * Esto escribe en las preferencias de varias máquinas y no hay deshacer, así
   * que primero se enseña exactamente qué grupos van a salir.
   */
  const confirmAutoGroup = useCallback(() => {
    const lines = plan.groups
      .slice(0, 6)
      .map(
        group =>
          `${group.name} · ${group.sessions.length}${group.exists ? '' : ' (new)'}`,
      );
    if (plan.groups.length > 6) {
      lines.push(`and ${plan.groups.length - 6} more`);
    }
    Alert.alert(
      `Group ${plan.moved} ${plan.moved === 1 ? 'session' : 'sessions'}`,
      lines.join('\n'),
      [
        { text: 'Cancel', style: 'cancel' },
        { text: 'Group', onPress: applyAutoGroup },
      ],
    );
  }, [plan, applyAutoGroup]);

  const confirmDelete = useCallback(() => {
    const count = selectedIds.length;
    // Borrar no se deshace: siempre pasa por confirmación, y el botón
    // destructivo nunca es el que queda bajo el pulgar por defecto.
    Alert.alert(
      count === 1 ? 'Delete session' : `Delete ${count} sessions`,
      count === 1
        ? 'It is removed from the bridge. The history on disk is kept.'
        : 'They are removed from the bridge. The history on disk is kept.',
      [
        { text: 'Cancel', style: 'cancel' },
        {
          text: 'Delete',
          style: 'destructive',
          onPress: () => {
            setIsWorking(true);
            forEachSelected((baseUrl, token, id) =>
              deleteSession(baseUrl, token, id),
            )
              .catch(() => undefined)
              .finally(() => {
                setIsWorking(false);
                setSelectedIds([]);
                refresh();
              });
          },
        },
      ],
    );
  }, [selectedIds.length, forEachSelected, refresh]);

  const previews = useSessionPreviews(
    open,
    routes,
    isLoaded && state.data !== null,
    snapshot?.previews ?? null,
  );

  usePrefetchChats(open, routes, isLoaded && state.data !== null);

  // Se guarda lo que se ve, para pintarlo al instante en el próximo arranque.
  // Solo con datos de la red: guardar la propia foto no aporta nada.
  useEffect(() => {
    if (state.data === null || !hasLivePrefs.current) {
      return;
    }
    saveHomeSnapshot({
      sessions: state.data.sessions,
      groups,
      serverMaps,
      pinnedIds,
      pinnedGroups,
      previews,
    });
  }, [state.data, groups, serverMaps, pinnedIds, pinnedGroups, previews]);

  /**
   * Sondear tarda hasta 1,5 s por servidor. Sin contarlo como carga, la
   * pantalla alcanza a pintar «ningún servidor responde» antes de haber
   * preguntado — y luego se corrige sola, que es peor que esperar.
   */
  const isProbing = servers.some(
    server => routes[server.id]?.isProbing ?? true,
  );

  // Con foto no hay carga que enseñar: la lista ya está. Sin ella, el cargador
  // es honesto — pero no mientras se lee la foto, que tarda milisegundos y
  // solo haría parpadear un spinner.
  const isFirstLoad =
    state.data === null &&
    (snapshot === undefined ||
      (snapshot === null && (state.status === 'checking' || isProbing)));
  const isSelectionMode = selectedIds.length > 0;
  const serverNameOf = useCallback(
    (session: SessionSummary) =>
      servers.find(server => server.id === session.serverId)?.name ?? null,
    [servers],
  );
  /** Spaces spread over several machines: there the row says which one. */
  const mixedSpaces = useMemo(() => {
    const hosts = new Map<string, Set<string>>();
    for (const session of open) {
      const key = spaceKeyOf(session);
      hosts.set(key, (hosts.get(key) ?? new Set()).add(session.serverId));
    }
    return new Set([...hosts].filter(([, ids]) => ids.size > 1).map(([key]) => key));
  }, [open, spaceKeyOf]);

  const openOne = useCallback(
    (session: SessionSummary) => {
      closeSearch();
      onOpenSession(session);
    },
    [onOpenSession, closeSearch],
  );

  const found = useMemo(
    () => search(query, open, spaces),
    [query, open, spaces],
  );
  const goToSpace = (key: string) =>
    goTo(spaces.findIndex(entry => entry.key === key));
  const askHub = (text: string) => {
    closeSearch();
    onOpenDirect(text);
  };
  /** The keyboard's button takes the first result, or asks the hub. */
  const submitSearch = () => {
    const text = query.trim();
    if (found.sessions[0] !== undefined) {
      openOne(found.sessions[0]);
    } else if (found.spaces[0] !== undefined) {
      goToSpace(found.spaces[0].key);
    } else if (text.length > 0) {
      askHub(text);
    }
  };

  const lineOf = (
    session: SessionSummary,
    variant: Extract<Row, { kind: 'session' }>['variant'],
    depth: number,
    selectable: boolean,
  ): ReactElement => {
    const isOffline = isOfflineOf(session);
    const state_ = live[session.key];
    const sentText =
      state_?.lastSentAt !== undefined &&
      state_.lastSentAt !== null &&
      state_.lastSentAt >= session.lastSentAt
        ? state_.lastSentText
        : session.lastSentText;
    return (
      <SessionLine
        key={session.key}
        session={
          sentText === session.lastSentText
            ? session
            : { ...session, lastSentText: sentText }
        }
        variant={variant}
        depth={depth}
        space={spaceBySession[session.key] ?? null}
        pendingTool={state_?.pendingTool ?? null}
        isWorking={signals.isWorking(session)}
        activity={state_?.activity ?? null}
        isUnread={session.isOpen && signals.isUnread(session)}
        draft={drafts[session.key]}
        // Lo que llegó por el socket manda sobre lo que se pidió al abrir: es
        // más reciente por definición.
        preview={state_?.preview ?? previews[session.key]?.text}
        serverName={
          isOffline || mixedSpaces.has(spaceKeyOf(session))
            ? serverNameOf(session)
            : null
        }
        isOffline={isOffline}
        isSelected={selectedIds.includes(session.key)}
        // En modo selección el toque añade o quita, no abre: si no, habría
        // que apuntar siempre a una casilla diminuta.
        onPress={selectable && isSelectionMode ? toggleSelection : openOne}
        onLongPress={selectable ? toggleSelection : undefined}
      />
    );
  };

  const agentHost = servers.find(server => server.agent);
  const isAgentOnline =
    agentHost !== undefined && (routes[agentHost.id]?.baseUrl.length ?? 0) > 0;

  return (
    <View className="flex-1 bg-white">
      <SpaceBackdrop palettes={palettes} width={width} scrollX={scrollX} />
      <View style={{ paddingTop: insets.top }}>
        {isSelectionMode ? (
          // Barra contextual: sustituye al encabezado mientras hay selección.
          <View className="h-10 flex-row items-center gap-1 px-2">
            <Pressable
              accessibilityRole="button"
              accessibilityLabel="Cancel selection"
              onPress={() => setSelectedIds([])}
              className="h-9 w-9 items-center justify-center rounded-full active:bg-slate-500/15"
            >
              <CloseIcon size={18} color={ink('#0f172a')} />
            </Pressable>

            <Text
              numberOfLines={1}
              className="ml-2 flex-1 text-[14px] font-semibold text-slate-900"
            >
              {selectedIds.length === 1
                ? selectedSessions[0]?.name ?? '1 selected'
                : `${selectedIds.length} selected`}
            </Text>

            {isWorking ? (
              <ActivityIndicator size="small" color={ink('#64748b')} />
            ) : (
              <>
                {/* Anclar solo tiene sentido sobre una: con varias, el orden
                    entre ellas quedaría sin definir. */}
                {selectedIds.length === 1 ? (
                  <>
                    <Pressable
                      accessibilityRole="button"
                      accessibilityLabel="Rename"
                      onPress={() => setIsRenaming(true)}
                      className="h-9 w-9 items-center justify-center rounded-full active:bg-slate-500/15"
                    >
                      <RenameIcon size={18} color={ink('#475569')} />
                    </Pressable>

                    <Pressable
                      accessibilityRole="button"
                      accessibilityLabel={
                        pinnedIds.includes(selectedIds[0]!)
                          ? 'Unpin'
                          : 'Pin to top'
                      }
                      onPress={togglePin}
                      className="h-9 w-9 items-center justify-center rounded-full active:bg-slate-500/15"
                    >
                      <PinIcon
                        size={18}
                        color={
                          pinnedIds.includes(selectedIds[0]!)
                            ? ink('#0f172a')
                            : ink('#475569')
                        }
                      />
                    </Pressable>
                  </>
                ) : null}

                <Pressable
                  accessibilityRole="button"
                  accessibilityLabel="Move to a group"
                  onPress={() => setIsMoving(true)}
                  className="h-9 w-9 items-center justify-center rounded-full bg-slate-500/15 active:opacity-70"
                >
                  <MoveToGroupIcon size={18} color={ink('#0f172a')} />
                </Pressable>

                <Pressable
                  accessibilityRole="button"
                  accessibilityLabel={allArchived ? 'Unarchive' : 'Archive'}
                  onPress={applyArchive}
                  className="h-9 w-9 items-center justify-center rounded-full active:bg-slate-500/15"
                >
                  <ArchiveIcon
                    size={18}
                    color={allArchived ? ink('#0f172a') : ink('#475569')}
                  />
                </Pressable>

                <Pressable
                  accessibilityRole="button"
                  accessibilityLabel="Delete"
                  onPress={confirmDelete}
                  className="h-9 w-9 items-center justify-center rounded-full active:bg-rose-50"
                >
                  <TrashIcon size={18} color={ink('#be123c')} />
                </Pressable>
              </>
            )}
          </View>
        ) : (
          <SpaceRail
            spaces={spaces}
            palettes={palettes}
            activity={activity}
            current={current}
            width={width}
            scrollX={scrollX}
            isAgentOnline={isAgentOnline}
            // Tocar el que ya está abierto enseña sus opciones.
            onSelect={index =>
              index === current && index > 0 ? setIsSpaceOpen(true) : goTo(index)
            }
            onOpenAgent={onOpenAgent}
            onOpenSettings={onOpenSettings}
          />
        )}
      </View>

      <SearchBar
        pull={pull}
        isOpen={isSearching}
        query={query}
        onChange={setQuery}
        onSubmit={submitSearch}
        onClose={closeSearch}
      />

      {failedIds.length > 0 ? (
        <View className="mx-2.5 mb-1 flex-row items-center gap-2 rounded-xl bg-amber-500/15 py-1.5 pl-3 pr-1.5">
          <Pressable
            accessibilityRole="button"
            accessibilityHint="Shows your hosts"
            onPress={() => setShowServers(true)}
            className="flex-1 active:opacity-60"
          >
            <Text numberOfLines={2} className="text-[11.5px] text-amber-800">
              {failedIds
                .map(id => servers.find(entry => entry.id === id)?.name ?? 'A host')
                .join(', ')}
              {failedIds.length === 1 ? ' is not responding' : ' are not responding'}
            </Text>
          </Pressable>
          <Pressable
            accessibilityRole="button"
            onPress={() => {
              refreshRoutes();
              refresh();
            }}
            className="rounded-full bg-amber-500/20 px-3 py-1 active:opacity-70"
          >
            <Text className="text-[11px] font-semibold text-amber-800">Retry</Text>
          </Pressable>
        </View>
      ) : null}

      <View className="flex-1">
      {isFirstLoad ? (
        <View className="flex-1 items-center justify-center">
          {snapshot === undefined ? null : <ActivityIndicator color={ink('#64748b')} />}
        </View>
      ) : (
        <Animated.ScrollView
          ref={pager}
          horizontal
          pagingEnabled
          // Elegir varias y cambiar de página a la vez se confunden.
          scrollEnabled={!isSelectionMode}
          showsHorizontalScrollIndicator={false}
          scrollEventThrottle={16}
          // Escondida y no desmontada: al cancelar, la lista sigue donde iba.
          pointerEvents={isSearching ? 'none' : 'auto'}
          style={isSearching ? HIDDEN : undefined}
          importantForAccessibility={
            isSearching ? 'no-hide-descendants' : 'auto'
          }
          onScroll={onScroll}
          onMomentumScrollEnd={event => {
            const target =
              spaces[Math.round(event.nativeEvent.contentOffset.x / width)];
            if (target !== undefined) {
              show(target.key);
            }
          }}
          className="flex-1"
        >
          {spaces.map((entry, index) => {
            const rows = pages[index];
            return rows === null || rows === undefined ? (
              <View key={entry.key} style={{ width }} />
            ) : (
              <SpacePage
                key={entry.key}
                rows={rows}
                width={width}
                renderSession={row =>
                  lineOf(row.session, row.variant, row.depth, true)
                }
                onToggleGroup={toggleGroup}
                onPinGroup={toggleGroupPin}
                onToggleFold={key =>
                  key === 'archived'
                    ? setArchivedOpen(was => (was === entry.key ? null : entry.key))
                    : setOlderOpen(was =>
                        was.includes(entry.key)
                          ? was.filter(other => other !== entry.key)
                          : [...was, entry.key],
                      )
                }
                onClear={clearToday}
                bottomSpace={insets.bottom + HUB_BUTTON_CLEARANCE}
                empty={
                  reachable.length === 0
                    ? 'No host is responding. Check them in Settings.'
                    : 'No open sessions. Ask the hub to start one.'
                }
                pull={pull}
                canPull={!isSelectionMode}
                onPulled={openSearch}
              />
            );
          })}
        </Animated.ScrollView>
      )}
      {isSearching ? (
        <SearchResults
          query={query}
          sessions={found.sessions}
          spaces={found.spaces}
          bottomInset={insets.bottom}
          renderSession={session => lineOf(session, 'recent', 0, false)}
          onSpace={goToSpace}
          onAsk={askHub}
          onClose={closeSearch}
        />
      ) : null}
      </View>

      {isSelectionMode || isSearching ? null : (
        <HubButton
          colors={hubColors}
          width={width}
          scrollX={scrollX}
          bottomInset={insets.bottom}
          onPress={() => onOpenDirect('')}
        />
      )}

      {cleared.length > 0 ? (
        <UndoToast
          text={`Archived ${cleared.length} idle ${cleared.length === 1 ? 'session' : 'sessions'}`}
          accent={palettes[current]!.accentInk}
          bottomInset={insets.bottom}
          onUndo={undoClear}
          onGone={() => setCleared([])}
        />
      ) : null}

      <RenameDialog
        visible={isRenaming && selectedSessions.length === 1}
        initialName={selectedSessions[0]?.name ?? ''}
        isWorking={isWorking}
        onCancel={() => setIsRenaming(false)}
        onSubmit={applyRename}
      />

      <SpaceSheet
        space={isSpaceOpen ? space : null}
        loose={plan.moved}
        isWorking={isWorking}
        bottomInset={insets.bottom}
        onTint={swatch => setSpaceTint(space.key, swatch)}
        onAutoGroup={confirmAutoGroup}
        onClose={() => setIsSpaceOpen(false)}
      />

      <MoveToGroupSheet
        visible={isMoving}
        sessions={selectedSessions}
        groups={groups}
        groupBySession={groupBySession}
        serverNames={Object.fromEntries(
          servers.map(server => [server.id, server.name]),
        )}
        isWorking={isWorking}
        onCancel={() => setIsMoving(false)}
        onConfirm={applyMove}
      />

      <ServerSheet
        visible={showServers}
        onClose={() => setShowServers(false)}
        onRetry={() => {
          refreshRoutes();
          refresh();
        }}
      />
    </View>
  );
}
