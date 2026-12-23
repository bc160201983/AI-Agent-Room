import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { createHash, randomBytes, randomInt, randomUUID, timingSafeEqual } from 'node:crypto';
import type { CommandRequest, Room, RoomMessage, StreamEvent } from '../../shared/types';
import type { FullRoom, PairedPhone, PhoneEvent, PhoneMessage, PhoneRoom, PhoneRoomSummary, PhoneStatus, PhoneWork } from '../../shared/phone';
import { currentPlans, currentReplies, liveWork, nextProgress, type LiveRun } from '../../shared/liveWork';

// Lets the phone app, and the app on the user's other PCs, follow and steer rooms from anywhere, through Tailscale.
// It listens only on this PC's Tailscale address, and every request but pairing needs a paired device's key.

export interface PhoneHost {
  rooms: () => Promise<Room[]>;
  room: (id: string) => Room | undefined;
  busy: (id: string) => boolean;
  commands: () => CommandRequest[];
  send: (roomId: string, text: string) => Promise<unknown>;
  note: (roomId: string, note: { id: string; text: string }) => boolean;
  stop: (roomId: string) => unknown;
  answer: (requestId: string, approved: boolean) => unknown;
}

interface StoredPhone extends PairedPhone { keyHash: string }
interface Saved { enabled: boolean; port: number; phones: StoredPhone[] }
// A full stream also gets each reply as it is written. Other PCs ask for one.
interface Stream { phoneId: string; res: http.ServerResponse; full: boolean }
type Progress = Extract<StreamEvent, { type: 'progress' }>;

export const defaultPort = 47821;
const codeLetters = 'ABCDEFGHJKLMNPQRSTUVWXYZ23456789';
const codeMinutes = 10;
const codeTries = 5;
const maxBody = 64 * 1024;
const shownMessages = 60;
const longMessage = 12000;
// Another PC gets this many of a room's latest messages, whole.
const fullMessages = 200;
const fullText = 200_000;

// Tailscale gives each device an address in 100.64.0.0/10.
export function tailscaleAddress(interfaces = os.networkInterfaces()): string | undefined {
  const found: { name: string; address: string }[] = [];
  for (const [name, rows] of Object.entries(interfaces)) {
    for (const row of rows ?? []) {
      if (row.family !== 'IPv4' || row.internal) continue;
      const [a, b] = row.address.split('.').map(Number);
      if (a === 100 && b >= 64 && b <= 127) found.push({ name, address: row.address });
    }
  }
  return (found.find(row => /tailscale/i.test(row.name)) ?? found[0])?.address;
}

const hash = (key: string) => createHash('sha256').update(key).digest('hex');
const tail = (text: string, size: number) => text.length > size ? '…' + text.slice(-size) : text;

export class PhoneRemote {
  private saved: Saved;
  private server?: http.Server;
  private address?: string;
  private error?: string;
  private code?: { value: string; expiresAt: number; triesLeft: number };
  private streams = new Set<Stream>();
  private live = new Map<string, LiveRun>();
  // Reply text waiting to go to other PCs, at most five times a second.
  private pending = new Map<string, Progress>();
  private flushing?: NodeJS.Timeout;
  private watch?: NodeJS.Timeout;
  private beat?: NodeJS.Timeout;
  private file: string;

  constructor(dataDir: string, private host: PhoneHost, private find: () => string | undefined = tailscaleAddress) {
    this.file = path.join(dataDir, 'phone.json');
    this.saved = this.read();
  }

  private read(): Saved {
    try {
      const data = JSON.parse(fs.readFileSync(this.file, 'utf8')) as Partial<Saved>;
      return {
        enabled: data.enabled === true,
        port: Number.isInteger(data.port) && data.port! > 1023 && data.port! < 65536 ? data.port! : defaultPort,
        phones: Array.isArray(data.phones) ? data.phones.filter(p => p && typeof p.keyHash === 'string' && typeof p.id === 'string') : [],
      };
    } catch {
      return { enabled: false, port: defaultPort, phones: [] };
    }
  }

  private write() {
    const temp = this.file + '.tmp';
    fs.writeFileSync(temp, JSON.stringify(this.saved, null, 2), { mode: 0o600 });
    fs.renameSync(temp, this.file);
  }

  status(): PhoneStatus {
    if (this.code && (this.code.expiresAt <= Date.now() || this.code.triesLeft <= 0)) this.code = undefined;
    const state = !this.saved.enabled ? 'off' : this.server?.listening ? 'listening' : this.error ? 'error' : 'waiting';
    return {
      enabled: this.saved.enabled, state, port: this.saved.port,
      address: this.server?.listening ? this.address : undefined,
      error: state === 'error' ? this.error : undefined,
      code: this.code && { ...this.code },
      phones: this.saved.phones.map(({ keyHash: _key, ...phone }) => phone),
    };
  }

  // Starts listening if phones are allowed. Call once at startup.
  start() {
    if (this.saved.enabled) void this.listen();
    return this.status();
  }

  async setEnabled(on: boolean) {
    this.saved.enabled = on;
    this.write();
    if (on) await this.listen();
    else await this.close();
    return this.status();
  }

  pairCode() {
    if (!this.saved.enabled) throw new Error('Turn on phone access first.');
    const value = Array.from({ length: 8 }, () => codeLetters[randomInt(codeLetters.length)]).join('');
    this.code = { value, expiresAt: Date.now() + codeMinutes * 60_000, triesLeft: codeTries };
    return this.status();
  }

  cancelCode() {
    this.code = undefined;
    return this.status();
  }

  removePhone(id: string) {
    this.saved.phones = this.saved.phones.filter(phone => phone.id !== id);
    this.write();
    for (const stream of [...this.streams]) {
      if (stream.phoneId !== id) continue;
      this.push(stream, { type: 'removed' });
      stream.res.end();
      this.streams.delete(stream);
    }
    return this.status();
  }

  stopAll() {
    clearInterval(this.watch);
    void this.close();
  }

  private async listen() {
    clearInterval(this.watch);
    // Tailscale may start after the app, or its address may change.
    this.watch = setInterval(() => {
      const address = this.find();
      if (address !== this.address || !this.server?.listening) void this.bind();
    }, 30_000);
    await this.bind();
  }

  private async bind() {
    const address = this.find();
    if (this.server?.listening && address === this.address) return;
    await this.close(false);
    this.address = address;
    this.error = undefined;
    if (!address) return;
    const server = http.createServer((req, res) => { void this.handle(req, res); });
    server.requestTimeout = 30_000;
    await new Promise<void>(resolve => {
      server.once('error', (err: NodeJS.ErrnoException) => {
        this.error = err.code === 'EADDRINUSE'
          ? 'Port ' + this.saved.port + ' is in use by another program.'
          : 'Could not listen on ' + address + ': ' + err.message;
        resolve();
      });
      server.listen(this.saved.port, address, () => resolve());
    });
    if (server.listening) {
      this.server = server;
      clearInterval(this.beat);
      this.beat = setInterval(() => { for (const stream of this.streams) stream.res.write(': still here\n\n'); }, 25_000);
    }
  }

  private async close(stopWatching = true) {
    if (stopWatching) clearInterval(this.watch);
    clearInterval(this.beat);
    this.flush();
    for (const stream of this.streams) stream.res.end();
    this.streams.clear();
    const server = this.server;
    this.server = undefined;
    if (!server) return;
    server.closeAllConnections();
    await new Promise<void>(resolve => server.close(() => resolve()));
  }

  // Every app event passes through here, so phones see work as it happens.
  observe(event: StreamEvent) {
    const roomId = 'roomId' in event ? event.roomId : event.type === 'room_updated' ? event.room.id : undefined;
    if (!roomId) return;
    const live = this.live.get(roomId);
    switch (event.type) {
      case 'run_start':
        this.live.set(roomId, { id: event.runId, start: event.startedAt, status: 'Starting…', agent: event.leadProvider, text: '', streams: {} });
        return this.broadcast({ type: 'run', roomId, state: 'started' });
      case 'run_complete':
        this.flush();
        this.live.delete(roomId);
        return this.broadcast({ type: 'run', roomId, state: event.stopped ? 'stopped' : 'finished' });
      case 'run_error':
        this.flush();
        this.live.delete(roomId);
        return this.broadcast({ type: 'run', roomId, state: 'failed', error: event.error });
      case 'status':
        if (!live) return;
        this.live.set(roomId, nextProgress(live, event));
        this.broadcast({ type: 'stream', roomId, event }, true);
        // A new status restarts the phone's timer.
        return this.broadcast({ type: 'room', roomId, reason: 'status' });
      case 'progress': {
        if (!live) return;
        this.live.set(roomId, nextProgress(live, { ...event, text: tail(event.text, fullText) }));
        if ([...this.streams].some(stream => stream.full)) {
          this.pending.set(roomId + ' ' + (event.messageId ?? '') + ' ' + event.providerId, event);
          this.flushing ??= setTimeout(() => this.flush(), 200);
        }
        return this.broadcast({ type: 'live', roomId, agent: event.providerId, text: tail(event.text, 600) });
      }
      case 'command_requested':
        return this.broadcast({ type: 'command', request: event.request });
      case 'command_resolved':
        return this.broadcast({ type: 'command_done', roomId, requestId: event.requestId });
      case 'message_added': case 'message_updated': case 'work_step': case 'workstream_updated':
      case 'room_updated': case 'note_read': case 'plan_updated': case 'council_entry':
        return this.broadcast({ type: 'room', roomId, reason: event.type });
    }
  }

  // Full events go only to other PCs; phones get the short form.
  private broadcast(event: PhoneEvent, fullOnly = false) {
    for (const stream of this.streams) if (stream.full || !fullOnly) this.push(stream, event);
  }

  private flush() {
    clearTimeout(this.flushing);
    this.flushing = undefined;
    const events = [...this.pending.values()];
    this.pending.clear();
    for (const event of events) this.broadcast({ type: 'stream', roomId: event.roomId, event: { ...event, text: tail(event.text, fullText) } }, true);
  }

  private push(stream: Stream, event: PhoneEvent) {
    stream.res.write('event: ' + event.type + '\ndata: ' + JSON.stringify(event) + '\n\n');
  }

  private phone(req: http.IncomingMessage) {
    const header = req.headers.authorization ?? '';
    const key = header.startsWith('Bearer ') ? header.slice(7).trim() : '';
    if (key.length < 20) return undefined;
    const given = Buffer.from(hash(key), 'hex');
    return this.saved.phones.find(phone => {
      const stored = Buffer.from(phone.keyHash, 'hex');
      return stored.length === given.length && timingSafeEqual(stored, given);
    });
  }

  private async handle(req: http.IncomingMessage, res: http.ServerResponse) {
    const reply = (status: number, body: unknown) => {
      if (res.headersSent) return;
      res.writeHead(status, { 'Content-Type': 'application/json; charset=utf-8', 'Cache-Control': 'no-store' });
      res.end(JSON.stringify(body));
    };
    try {
      const url = new URL(req.url ?? '/', 'http://phone');
      const parts = url.pathname.split('/').filter(Boolean).map(decodeURIComponent);
      if (parts[0] !== 'api') return reply(404, { error: 'Not found.' });
      // Browsers can't send JSON to another site without asking first, and nothing here answers that question.
      if (req.method === 'POST' && !/^application\/json\b/i.test(req.headers['content-type'] ?? '')) return reply(415, { error: 'Send JSON.' });
      if (req.method === 'GET' && parts[1] === 'hello') return reply(200, { app: 'AI Agent Room', paired: Boolean(this.phone(req)) });
      if (req.method === 'POST' && parts[1] === 'pair') return reply(...this.pair(await body(req)));

      const phone = this.phone(req);
      if (!phone) return reply(401, { error: 'This device is not paired. Pair it again in Settings → General on the PC.' });
      if (!phone.lastSeen || Date.now() - phone.lastSeen > 60_000) { phone.lastSeen = Date.now(); this.write(); }

      if (req.method === 'GET' && parts[1] === 'events') return this.stream(phone, res, url.searchParams.get('full') === '1');
      if (req.method === 'POST' && parts[1] === 'unpair') { this.removePhone(phone.id); return reply(200, { ok: true }); }
      if (req.method === 'GET' && parts[1] === 'rooms' && parts.length === 2) return reply(200, await this.summaries());
      if (parts[1] === 'rooms' && parts[2]) {
        const room = this.host.room(parts[2]);
        if (!room) return reply(404, { error: 'This room no longer exists.' });
        if (req.method === 'GET' && parts.length === 3) return reply(200, this.detail(room));
        if (req.method === 'GET' && parts[3] === 'full') return reply(200, this.full(room));
        if (req.method === 'POST' && parts[3] === 'messages') return reply(...this.message(room, await body(req)));
        if (req.method === 'POST' && parts[3] === 'stop') { this.host.stop(room.id); return reply(200, { ok: true }); }
        if (req.method === 'POST' && parts[3] === 'continue') return reply(...this.carryOn(room));
      }
      if (req.method === 'POST' && parts[1] === 'commands' && parts[2]) {
        const { approved } = await body(req);
        if (typeof approved !== 'boolean') return reply(400, { error: 'Say whether the command is approved.' });
        if (!this.host.commands().some(request => request.id === parts[2])) return reply(404, { error: 'This command was already answered.' });
        this.host.answer(parts[2], approved);
        return reply(200, { ok: true });
      }
      return reply(404, { error: 'Not found.' });
    } catch (err) {
      reply((err as { status?: number }).status ?? 500, { error: err instanceof Error ? err.message : 'Something went wrong.' });
    }
  }

  private pair(input: Record<string, unknown>): [number, unknown] {
    const code = this.code;
    if (!code || code.expiresAt <= Date.now() || code.triesLeft <= 0) {
      this.code = undefined;
      return [403, { error: 'No pairing code is showing on the PC. Choose Pair a phone or PC in Settings → General.' }];
    }
    const given = String(input.code ?? '').toUpperCase().replace(/[^A-Z0-9]/g, '');
    if (given !== code.value) {
      code.triesLeft--;
      if (code.triesLeft <= 0) this.code = undefined;
      return [403, { error: code.triesLeft > 0 ? 'That code is not right. ' + code.triesLeft + ' tries left.' : 'That code is not right. Show a new code on the PC.' }];
    }
    this.code = undefined;
    const key = randomBytes(32).toString('base64url');
    const kind = input.kind === 'pc' ? 'pc' : 'phone';
    const name = String(input.device ?? '').replace(/[\u0000-\u001f]/g, '').trim().slice(0, 60) || (kind === 'pc' ? 'PC' : 'Phone');
    const phone: StoredPhone = { id: randomUUID(), name, pairedAt: Date.now(), keyHash: hash(key), kind };
    this.saved.phones.push(phone);
    this.write();
    return [200, { key, phoneId: phone.id, pc: os.hostname() }];
  }

  private stream(phone: StoredPhone, res: http.ServerResponse, full: boolean) {
    res.writeHead(200, { 'Content-Type': 'text/event-stream; charset=utf-8', 'Cache-Control': 'no-store', Connection: 'keep-alive' });
    res.write(': connected\n\n');
    const stream = { phoneId: phone.id, res, full };
    this.streams.add(stream);
    res.on('close', () => this.streams.delete(stream));
  }

  // The same lines the window shows, with when each step started by this PC's clock.
  private work(room: Room): PhoneWork[] {
    if (!this.host.busy(room.id)) return [];
    return liveWork(room, this.live.get(room.id), this.host.commands().filter(request => request.roomId === room.id));
  }

  private summary(room: Room): PhoneRoomSummary {
    const tasks = room.workstream?.tasks;
    const last = [...room.messages].reverse().find(m => m.content.trim());
    return {
      id: room.id, name: room.name, workstream: Boolean(room.workstream), busy: this.host.busy(room.id), work: this.work(room),
      asking: this.host.commands().filter(request => request.roomId === room.id).length,
      tasks: tasks && { done: tasks.filter(t => t.status === 'done').length, total: tasks.length },
      preview: last ? last.content.replace(/\s+/g, ' ').trim().slice(0, 140) : '',
      updatedAt: room.updatedAt,
      clock: Date.now(),
    };
  }

  private async summaries() {
    const rooms = await this.host.rooms();
    return rooms.map(room => this.summary(this.host.room(room.id) ?? room)).sort((a, b) => Number(b.busy) - Number(a.busy) || b.updatedAt - a.updatedAt);
  }

  private detail(room: Room): PhoneRoom {
    const live = this.live.get(room.id);
    const busy = this.host.busy(room.id);
    const shown = room.messages.filter(m => m.role !== 'system' || m.content.trim()).slice(-shownMessages);
    const stream = room.workstream;
    return {
      ...this.summary(room),
      status: busy ? live?.status : undefined,
      started: busy ? live?.start : undefined,
      plans: busy ? currentPlans(currentReplies(room, live)).map(plan => ({
        agent: plan.providerId,
        steps: plan.steps.map(step => ({ text: step.text.slice(0, 300), status: step.status, active: step.activeText?.slice(0, 300) })),
        more: plan.more, doneOnly: plan.doneOnly,
      })) : [],
      live: busy ? Object.fromEntries(Object.entries(live?.streams ?? {}).map(([agent, text]) => [agent, tail(text ?? '', 600)])) : {},
      goal: stream?.goal,
      taskList: stream?.tasks.map(task => ({
        number: task.number, title: task.title, status: task.status, agent: task.agent,
        result: task.result ? task.result.slice(0, 600) : undefined,
        stoppedPartway: task.status === 'todo' && task.stoppedAt !== undefined,
      })),
      messages: shown.map(message),
      earlier: Math.max(0, room.messages.length - shown.length),
      commands: this.host.commands().filter(request => request.roomId === room.id),
      canContinue: !busy && (stream ? stream.tasks.some(t => t.status === 'todo' || t.status === 'doing') : room.messages.length > 0),
    };
  }

  // Another PC shows the room with the same view as its own rooms, so it gets the room as it is, recent messages whole.
  private full(room: Room): FullRoom {
    const busy = this.host.busy(room.id);
    const shown = room.messages.slice(-fullMessages);
    return {
      room: { ...room, messages: shown },
      run: busy ? this.live.get(room.id) : undefined,
      commands: this.host.commands().filter(request => request.roomId === room.id),
      busy, earlier: room.messages.length - shown.length, clock: Date.now(),
    };
  }

  private message(room: Room, input: Record<string, unknown>): [number, unknown] {
    const text = typeof input.text === 'string' ? input.text.trim() : '';
    if (!text) return [400, { error: 'Write a message first.' }];
    if (text.length > 20000) return [400, { error: 'This message is too long for the phone. Send it from the PC.' }];
    if (this.host.busy(room.id)) {
      // Starting a new run would stop the agents at work, so a message sent now goes to them as a note.
      if (input.now !== true) return [409, { error: 'Agents are working. Send it now, and they read it at their next step, or wait until they finish.', busy: true }];
      const id = randomUUID();
      if (!this.host.note(room.id, { id, text })) return [409, { error: 'The agents can\'t read messages at this moment. Wait until they finish, then send it.', busy: true }];
      return [200, { ok: true, note: id }];
    }
    this.begin(room.id, text);
    return [202, { ok: true }];
  }

  private carryOn(room: Room): [number, unknown] {
    if (this.host.busy(room.id)) return [409, { error: 'Agents are already working.' }];
    this.begin(room.id, room.workstream ? 'Continue with the remaining tasks.' : 'Continue from where you stopped.');
    return [202, { ok: true }];
  }

  // The run takes as long as the agents work, so the phone hears about it from the event stream.
  private begin(roomId: string, text: string) {
    void this.host.send(roomId, text).catch((err: unknown) =>
      this.broadcast({ type: 'run', roomId, state: 'failed', error: err instanceof Error ? err.message : String(err) }));
  }
}

function message(m: RoomMessage): PhoneMessage {
  const content = m.content || m.council?.synthesis?.content || m.warRoom?.synthesis?.content || '';
  const by = m.workstream;
  return {
    id: m.id, role: m.role, agent: m.providerId,
    task: by?.by === 'agent' ? by.label : undefined,
    content: content.length > longMessage ? content.slice(0, longMessage) : content,
    shortened: content.length > longMessage || undefined,
    timestamp: m.timestamp,
    steps: (m.steps ?? []).slice(-8).map(step => ({ agent: step.providerId, kind: step.kind, target: step.target.slice(0, 200), state: step.state })),
    notes: m.notes?.length ? m.notes.map(note => note.text) : undefined,
  };
}

function body(req: http.IncomingMessage): Promise<Record<string, unknown>> {
  return new Promise((resolve, reject) => {
    let size = 0;
    const chunks: Buffer[] = [];
    req.on('data', (chunk: Buffer) => {
      size += chunk.length;
      if (size > maxBody) { reject(Object.assign(new Error('The request is too large.'), { status: 413 })); req.destroy(); return; }
      chunks.push(chunk);
    });
    req.on('end', () => {
      if (!chunks.length) return resolve({});
      try {
        const parsed = JSON.parse(Buffer.concat(chunks).toString('utf8'));
        resolve(parsed && typeof parsed === 'object' && !Array.isArray(parsed) ? parsed : {});
      } catch { reject(Object.assign(new Error('The request is not valid JSON.'), { status: 400 })); }
    });
    req.on('error', reject);
  });
}
