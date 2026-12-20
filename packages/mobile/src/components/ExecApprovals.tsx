import { useCallback, useEffect, useState } from 'react';
import { Alert, Pressable, Text, View } from 'react-native';

import { useServers } from '../config/ServerConfigContext';
import { approveExec, denyExec, fetchApprovals, type ExecApproval } from '../config/hub';

/** Fuera del JSX: un literal ahí dentro dispara `no-inline-styles`. */
const MONO = { fontFamily: 'monospace' } as const;
const POLL_MS = 15_000;

function minutesLeft(at: number): string {
  const min = Math.max(0, Math.round((at - Date.now()) / 60_000));
  return min < 1 ? 'expires now' : `${min} min left`;
}

/**
 * Comandos que el agente (o alguien con el hub) quiere correr en un host y
 * que esperan la firma de este teléfono (docs/hub.md, «Signed exec»). El host
 * solo los corre con esa firma, aunque el hub se lo pida.
 */
export function ExecApprovals() {
  const { hub } = useServers();
  const [pending, setPending] = useState<ExecApproval[]>([]);
  const [busy, setBusy] = useState<string | null>(null);

  const load = useCallback(() => {
    if (!hub) {
      return;
    }
    fetchApprovals(hub)
      .then(list => setPending(list.filter(a => a.status === 'pending' && a.expiresAt > Date.now())))
      .catch(() => undefined);
  }, [hub]);

  useEffect(() => {
    load();
    const timer = setInterval(load, POLL_MS);
    return () => clearInterval(timer);
  }, [load]);

  const decide = (approval: ExecApproval, allow: boolean) => {
    if (!hub || busy) {
      return;
    }
    setBusy(approval.id);
    Promise.resolve()
      .then(() => (allow ? approveExec(hub, approval) : denyExec(hub, approval)))
      .then(load, error =>
        Alert.alert('Could not answer', error instanceof Error ? error.message : 'Try again.'),
      )
      .finally(() => setBusy(null));
  };

  const confirmRun = (approval: ExecApproval) => {
    Alert.alert(
      `Run on ${approval.hostName ?? 'host'}?`,
      `${approval.cmd}\n\nin ${approval.cwd || 'the home folder'}`,
      [
        { text: 'Cancel', style: 'cancel' },
        { text: 'Sign and run', style: 'destructive', onPress: () => decide(approval, true) },
      ],
    );
  };

  if (pending.length === 0) {
    return null;
  }
  return (
    <View className="mb-5">
      <Text className="mb-2 text-[11px] font-semibold uppercase tracking-widest text-amber-700">
        Commands waiting for your signature
      </Text>
      {pending.map(approval => (
        <View key={approval.id} className="mb-2 rounded-[20px] bg-amber-50 p-4">
          <Text className="text-[12px] font-semibold text-slate-700">
            {approval.hostName ?? approval.hostId} · {approval.cwd || '~'}
          </Text>
          <Text selectable style={MONO} className="mt-2 text-[12.5px] text-slate-900">
            {approval.cmd}
          </Text>
          <Text className="mt-2 text-[10.5px] text-slate-500">{minutesLeft(approval.expiresAt)}</Text>
          <View className="mt-3 flex-row gap-2">
            <Pressable
              accessibilityRole="button"
              accessibilityLabel={`Deny ${approval.cmd}`}
              disabled={busy !== null}
              onPress={() => decide(approval, false)}
              className="h-10 flex-1 items-center justify-center rounded-[20px] bg-white active:opacity-70"
            >
              <Text className="text-xs font-semibold text-slate-600">Deny</Text>
            </Pressable>
            <Pressable
              accessibilityRole="button"
              accessibilityLabel={`Sign and run ${approval.cmd}`}
              disabled={busy !== null}
              onPress={() => confirmRun(approval)}
              className="h-10 flex-1 items-center justify-center rounded-[20px] bg-slate-900 active:opacity-80"
            >
              <Text className="text-xs font-semibold text-slate-50">
                {busy === approval.id ? 'Signing…' : 'Sign and run'}
              </Text>
            </Pressable>
          </View>
        </View>
      ))}
    </View>
  );
}
