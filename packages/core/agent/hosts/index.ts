/**
 * The agent's reach into the owner's other machines through the hub
 * (docs/hub.md, phase 3). Imported for its side effects by agent/index.ts.
 */

import { ensureHubAgentEnrollment } from './client';
import { registerHostTools } from './tools';

registerHostTools();
void ensureHubAgentEnrollment();
