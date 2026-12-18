/**
 * Voice: the text-to-speech voices on offer (ElevenLabs, Deepgram Aura) and
 * one-shot speech-to-text of an uploaded audio clip through Deepgram.
 */

import { corsHeaders } from '../../config/config';
import { listAuraVoices, transcribeAudioBuffer } from '../../integrations/deepgram';
import { listElevenLabsVoices } from '../../integrations/tts';
import { createRouter, type Router } from '../router';

export function createVoiceRouter(): Router {
  const router = createRouter();

  router.get('/elevenlabs/voices', async () => {
    try {
      return Response.json({ voices: await listElevenLabsVoices() }, { headers: corsHeaders });
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      return Response.json({ voices: [], error: msg }, { status: 502, headers: corsHeaders });
    }
  });
  router.get('/deepgram/voices', async () => {
    try {
      return Response.json({ voices: await listAuraVoices() }, { headers: corsHeaders });
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      return Response.json({ voices: [], error: msg }, { status: 502, headers: corsHeaders });
    }
  });
  router.post('/deepgram/transcribe', async (c) => {
    try {
      const buf = new Uint8Array(await c.req.raw.arrayBuffer());
      if (buf.byteLength === 0) {
        return Response.json({ error: 'empty audio body' }, { status: 400, headers: corsHeaders });
      }
      const { transcript, detectedLanguage, durationSec } = await transcribeAudioBuffer(buf);
      return Response.json({ transcript, detectedLanguage, durationSec }, { headers: corsHeaders });
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      return Response.json({ error: msg }, { status: 500, headers: corsHeaders });
    }
  });

  return router;
}
