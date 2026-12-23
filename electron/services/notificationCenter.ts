import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { PROVIDER_META } from '../../shared/pricing';
import type { AppNotification, AppSettings, NotificationKind, Room, StreamEvent } from '../../shared/types';

const LIMIT = 200;

export interface NotificationDeps {
  dataDir: string;
  settings(): AppSettings;
  room(id: string): Room | undefined;
  // True when the window is hidden, minimised or not focused.
  away(): boolean;
  toast(item: AppNotification, sound: boolean): void;
  // Draws attention to the window, for example by flashing it in the taskbar.
  attention(): void;
  emit(event: StreamEvent): void;
}

function excerpt(text: string, size = 160) {
  const plain = text.replace(/```[\s\S]*?```/g, ' ').replace(/[`*_#>|[\]]/g, '').replace(/\s+/g, ' ').trim();
  return plain.length > size ? plain.slice(0, size - 1).trimEnd() + '…' : plain;
}

// Keeps alerts across restarts and shows desktop alerts while you are away from the window.
export class NotificationCenter {
  private items: AppNotification[] = [];
  private visible?: string;
  // Rooms whose run just failed, so the end of the same run doesn't also say it finished.
  private failed = new Set<string>();
  private readonly file: string;

  constructor(private deps: NotificationDeps) {
    this.file = path.join(deps.dataDir, 'notifications.json');
    try {
      const saved = JSON.parse(fs.readFileSync(this.file, 'utf8'));
      if (Array.isArray(saved)) this.items = saved.filter(item => item && typeof item.id === 'string' && typeof item.title === 'string').slice(0, LIMIT);
    } catch {
      this.items = [];
    }
  }

  list() {
    return this.items.map(item => ({ ...item }));
  }

  // The room on screen. Alerts for it are only kept while you are away.
  setVisible(roomId?: string) {
    this.visible = roomId || undefined;
  }

  private unseen(roomId: string) {
    return this.deps.away() || this.visible !== roomId;
  }

  observe(event: StreamEvent) {
    if (event.type === 'command_requested') {
      if (!this.unseen(event.roomId)) return;
      const room = this.deps.room(event.roomId);
      this.add({ kind: 'approval', roomId: event.roomId, providerId: event.request.providerId,
        title: PROVIDER_META[event.request.providerId].shortLabel + ' wants to run a command',
        body: (room ? room.name + ': ' : '') + excerpt(event.request.command, 120) });
    } else if (event.type === 'run_error') {
      this.failed.add(event.roomId);
      if (!this.unseen(event.roomId)) return;
      const room = this.deps.room(event.roomId);
      this.add({ kind: 'failed', roomId: event.roomId, title: (room?.name ?? 'A room') + ' stopped with an error', body: excerpt(event.error) });
    } else if (event.type === 'run_complete') {
      const failed = this.failed.delete(event.roomId);
      if (failed || event.stopped || !this.unseen(event.roomId)) return;
      const room = this.deps.room(event.roomId);
      if (!room) return;
      const last = [...room.messages].reverse().find(m => m.role === 'assistant' && m.content.trim());
      const tasks = room.workstream?.tasks ?? [];
      const title = !room.workstream ? (last?.providerId ? PROVIDER_META[last.providerId].shortLabel : 'The agents') + ' replied in ' + room.name
        : tasks.length && tasks.every(t => t.status === 'done') ? room.name + ' is done'
        : room.name + ' needs you';
      this.add({ kind: 'finished', roomId: room.id, providerId: last?.providerId, title, body: last ? excerpt(last.content) : '' });
    }
  }

  add(fields: Omit<AppNotification, 'id' | 'createdAt' | 'read'>) {
    const options = this.deps.settings().notifications;
    if (!options?.enabled || options.kinds?.[fields.kind] === false) return undefined;
    const item: AppNotification = { ...fields, id: crypto.randomUUID(), createdAt: Date.now(), read: false };
    this.items = [item, ...this.items].slice(0, LIMIT);
    this.save();
    if (this.deps.away()) {
      const needsYou: NotificationKind[] = ['approval', 'finished'];
      if (options.desktop) this.deps.toast(item, options.sound && needsYou.includes(item.kind));
      if (item.kind === 'approval') this.deps.attention();
    }
    return item;
  }

  markRead() {
    if (!this.items.some(item => !item.read)) return this.list();
    this.items = this.items.map(item => ({ ...item, read: true }));
    this.save();
    return this.list();
  }

  clear(id?: string) {
    this.items = id ? this.items.filter(item => item.id !== id) : [];
    this.save();
    return this.list();
  }

  private save() {
    try {
      fs.mkdirSync(this.deps.dataDir, { recursive: true });
      const temporary = this.file + '.tmp';
      fs.writeFileSync(temporary, JSON.stringify(this.items));
      fs.renameSync(temporary, this.file);
    } catch {
      // Alerts are a convenience. Failing to keep one must not stop the work.
    }
    this.deps.emit({ type: 'notifications', items: this.list() });
  }
}
