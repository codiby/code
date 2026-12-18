/**
 * Voice settings for the devices (behind `deviceOnly`): the phone's
 * dictation talks to Deepgram directly, with the key the hub keeps in
 * `CODIBY_DEEPGRAM_API_KEY` (model and language in `CODIBY_DEEPGRAM_MODEL`,
 * `CODIBY_DEEPGRAM_LANGUAGE`). Only enrolled devices get it; no audio goes
 * through the hub or a host.
 */

import { corsHeaders } from '../../config/config';
import { createRouter, type Router } from '../router';

export function deepgramConfig(): { apiKey: string; model: string; language: string } | null {
  const apiKey = process.env.CODIBY_DEEPGRAM_API_KEY?.trim();
  if (!apiKey) return null;
  return {
    apiKey,
    model: process.env.CODIBY_DEEPGRAM_MODEL?.trim() || 'nova-3',
    language: process.env.CODIBY_DEEPGRAM_LANGUAGE?.trim() || 'multi',
  };
}

export function createHubVoiceRouter(): Router {
  const router = createRouter();
  router.get('/hub/voice', () => Response.json({ deepgram: deepgramConfig() }, { headers: corsHeaders }));
  return router;
}
