import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { randomUUID } from 'node:crypto';
import type { FullRoom, PhoneEvent, PhoneRoomSummary } from '../../shared/phone';
import type { LinkedPc, PcEvent, PcState } from '../../shared/pcs';
import { defaultPort } from './phoneRemote';

// Connects to the user's other PCs through the same server their phone uses, and keeps a live line to each.
// Each PC keeps its own rooms; this one only shows them and passes on what the user does.

interface SafeStorageLike {
  isEncryptionAvailable(): boolean;
  encryptString(plainText: string): Buffer;
  decryptString(encrypted: Buffer): string;
}

interface StoredPc { id: string; name: string; address: string; addedAt: number; key: { encrypted: boolean; value: string } }

interface Link {
  state: PcState;
  error?: string;
  rooms: PhoneRoomSummary[];
  skew: number;
  seenAt?: number;
  attempt: number;
  abort?: AbortController;
  retry?: NodeJS.Timeout;
  quiet?: NodeJS.Timeout;
  refresh?: NodeJS.Timeout;
  // Something changed after the room list was last asked for.
  stale?: boolean;
  stopped?: boolean;
}

// Seconds between tries while another PC can't be reached.
const retrySeconds = [2, 5, 10, 20, 30];
// The other PC says something at least every 25 seconds. Silence longer than this means the line is gone.
const quietMs = 70_000;
const requestMs = 15_000;

export function pcAddress(text: string) {
  const value = text.trim().replace(/^https?:\/\//i, '').replace(/\/.*$/, '');
  if (!value) throw new Error('Enter the other PC\'s address.');
  if (!/^[A-Za-z0-9.-]+(:\d{2,5})?$/.test(value)) throw new Error('That address doesn\'t look right. Copy it from Settings → General on the other PC.');
  return /:\d+$/.test(value) ? value : value + ':' + defaultPort;
}

export class PcLinks {
  private saved: StoredPc[];
  private links = new Map<string, Link>();
  private file: string;

  constructor(dataDir: string, private storage: () => SafeStorageLike | undefined, private emit: (event: PcEvent) => void,
    private device = os.hostname()) {
    this.file = path.join(dataDir, 'pcs.json');
    this.saved = this.read();
  }

  private read(): StoredPc[] {
    try {
      const data = JSON.parse(fs.readFileSync(this.file, 'utf8')) as { pcs?: StoredPc[] };
      return Array.isArray(data.pcs) ? data.pcs.filter(pc => pc && typeof pc.id === 'string' && typeof pc.address === 'string' && pc.key) : [];
    } catch {
      return [];
    }
  }

  private write() {
    const temp = this.file + '.tmp';
    fs.writeFileSync(temp, JSON.stringify({ pcs: this.saved }, null, 2), { mode: 0o600 });
    fs.renameSync(temp, this.file);
  }

  // Keys are kept the way the app keeps its API keys: encrypted by the system when it can.
  private seal(key: string): StoredPc['key'] {
    const storage = this.storage();
    if (storage?.isEncryptionAvailable()) return { encrypted: true, value: storage.encryptString(key).toString('base64') };
    return { encrypted: false, value: Buffer.from(key, 'utf8').toString('base64') };
  }

  private key(pc: StoredPc) {
    try {
      if (!pc.key.encrypted) return Buffer.from(pc.key.value, 'base64').toString('utf8');
      const storage = this.storage();
      return storage?.isEncryptionAvailable() ? storage.decryptString(Buffer.from(pc.key.value, 'base64')) : '';
    } catch {
      return '';
    }
  }

  private link(id: string) {
    let link = this.links.get(id);
    if (!link) this.links.set(id, link = { state: 'connecting', rooms: [], skew: 0, attempt: 0 });
    return link;
  }

  list(): LinkedPc[] {
    return this.saved.map(pc => {
      const link = this.link(pc.id);
      return { id: pc.id, name: pc.name, address: pc.address, addedAt: pc.addedAt, state: link.state, error: link.error,
        rooms: link.rooms, skew: link.skew, seenAt: link.seenAt };
    });
  }

  private changed() {
    this.emit({ type: 'pcs', pcs: this.list() });
  }

  // Connects to every saved PC. Call at startup, and again after stopAll if the app goes on.
  start() {
    for (const pc of this.saved) {
      Object.assign(this.link(pc.id), { state: 'connecting', error: undefined, attempt: 0, stopped: false });
      void this.connect(pc.id);
    }
    return this.list();
  }

  stopAll() {
    for (const id of this.links.keys()) this.halt(id);
  }

  private halt(id: string) {
    const link = this.links.get(id);
    if (!link) return;
    link.stopped = true;
    clearTimeout(link.retry);
    clearTimeout(link.quiet);
    clearTimeout(link.refresh);
    link.refresh = undefined;
    link.abort?.abort();
  }

  // Pairs with another PC using the code it shows, then keeps a line open to it.
  async add(addressText: string, codeText: string) {
    const address = pcAddress(addressText);
    const code = codeText.toUpperCase().replace(/[^A-Z0-9]/g, '');
    if (code.length !== 8) throw new Error('Enter the 8-character code the other PC shows.');
    let res: Response;
    try {
      res = await fetch('http://' + address + '/api/pair', {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ code, device: this.device, kind: 'pc' }), signal: AbortSignal.timeout(requestMs),
      });
    } catch {
      throw new Error('Can\'t reach ' + address + '. Check that the other PC is on and connected to Tailscale, and that Let phones and other PCs connect is on there.');
    }
    const data = await res.json().catch(() => ({})) as { key?: string; pc?: string; error?: string; app?: string };
    if (!res.ok || typeof data.key !== 'string') throw new Error(data.error || 'The other PC did not pair (' + res.status + ').');
    // Pairing again with the same PC replaces the old pairing.
    const replaced = this.saved.filter(pc => pc.address === address);
    for (const old of replaced) { this.halt(old.id); this.links.delete(old.id); }
    const pc: StoredPc = { id: randomUUID(), name: (data.pc || address).slice(0, 60), address, addedAt: Date.now(), key: this.seal(data.key) };
    this.saved = [...this.saved.filter(row => row.address !== address), pc];
    this.write();
    void this.connect(pc.id);
    this.changed();
    // The old key would stay valid otherwise, and the other PC would list this one twice.
    for (const old of replaced) void this.goodbye(old);
    return this.list();
  }

  // Tells the other PC to forget a pairing. If it can't be reached, Remove there does the same.
  private goodbye(pc: StoredPc) {
    return this.call(pc, 'POST', '/api/unpair', {}, AbortSignal.timeout(3000)).catch(() => undefined);
  }

  async remove(id: string) {
    const pc = this.saved.find(row => row.id === id);
    if (!pc) return this.list();
    this.halt(id);
    await this.goodbye(pc);
    this.links.delete(id);
    this.saved = this.saved.filter(row => row.id !== id);
    this.write();
    this.changed();
    return this.list();
  }

  async room(pcId: string, roomId: string): Promise<FullRoom> {
    const full = await this.json(pcId, 'GET', '/api/rooms/' + encodeURIComponent(roomId) + '/full') as Partial<FullRoom> | null;
    if (!Array.isArray(full?.room?.messages) || !Array.isArray(full.commands)) throw new Error('This room can\'t be shown here. Update the app on both PCs.');
    return full as FullRoom;
  }

  // While agents work there, a message goes to them at their next step, as Send now does here.
  async send(pcId: string, roomId: string, text: string, now: boolean) {
    await this.json(pcId, 'POST', '/api/rooms/' + encodeURIComponent(roomId) + '/messages', { text, now });
  }

  async stop(pcId: string, roomId: string) {
    await this.json(pcId, 'POST', '/api/rooms/' + encodeURIComponent(roomId) + '/stop', {});
  }

  async carryOn(pcId: string, roomId: string) {
    await this.json(pcId, 'POST', '/api/rooms/' + encodeURIComponent(roomId) + '/continue', {});
  }

  async answer(pcId: string, requestId: string, approved: boolean) {
    await this.json(pcId, 'POST', '/api/commands/' + encodeURIComponent(requestId), { approved });
  }

  private call(pc: StoredPc, method: string, route: string, body?: unknown, signal: AbortSignal = AbortSignal.timeout(requestMs)) {
    const headers: Record<string, string> = { Authorization: 'Bearer ' + this.key(pc) };
    if (body !== undefined) headers['Content-Type'] = 'application/json';
    return fetch('http://' + pc.address + route, { method, headers, body: body === undefined ? undefined : JSON.stringify(body), signal });
  }

  private async json(pcId: string, method: string, route: string, body?: unknown) {
    const pc = this.saved.find(row => row.id === pcId);
    if (!pc) throw new Error('That PC was removed.');
    const unreachable = () => new Error('Can\'t reach ' + pc.name + '. It may be off, asleep or not connected to Tailscale.');
    let res: Response;
    try {
      res = await this.call(pc, method, route, body);
    } catch {
      throw unreachable();
    }
    const data = await res.json().catch(() => {
      // The line broke in the middle of the answer, or it took too long.
      if (res.ok) throw unreachable();
      return {};
    }) as Record<string, unknown>;
    if (res.status === 401) {
      this.unpaired(pc);
      throw new Error(pc.name + ' no longer accepts this PC. Remove it in Settings and pair again.');
    }
    if (!res.ok) throw new Error(typeof data.error === 'string' ? data.error : pc.name + ' could not do that (' + res.status + ').');
    return data;
  }

  private set(id: string, state: PcState, error?: string) {
    const link = this.link(id);
    if (link.state === state && link.error === error) return;
    link.state = state;
    link.error = error;
    this.changed();
  }

  private unpaired(pc: StoredPc, why?: string) {
    const link = this.link(pc.id);
    clearTimeout(link.retry);
    link.abort?.abort();
    link.rooms = [];
    this.set(pc.id, 'unpaired', why ?? pc.name + ' no longer accepts this PC. Remove it and pair again.');
  }

  // Keeps the event stream open, and tries again with growing pauses when it drops.
  private async connect(id: string) {
    const pc = this.saved.find(row => row.id === id);
    const link = this.link(id);
    if (!pc || link.stopped) return;
    clearTimeout(link.retry);
    link.abort?.abort();
    const abort = new AbortController();
    link.abort = abort;
    const hush = () => {
      clearTimeout(link.quiet);
      link.quiet = setTimeout(() => abort.abort(), quietMs);
    };
    try {
      if (!this.key(pc)) return this.unpaired(pc, 'The key for ' + pc.name + ' can\'t be read on this PC. Remove it and pair again.');
      const res = await this.call(pc, 'GET', '/api/events?full=1', undefined, abort.signal);
      if (res.status === 401) return this.unpaired(pc);
      if (!res.ok || !res.body) throw new Error(pc.name + ' answered with ' + res.status + '.');
      link.attempt = 0;
      link.seenAt = Date.now();
      hush();
      await this.refresh(pc);
      abort.signal.throwIfAborted();
      if (link.state !== 'unpaired') this.set(id, 'online');
      const reader = res.body.getReader();
      const decoder = new TextDecoder();
      let buffer = '';
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        hush();
        link.seenAt = Date.now();
        buffer += decoder.decode(value, { stream: true });
        let end: number;
        while ((end = buffer.indexOf('\n\n')) >= 0) {
          const block = buffer.slice(0, end);
          buffer = buffer.slice(end + 2);
          const data = block.split('\n').filter(line => line.startsWith('data:')).map(line => line.slice(5).trimStart()).join('\n');
          if (data) {
            try { this.handle(pc, JSON.parse(data) as PhoneEvent); } catch { /* A broken event is skipped. */ }
          }
        }
      }
      throw new Error('The connection to ' + pc.name + ' closed.');
    } catch (err) {
      // A newer try took over.
      if (link.abort !== abort) return;
      clearTimeout(link.quiet);
      // The PC was removed or shut this one out.
      if (link.stopped || link.state === 'unpaired') return;
      const wait = retrySeconds[Math.min(link.attempt, retrySeconds.length - 1)];
      link.attempt++;
      const quiet = abort.signal.aborted;
      this.set(id, 'offline', quiet || !(err instanceof Error) || /fetch failed|ECONNREFUSED|closed|aborted/i.test(err.message)
        ? 'Can\'t reach ' + pc.name + '. It may be off, asleep or not connected to Tailscale.'
        : err.message);
      link.retry = setTimeout(() => void this.connect(id), wait * 1000);
    }
  }

  private handle(pc: StoredPc, event: PhoneEvent) {
    if (event.type === 'removed') return this.unpaired(pc, pc.name + ' removed this PC. Pair it again to see its rooms.');
    if (event.type === 'live') return;
    if (event.type === 'stream') return this.emit({ type: 'stream', pcId: pc.id, roomId: event.roomId, event: event.event });
    const roomId = event.type === 'command' ? event.request.roomId : event.roomId;
    this.emit({ type: 'room', pcId: pc.id, roomId });
    this.refreshSoon(pc);
  }

  // Many events come together while agents work, so the room list is asked for once for all of them, and never twice at a time.
  private refreshSoon(pc: StoredPc, wait = 300) {
    const link = this.link(pc.id);
    link.stale = true;
    link.refresh ??= setTimeout(async () => {
      link.stale = false;
      const arrived = await this.refresh(pc).then(() => true, () => false);
      link.refresh = undefined;
      // Connecting again asks for the list too.
      if (link.stopped || link.state !== 'online') return;
      if (!arrived) this.refreshSoon(pc, 5000);
      else if (link.stale) this.refreshSoon(pc);
    }, wait);
  }

  private async refresh(pc: StoredPc) {
    const rooms = await this.json(pc.id, 'GET', '/api/rooms') as unknown as PhoneRoomSummary[];
    if (!Array.isArray(rooms)) throw new Error(pc.name + ' sent an answer this app can\'t read. Update the app on both PCs.');
    const link = this.link(pc.id);
    link.rooms = rooms;
    if (link.rooms[0]?.clock) link.skew = link.rooms[0].clock - Date.now();
    this.changed();
  }
}
