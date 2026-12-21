import { afterEach, expect, test } from 'bun:test';
import * as Y from 'yjs';
import { applyOps, blocksOf, readBlocks } from './doc';
import {
  applyClientUpdate, deleteNotebook, getNotebook, notebookState, sealAgentEdit, setNotebookBroadcaster,
  takeNotebookNotices, undoAgent,
} from './store';

const SID = 'nb-test-session';
afterEach(() => deleteNotebook(SID));

test('agent edits broadcast as Yjs updates a client can merge', () => {
  const frames: any[] = [];
  setNotebookBroadcaster((_sid, msg) => frames.push(msg));
  applyOps(getNotebook(SID), [{ op: 'insert', block: { id: 'p', type: 'paragraph', text: 'hola **mundo**' } }]);
  const client = new Y.Doc();
  Y.applyUpdate(client, Buffer.from(notebookState(SID).update, 'base64'));
  expect(readBlocks(client)).toEqual([{ id: 'p', type: 'paragraph', text: 'hola **mundo**' }]);
  expect(frames.at(-1)).toMatchObject({ type: 'notebook_update', sessionId: SID, origin: 'agent' });
});

test('a client edit becomes a notice for the agent, and undo only reverts the agent', () => {
  const doc = getNotebook(SID);
  applyOps(doc, [{ op: 'replace', blocks: [{ id: 't', type: 'title', text: 'Semana' }, { id: 'x', type: 'divider' }] }]);
  sealAgentEdit(SID);
  applyOps(doc, [{ op: 'delete', id: 'x' }]);
  sealAgentEdit(SID);

  const client = new Y.Doc();
  Y.applyUpdate(client, Y.encodeStateAsUpdate(doc));
  const sv = Y.encodeStateVector(client);
  (blocksOf(client).get(0).get('text') as Y.Text).insert(6, ' 52');
  applyClientUpdate(SID, Buffer.from(Y.encodeStateAsUpdate(client, sv)).toString('base64'), 'mac');

  expect(takeNotebookNotices(SID)).toContain('- t: edited title');
  expect(takeNotebookNotices(SID)).toBeNull();

  expect(undoAgent(SID)).toBe(true);
  expect(readBlocks(doc).map(b => [b.id, b.text])).toEqual([['t', 'Semana 52'], ['x', undefined]]);
});

test('a stepwise agent edit still undoes in one step', async () => {
  const { applyStep, prepareOps } = await import('./doc');
  const { beginAgentEdit } = await import('./store');
  const doc = getNotebook(SID);
  applyOps(doc, [{ op: 'replace', blocks: [{ id: 'a', type: 'paragraph', text: 'uno' }] }]);
  sealAgentEdit(SID);
  const ops = [{ op: 'update' as const, id: 'a', block: { text: 'dos' } }, { op: 'insert' as const, block: { id: 'b', type: 'divider' as const } }];
  expect(prepareOps(doc, ops)).toBeNull();
  beginAgentEdit(SID);
  ops.forEach((o, i) => applyStep(doc, o, i));
  sealAgentEdit(SID);
  expect(readBlocks(doc).map(b => b.id)).toEqual(['a', 'b']);
  undoAgent(SID);
  expect(readBlocks(doc)).toEqual([{ id: 'a', type: 'paragraph', text: 'uno' }]);
});
