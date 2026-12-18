import type { ChatMessage } from '../api/types';

/** Id de una burbuja que el teléfono pintó antes de que el bridge la confirme. */
export const OPTIMISTIC_PREFIX = 'local-';

/** Margen para el reloj del teléfono contra el del bridge. */
const CLOCK_SKEW_MS = 2 * 60_000;

/**
 * Lo que trae la red reemplaza la lista, pero no debe tragarse lo que el
 * usuario acaba de mandar y el bridge todavía no devuelve: esas burbujas
 * optimistas se vuelven a poner al final hasta que llegue su eco.
 *
 * Antes, escribir justo al abrir un chat hacía que la primera sincronización
 * borrara la burbuja; con el relevo del chat directo, el mensaje que viaja
 * desaparecía a media animación.
 */
export function keepPending(
  next: ChatMessage[],
  current: ChatMessage[],
): ChatMessage[] {
  const confirmed = next.filter(m => !m.id.startsWith(OPTIMISTIC_PREFIX));
  const pending = current.filter(
    m =>
      m.id.startsWith(OPTIMISTIC_PREFIX) &&
      !confirmed.some(
        echo =>
          echo.role === m.role &&
          echo.content === m.content &&
          echo.timestamp >= m.timestamp - CLOCK_SKEW_MS,
      ),
  );
  if (pending.length === 0) {
    return next;
  }
  const ids = new Set(next.map(m => m.id));
  return [...next, ...pending.filter(m => !ids.has(m.id))];
}

/**
 * Lo que este teléfono mandó y el bridge todavía no devuelve, por sesión. Vive
 * fuera de la pantalla: salir del chat y volver no puede borrar un mensaje.
 */
const outbox = new Map<string, ChatMessage[]>();
const outboxListeners = new Set<
  (sessionKey: string, id: string, sendState: ChatMessage['sendState']) => void
>();

export function pendingOf(sessionKey: string): ChatMessage[] {
  return outbox.get(sessionKey) ?? [];
}

/** Guarda las burbujas sin confirmar de la lista que está en pantalla. */
export function rememberPending(sessionKey: string, shown: ChatMessage[]) {
  const pending = shown.filter(m => m.id.startsWith(OPTIMISTIC_PREFIX));
  if (pending.length === 0) {
    outbox.delete(sessionKey);
  } else {
    outbox.set(sessionKey, pending);
  }
}

export function withSendState(
  messages: ChatMessage[],
  id: string,
  sendState: ChatMessage['sendState'],
): ChatMessage[] {
  return messages.map(m => (m.id === id ? { ...m, sendState } : m));
}

/**
 * Cómo acabó un envío. Puede terminar con el chat ya cerrado, o abierto otra
 * vez: se anota en la bandeja y se avisa a la pantalla que esté montada.
 */
export function settlePending(
  sessionKey: string,
  id: string,
  sendState: ChatMessage['sendState'],
) {
  const pending = outbox.get(sessionKey);
  if (pending !== undefined) {
    outbox.set(sessionKey, withSendState(pending, id, sendState));
  }
  for (const listener of outboxListeners) {
    listener(sessionKey, id, sendState);
  }
}

export function onPendingSettled(
  sessionKey: string,
  listener: (id: string, sendState: ChatMessage['sendState']) => void,
): () => void {
  const entry = (
    key: string,
    id: string,
    sendState: ChatMessage['sendState'],
  ) => {
    if (key === sessionKey) {
      listener(id, sendState);
    }
  };
  outboxListeners.add(entry);
  return () => {
    outboxListeners.delete(entry);
  };
}

/** Retira las burbujas locales que el bridge ya tiene en su cola, una por una. */
export function withoutQueued(
  shown: ChatMessage[],
  queue: ChatMessage[],
): ChatMessage[] {
  const waiting = queue.map(m => m.content);
  const next = shown.filter(m => {
    const at = m.id.startsWith(OPTIMISTIC_PREFIX)
      ? waiting.indexOf(m.content)
      : -1;
    if (at < 0) {
      return true;
    }
    waiting.splice(at, 1);
    return false;
  });
  return next.length === shown.length ? shown : next;
}

/** La conversación con la cola del bridge al final, sin repetir lo ya entregado. */
export function withQueue(
  messages: ChatMessage[],
  queue: ChatMessage[],
): ChatMessage[] {
  const ids = new Set(messages.map(m => m.id));
  const waiting = queue.filter(m => !ids.has(m.id));
  return waiting.length === 0 ? messages : [...messages, ...waiting];
}

/**
 * Cola de espera del bridge por sesión, fuera de la pantalla: al salir del chat
 * y volver se pinta desde el primer fotograma sin esperar el `session_state`.
 */
const queued = new Map<string, ChatMessage[]>();

export function queueOf(sessionKey: string): ChatMessage[] {
  return queued.get(sessionKey) ?? [];
}

export function rememberQueue(sessionKey: string, next: ChatMessage[]) {
  if (next.length === 0) {
    queued.delete(sessionKey);
  } else {
    queued.set(sessionKey, next);
  }
}
