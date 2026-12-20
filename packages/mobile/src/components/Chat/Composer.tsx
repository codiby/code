import {
  useEffect,
  useRef,
  useState,
  type ComponentRef,
  type ReactNode,
} from 'react';
import {
  ActivityIndicator,
  Image,
  Pressable,
  ScrollView,
  Text,
  TextInput,
  View,
} from 'react-native';

import type { MessageImage } from '../../api/types';
import type { MessageReply } from '../../lib/messageReply';
import { ReplyQuote } from './ReplyQuote';
import { PlusIcon } from '../SessionList/icons';
import { CloseIcon, SendIcon } from './icons';
import type { SpacePalette } from '../../lib/spacePalette';
import { useInk, useIsDark } from '../../theme';
import { surfaces } from '../Spaces/surfaces';

export interface ComposerProps {
  readonly onSend: (text: string, images: MessageImage[]) => Promise<void>;
  readonly disabled?: boolean;
  /** Solo bloquea Enviar; el mensaje se puede preparar antes de elegir chat. */
  readonly sendDisabled?: boolean;
  readonly initialImages?: MessageImage[];
  readonly allowAttachments?: boolean;
  readonly placeholder?: string;
  /** Lo que va entre adjuntar y enviar: modo, modelo o destino. */
  readonly context?: ReactNode;
  /** Citas pendientes; salen todas, cada una con su nota, en el próximo mensaje. */
  readonly replies?: readonly MessageReply[];
  readonly onChangeReplies?: (
    next: (prev: MessageReply[]) => MessageReply[],
  ) => void;
  /** Texto recuperado al volver a la sesión. */
  readonly initialText?: string;
  /** Se llama en cada cambio; la pantalla decide cuándo persistir. */
  readonly onTextChange?: (text: string) => void;
  /**
   * Texto que se vuelca en el input desde fuera, para el toque largo de una
   * sugerencia. Va emparejado con `insertNonce` porque volcar el mismo texto
   * dos veces seguidas es un caso legítimo y comparar el valor no lo
   * distinguiría.
   */
  readonly insertText?: string;
  readonly insertNonce?: number;
  /** Colour of the Space it writes to; without it, the app's green. */
  readonly accent?: SpacePalette;
  /** The agent is working: with nothing written, the button stops it. */
  readonly onStop?: () => void;
}

/**
 * El bridge acepta las imágenes como base64 dentro del mensaje, así que se
 * reescalan al elegirlas: una foto de 12 MP en base64 son varios MB de JSON
 * por adjunto.
 */
const PICKER_OPTIONS = {
  mediaType: 'photo',
  includeBase64: true,
  maxWidth: 1920,
  maxHeight: 1920,
  quality: 0.8,
  selectionLimit: 4,
} as const;

export function Composer({
  onSend,
  disabled = false,
  sendDisabled = false,
  initialImages = [],
  allowAttachments = true,
  placeholder = 'Write a message…',
  context,
  replies = [],
  onChangeReplies,
  initialText = '',
  onTextChange,
  insertText,
  insertNonce = 0,
  accent,
  onStop,
}: ComposerProps) {
  const ink = useInk();
  const surface = surfaces(useIsDark());
  const solid = accent?.solid ?? '#0b7d5c';
  const [text, setText] = useState(initialText);
  const inputRef = useRef<ComponentRef<typeof TextInput>>(null);
  const replyCount = replies.length;
  useEffect(() => {
    if (replyCount > 0) {
      inputRef.current?.focus();
    }
  }, [replyCount]);
  // Una cita con nota ya es un mensaje, aunque el campo de texto esté vacío.
  const hasNotes = replies.some(r => r.note?.trim());

  // Solo el nonce está en las dependencias: si estuviera `insertText`, editar
  // el input después de volcar una sugerencia lo revertiría al siguiente
  // render.
  useEffect(() => {
    if (insertNonce > 0 && insertText !== undefined) {
      setText(insertText);
      onTextChange?.(insertText);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [insertNonce]);
  const [images, setImages] = useState<MessageImage[]>(initialImages);
  const [isSending, setIsSending] = useState(false);
  const sendingRef = useRef(false);
  const [error, setError] = useState<string | null>(null);

  const trimmed = text.trim();
  const canSend =
    (trimmed.length > 0 || images.length > 0 || hasNotes) &&
    !isSending &&
    !disabled &&
    !sendDisabled;

  const pickImages = () => {
    setError(null);
    // La extensión no abre la galería ni carga sus módulos nativos.
    const { launchImageLibrary } =
      require('react-native-image-picker') as typeof import('react-native-image-picker');
    launchImageLibrary(PICKER_OPTIONS)
      .then(result => {
        if (result.didCancel === true) {
          return;
        }
        if (result.errorMessage !== undefined) {
          setError(result.errorMessage);
          return;
        }
        const picked = (result.assets ?? [])
          .filter(asset => typeof asset.base64 === 'string')
          .map(asset => ({
            mediaType: asset.type ?? 'image/jpeg',
            data: asset.base64!,
          }));
        setImages(current => [...current, ...picked].slice(0, 4));
      })
      .catch(() => setError('Could not open the gallery'));
  };

  const removeImage = (index: number) => {
    setImages(current => current.filter((_, i) => i !== index));
  };

  // Con algo escrito el botón envía: lo tuyo espera a que termine su paso.
  const isStop =
    onStop !== undefined && trimmed.length === 0 && images.length === 0 && !hasNotes;

  const submit = () => {
    if (!canSend || sendingRef.current) {
      return;
    }
    sendingRef.current = true;
    setIsSending(true);
    setError(null);
    // Se limpia de inmediato: si falla, todo vuelve al compositor.
    const queued = images;
    setText('');
    // Además del estado, el campo nativo: con una palabra a medio componer,
    // el teclado de Samsung devolvía el texto tras un `value=''`.
    inputRef.current?.clear();
    onTextChange?.('');
    setImages([]);
    onSend(trimmed, queued)
      .catch((cause: unknown) => {
        setText(trimmed);
        onTextChange?.(trimmed);
        setImages(queued);
        setError(cause instanceof Error ? cause.message : 'Could not send');
      })
      .finally(() => {
        sendingRef.current = false;
        setIsSending(false);
      });
  };

  return (
    <View pointerEvents="box-none" className="px-1.5 pb-[7px]">
      {error !== null ? (
        <View className="mb-1.5 self-start rounded-full bg-rose-100 px-3 py-1">
          <Text className="text-[11px] font-medium text-rose-700">{error}</Text>
        </View>
      ) : null}

      {images.length > 0 ? (
        <ScrollView
          horizontal
          showsHorizontalScrollIndicator={false}
          className="mb-1.5 max-h-20 grow-0"
          contentContainerClassName="gap-2 pr-2"
        >
          {images.map((image, index) => (
            <View key={index} className="relative">
              <Image
                source={{ uri: `data:${image.mediaType};base64,${image.data}` }}
                className="h-16 w-16 rounded-xl border border-slate-200 bg-slate-100"
              />
              <Pressable
                accessibilityRole="button"
                accessibilityLabel="Remove attachment"
                onPress={() => removeImage(index)}
                className="absolute -right-1.5 -top-1.5 h-5 w-5 items-center justify-center rounded-full bg-slate-900 active:opacity-70"
              >
                <CloseIcon size={11} color={ink('#f8fafc')} />
              </Pressable>
            </View>
          ))}
        </ScrollView>
      ) : null}

      {/* La caja de Claude Code: lo que escribes arriba, a todo el ancho, y
          una fila de controles debajo. */}
      <View
        style={accent ? { backgroundColor: surface.tile, borderColor: surface.edge } : undefined}
        className={`overflow-hidden rounded-[22px] border ${
          accent ? '' : 'border-slate-200 bg-slate-100'
        }`}
      >
          {replyCount > 0 ? (
            <ScrollView
              className="mx-2 mt-2 max-h-56"
              contentContainerClassName="gap-1.5"
              keyboardShouldPersistTaps="handled"
            >
              {replies.map((reply, i) => (
                <ReplyQuote
                  key={`${reply.id}:${reply.text}`}
                  reply={reply}
                  index={replyCount > 1 ? i : undefined}
                  onCancel={() =>
                    onChangeReplies?.(prev => prev.filter((_, j) => j !== i))
                  }
                  onNoteChange={note =>
                    onChangeReplies?.(prev =>
                      prev.map((r, j) => (j === i ? { ...r, note } : r)),
                    )
                  }
                />
              ))}
            </ScrollView>
          ) : null}
          <TextInput
            ref={inputRef}
            value={text}
            onChangeText={next => {
              setText(next);
              onTextChange?.(next);
            }}
            placeholder={placeholder}
            accessibilityLabel="Message"
            placeholderTextColor={ink('#64748b')}
            multiline
            maxLength={8000}
            editable={!disabled && !isSending}
            className="max-h-40 min-h-[44px] bg-transparent px-4 pb-1.5 pt-3 text-[14.5px] leading-5 text-slate-900"
          />
          <View className="h-11 flex-row items-center gap-1 px-1.5 pb-1">
            {allowAttachments ? (
              <Pressable
                accessibilityRole="button"
                accessibilityLabel="Attach image"
                hitSlop={4}
                onPress={pickImages}
                disabled={disabled || isSending}
                className="h-8 w-8 items-center justify-center rounded-full border border-slate-500/25 active:bg-slate-500/15"
              >
                <PlusIcon size={15} color={ink('#475569')} />
              </Pressable>
            ) : null}
            <View className="min-w-0 flex-1 flex-row items-center px-0.5">
              {context}
            </View>
            <Pressable
              accessibilityRole="button"
              accessibilityLabel={isStop ? 'Stop' : 'Send'}
              accessibilityState={{ disabled: !isStop && !canSend }}
              hitSlop={6}
              onPress={isStop ? onStop : submit}
              disabled={!isStop && !canSend}
              style={isStop || canSend ? { backgroundColor: solid } : undefined}
              className={`h-8 w-8 items-center justify-center rounded-full ${
                isStop || canSend ? 'active:opacity-80' : 'bg-slate-500/15'
              }`}
            >
              {isStop ? (
                <View className="h-[11px] w-[11px] rounded-[2.5px] bg-[#ffffff]" />
              ) : isSending ? (
                <ActivityIndicator size="small" color={ink('#6a707a')} />
              ) : (
                <SendIcon
                  size={17}
                  color={canSend ? '#ffffff' : ink('#94a3b8')}
                />
              )}
            </Pressable>
          </View>
      </View>
    </View>
  );
}
