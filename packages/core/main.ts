/**
 * Entry point of the bundled server: a hub (CODIBY_ROLE=hub or `role: "hub"`
 * in ~/.codiby/config.json, docs/hub.md) or a regular host bridge (index.ts).
 * The import is dynamic so a hub never loads the host's sessions and agents.
 */

import { nodeRole } from './config/node';

if (nodeRole() === 'hub') {
  const { startHub } = await import('./hub/server');
  startHub();
} else {
  await import('./index');
}
