import { useEffect, useRef } from 'react';
import { Animated, Linking, Pressable, ScrollView, Text, View } from 'react-native';

import {
  inlineSegments,
  notebookSummary,
  personColor,
  toneColor,
  type NotebookBlock,
  type NotebookRow,
} from '../../lib/notebook';
import { useInk } from '../../theme';

const GLOW_MS = 1800;

/** One line of the notebook's inline markdown, as styled runs. */
function Rich({ text, className, style }: { readonly text: string; readonly className?: string; readonly style?: object }) {
  return (
    <Text className={className} style={style}>
      {inlineSegments(text).map((s, i) => (
        <Text
          key={i}
          onPress={s.link ? () => Linking.openURL(s.link!).catch(() => {}) : undefined}
          style={{
            fontWeight: s.bold ? '700' : undefined,
            fontStyle: s.italic ? 'italic' : undefined,
            textDecorationLine: s.strike ? 'line-through' : s.link ? 'underline' : undefined,
            fontFamily: s.code ? 'monospace' : undefined,
            color: s.link ? '#6d4fe0' : undefined,
            backgroundColor: s.code ? 'rgba(148,163,184,0.18)' : undefined,
          }}
        >
          {s.text}
        </Text>
      ))}
    </Text>
  );
}

/** A block the agent just touched: a violet edge that fades out. */
function Glow({ at, children }: { readonly at: number | undefined; readonly children: React.ReactNode }) {
  const v = useRef(new Animated.Value(0)).current;
  useEffect(() => {
    if (at === undefined || Date.now() - at > GLOW_MS) {
      return;
    }
    v.setValue(1);
    const run = Animated.timing(v, { toValue: 0, duration: GLOW_MS, useNativeDriver: false });
    run.start();
    return () => run.stop();
  }, [at, v]);
  return (
    <Animated.View
      style={{
        borderLeftWidth: 3,
        borderLeftColor: v.interpolate({ inputRange: [0, 1], outputRange: ['rgba(139,124,255,0)', 'rgba(139,124,255,1)'] }),
        backgroundColor: v.interpolate({ inputRange: [0, 1], outputRange: ['rgba(139,124,255,0)', 'rgba(139,124,255,0.14)'] }),
        borderRadius: 12,
        marginLeft: -3,
      }}
    >
      {children}
    </Animated.View>
  );
}

function TicketCard({ row, color }: { readonly row: NotebookRow; readonly color: string }) {
  const who = row.who.trim();
  return (
    <View className="mb-2 rounded-[14px] border border-slate-500/20 px-3 py-2.5">
      <View className="flex-row items-center">
        <Text
          style={{ color, backgroundColor: `${color}22`, fontFamily: 'monospace' }}
          className="overflow-hidden rounded-md px-1.5 py-0.5 text-[11px]"
        >
          {row.ticket || '—'}
        </Text>
        <Text style={{ fontFamily: 'monospace' }} className="ml-auto text-[11px] text-slate-500">
          {row.pr || '—'}
        </Text>
      </View>
      {row.title ? <Rich text={row.title} className="mt-1.5 text-[14.5px] font-medium text-slate-900" /> : null}
      {row.next || who ? (
        <View className="mt-1.5 flex-row items-center gap-1.5">
          {who ? (
            <View style={{ backgroundColor: personColor(who) }} className="h-[18px] w-[18px] items-center justify-center rounded-full">
              <Text className="text-[9.5px] font-bold text-white">{who[0]!.toUpperCase()}</Text>
            </View>
          ) : null}
          <Rich text={row.next} className="min-w-0 flex-1 text-[13px] text-slate-600" />
        </View>
      ) : null}
    </View>
  );
}

function Block({ block }: { readonly block: NotebookBlock }) {
  const ink = useInk();
  switch (block.type) {
    case 'title':
      return <Rich text={block.text} className="text-[22px] font-bold tracking-[-0.4px] text-slate-900" />;
    case 'heading':
      return (
        <Rich
          text={block.text}
          className={`mt-3 font-semibold text-slate-900 ${block.level === 1 ? 'text-[19px]' : block.level === 2 ? 'text-[16px]' : 'text-[14px]'}`}
        />
      );
    case 'paragraph':
      return <Rich text={block.text} className="text-[14px] leading-[21px] text-slate-700" />;
    case 'callout':
      return (
        <View
          style={block.tone === 'gray' ? undefined : { backgroundColor: `${toneColor(block.tone)}14`, borderColor: `${toneColor(block.tone)}40` }}
          className="flex-row gap-2 rounded-xl border border-slate-500/20 px-3 py-2.5"
        >
          {block.icon ? <Text className="text-[14px]">{block.icon}</Text> : null}
          <Rich text={block.text} className="min-w-0 flex-1 text-[13.5px] leading-5 text-slate-700" />
        </View>
      );
    case 'divider':
      return <View className="my-2 h-px bg-slate-500/20" />;
    case 'checklist':
      return (
        <View>
          {block.items.map(item => (
            <View key={item.id} className="flex-row items-start gap-2.5 py-1.5">
              <View
                style={item.checked ? { backgroundColor: '#10b981', borderColor: '#10b981' } : { borderColor: ink('#94a3b8') }}
                className="mt-0.5 h-[18px] w-[18px] items-center justify-center rounded-md border-[1.5px]"
              >
                {item.checked ? <Text className="text-[11px] font-bold text-white">✓</Text> : null}
              </View>
              <Rich
                text={item.text}
                className={`min-w-0 flex-1 text-[14px] ${item.checked ? 'text-slate-400 line-through' : 'text-slate-800'}`}
              />
            </View>
          ))}
        </View>
      );
    case 'tickets': {
      const color = toneColor(block.tone);
      return (
        <View>
          <View className="mb-2 mt-2 flex-row items-center gap-2">
            <View style={{ backgroundColor: color }} className="h-2 w-2 rounded-full" />
            <Text className="text-[13px] font-semibold text-slate-900">{block.label}</Text>
            <Text className="overflow-hidden rounded-full bg-slate-500/15 px-1.5 text-[11px] text-slate-500">{block.rows.length}</Text>
          </View>
          {block.rows.length === 0 ? <Text className="mb-2 text-[12px] text-slate-400">Sin tickets</Text> : null}
          {block.rows.map(row => (
            <TicketCard key={row.id} row={row} color={color} />
          ))}
        </View>
      );
    }
    default:
      return null;
  }
}

export interface NotebookViewProps {
  readonly blocks: readonly NotebookBlock[];
  readonly touched: ReadonlyMap<string, number>;
  readonly canUndoAgent: boolean;
  readonly onUndoAgent: () => void;
}

/** The session's notebook, read on the phone: the same blocks as the desktop tab, stacked for a narrow screen. */
export function NotebookView({ blocks, touched, canUndoAgent, onUndoAgent }: NotebookViewProps) {
  const title = blocks.find(b => b.type === 'title');
  const summary = notebookSummary(blocks);
  return (
    <ScrollView contentContainerClassName="px-4 pb-8 pt-3.5">
      {title ? <Rich text={title.text} className="text-[22px] font-bold tracking-[-0.4px] text-slate-900" /> : null}
      <View className="mb-3 mt-0.5 flex-row items-center">
        <Text className="min-w-0 flex-1 text-[12px] text-slate-500">{summary}</Text>
        {canUndoAgent ? (
          <Pressable accessibilityRole="button" onPress={onUndoAgent} className="rounded-full border border-slate-500/25 px-2.5 py-1 active:opacity-60">
            <Text className="text-[11.5px] font-medium text-slate-600">Deshacer al agente</Text>
          </Pressable>
        ) : null}
      </View>
      {blocks.length === 0 ? (
        <Text className="py-10 text-center text-[13px] text-slate-500">
          El cuaderno está vacío. Pídele al agente que lo arme.
        </Text>
      ) : null}
      {blocks
        .filter(b => b !== title)
        .map(b => (
          <View key={b.id} className="mb-2">
            <Glow at={touched.get(b.id)}>
              <View className="pl-[3px]">
                <Block block={b} />
              </View>
            </Glow>
          </View>
        ))}
    </ScrollView>
  );
}
