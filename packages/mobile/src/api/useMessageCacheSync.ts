import { useEffect } from 'react';

import { appendMessage } from './messageStore';
import { parseLiveMessage, parseQueue } from './messages';
import { useSockets, type Frame } from './SocketProvider';
import { rememberQueue } from '../lib/pendingMessages';

/**
 * Mantiene la caché de mensajes al día mientras no estás en el chat.
 *
 * Se monta una sola vez, arriba del todo. Es lo que hace que volver a una
 * conversación sea instantáneo *y* correcto: como el socket es compartido y la
 * suscripción no se retira al salir, los mensajes de las sesiones que ya
 * visitaste siguen llegando, y aquí se guardan aunque estés en el Home.
 *
 * Sin esto, la caché quedaría congelada en el momento de salir y al volver
 * mostraría una conversación vieja hasta que la recarga la corrigiera — que es
 * justo el parpadeo que se quería quitar.
 */
export function useMessageCacheSync() {
  const sockets = useSockets();

  useEffect(
    () =>
      sockets.addListener((serverId: string, frame: Frame) => {
        const rawId = frame.sessionId;
        if (typeof rawId !== 'string') {
          return;
        }
        // Misma razón que en el resto: la clave lleva el servidor.
        const key = `${serverId}:${rawId}`;
        if (frame.type === 'message') {
          const message = parseLiveMessage(frame.message);
          if (message !== null) {
            appendMessage(key, message);
          }
          return;
        }
        if (frame.type === 'queue_updated') {
          const queue = parseQueue(frame.queue);
          if (queue !== null) {
            rememberQueue(key, queue);
          }
          return;
        }
        if (
          frame.type === 'session_state' &&
          typeof frame.state === 'object' &&
          frame.state !== null
        ) {
          const queue = parseQueue(
            (frame.state as Record<string, unknown>).queuedMessages,
          );
          if (queue !== null) {
            rememberQueue(key, queue);
          }
        }
      }),
    [sockets],
  );
}
