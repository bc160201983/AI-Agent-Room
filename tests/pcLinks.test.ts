import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { PhoneRemote, type PhoneHost } from '../electron/services/phoneRemote';
import { PcLinks, pcAddress } from '../electron/services/pcLinks';
import type { LinkedPc, PcEvent } from '../shared/pcs';
import type { CommandRequest, Room } from '../shared/types';

// Real servers on this computer stand in for the user's other PCs, and a real client connects to them.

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

// Another PC running the app: its own rooms, runs and approvals.
async function otherPc(name: string, port = 41000 + Math.floor(Math.random() * 9000)) {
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
  let remote = new PhoneRemote(dir, host, () => '127.0.0.1');
  remote.start();
  stops.push(() => remote.stopAll());
  await new Promise(resolve => setTimeout(resolve, 50));
  return {
    name, port, rooms, busy, commands, calls, address: '127.0.0.1:' + port,
    get remote() { return remote; },
    code: () => remote.pairCode().code!.value,
    // Turns the PC off, and back on with the same pairings.
    off: () => remote.stopAll(),
    on: async () => { remote = new PhoneRemote(dir, host, () => '127.0.0.1'); remote.start(); stops.push(() => remote.stopAll()); await new Promise(resolve => setTimeout(resolve, 50)); },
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
    const desk = await online(links, os.hostname());
    expect(desk).toBeDefined();
    expect(links.list().every(pc => pc.state === 'online')).toBe(true);
    expect(links.list().map(pc => pc.rooms.map(r => r.name))).toEqual([['office login page'], ['laptop login page']]);
    // Each PC lists this one as a PC, under this PC's name.
    expect(office.remote.status().phones).toMatchObject([{ name: 'Desk', kind: 'pc' }]);
    // The key is kept encrypted, never as plain text.
    const saved = fs.readFileSync(path.join(dir, 'pcs.json'), 'utf8');
    expect(JSON.parse(saved).pcs[0].key.encrypted).toBe(true);
    expect(saved).not.toMatch(/"key":\s*"[A-Za-z0-9_-]{40,}"/);

    // Pairing again with the same PC replaces the old pairing.
    await links.add(office.address, office.code());
    expect(links.list().filter(pc => pc.address === office.address)).toHaveLength(1);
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
  }, 20000);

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
