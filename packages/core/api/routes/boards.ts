/**
 * Boards: kanban boards of sessions — the boards themselves, their statuses
 * (columns) and allowed transitions, which sessions sit on them and in which
 * status, and a session's own view of its board.
 */

import {
  handleAddBoardSession, handleCreateBoard, handleCreateStatus, handleCreateTransition, handleDeleteBoard, handleDeleteStatus,
  handleDeleteTransition, handleGetBoard, handleGetSessionBoard, handleListBoards, handleMoveBoardSession, handleRemoveBoardSession,
  handleReorderStatuses, handleSetSessionStatus, handleUpdateBoard, handleUpdateStatus,
} from '../../handlers/boards';
import { alias, createRouter, type Ctx, type Router } from '../router';

export function createBoardsRouter(): Router {
  const router = createRouter();

  router.get('/boards', () => handleListBoards());
  router.post('/boards', (c) => handleCreateBoard(c.req.raw));
  router.get('/boards/:id', (c) => handleGetBoard(c.req.param('id')));

  const update = (c: Ctx) => handleUpdateBoard(c.req.param('id')!, c.req.raw);
  router.post('/boards/:id/update', update);
  alias(router, 'PATCH /boards/:id', 'POST /boards/:id/update', update);

  const remove = (c: Ctx) => handleDeleteBoard(c.req.param('id')!);
  router.post('/boards/:id/delete', remove);
  alias(router, 'DELETE /boards/:id', 'POST /boards/:id/delete', remove);

  // Statuses. `reorder` ahead of `:statusId`.
  router.post('/boards/:id/statuses', (c) => handleCreateStatus(c.req.param('id'), c.req.raw));
  const reorder = (c: Ctx) => handleReorderStatuses(c.req.param('id')!, c.req.raw);
  router.post('/boards/:id/statuses/reorder', reorder);
  alias(router, 'PUT /boards/:id/statuses/order', 'POST /boards/:id/statuses/reorder', reorder);

  const updateStatus = (c: Ctx) => handleUpdateStatus(c.req.param('id')!, c.req.param('statusId')!, c.req.raw);
  router.post('/boards/:id/statuses/:statusId/update', updateStatus);
  alias(router, 'PATCH /boards/:id/statuses/:statusId', 'POST /boards/:id/statuses/:statusId/update', updateStatus);

  const deleteStatus = (c: Ctx) => handleDeleteStatus(c.req.param('id')!, c.req.param('statusId')!, c.req.raw);
  router.post('/boards/:id/statuses/:statusId/delete', deleteStatus);
  alias(router, 'DELETE /boards/:id/statuses/:statusId', 'POST /boards/:id/statuses/:statusId/delete', deleteStatus);

  // Transitions.
  router.post('/boards/:id/transitions', (c) => handleCreateTransition(c.req.param('id'), c.req.raw));
  const deleteTransition = (c: Ctx) => handleDeleteTransition(c.req.param('id')!, c.req.param('transitionId')!);
  router.post('/boards/:id/transitions/:transitionId/delete', deleteTransition);
  alias(router, 'DELETE /boards/:id/transitions/:transitionId', 'POST /boards/:id/transitions/:transitionId/delete', deleteTransition);

  // Sessions on a board.
  router.post('/boards/:id/sessions', (c) => handleAddBoardSession(c.req.param('id'), c.req.raw));
  router.post('/boards/:id/sessions/:sessionId/move', (c) => handleMoveBoardSession(c.req.param('id'), c.req.param('sessionId'), c.req.raw));
  const removeSession = (c: Ctx) => handleRemoveBoardSession(c.req.param('id')!, c.req.param('sessionId')!);
  router.post('/boards/:id/sessions/:sessionId/remove', removeSession);
  alias(router, 'DELETE /boards/:id/sessions/:sessionId', 'POST /boards/:id/sessions/:sessionId/remove', removeSession);

  // A session's view of its board.
  router.get('/sessions/:id/board', (c) => handleGetSessionBoard(c.req.param('id')));
  const setStatus = (c: Ctx) => handleSetSessionStatus(c.req.param('id')!, c.req.raw);
  router.post('/sessions/:id/board/set-status', setStatus);
  alias(router, 'POST /sessions/:id/board/status', 'POST /sessions/:id/board/set-status', setStatus);

  return router;
}
