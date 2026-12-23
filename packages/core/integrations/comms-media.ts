/**
 * Files in and out of the WhatsApp tools (integrations/comms.ts).
 *
 * The file is on the computer whose agent sends it, wacli is on the hub, and
 * the hub link takes at most `CHUNK_BYTES` per request. So a file to send is
 * first staged on the bridge that runs the tool, piece by piece
 * (`POST /comms/media`), and the tool then names the upload, never a path:
 * no caller can make the hub read its own files. Received files go the other
 * way in one streamed answer (`GET /comms/media`).
 */

import { mkdir, open, stat, writeFile } from 'fs/promises';
import { homedir } from 'os';
import { basename, extname, isAbsolute, join } from 'path';
import { CODIBY_DIR } from '../config/config';

export const MEDIA_KINDS = ['image', 'video', 'audio', 'document', 'sticker'] as const;
export type MediaKind = (typeof MEDIA_KINDS)[number];

export const MAX_MEDIA_BYTES = 64 * 1024 * 1024;
/** All uploads waiting at once, kept in memory. */
const MAX_STAGED_BYTES = 2 * MAX_MEDIA_BYTES;
const STAGED_TTL_MS = 10 * 60_000;

/** Same guesses as `wacli media`. The first extension of a type names received files. */
const TYPES: [ext: string, mimetype: string, kind: MediaKind][] = [
  ['.jpg', 'image/jpeg', 'image'],
  ['.jpeg', 'image/jpeg', 'image'],
  ['.png', 'image/png', 'image'],
  ['.gif', 'image/gif', 'image'],
  ['.webp', 'image/webp', 'sticker'],
  ['.mp4', 'video/mp4', 'video'],
  ['.mov', 'video/quicktime', 'video'],
  ['.webm', 'video/webm', 'video'],
  ['.mp3', 'audio/mpeg', 'audio'],
  ['.ogg', 'audio/ogg', 'audio'],
  ['.opus', 'audio/ogg; codecs=opus', 'audio'],
  ['.m4a', 'audio/mp4', 'audio'],
  ['.pdf', 'application/pdf', 'document'],
  ['.epub', 'application/epub+zip', 'document'],
  ['.mobi', 'application/x-mobipocket-ebook', 'document'],
  ['.txt', 'text/plain', 'document'],
  ['.csv', 'text/csv', 'document'],
  ['.zip', 'application/zip', 'document'],
  ['.apk', 'application/vnd.android.package-archive', 'document'],
  ['.doc', 'application/msword', 'document'],
  ['.docx', 'application/vnd.openxmlformats-officedocument.wordprocessingml.document', 'document'],
  ['.xls', 'application/vnd.ms-excel', 'document'],
  ['.xlsx', 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet', 'document'],
  ['.pptx', 'application/vnd.openxmlformats-officedocument.presentationml.presentation', 'document'],
];

export function guessMedia(fileName: string): { mimetype: string; kind: MediaKind } {
  const ext = extname(fileName).toLowerCase();
  const hit = TYPES.find(([e]) => e === ext);
  return hit ? { mimetype: hit[1], kind: hit[2] } : { mimetype: 'application/octet-stream', kind: 'document' };
}

// ---------------------------------------------------------------------------
// Uploads waiting to be sent
// ---------------------------------------------------------------------------

interface Staged { chunks: Uint8Array[]; size: number; at: number }
const staged = new Map<string, Staged>();

function dropExpired(): void {
  for (const [id, s] of staged) if (Date.now() - s.at > STAGED_TTL_MS) staged.delete(id);
}

/** Adds a piece to upload `id`; pieces come in order. Throws with the reason it cannot. */
export function stageChunk(id: string, offset: number, chunk: Uint8Array): number {
  dropExpired();
  if (!/^[\w-]{8,64}$/.test(id)) throw new Error('Bad upload id');
  if (!chunk.length) throw new Error('Empty piece');
  const entry = staged.get(id) ?? { chunks: [], size: 0, at: 0 };
  if (offset !== entry.size) throw new Error(`Expected the piece at ${entry.size}, got ${offset}`);
  if (entry.size + chunk.length > MAX_MEDIA_BYTES) {
    staged.delete(id);
    throw new Error(`Files over ${MAX_MEDIA_BYTES / 1048576} MB cannot be sent`);
  }
  let total = chunk.length;
  for (const s of staged.values()) total += s.size;
  if (total > MAX_STAGED_BYTES) throw new Error('Too many files are being sent at once; try again in a moment');
  entry.chunks.push(chunk);
  entry.size += chunk.length;
  entry.at = Date.now();
  staged.set(id, entry);
  return entry.size;
}

/** The whole upload, once: it is gone from memory after this. */
export function takeStaged(id: string): Buffer | null {
  dropExpired();
  const entry = staged.get(id);
  if (!entry) return null;
  staged.delete(id);
  return Buffer.concat(entry.chunks);
}

// ---------------------------------------------------------------------------
// This computer's files
// ---------------------------------------------------------------------------

type PutChunk = (id: string, offset: number, chunk: Uint8Array) => Promise<unknown> | unknown;

/** Uploads the file at `args.path` with `put` and swaps the path for the upload in the tool's arguments. */
export async function uploadFromPath(args: Record<string, unknown>, chunkBytes: number, put: PutChunk): Promise<Record<string, unknown>> {
  const { path: raw, ...rest } = args;
  if (typeof raw !== 'string' || !raw.trim()) throw new Error('path is required');
  const path = raw.startsWith('~/') ? join(homedir(), raw.slice(2)) : raw;
  if (!isAbsolute(path)) throw new Error('path must be absolute');
  const info = await stat(path).catch(() => null);
  if (!info?.isFile()) throw new Error(`No file at ${path}`);
  if (!info.size) throw new Error(`${path} is empty`);
  if (info.size > MAX_MEDIA_BYTES) throw new Error(`${path} is ${(info.size / 1048576).toFixed(1)} MB; the limit is ${MAX_MEDIA_BYTES / 1048576} MB`);

  const upload = crypto.randomUUID();
  const file = await open(path, 'r');
  try {
    let offset = 0;
    for (;;) {
      // A new buffer each time: a local `put` keeps the piece.
      const { bytesRead, buffer } = await file.read(new Uint8Array(chunkBytes), 0, chunkBytes, offset);
      if (!bytesRead) break;
      await put(upload, offset, buffer.subarray(0, bytesRead));
      offset += bytesRead;
    }
  } finally {
    await file.close();
  }
  return { ...rest, upload, fileName: basename(path) };
}

/**
 * Saves a received file under `~/.codiby/whatsapp-media` and returns its
 * path. The folder is fixed and the name comes from the message id, so a
 * download needs no approval: it cannot overwrite anything of the user's.
 */
export async function saveReceived(id: string, mime: string, data: Uint8Array, dir = join(CODIBY_DIR, 'whatsapp-media')): Promise<string> {
  const bare = mime.split(';')[0]!.trim().toLowerCase();
  const ext = TYPES.find(([, m]) => m === bare)?.[0] ?? '.bin';
  await mkdir(dir, { recursive: true, mode: 0o700 });
  const path = join(dir, `${id.replace(/[^\w-]/g, '').slice(0, 100) || 'file'}${ext}`);
  await writeFile(path, data, { mode: 0o600 });
  return path;
}
