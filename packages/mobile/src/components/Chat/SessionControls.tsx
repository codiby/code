import { useState } from 'react';
import { View } from 'react-native';

import {
  MODE_ORDER,
  MODE_TEXT,
  useSessionControls,
  type PermissionMode,
} from '../../api/useSessionControls';
import type { SessionSummary } from '../../api/types';
import { modelName } from '../../lib/modelName';
import { ModelPicker } from '../ModelPicker';
import { ControlChip } from './ControlChip';
import { OptionSheet } from './OptionSheet';

const TONE: Record<PermissionMode, string> = {
  default: 'text-slate-600',
  acceptEdits: 'text-emerald-700',
  plan: 'text-violet-700',
  bypassPermissions: 'text-amber-700',
};

/** Permission mode and model, in the composer of every conversation. */
export function SessionControls({
  session,
  baseUrl,
  token,
}: {
  readonly session: SessionSummary;
  readonly baseUrl: string;
  readonly token: string;
}) {
  const { mode, model, selectMode, selectModel } = useSessionControls(session);
  const [sheet, setSheet] = useState<'mode' | 'model' | null>(null);
  const close = () => setSheet(null);
  const shown = model ?? session.defaultModel ?? null;

  return (
    <View className="min-w-0 flex-1 flex-row items-center justify-between">
      <ControlChip
        text={MODE_TEXT[mode].label}
        label={`Permission mode: ${MODE_TEXT[mode].label}`}
        tone={TONE[mode]}
        onPress={() => setSheet('mode')}
      />
      <ControlChip
        text={shown === null ? 'Default' : modelName(shown)}
        label={`Model: ${shown ?? 'default'}`}
        onPress={() => setSheet('model')}
      />
      <ModelPicker
        visible={sheet === 'model'}
        baseUrl={baseUrl}
        token={token}
        provider={session.provider}
        current={model}
        onSelect={next => {
          close();
          selectModel(next);
        }}
        onClose={close}
      />
      <OptionSheet
        visible={sheet === 'mode'}
        options={MODE_ORDER.map(id => ({
          id,
          ...MODE_TEXT[id],
          tone: id === 'default' ? undefined : TONE[id],
        }))}
        current={mode}
        onSelect={selectMode}
        onClose={close}
      />
    </View>
  );
}
