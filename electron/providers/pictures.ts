import { readFileSync, statSync } from 'node:fs';
import path from 'node:path';
import type { ProviderId } from '../../shared/types';
import type { ProviderImage } from '../services/attachments';
import type { ChatTurnMessage, CompletionRequest } from './types';

// Pictures an agent opened go with every later request of the same run, so only the newest ones are sent.
const maxOpened = 8;
const maxOpenedBytes = 16 * 1024 * 1024;

// Local and OpenRouter models often can't take pictures, and one would fail the whole request.
export const seesPictures = (provider: ProviderId) => provider === 'claude' || provider === 'chatgpt' || provider === 'gemini';

export const pictureGone = '\n[This picture is no longer attached. Open it again if you need to see it.]';

// The pictures to send, by the tool result each one came with.
export function openedPictures(req: Pick<CompletionRequest, 'messages' | 'providerId'>) {
  const shown = new Map<ChatTurnMessage, ProviderImage>();
  if (!seesPictures(req.providerId)) return shown;
  let left = maxOpenedBytes;
  for (const message of [...req.messages].reverse()) {
    if (message.role !== 'tool' || !message.image) continue;
    let size: number;
    try { size = statSync(message.image.path).size; } catch { continue; }
    if (shown.size >= maxOpened || size > left) break;
    left -= size;
    shown.set(message, message.image);
  }
  return shown;
}

export const pictureData = (image: ProviderImage) => ({ mimeType: image.mime, data: readFileSync(image.path).toString('base64') });

// The folders a command-line agent needs to see the attached and opened pictures. They hold nothing else.
export function pictureFolders(req: Pick<CompletionRequest, 'images' | 'messages' | 'providerId'>) {
  return [...new Set([...req.images ?? [], ...openedPictures(req).values()].map(image => path.dirname(image.path)))];
}
