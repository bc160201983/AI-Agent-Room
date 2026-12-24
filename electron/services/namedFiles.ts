import fs from 'node:fs';
import path from 'node:path';
import type { Room } from '../../shared/types';
import { projectPath } from './projectFiles';

const plain = (text: string) => {
  const slashes = text.replaceAll('\\', '/').replace(/\/{2,}/g, '/');
  return process.platform === 'win32' ? slashes.toLowerCase() : slashes;
};

// Only what the user wrote. An agent that writes a path doesn't get to open it.
function userWords(room: Room) {
  const stream = room.workstream;
  return [
    stream?.goal ?? '',
    ...(stream?.side ?? room.side ?? []).filter(m => m.role === 'user').map(m => m.content),
    ...room.messages.flatMap(m => [...m.role === 'user' ? [m.content] : [], ...m.notes?.map(n => n.text) ?? []]),
  ];
}

// The path has to be there in full, not as the start or the end of another one.
function names(text: string, file: string) {
  for (let at = text.indexOf(file); at >= 0; at = text.indexOf(file, at + 1)) {
    const after = text.slice(at + file.length, at + file.length + 2);
    if (!/[\p{L}\p{N}_]/u.test(text[at - 1] ?? ' ') && /^(?:$|[\s"'`)\],;:>|*!?]|\.(?:$|\s))/.test(after)) return true;
  }
  return false;
}

export interface FilePlace { root: string; file: string; outside: boolean }

// Where a file an agent asks for is. Outside the project, agents open only files whose full path the user wrote.
export function findFile(room: Room, root: string, asked: string): FilePlace {
  const absolute = path.resolve(root, path.isAbsolute(asked) ? asked : asked.replace(/^[/\\]+/, ''));
  const relative = path.relative(path.resolve(root), absolute);
  if (relative !== '..' && !relative.startsWith('..' + path.sep) && !path.isAbsolute(relative)) return { root, file: asked, outside: false };
  const drive = path.parse(absolute).root;
  // Never another computer or a device, and never a hidden stream of another file.
  const local = process.platform !== 'win32' || (/^[a-z]:\\$/i.test(drive) && !absolute.slice(2).includes(':'));
  if (!local || !userWords(room).some(words => names(plain(words), plain(absolute)))) {
    throw new Error('This file is outside the project folder. There you can only open files whose full path the user wrote in this room. If you need it, ask the user to send its full path or to attach it.');
  }
  // Private files and links stay closed, also when the user named them.
  const file = path.relative(drive, absolute);
  projectPath(drive, file);
  if (!fs.existsSync(absolute)) throw new Error('File not found: ' + asked);
  return { root: drive, file, outside: true };
}
