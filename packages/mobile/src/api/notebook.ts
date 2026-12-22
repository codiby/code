import { requestJson } from './client';
import { parseNotebook, type Notebook } from '../lib/notebook';

/** `GET /sessions/:id/notebook`: the session's notebook as plain blocks. */
export function fetchNotebook(baseUrl: string, token: string, sessionId: string): Promise<Notebook> {
  return requestJson(baseUrl, `/sessions/${encodeURIComponent(sessionId)}/notebook`, parseNotebook, token);
}

/** `POST /sessions/:id/notebook/undo-agent`: revert the agent's last notebook edit. */
export function undoAgentNotebookEdit(baseUrl: string, token: string, sessionId: string): Promise<void> {
  return requestJson(
    baseUrl,
    `/sessions/${encodeURIComponent(sessionId)}/notebook/undo-agent`,
    () => undefined,
    token,
    { method: 'POST', body: {} },
  );
}
