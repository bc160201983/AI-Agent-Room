import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { PhoneRemote, type PhoneHost } from '../electron/services/phoneRemote';
import { PcLinks, pcAddress } from '../electron/services/pcLinks';
import type { LinkedPc, PcEvent } from '../shared/pcs';
import type { PhoneEvent } from '../shared/phone';
import type { CommandRequest, Room } from '../shared/types';

// Real servers on this computer stand in for the user's other PCs, and a real client connects to them.
// That takes a while when this computer is busy.
vi.setConfig({ testTimeout: 20_000 });

const dirs: string[] = [];
const stops: (() => void)[] = [];
afterEach(() => {
  for (const stop of stops.splice(0)) stop();
  for (const dir of dirs.splice(0)) fs.rmSync(dir, { recursive: true, force: true });
});

const temp = (name: string) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), name + '-'));
  dirs.push(dir);
  return dir;
};

function room(id: string, extra: Partial<Room> = {}): Room {
  return {
    id, name: 'Room ' + id, workspacePath: null, readOnlyWorkspace: false, mode: 'lead', leadProvider: 'claude', judgeProvider: 'claude',
    messages: [{ id: id + '-1', role: 'user', content: 'Fix the login page', timestamp: 1 }], compactedBeforeMessageId: null,
    memory: { goal: '', decisions: [], openQuestions: [], updatedAt: 0 } as never, diffProposals: [], testCommand: '', createdAt: 1, updatedAt: 1, ...extra,
  };
}

// A port nothing uses. Other tests and programs open ports at the same time, so a guess can be taken.
const freePort = () => new Promise<number>((resolve, reject) => {
  const server = net.createServer().once('error', reject);
  server.listen(0, '127.0.0.1', () => {
    const { port } = server.address() as net.AddressInfo;
    server.close(() => resolve(port));
  });
});

// Another PC running the app: its own rooms, runs and approvals.
async function otherPc(name: string) {
  const port = await freePort();
  const dir = temp(name);
  fs.writeFileSync(path.join(dir, 'phone.json'), JSON.stringify({ enabled: true, port, phones: [] }));
  const rooms = new Map<string, Room>([[name + '-a', room(name + '-a', { name: name + ' login page', updatedAt: 2 })]]);
  const busy = new Set<string>();
  const commands: CommandRequest[] = [];
  const calls: string[] = [];
  const host: PhoneHost = {
    rooms: async () => [...rooms.values()],
    room: id => rooms.get(id),
    busy: id => busy.has(id),
    commands: () => commands,
    send: async (roomId, text) => { calls.push('send ' + roomId + ': ' + text); },
    note: (roomId, note) => { calls.push('note ' + roomId + ': ' + note.text); return true; },
    stop: roomId => { calls.push('stop ' + roomId); },
    answer: (id, approved) => { calls.push('answer ' + id + ' ' + approved); },
  };
  let remote: PhoneRemote;
  const on = async () => {
    const next = remote = new PhoneRemote(dir, host, () => '127.0.0.1');
    next.start();
    stops.push(() => next.stopAll());
    await until(() => next.status().state === 'listening');
  };
  await on();
  return {
    name, port, rooms, busy, commands, calls, address: '127.0.0.1:' + port,
    get remote() { return remote; },
    code: () => remote.pairCode().code!.value,
    // Turns the PC off, and back on with the same pairings.
    off: () => remote.stopAll(),
    on,
  };
}

// A PC in miniature that answers as the test says, also wrongly.
async function oddPc(answer: (route: string, res: http.ServerResponse) => void) {
  let line: http.ServerResponse | undefined;
  const server = http.createServer((req, res) => {
    const route = req.url!.replace('/api', '');
    if (route === '/pair') return res.end(JSON.stringify({ key: 'k'.repeat(43), pc: 'Odd PC' }));
    if (route.startsWith('/events')) return (line = res).writeHead(200, { 'Content-Type': 'text/event-stream' }).write(': connected\n\n');
    answer(route, res);
  });
  await new Promise<void>(resolve => server.listen(0, '127.0.0.1', resolve));
  stops.push(() => { server.closeAllConnections(); server.close(); });
  return {
    address: '127.0.0.1:' + (server.address() as net.AddressInfo).port,
    say: (event: PhoneEvent) => line!.write('event: ' + event.type + '\ndata: ' + JSON.stringify(event) + '\n\n'),
  };
}

// The system's encryption, as Electron's safeStorage offers it.
const storage = {
  isEncryptionAvailable: () => true,
  encryptString: (text: string) => Buffer.from('sealed:' + [...text].reverse().join('')),
  decryptString: (data: Buffer) => [...data.toString().slice(7)].reverse().join(''),
};

function client(dir = temp('desk')) {
  const events: PcEvent[] = [];
  const links = new PcLinks(dir, () => storage, event => events.push(event), 'Desk');
  stops.push(() => links.stopAll());
  return { dir, links, events };
}

async function until<T>(read: () => T | undefined | false, ms = 8000): Promise<T> {
  const end = Date.now() + ms;
  for (;;) {
    const value = read();
    if (value) return value;
    if (Date.now() > end) throw new Error('Timed out');
    await new Promise(resolve => setTimeout(resolve, 25));
  }
}

const find = (links: PcLinks, name: string) => links.list().find(pc => pc.name === name);
const online = (links: PcLinks, name: string) => until(() => { const pc = find(links, name); return pc?.state === 'online' && pc.rooms.length ? pc : undefined; });

describe('other PCs', () => {
  it('reads an address the way the other PC shows it', () => {
    expect(pcAddress(' 100.101.102.103 ')).toBe('100.101.102.103:47821');
    expect(pcAddress('http://100.101.102.103:5000/')).toBe('100.101.102.103:5000');
    expect(pcAddress('office-pc')).toBe('office-pc:47821');
    expect(() => pcAddress('')).toThrow(/Enter the other PC/);
    expect(() => pcAddress('100.1.2.3; rm -rf')).toThrow(/doesn't look right/);
  });

  it('pairs with two PCs by code and shows each one\'s rooms', async () => {
    const office = await otherPc('office');
    const laptop = await otherPc('laptop');
    const { links, dir } = client();
    await expect(links.add(office.address, 'WRONGCOD')).rejects.toThrow(/No pairing code is showing/);
    office.code();
    await expect(links.add(office.address, 'WRONGCOD')).rejects.toThrow(/not right/);
    await expect(links.add(office.address, 'ABC')).rejects.toThrow(/8-character code/);
    await expect(links.add('127.0.0.1:19', 'ABCDEFGH')).rejects.toThrow(/Can't reach 127.0.0.1:19/);

    await links.add(office.address, office.code());
    await links.add(laptop.address.replace(':', ':'), laptop.code().toLowerCase().replace(/(....)/, '$1-'));
    expect(links.list().map(pc => pc.address)).toEqual([office.address, laptop.address]);
    // Both carry this computer's name here, and each connects in its own time.
    await until(() => links.list().every(pc => pc.state === 'online' && pc.rooms.length));
    expect(links.list().map(pc => pc.name)).toEqual([os.hostname(), os.hostname()]);
    expect(links.list().map(pc => pc.rooms.map(r => r.name))).toEqual([['office login page'], ['laptop login page']]);
    // Each PC lists this one as a PC, under this PC's name.
    expect(office.remote.status().phones).toMatchObject([{ name: 'Desk', kind: 'pc' }]);
    // The key is kept encrypted, never as plain text.
    const saved = fs.readFileSync(path.join(dir, 'pcs.json'), 'utf8');
    expect(JSON.parse(saved).pcs[0].key.encrypted).toBe(true);
    expect(saved).not.toMatch(/"key":\s*"[A-Za-z0-9_-]{40,}"/);

    // Pairing again with the same PC replaces the old pairing, there too, so the old key stops working.
    const [old] = office.remote.status().phones;
    await links.add(office.address, office.code());
    expect(links.list().filter(pc => pc.address === office.address)).toHaveLength(1);
    await until(() => office.remote.status().phones.length === 1);
    expect(office.remote.status().phones[0].id).not.toBe(old.id);
    await until(() => links.list().every(pc => pc.state === 'online' && pc.rooms.length));
  });

  it('says so when another PC\'s answer breaks off or can\'t be read, and keeps the rooms it had', async () => {
    const list = [{ id: 'a', name: 'Cart', workstream: false, busy: false, work: [], asking: 0, preview: '', updatedAt: 1, clock: Date.now() }];
    let answer = JSON.stringify(list);
    let cut = false;
    let cuts = 0;
    const odd = await oddPc((_route, res) => {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      if (!cut) return res.end(answer);
      cuts++;
      res.write(answer.slice(0, 10));
      setTimeout(() => res.destroy(), 20);
    });
    const { links } = client();
    await links.add(odd.address, 'ABCDEFGH');
    const pc = await online(links, 'Odd PC');
    cut = true;
    await expect(links.room(pc.id, 'a')).rejects.toThrow(/Can't reach Odd PC/);
    const refresh = () => (links as unknown as { refresh: (pc: unknown) => Promise<void> }).refresh(pc);
    await expect(refresh()).rejects.toThrow(/Can't reach Odd PC/);
    cut = false;
    for (answer of ['{}', 'null', '{"room":{"id":"a"},"commands":[]}', '{"room":{"messages":[]}}']) {
      await expect(links.room(pc.id, 'a')).rejects.toThrow(/Update the app on both PCs/);
      await expect(refresh()).rejects.toThrow(/Update the app on both PCs/);
    }
    expect(find(links, 'Odd PC')!.rooms.map(r => r.name)).toEqual(['Cart']);

    // The list is asked for again by itself, also when nothing more happens there.
    [answer, cut, cuts] = [JSON.stringify([{ ...list[0], name: 'Checkout' }]), true, 0];
    odd.say({ type: 'room', roomId: 'a', reason: 'room_updated' });
    await until(() => cuts);
    cut = false;
    await until(() => find(links, 'Odd PC')!.rooms[0].name === 'Checkout');
  });

  it('asks for the room list once for many events, and one request at a time', async () => {
    const office = await otherPc('office');
    const { links } = client();
    await links.add(office.address, office.code());
    await online(links, os.hostname());
    let asked = 0;
    let open = 0;
    let most = 0;
    const host = (office.remote as unknown as { host: PhoneHost }).host;
    const rooms = host.rooms;
    host.rooms = async () => {
      asked++;
      most = Math.max(most, ++open);
      await new Promise(resolve => setTimeout(resolve, 400));
      open--;
      return rooms();
    };
    // Events that never settle still bring a new list.
    office.rooms.get('office-a')!.name = 'Renamed';
    const events = setInterval(() => office.remote.roomsChanged('office-a'), 50);
    stops.push(() => clearInterval(events));
    await until(() => find(links, os.hostname())!.rooms[0].name === 'Renamed');
    office.rooms.get('office-a')!.name = 'Last';
    office.remote.roomsChanged('office-a');
    clearInterval(events);
    await until(() => find(links, os.hostname())!.rooms[0].name === 'Last');
    expect(most).toBe(1);
    expect(asked).toBeLessThan(5);
  });

  it('connects again after everything was stopped, as on a Mac whose window opens again', async () => {
    const office = await otherPc('office');
    const { links, events } = client();
    await links.add(office.address, office.code());
    const pc = await online(links, os.hostname());
    links.stopAll();
    office.rooms.get('office-a')!.name = 'Renamed meanwhile';
    expect(links.start()).toMatchObject([{ id: pc.id, state: 'connecting' }]);
    await until(() => find(links, os.hostname())?.state === 'online' && find(links, os.hostname())!.rooms[0].name === 'Renamed meanwhile');
    // What happens there is heard again.
    events.length = 0;
    office.remote.roomsChanged('office-a');
    await until(() => events.some(e => e.type === 'room'));
    // It also comes back by itself when that PC goes off and on.
    office.off();
    await until(() => find(links, os.hostname())?.state === 'offline');
    await office.on();
    await until(() => find(links, os.hostname())?.state === 'online', 12000);
  });

  it('shows another PC\'s room whole, with its run, plan and the reply as it is written', async () => {
    const office = await otherPc('office');
    const long = 'x'.repeat(15000);
    office.rooms.set('office-a', room('office-a', { name: 'Cart', messages: [
      { id: 'u', role: 'user', content: 'Fix the cart', timestamp: 1 },
      { id: 'old', role: 'assistant', providerId: 'claude', content: long, timestamp: 2 },
    ] }));
    const { links, events } = client();
    await links.add(office.address, office.code());
    const pc = await online(links, os.hostname());

    office.busy.add('office-a');
    const started = Date.now();
    office.remote.observe({ type: 'run_start', roomId: 'office-a', runId: 'r', startedAt: started, leadProvider: 'claude' });
    office.rooms.get('office-a')!.messages.push({ id: 'reply', role: 'assistant', providerId: 'claude', content: '', timestamp: started + 1,
      steps: [{ id: 's', providerId: 'claude', kind: 'read', target: 'src/cart.ts', state: 'running', startedAt: started + 2 }],
      plans: [{ providerId: 'claude', source: 'claude', updatedAt: started, steps: [{ text: 'Read the cart', status: 'in_progress' }] }] });
    office.remote.observe({ type: 'work_step', roomId: 'office-a', messageId: 'reply', step: office.rooms.get('office-a')!.messages[2].steps![0] } as never);
    const reply = 'The total is wrong because '.repeat(40);
    office.remote.observe({ type: 'progress', roomId: 'office-a', providerId: 'claude', messageId: 'reply', phase: 'answer', text: reply, at: started });
    office.commands.push({ id: 'c1', roomId: 'office-a', providerId: 'claude', command: 'npm test', cwd: '/x', requestedAt: started + 3 });
    office.remote.observe({ type: 'command_requested', roomId: 'office-a', request: office.commands[0] });

    // The whole reply arrives, not the phone's short tail.
    const streamed = await until(() => events.find(e => e.type === 'stream' && e.event.type === 'progress'));
    expect(streamed).toMatchObject({ pcId: pc.id, roomId: 'office-a', event: { text: reply, messageId: 'reply' } });
    await until(() => events.some(e => e.type === 'room' && e.roomId === 'office-a'));
    const listed = await until(() => find(links, os.hostname())?.rooms.find(r => r.id === 'office-a' && r.busy && r.asking === 1));
    expect(listed.work[0]).toMatchObject({ agent: 'claude', text: 'Waiting for your approval' });

    const full = await links.room(pc.id, 'office-a');
    expect(full.busy).toBe(true);
    expect(full.room.messages[1].content).toBe(long);
    expect(full.room.messages[2].plans![0].steps[0].status).toBe('in_progress');
    expect(full.run).toMatchObject({ start: started, streams: { claude: reply } });
    expect(full.commands.map(c => c.id)).toEqual(['c1']);
    expect(Math.abs(full.clock - Date.now())).toBeLessThan(2000);
    await expect(links.room(pc.id, 'nope')).rejects.toThrow(/no longer exists/);
  });

  it('passes on messages, Send now, Stop, Continue and approvals', async () => {
    const office = await otherPc('office');
    const { links } = client();
    await links.add(office.address, office.code());
    const pc = await online(links, os.hostname());
    await links.send(pc.id, 'office-a', 'Add a test', false);
    office.busy.add('office-a');
    await expect(links.send(pc.id, 'office-a', 'Use port 3000', false)).rejects.toThrow(/Agents are working/);
    await links.send(pc.id, 'office-a', 'Use port 3000', true);
    await links.stop(pc.id, 'office-a');
    office.busy.delete('office-a');
    office.rooms.get('office-a')!.workstream = { tasks: [], goal: 'Ship' } as never;
    await links.carryOn(pc.id, 'office-a');
    office.commands.push({ id: 'c2', roomId: 'office-a', providerId: 'claude', command: 'npm test', cwd: '/x', requestedAt: 1 });
    await links.answer(pc.id, 'c2', false);
    await new Promise(resolve => setTimeout(resolve, 20));
    expect(office.calls).toEqual(['send office-a: Add a test', 'note office-a: Use port 3000', 'stop office-a',
      'send office-a: Continue with the remaining tasks.', 'answer c2 false']);
  });

  it('says when another PC can\'t be reached, and reconnects when it is back', async () => {
    const office = await otherPc('office');
    const { links, events } = client();
    await links.add(office.address, office.code());
    await online(links, os.hostname());
    office.off();
    const away = await until(() => find(links, os.hostname())?.state === 'offline' && find(links, os.hostname()));
    expect(away.error).toMatch(/Can't reach .* off, asleep or not connected to Tailscale/);
    await expect(links.room(away.id, 'office-a')).rejects.toThrow(/Can't reach/);
    await office.on();
    await until(() => find(links, os.hostname())?.state === 'online', 12000);
    expect(events.filter(e => e.type === 'pcs').map(e => (e as { pcs: LinkedPc[] }).pcs[0]?.state)).toContain('offline');
  });

  it('stops showing a PC that removed this one, and unpairs itself on Remove', async () => {
    const office = await otherPc('office');
    const laptop = await otherPc('laptop');
    const { links } = client();
    await links.add(office.address, office.code());
    await links.add(laptop.address, laptop.code());
    await until(() => links.list().every(pc => pc.state === 'online'));
    office.remote.removePhone(office.remote.status().phones[0].id);
    const gone = await until(() => links.list().find(pc => pc.address === office.address && pc.state === 'unpaired'));
    expect(gone.error).toMatch(/removed this PC/);
    expect(gone.rooms).toEqual([]);
    await expect(links.room(gone.id, 'office-a')).rejects.toThrow(/no longer accepts this PC/);

    const lap = links.list().find(pc => pc.address === laptop.address)!;
    await links.remove(lap.id);
    expect(laptop.remote.status().phones).toEqual([]);
    expect(links.list().map(pc => pc.address)).toEqual([office.address]);
  });

  it('connects again to the saved PCs after a restart', async () => {
    const office = await otherPc('office');
    const first = client();
    await first.links.add(office.address, office.code());
    await online(first.links, os.hostname());
    first.links.stopAll();
    const again = client(first.dir);
    expect(again.links.start().map(pc => pc.address)).toEqual([office.address]);
    await online(again.links, os.hostname());
    // Without the system's encryption the key can't be read, and the app says so.
    const locked = new PcLinks(first.dir, () => ({ ...storage, isEncryptionAvailable: () => false }), () => undefined);
    stops.push(() => locked.stopAll());
    locked.start();
    const stuck = await until(() => locked.list()[0]?.state === 'unpaired' && locked.list()[0]);
    expect(stuck.error).toMatch(/can't be read on this PC/);
  });
});
