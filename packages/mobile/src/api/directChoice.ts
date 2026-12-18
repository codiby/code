import AsyncStorage from '@react-native-async-storage/async-storage';

import { PROVIDERS, type ProviderName } from './providers';

/** The direct chat's agent and model (ChatScreen, the assistant panel): Claude unless picked otherwise. */
export const DIRECT_PROVIDER_KEY = 'codiby.direct-provider';
export const DIRECT_MODEL_KEY = 'codiby.direct-model';

export async function savedDirectChoice(): Promise<{ provider: ProviderName; model: string | null }> {
  const [provider, model] = await Promise.all([
    AsyncStorage.getItem(DIRECT_PROVIDER_KEY).catch(() => null),
    AsyncStorage.getItem(DIRECT_MODEL_KEY).catch(() => null),
  ]);
  const p = PROVIDERS.find(x => x === provider) ?? 'claude';
  return { provider: p, model: p === provider ? model || null : null };
}
