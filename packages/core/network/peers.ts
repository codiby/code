import { join } from 'node:path';
import { CODIBY_DIR } from '../config/config';
import { getHostIdentity } from './host-identity';
import { listRemotes, pinRemoteHost } from './remotes';
import { acquireTunnel, releaseTunnel } from './ssh-tunnel';
import { PeerClient } from './peer-client';
import { PeerReceipts } from './peer-protocol';
import { isHubRemote } from './hub-remotes';

export const peerReceipts = new PeerReceipts(join(CODIBY_DIR, 'peer-receipts'));
export const peers = new PeerClient({
  identity: getHostIdentity,
  remotes: listRemotes,
  pin: pinRemoteHost,
  // Only hosts linked to the same hub coordinate: the hub authenticated both ends.
  credentials: id => { if (!isHubRemote(id)) throw new Error('Cross-host tools and project sync go through the hub: link both hosts to it (codiby --setup)'); return {}; },
  connect: async remoteId => {
    try {
      const { localTunnelPort } = await acquireTunnel(remoteId);
      return { baseUrl: `http://127.0.0.1:${localTunnelPort}`, release: () => releaseTunnel(remoteId) };
    } catch (error) {
      releaseTunnel(remoteId);
      throw error;
    }
  },
});
