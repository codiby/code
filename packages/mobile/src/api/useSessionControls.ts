import { useCallback, useSyncExternalStore } from 'react';
import { Alert } from 'react-native';

import { useSockets } from './SocketProvider';
import type { SessionSummary } from './types';

export type PermissionMode =
  | 'default'
  | 'acceptEdits'
  | 'plan'
  | 'bypassPermissions';

export const MODE_ORDER: readonly PermissionMode[] = [
  'default',
  'acceptEdits',
  'plan',
  'bypassPermissions',
];

/** Mismos nombres que el selector del escritorio. */
export const MODE_TEXT: Record<
  PermissionMode,
  { readonly label: string; readonly description: string }
> = {
  default: {
    label: 'Default',
    description: 'Asks before running commands or editing files.',
  },
  acceptEdits: {
    label: 'Accept Edits',
    description: 'Edits files without asking; still asks before commands.',
  },
  plan: {
    label: 'Plan',
    description:
      'Read-only: explores and proposes a plan before changing anything.',
  },
  bypassPermissions: {
    label: 'Bypass All',
    description: 'Runs every command and edit without asking. Use with care.',
  },
};

function toPermissionMode(value: string | null | undefined): PermissionMode {
  return MODE_ORDER.find(option => option === value) ?? 'default';
}

/**
 * What was picked on this phone, until the session list says it too. The chat
 * and the session's info are open at once and hold the same old `session`, so
 * a change in one has to show in the other. Each entry remembers the value it
 * replaced: once the list brings a different one, the list is right.
 */
interface Picked<T> {
  readonly from: T;
  readonly to: T;
}
const modes = new Map<string, Picked<PermissionMode>>();
const models = new Map<string, Picked<string | null>>();
const listeners = new Set<() => void>();
let version = 0;

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
function changed() {
  version += 1;
  listeners.forEach(listener => listener());
}
function current<T>(picked: Picked<T> | undefined, listed: T): T {
  return picked !== undefined && picked.from === listed ? picked.to : listed;
}

/**
 * The model and the permission mode of a session, and changing them: the same
 * messages the desktop sends. The bridge saves them, tells the provider if it
 * is running and leaves a note in the chat.
 */
export function useSessionControls(session: SessionSummary) {
  const sockets = useSockets();
  useSyncExternalStore(subscribe, () => version);
  const { id, key, serverId } = session;
  const listedMode = toPermissionMode(session.permissionMode);
  const listedModel = session.model ?? null;
  const mode = current(modes.get(key), listedMode);
  const model = current(models.get(key), listedModel);

  const selectModel = useCallback(
    (next: string | null) => {
      if (
        sockets.send(serverId, {
          type: 'set_model',
          sessionId: id,
          model: next ?? '',
        })
      ) {
        models.set(key, { from: listedModel, to: next });
        changed();
      } else {
        Alert.alert('Model not changed', 'The connection to the server is down.');
      }
    },
    [sockets, serverId, id, key, listedModel],
  );

  const selectMode = useCallback(
    (next: PermissionMode) => {
      const apply = () => {
        if (
          sockets.send(serverId, {
            type: 'set_permission_mode',
            sessionId: id,
            mode: next,
          })
        ) {
          modes.set(key, { from: listedMode, to: next });
          changed();
        } else {
          Alert.alert('Mode not changed', 'The connection to the server is down.');
        }
      };
      if (next === mode) {
        return;
      }
      if (next !== 'bypassPermissions') {
        apply();
        return;
      }
      // Igual que el aviso del escritorio: bypass aprueba todo sin preguntar.
      Alert.alert(
        'Bypass permissions?',
        'The agent will run every command and edit without asking, for the rest of this session.',
        [
          { text: 'Cancel', style: 'cancel' },
          { text: 'Bypass', style: 'destructive', onPress: apply },
        ],
      );
    },
    [sockets, serverId, id, key, listedMode, mode],
  );

  return { model, mode, selectModel, selectMode };
}
