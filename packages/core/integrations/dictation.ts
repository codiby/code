/**
 * Composer dictation: live speech-to-text into the input box. Unlike voice
 * mode (voice.ts) nothing reaches the agent — the client shows the text as it
 * arrives and the user sends it themselves.
 *
 *   native mic ──PCM16 mono──▶ /dictation/ws?sample_rate=N ──▶ Deepgram listen
 *   composer   ◀──{type:'transcript'}──────────────────────────┘
 *
 * Client → server
 *   binary                     raw little-endian PCM16 mono at `sample_rate`
 *   {type:'finalize'}          the user stopped: flush what Deepgram still
 *                              holds, then the server closes the socket
 * Server → client
 *   {type:'ready'}             Deepgram is listening
 *   {type:'transcript', text, final}   everything heard so far; `final` when
 *                              no interim words are pending
 *   {type:'error', message}
 */

import { log, logError } from '../lib/logger';
import { loadDeepgramSettings } from '../session/storage';

/** Deepgram closes a listen socket after ~10 s without audio or KeepAlive. */
const KEEPALIVE_MS = 5_000;
/** How long to wait for Deepgram's last results after CloseStream. */
const FINALIZE_TIMEOUT_MS = 4_000;

interface ClientSocket {
  send(data: string | Uint8Array | ArrayBuffer): unknown;
  close(code?: number, reason?: string): void;
}

/** Joins finalized segments with the interim one still being spoken. */
export function joinTranscript(finals: string[], interim: string): string {
  return [...finals, interim].map((s) => s.trim()).filter(Boolean).join(' ');
}

/** Clamps the client's `sample_rate` query to what Deepgram accepts. */
export function parseSampleRate(raw: string | null): number {
  const n = Number(raw);
  return Number.isInteger(n) && n >= 8_000 && n <= 192_000 ? n : 16_000;
}

class DictationBridge {
  private listen: WebSocket | null = null;
  private pending: (Uint8Array | ArrayBuffer)[] = [];
  private finals: string[] = [];
  private keepAlive: ReturnType<typeof setInterval> | null = null;
  private finalizeTimer: ReturnType<typeof setTimeout> | null = null;
  private finalizing = false;
  private disposed = false;

  constructor(private ws: ClientSocket, private sampleRate: number) {}

  private sendClient(msg: object) {
    try { this.ws.send(JSON.stringify(msg)); } catch {}
  }

  private fail(message: string) {
    logError(`[dictation] ${message}`);
    this.sendClient({ type: 'error', message });
  }

  start() {
    const settings = loadDeepgramSettings();
    if (!settings.apiKey) {
      this.fail('Deepgram API key not configured');
      this.ws.close(4000, 'Deepgram not configured');
      return;
    }
    const params = new URLSearchParams({
      model: settings.model || 'nova-3',
      language: settings.language || 'multi',
      encoding: 'linear16',
      sample_rate: String(this.sampleRate),
      channels: '1',
      smart_format: 'true',
      punctuate: 'true',
      interim_results: 'true',
    });
    const listen = new WebSocket(`wss://api.deepgram.com/v1/listen?${params}`, {
      // @ts-expect-error — Bun-specific extension
      headers: { Authorization: `Token ${settings.apiKey}` },
    });
    listen.binaryType = 'arraybuffer';
    this.listen = listen;

    listen.addEventListener('open', () => {
      if (this.disposed) { listen.close(); return; }
      log(`[dictation] listening (${params.get('model')}, ${params.get('language')}, ${this.sampleRate} Hz)`);
      for (const frame of this.pending) listen.send(frame);
      this.pending = [];
      this.keepAlive = setInterval(() => {
        try { listen.send(JSON.stringify({ type: 'KeepAlive' })); } catch {}
      }, KEEPALIVE_MS);
      this.sendClient({ type: 'ready' });
      if (this.finalizing) this.closeStream();
    });
    listen.addEventListener('message', (ev: MessageEvent) => {
      if (typeof ev.data !== 'string') return;
      try { this.onListenEvent(JSON.parse(ev.data)); }
      catch (err) { logError(`[dictation] bad listen message: ${err}`); }
    });
    listen.addEventListener('close', (ev: CloseEvent) => {
      if (this.disposed) return;
      // A close after CloseStream is the normal end of a dictation.
      if (!this.finalizing) this.fail(`Deepgram listen closed (code=${ev.code}${ev.reason ? `, ${ev.reason}` : ''})`);
      this.ws.close(this.finalizing ? 1000 : 4001, 'dictation ended');
    });
    listen.addEventListener('error', () => {
      if (!this.disposed) this.fail('Deepgram listen socket error');
    });
  }

  private onListenEvent(data: any) {
    if (data.type !== 'Results') return;
    const text: string = (data.channel?.alternatives?.[0]?.transcript ?? '').trim();
    if (data.is_final && text) this.finals.push(text);
    const interim = data.is_final ? '' : text;
    this.sendClient({ type: 'transcript', text: joinTranscript(this.finals, interim), final: !!data.is_final });
  }

  /** Asks Deepgram for its last results; it closes the socket when done. */
  private closeStream() {
    try { this.listen?.send(JSON.stringify({ type: 'CloseStream' })); } catch {}
    this.finalizeTimer = setTimeout(() => this.ws.close(1000, 'dictation ended'), FINALIZE_TIMEOUT_MS);
  }

  message(message: string | Uint8Array | ArrayBuffer) {
    if (typeof message === 'string') {
      let msg: any;
      try { msg = JSON.parse(message); } catch { return; }
      if (msg?.type === 'finalize' && !this.finalizing) {
        this.finalizing = true;
        if (this.listen?.readyState === WebSocket.OPEN) this.closeStream();
      }
      return;
    }
    if (this.finalizing) return;
    if (this.listen?.readyState === WebSocket.OPEN) this.listen.send(message);
    else this.pending.push(message);
  }

  dispose() {
    this.disposed = true;
    if (this.keepAlive) clearInterval(this.keepAlive);
    if (this.finalizeTimer) clearTimeout(this.finalizeTimer);
    try { this.listen?.close(); } catch {}
    this.listen = null;
  }
}

const bridges = new Map<ClientSocket, DictationBridge>();

export function openDictation(ws: ClientSocket, sampleRate: number) {
  const bridge = new DictationBridge(ws, sampleRate);
  bridges.set(ws, bridge);
  bridge.start();
}

export function dictationMessage(ws: ClientSocket, message: string | Uint8Array | ArrayBuffer) {
  bridges.get(ws)?.message(message);
}

export function closeDictation(ws: ClientSocket) {
  bridges.get(ws)?.dispose();
  bridges.delete(ws);
}
