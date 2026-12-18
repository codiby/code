import { useCallback, useEffect, useState } from 'react';
import { ActivityIndicator, Modal, Pressable, ScrollView, Text, View } from 'react-native';
import { useSafeAreaInsets } from 'react-native-safe-area-context';

import { useServers } from '../config/ServerConfigContext';
import { cancelQueued, fetchQueue, type QueueItem } from '../config/hub';
import type { ServerEntry } from '../config/servers';
import { useInk } from '../theme';

const STATUS_LABEL: Record<QueueItem['status'], string> = {
  queued: 'waiting',
  delivering: 'sending',
  delivered: 'delivered',
  failed: 'failed',
  expired: 'expired',
  cancelled: 'cancelled',
};

function ago(at: number): string {
  const min = Math.max(0, Math.round((Date.now() - at) / 60_000));
  if (min < 1) return 'just now';
  if (min < 60) return `${min} min ago`;
  const h = Math.round(min / 60);
  return h < 24 ? `${h} h ago` : `${Math.round(h / 24)} d ago`;
}

export interface HostQueueSheetProps {
  readonly server: ServerEntry | null;
  readonly onClose: () => void;
}

/**
 * Lo que el hub guarda para un host desconectado (docs/hub.md, «Offline
 * queue»): sale en orden cuando el host vuelve. Lo que sigue esperando se
 * puede cancelar.
 */
export function HostQueueSheet({ server, onClose }: HostQueueSheetProps) {
  const ink = useInk();
  const insets = useSafeAreaInsets();
  const { hub } = useServers();
  const [items, setItems] = useState<QueueItem[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    if (!server || !hub) {
      return;
    }
    fetchQueue(hub, server.id)
      .then(next => {
        setItems(next);
        setError(null);
      })
      .catch(cause => setError(cause instanceof Error ? cause.message : 'Could not load the queue'));
  }, [server, hub]);

  useEffect(() => {
    setItems(null);
    load();
  }, [load]);

  const cancel = (item: QueueItem) => {
    if (!server || !hub) {
      return;
    }
    cancelQueued(hub, server.id, item.id).then(load, () => setError('Could not cancel it. Try again.'));
  };

  return (
    <Modal visible={server !== null} transparent animationType="slide" onRequestClose={onClose}>
      <Pressable accessibilityRole="button" accessibilityLabel="Close" onPress={onClose} className="flex-1 bg-black/45" />
      <View style={{ paddingBottom: insets.bottom + 18 }} className="max-h-[70%] rounded-t-3xl bg-white pt-2">
        <View className="mx-auto mb-3 h-1 w-9 rounded-full bg-slate-300" />
        <Text className="px-5 text-[15px] font-bold text-slate-900">
          Queue · {server?.name ?? ''}
        </Text>
        <Text className="px-5 pb-3 pt-1 text-[11.5px] leading-4 text-slate-500">
          Messages sent while this host was offline wait at the hub and go out
          in order when it is back. A message is kept 24 h.
        </Text>
        {error ? <Text className="px-5 pb-2 text-xs text-rose-600">{error}</Text> : null}
        {items === null ? (
          <ActivityIndicator className="my-6" color={ink('#94a3b8')} />
        ) : items.length === 0 ? (
          <Text className="px-5 py-6 text-center text-[13px] text-slate-400">Nothing waiting.</Text>
        ) : (
          <ScrollView>
            {items.map(item => (
              <View key={item.id} className="flex-row items-center gap-3 border-t border-slate-100 px-5 py-3">
                <View className="flex-1">
                  <Text numberOfLines={2} className="text-[13px] text-slate-900">
                    {item.summary}
                  </Text>
                  <Text className="mt-0.5 text-[10.5px] text-slate-400">
                    {STATUS_LABEL[item.status]} · {ago(item.createdAt)}
                  </Text>
                </View>
                {item.status === 'queued' ? (
                  <Pressable
                    accessibilityRole="button"
                    accessibilityLabel={`Cancel ${item.summary}`}
                    onPress={() => cancel(item)}
                    className="rounded-full bg-slate-100 px-3 py-1.5 active:opacity-70"
                  >
                    <Text className="text-[11px] font-semibold text-slate-600">Cancel</Text>
                  </Pressable>
                ) : null}
              </View>
            ))}
          </ScrollView>
        )}
      </View>
    </Modal>
  );
}
