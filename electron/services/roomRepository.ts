import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { Room, RoomRecovery } from '../../shared/types';

// Windows refuses to replace a file while something else, such as a virus scanner, looks at it. That takes a moment.
export function swapIn(from: string, to: string) {
  for (let left = 20; ; left--) {
    try { return fs.renameSync(from, to); }
    catch (error) {
      const busy = ['EPERM', 'EACCES', 'EBUSY'].includes((error as NodeJS.ErrnoException).code ?? '');
      if (process.platform !== 'win32' || !busy || !left) throw error;
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 25);
    }
  }
}

function writeAtomic(target: string, value: unknown) {
  const tmp = target + '.' + crypto.randomUUID() + '.tmp';
  try {
    fs.writeFileSync(tmp, JSON.stringify(value), 'utf8');
    swapIn(tmp, target);
  } finally {
    if (fs.existsSync(tmp)) fs.unlinkSync(tmp);
  }
}

function parseRoom(value: unknown): Room {
  if (!value || typeof value !== 'object' || !('id' in value) || typeof value.id !== 'string' ||
      !value.id || ('messages' in value && !Array.isArray(value.messages))) {
    throw new Error('Invalid room data');
  }
  return value as Room;
}

// An atomic directory rename commits migration. The original rooms.json remains untouched.
export class RoomRepository {
  private readonly dir: string;
  private readonly archive: string;
  // Unreadable rooms found the last time each list was read.
  private readonly unreadable = { rooms: 0, archive: 0 };
  constructor(private readonly base: string) {
    this.dir = path.join(base, 'rooms-v2');
    this.archive = path.join(base, 'room-archive');
  }

  private file(id: string, dir = this.dir) {
    return path.join(dir, crypto.createHash('sha256').update(id).digest('hex') + '.json');
  }

  private initialize() {
    if (fs.existsSync(this.dir)) return;
    const legacy = path.join(this.base, 'rooms.json');
    let records: Room[] = [];
    if (fs.existsSync(legacy)) {
      try {
        const raw: unknown = JSON.parse(fs.readFileSync(legacy, 'utf8'));
        if (!Array.isArray(raw)) throw new Error();
        records = raw.map(parseRoom);
        if (new Set(records.map(r => r.id)).size !== records.length) throw new Error();
      } catch {
        throw new Error('Could not read rooms.json. Your original history is intact. Restore a valid copy and retry.');
      }
    }
    const staging = fs.mkdtempSync(path.join(this.base, 'rooms-migration-'));
    for (const room of records) {
      const target = this.file(room.id, staging);
      writeAtomic(target, room);
      fs.copyFileSync(target, target + '.bak');
    }
    fs.renameSync(staging, this.dir);
  }

  private read(file: string): Room {
    const data = parseRoom(JSON.parse(fs.readFileSync(file, 'utf8')));
    if (path.basename(file).replace(/\.bak$/, '') !== path.basename(this.file(data.id))) {
      throw new Error('Room identifier mismatch');
    }
    return data;
  }

  get(id: string): Room | undefined {
    this.initialize();
    const file = this.file(id);
    if (!fs.existsSync(file) && !fs.existsSync(file + '.bak')) return undefined;
    try {
      return this.read(file);
    } catch {
      throw new Error('Room history could not be read. Restore the last good backup to continue.');
    }
  }

  private entries(dir: string) {
    if (!fs.existsSync(dir)) return [];
    return [...new Set(fs.readdirSync(dir).filter(n => /\.json(\.bak)?$/.test(n))
      .map(n => path.join(dir, n.replace(/\.bak$/, ''))))];
  }

  private readable(file: string): Room | undefined {
    try { return this.read(file); } catch { return undefined; }
  }

  // Restores each damaged room from its backup. If the backup is damaged too, both files are renamed
  // so the room stops blocking the list. Nothing is deleted, and one bad room never stops the rest.
  recover(): RoomRecovery {
    this.initialize();
    const result: RoomRecovery = { restored: 0, setAside: 0, failed: 0, folder: this.base };
    for (const file of [...this.entries(this.dir), ...this.entries(this.archive)]) {
      if (this.readable(file)) continue;
      const suffix = '.' + Date.now() + '.damaged';
      const backup = this.readable(file + '.bak');
      try {
        if (backup) {
          if (fs.existsSync(file)) fs.copyFileSync(file, file + suffix);
          writeAtomic(file, backup);
          result.restored++;
        } else {
          for (const copy of [file, file + '.bak']) if (fs.existsSync(copy)) fs.renameSync(copy, copy + suffix);
          result.setAside++;
        }
      } catch {
        result.failed++;
      }
    }
    return result;
  }

  // Returns every room that can be read. Throws only when there are rooms and none of them can be.
  list(archived = false): Room[] {
    this.initialize();
    const files = this.entries(archived ? this.archive : this.dir);
    const rooms = files.map(f => this.readable(f)).filter((r): r is Room => !!r);
    this.unreadable[archived ? 'archive' : 'rooms'] = files.length - rooms.length;
    if (files.length && !rooms.length) {
      throw new Error('Room history could not be read. Restore the last good backup to continue.');
    }
    return rooms.sort((a, b) => b.createdAt - a.createdAt);
  }

  damaged(archived = false) {
    return this.unreadable[archived ? 'archive' : 'rooms'];
  }

  create(room: Room): Room {
    this.initialize();
    const file = this.file(room.id);
    if (fs.existsSync(file) || fs.existsSync(file + '.bak')) throw new Error('Room already exists');
    const next = { ...room, revision: 1 };
    writeAtomic(file, next);
    writeAtomic(file + '.bak', next);
    return next;
  }

  save(room: Room): Room {
    const current = this.get(room.id);
    if (!current) throw new Error('Room no longer exists');
    if ((room.revision ?? 0) !== (current.revision ?? 0)) throw new Error('Room changed. Reload the latest version.');
    const next = { ...room, revision: (current.revision ?? 0) + 1 };
    const file = this.file(room.id);
    writeAtomic(file + '.bak', current);
    writeAtomic(file, next);
    return next;
  }

  private writeArchive(room: Room) {
    fs.mkdirSync(this.archive, { recursive: true });
    const file = this.file(room.id, this.archive);
    writeAtomic(file, room);
    writeAtomic(file + '.bak', room);
  }

  checkpoint(source: Room) {
    const id = crypto.randomUUID();
    const now = Date.now();
    this.writeArchive({
      ...source, id, revision: 1, name: 'Checkpoint · ' + source.name,
      createdAt: now, updatedAt: now,
      diffProposals: source.diffProposals.map(p => ({ ...p, roomId: id })),
    });
    return id;
  }

  remove(id: string) {
    const current = this.get(id);
    if (!current) return;
    const file = this.file(id);
    this.writeArchive(current);
    if (fs.existsSync(file + '.bak')) fs.unlinkSync(file + '.bak');
    fs.unlinkSync(file);
  }

  purge(id: string) {
    const file = this.file(id, this.archive);
    if (!fs.existsSync(file)) throw new Error('That room is no longer in the archive.');
    fs.unlinkSync(file);
    if (fs.existsSync(file + '.bak')) fs.unlinkSync(file + '.bak');
  }

  restore(id: string) {
    const file = this.file(id, this.archive);
    const restored = this.create({ ...this.read(file), updatedAt: Date.now() });
    if (fs.existsSync(file + '.bak')) fs.unlinkSync(file + '.bak');
    fs.unlinkSync(file);
    return restored;
  }
}
