import fs from 'node:fs';
import path from 'node:path';
import { createHash, randomUUID } from 'node:crypto';
import { Attachment, checkAttachment, imageType, maxFiles, maxImageBytes, maxText, RawAttachment } from '../../shared/attachments';
import type { Room } from '../../shared/types';
import { projectPath, toRelativeWorkspacePath } from './projectFiles';

// For external files the path must come from the native picker. The renderer
// only passes a project-relative path or the bytes from a user drop.
export async function loadAttachment(file: string, root?: string | null, projectOnly = false): Promise<RawAttachment> {
  let name = path.basename(file);
  try {
    if (projectOnly && !root) throw new Error('Open the project before attaching this file.');
    let absolute = projectOnly ? projectPath(root!, file) : file;
    if (root) {
      const rel = toRelativeWorkspacePath(root, absolute);
      if (!rel.startsWith('../') && !path.isAbsolute(rel)) {
        name = rel;
        absolute = projectPath(root, rel);
      }
    }
    const stat = await fs.promises.lstat(absolute);
    if (!stat.isFile()) throw new Error('Choose a regular file.');
    checkAttachment(name, stat.size);
    const handle = await fs.promises.open(absolute, 'r');
    try {
      const bytes = new Uint8Array(stat.size);
      let position = 0;
      while (position < bytes.length) {
        const {bytesRead} = await handle.read(bytes, position, bytes.length - position, position);
        if (!bytesRead) throw new Error('File changed while attaching. Try again.');
        position += bytesRead;
      }
      return {name, size: stat.size, bytes};
    } finally { await handle.close(); }
  } catch (error) {
    const reason = error instanceof Error && !('code' in error) ? error.message : 'Unable to open this file.';
    return {name, error: reason};
  }
}

export function validateAttachments(files: Attachment[]) {
  if (!Array.isArray(files) || files.length > maxFiles) throw new Error('Attach up to ' + maxFiles + ' files.');
  for (const file of files) {
    checkAttachment(file.name, file.size);
    if (typeof file.data !== 'string' || !file.data) throw new Error('Invalid attachment.');
    if (file.kind === 'text') {
      if (file.data.length > maxText) throw new Error('Text excerpt is too large.');
    } else if (file.kind === 'image') {
      if (file.data.length > Math.ceil(maxImageBytes/3) * 4 || file.size > maxImageBytes)
        throw new Error('Choose an image up to 5 MB.');
      const bytes = Buffer.from(file.data, 'base64');
      if (bytes.length !== file.size || !file.mime || imageType(bytes) !== file.mime) throw new Error('Invalid image.');
    } else throw new Error('Unsupported attachment type.');
  }
}

export interface ProviderImage {
  path: string;
  mime: 'image/png' | 'image/jpeg' | 'image/webp';
}

const week = 7 * 24 * 60 * 60_000;

// Keep images out of room JSON and give the CLI access only to this message's copies.
export class AttachmentStore {
  constructor(private base: string) {}

  saveImages(files: Attachment[]) {
    const images = files.filter(f => f.kind === 'image');
    if (!images.length) return undefined;
    const id = randomUUID();
    const dir = path.join(this.base, 'attachments', id);
    fs.mkdirSync(dir, {recursive: true, mode: 0o700});
    images.forEach((image, index) => {
      const file = path.join(dir, 'image-' + (index+1) + '.' + image.mime.slice(6));
      fs.writeFileSync(file, image.data, {encoding:'base64', mode:0o600, flag:'wx'});
    });
    return id;
  }

  // A copy of a picture an agent opened. A command-line agent needs the picture's folder, and this one holds only
  // what was opened in the same room, never the user's other files.
  keepOpened(roomId: string, bytes: Uint8Array, mime: ProviderImage['mime']): ProviderImage {
    const all = path.join(this.base, 'attachments', 'opened');
    const dir = path.join(all, createHash('sha256').update(roomId).digest('hex').slice(0, 32));
    fs.mkdirSync(dir, {recursive: true, mode: 0o700});
    const file = path.join(dir, createHash('sha256').update(bytes).digest('hex').slice(0, 32) + '.' + mime.slice(6));
    const now = new Date();
    if (fs.existsSync(file)) fs.utimesSync(file, now, now);
    else fs.writeFileSync(file, bytes, {mode: 0o600});
    // Copies are only needed while agents work, so old ones go.
    for (const room of fs.readdirSync(all)) {
      for (const name of fs.readdirSync(path.join(all, room))) {
        const old = path.join(all, room, name);
        try { if (now.getTime() - fs.statSync(old).mtimeMs > week) fs.rmSync(old); } catch { /* Another run removed it. */ }
      }
    }
    return {path: file, mime};
  }

  imagesFor(room: Room, before?: string): ProviderImage[] | undefined {
    const end = before ? room.messages.findIndex(m => m.id === before) : room.messages.length;
    if (end < 1) return undefined;
    const id = room.messages.slice(0, end).reverse().find(m => m.role === 'user')?.imageSet;
    if (!id) return undefined;
    if (!/^[0-9a-f-]{36}$/.test(id)) throw new Error('Invalid image reference.');
    const dir = path.join(this.base,'attachments',id);
    if (!fs.existsSync(dir)) throw new Error('Attached images are missing. Please attach them again.');
    return fs.readdirSync(dir).filter(name => /^image-\d+\.(png|jpeg|webp)$/.test(name))
      .sort((a,b)=>a.localeCompare(b, 'en', {numeric:true})).map(name => ({
        path: path.join(dir, name), mime: ('image/' + path.extname(name).slice(1)) as ProviderImage['mime'],
      }));
  }
}
