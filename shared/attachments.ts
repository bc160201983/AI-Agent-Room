import type { CollaborationMode } from './types';

export const maxFiles = 12;
export const maxFileBytes = 16 * 1024 * 1024;
export const maxImageBytes = 5 * 1024 * 1024;
export const maxText = 12_000;

export type RawAttachment = { name: string; size: number; bytes: Uint8Array; error?: never }
  | { name: string; error: string; bytes?: never; size?: never };
export type ImageType = 'image/png' | 'image/jpeg' | 'image/webp';
export type Attachment = { name: string; size: number; data: string } & (
  {kind:'text'; truncated: boolean} | {kind:'image'; mime: ImageType}
);
// A message waiting to be sent to a busy room, kept so it survives closing the app.
export type QueuedMessage = { id: string; text: string; files: Attachment[] };
export const maxQueued = 50;

const isImageType = (mime: unknown): mime is ImageType => mime === 'image/png' || mime === 'image/jpeg' || mime === 'image/webp';
function cleanAttachment(value: unknown): Attachment | undefined {
  const file = value as Record<string, unknown>;
  if (!file || typeof file.name !== 'string' || typeof file.data !== 'string' || !Number.isSafeInteger(file.size)) return;
  const base = { name: file.name, size: file.size as number, data: file.data };
  if (file.kind === 'text') return { ...base, kind: 'text', truncated: file.truncated === true };
  if (file.kind === 'image' && isImageType(file.mime)) return { ...base, kind: 'image', mime: file.mime };
}

// Reads saved waiting messages, dropping anything damaged and rooms that no longer exist.
export function cleanQueues(value: unknown, rooms?: Set<string>): Record<string, QueuedMessage[]> {
  const result: Record<string, QueuedMessage[]> = {};
  if (!value || typeof value !== 'object' || Array.isArray(value)) return result;
  for (const [room, items] of Object.entries(value)) {
    if (rooms && !rooms.has(room) || !Array.isArray(items)) continue;
    const queue = items.flatMap(item => {
      if (!item || typeof item.id !== 'string' || typeof item.text !== 'string' || !Array.isArray(item.files)) return [];
      const files = item.files.slice(0, maxFiles).map(cleanAttachment).filter((f: Attachment | undefined): f is Attachment => !!f);
      return item.text.trim() || files.length ? [{ id: item.id, text: item.text, files }] : [];
    }).slice(0, maxQueued);
    if (queue.length) result[room] = queue;
  }
  return result;
}

export interface SendOptions {
  modeOverride?: CollaborationMode;
  attachedFiles?: string[];
  attachments?: Attachment[];
}

// Keep common local credentials out of model requests, including explicit reads.
export function isPrivateName(name: string) {
  // Also prod.env and prod.env.local, but not a source file such as config.env.ts.
  if (/^\.env(?:\.|$)|\.env(?:\.(?:local|dev(?:elopment)?|prod(?:uction)?|staging|test))?$/i.test(name))
    return !/^\.env\.(example|sample|template)$|^(?:.+\.)?(?:example|sample|template)\.env$/i.test(name);
  return /^(?:\.git|\.aws|\.ssh|\.gnupg|\.kube|\.azure|\.npmrc|\.netrc|\.pypirc|\.git-credentials|\.docker|id_(?:rsa|dsa|ecdsa|ed25519)|(?:credentials|secrets?|service[-_]?account)(?:\.(?:json|ya?ml|ini|txt|toml|xml|conf))?)$/i.test(name)
    || /\.(?:pem|p12|pfx|key|keystore|jks|kdbx)$/i.test(name);
}

export function checkAttachment(name: string, size: number) {
  if (!name || /[\x00-\x1f]/.test(name) || name.split(/[\\/]/).some(part => isPrivateName(part) || part === '..'))
    throw new Error('Private files and invalid file names cannot be attached.');
  if (size === 0) throw new Error('This file is empty.');
  if (!Number.isSafeInteger(size) || size < 0 || size > maxFileBytes)
    throw new Error('Choose a file up to 16 MB.');
}

export function imageType(bytes: Uint8Array): ImageType | undefined {
  if (bytes[0] === 255 && bytes[1] === 216 && bytes[2] === 255) return 'image/jpeg';
  if (bytes[0] === 137 && bytes[1] === 80 && bytes[2] === 78 && bytes[3] === 71) return 'image/png';
  if (String.fromCharCode(...bytes.subarray(0,4)) === 'RIFF' &&
      String.fromCharCode(...bytes.subarray(8,12)) === 'WEBP') return 'image/webp';
}

export const fileDragType = 'application/x-agent-room-file';
