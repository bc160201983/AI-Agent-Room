import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { PhoneRemote, tailscaleAddress, type PhoneHost } from '../electron/services/phoneRemote';
import type { CommandRequest, Room, WorkstreamTask } from '../shared/types';

const dirs: string[] = [];
const remotes: PhoneRemote[] = [];
afterEach(() => {
  for (const remote of remotes.splice(0)) remote.stopAll();
  for (const dir of dirs.splice(0)) fs.rmSync(dir, { recursive: true, force: true });
});

function room(id: string, extra: Partial<Room> = {}): Room {
  return {
    id, name: 'Room ' + id, workspacePath: null, readOnlyWorkspace: false, mode: 'lead', leadProvider: 'claude', judgeProvider: 'claude',
    messages: [{ id: id + '-1', role: 'user', content: 'Fix the login page', timestamp: 1 }], compactedBeforeMessageId: null,
    memory: { goal: '', decisions: [], openQuestions: [], updatedAt: 0 } as never, diffProposals: [], testCommand: '', createdAt: 1, updatedAt: 1, ...extra,
  };
}

function task(number: number, status: WorkstreamTask['status'], extra: Partial<WorkstreamTask> = {}): WorkstreamTask {
  return { id: 't' + number, number, title: 'Task ' + number, details: '', status, costUsd: 0, createdAt: 1, ...extra };
}

// A fake app: rooms, runs and approvals the phone can see and change.
function setup(options: { address?: string | undefined; port?: number } = {}) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'phone-'));
  dirs.push(dir);
  const port = options.port ?? 40000 + Math.floor(Math.random() * 20000);
  fs.writeFileSync(path.join(dir, 'phone.json'), JSON.stringify({ enabled: false, port, phones: [] }));
  const rooms = new Map<string, Room>([['a', room('a')], ['b', room('b', { updatedAt: 5 })]]);
  const busy = new Set<string>();
  const commands: CommandRequest[] = [];
  const calls: string[] = [];
  let listening = true;
  const host: PhoneHost = {
    rooms: async () => [...rooms.values()],
    room: id => rooms.get(id),
    busy: id => busy.has(id),
    commands: () => commands,
    send: async (roomId, text) => { calls.push('send ' + roomId + ': ' + text); },
    note: (roomId, note) => { calls.push('note ' + roomId + ': ' + note.text); return listening; },
    stop: roomId => { calls.push('stop ' + roomId); busy.delete(roomId); },
    answer: (id, approved) => { calls.push('answer ' + id + ' ' + approved); },
  };
  const address = 'address' in options ? options.address : '127.0.0.1';
  let found = address;
  const remote = new PhoneRemote(dir, host, () => found);
  remotes.push(remote);
  const base = 'http://127.0.0.1:' + port + '/api';
  return {
    dir, port, rooms, busy, commands, calls, remote, base,
    setFound: (next: string | undefined) => { found = next; },
    stopListening: () => { listening = false; },
    async pair(code?: string) {
      const shown = code ?? remote.pairCode().code!.value;
      const res = await fetch(base + '/pair', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ code: shown, device: 'Pixel 10' }) });
      return { res, body: await res.json() as { key?: string; error?: string } };
    },
    async call(key: string, route: string, body?: unknown) {
      const res = await fetch(base + route, {
        method: body === undefined ? 'GET' : 'POST',
        headers: { Authorization: 'Bearer ' + key, ...(body === undefined ? {} : { 'Content-Type': 'application/json' }) },
        body: body === undefined ? undefined : JSON.stringify(body),
      });
      return { status: res.status, body: await res.json() as Record<string, unknown> };
    },
  };
}

async function paired() {
  const app = setup();
  await app.remote.setEnabled(true);
  const { body } = await app.pair();
  return { ...app, key: body.key! };
}

describe('phone access', () => {
  it('finds the Tailscale address and nothing else', () => {
    const row = (address: string) => ({ address, family: 'IPv4', internal: false, netmask: '', mac: '', cidr: null }) as os.NetworkInterfaceInfo;
    expect(tailscaleAddress({ Ethernet: [row('192.168.1.20')], Tailscale: [row('100.101.5.7')] })).toBe('100.101.5.7');
    expect(tailscaleAddress({ Ethernet: [row('100.130.0.1'), row('10.0.0.4')] })).toBeUndefined();
    expect(tailscaleAddress({ eth0: [row('100.64.0.9')], tailscale0: [row('100.88.1.2')] })).toBe('100.88.1.2');
    expect(tailscaleAddress({ Loopback: [{ ...row('100.70.0.1'), internal: true }] })).toBeUndefined();
  });

  it('stays off until turned on, and waits for Tailscale', async () => {
    const app = setup({ address: undefined });
    expect(app.remote.start().state).toBe('off');
    expect((await app.remote.setEnabled(true)).state).toBe('waiting');
    await expect(fetch(app.base + '/hello')).rejects.toThrow();
    app.setFound('127.0.0.1');
    await (app.remote as unknown as { bind: () => Promise<void> }).bind();
    const status = app.remote.status();
    expect(status).toMatchObject({ state: 'listening', address: '127.0.0.1', port: app.port });
    // Only on the Tailscale address, never on every network.
    const bound = (app.remote as unknown as { server: import('node:http').Server }).server.address() as import('node:net').AddressInfo;
    expect(bound.address).toBe('127.0.0.1');
    expect(await (await fetch(app.base + '/hello')).json()).toEqual({ app: 'AI Agent Room', paired: false });
    expect((await app.remote.setEnabled(false)).state).toBe('off');
    await expect(fetch(app.base + '/hello')).rejects.toThrow();
  });

  it('pairs a phone only with the code shown on the PC', async () => {
    const app = setup();
    expect(() => app.remote.pairCode()).toThrow(/Turn on phone access/);
    await app.remote.setEnabled(true);
    expect((await app.pair('ABCDEFGH')).res.status).toBe(403);

    const code = app.remote.pairCode().code!;
    expect(code.value).toMatch(/^[A-HJ-NP-Z2-9]{8}$/);
    const wrong = await app.pair(code.value === 'AAAAAAAA' ? 'BBBBBBBB' : 'AAAAAAAA');
    expect(wrong.res.status).toBe(403);
    expect(wrong.body.error).toMatch(/4 tries left/);
    const right = await app.pair(code.value.slice(0, 4).toLowerCase() + '-' + code.value.slice(4));
    expect(right.res.status).toBe(200);
    expect(right.body.key!.length).toBeGreaterThan(30);
    // The code works once, and the PC keeps only a hash of the key.
    expect(app.remote.status().code).toBeUndefined();
    expect((await app.pair(code.value)).res.status).toBe(403);
    const saved = fs.readFileSync(path.join(app.dir, 'phone.json'), 'utf8');
    expect(saved).not.toContain(right.body.key!);
    expect(app.remote.status().phones).toEqual([expect.objectContaining({ name: 'Pixel 10' })]);
    expect(JSON.stringify(app.remote.status())).not.toContain('keyHash');
  });

  it('drops the code after five wrong tries', async () => {
    const app = setup();
    await app.remote.setEnabled(true);
    const code = app.remote.pairCode().code!;
    const wrong = code.value === 'AAAAAAAA' ? 'BBBBBBBB' : 'AAAAAAAA';
    for (let i = 0; i < 5; i++) await app.pair(wrong);
    expect(app.remote.status().code).toBeUndefined();
    expect((await app.pair(code.value)).res.status).toBe(403);
  });

  it('drops the code after ten minutes', async () => {
    const app = setup();
    await app.remote.setEnabled(true);
    const code = app.remote.pairCode().code!;
    const now = Date.now();
    vi.spyOn(Date, 'now').mockReturnValue(now + 10 * 60_000 + 1);
    try {
      expect(app.remote.status().code).toBeUndefined();
      expect((await app.pair(code.value)).res.status).toBe(403);
    } finally { vi.restoreAllMocks(); }
  });

  it('lets only paired phones in, and keeps them after a restart', async () => {
    const app = await paired();
    expect((await app.call('not-a-real-key-but-long-enough', '/rooms')).status).toBe(401);
    expect((await fetch(app.base + '/rooms')).status).toBe(401);
    expect((await app.call(app.key, '/rooms')).status).toBe(200);
    // A web page can't post plain text here to get around the check.
    const form = await fetch(app.base + '/rooms/a/stop', { method: 'POST', headers: { Authorization: 'Bearer ' + app.key, 'Content-Type': 'text/plain' }, body: '{}' });
    expect(form.status).toBe(415);

    app.remote.stopAll();
    const again = new PhoneRemote(app.dir, { rooms: async () => [], room: () => undefined, busy: () => false, commands: () => [], send: async () => {}, note: () => false, stop: () => {}, answer: () => {} }, () => '127.0.0.1');
    remotes.push(again);
    expect(again.start().state).not.toBe('off');
    await new Promise(resolve => setTimeout(resolve, 50));
    expect((await app.call(app.key, '/rooms')).status).toBe(200);

    const phone = again.status().phones[0];
    expect(again.removePhone(phone.id).phones).toEqual([]);
    expect((await app.call(app.key, '/rooms')).status).toBe(401);
  });

  it('lists rooms with what each agent is doing', async () => {
    const app = await paired();
    app.rooms.set('w', room('w', {
      name: 'Release', updatedAt: 3,
      workstream: { tasks: [task(1, 'done'), task(2, 'doing', { agent: 'chatgpt', startedAt: 3 }), task(3, 'todo', { stoppedAt: 2 })], goal: 'Ship it' } as never,
      messages: [{ id: 'm', role: 'assistant', providerId: 'claude', content: 'Working', timestamp: 2,
        steps: [{ id: 's', providerId: 'claude', kind: 'read', target: 'src/app.ts', state: 'running', startedAt: 4 }],
        plans: [{ providerId: 'claude', source: 'claude', updatedAt: 4, steps: [
          { text: 'Read the app', status: 'completed' }, { text: 'Fix the bug', status: 'in_progress', activeText: 'Fixing the bug' }, { text: 'Run the tests', status: 'pending' }] }] }],
    }));
    app.busy.add('w');
    app.remote.observe({ type: 'run_start', roomId: 'w', runId: 'r', startedAt: 1, leadProvider: 'claude' });
    app.commands.push({ id: 'c1', roomId: 'w', providerId: 'gemini', command: 'npm test', cwd: '/x', requestedAt: 5 });

    const before = Date.now();
    const { body } = await app.call(app.key, '/rooms');
    const list = body as unknown as { id: string; busy: boolean; work: unknown[]; asking: number; tasks?: unknown; clock: number }[];
    expect(list.map(r => r.id)).toEqual(['w', 'b', 'a']);
    expect(list[0]).toMatchObject({ busy: true, asking: 1, tasks: { done: 1, total: 3 } });
    expect(list[0].work).toEqual([
      { agent: 'gemini', text: 'Waiting for your approval', since: 5 },
      { agent: 'claude', text: 'Reading src/app.ts', since: 4 },
      { agent: 'chatgpt', text: 'Working on TASK-2', since: 3 },
    ]);
    // The phone counts up from the PC's clock, not its own.
    expect(list[0].clock).toBeGreaterThanOrEqual(before);
    expect(list[0].clock).toBeLessThanOrEqual(Date.now());

    const detail = (await app.call(app.key, '/rooms/w')).body;
    // The plan of the reply being written, with each step's state, for the phone's task list.
    expect(detail.plans).toEqual([{ agent: 'claude', steps: [
      { text: 'Read the app', status: 'completed' }, { text: 'Fix the bug', status: 'in_progress', active: 'Fixing the bug' },
      { text: 'Run the tests', status: 'pending' }] }]);
    expect(detail).toMatchObject({ goal: 'Ship it', started: 1, canContinue: false, commands: [expect.objectContaining({ id: 'c1' })] });
    expect((detail.taskList as { stoppedPartway: boolean }[]).map(t => t.stoppedPartway)).toEqual([false, false, true]);
    expect((await app.call(app.key, '/rooms/nope')).status).toBe(404);
  });

  it('starts work when agents are idle, and passes a note when they are busy', async () => {
    const app = await paired();
    expect((await app.call(app.key, '/rooms/a/messages', { text: '  ' })).status).toBe(400);
    expect((await app.call(app.key, '/rooms/a/messages', { text: 'Add a dark mode' })).status).toBe(202);
    expect(app.calls).toEqual(['send a: Add a dark mode']);

    app.busy.add('a');
    const waiting = await app.call(app.key, '/rooms/a/messages', { text: 'Use blue' });
    expect(waiting.status).toBe(409);
    expect(waiting.body.busy).toBe(true);
    expect((await app.call(app.key, '/rooms/a/messages', { text: 'Use blue', now: true })).status).toBe(200);
    expect(app.calls).toEqual(['send a: Add a dark mode', 'note a: Use blue']);
    app.stopListening();
    expect((await app.call(app.key, '/rooms/a/messages', { text: 'And green', now: true })).status).toBe(409);
  });

  it('stops, continues and answers commands', async () => {
    const app = await paired();
    app.rooms.set('w', room('w', { workstream: { tasks: [task(1, 'todo')], goal: 'x' } as never }));
    expect((await app.call(app.key, '/rooms/w')).body.canContinue).toBe(true);
    expect((await app.call(app.key, '/rooms/w/continue', {})).status).toBe(202);
    expect((await app.call(app.key, '/rooms/a/continue', {})).status).toBe(202);
    app.busy.add('a');
    expect((await app.call(app.key, '/rooms/a/continue', {})).status).toBe(409);
    expect((await app.call(app.key, '/rooms/a/stop', {})).status).toBe(200);

    expect((await app.call(app.key, '/commands/c9', { approved: true })).status).toBe(404);
    app.commands.push({ id: 'c9', roomId: 'a', providerId: 'claude', command: 'rm -rf build', cwd: '/x', requestedAt: 1 });
    expect((await app.call(app.key, '/commands/c9', { approved: 'yes' })).status).toBe(400);
    expect((await app.call(app.key, '/commands/c9', { approved: false })).status).toBe(200);
    expect(app.calls).toEqual(['send w: Continue with the remaining tasks.', 'send a: Continue from where you stopped.', 'stop a', 'answer c9 false']);
  });

  it('streams events to paired phones and ends the stream when a phone is removed', async () => {
    const app = await paired();
    const res = await fetch(app.base + '/events', { headers: { Authorization: 'Bearer ' + app.key } });
    expect(res.headers.get('content-type')).toMatch(/text\/event-stream/);
    const reader = res.body!.getReader();
    let text = '';
    const read = async (until: string) => {
      while (!text.includes(until)) {
        const { value, done } = await reader.read();
        if (done) break;
        text += new TextDecoder().decode(value);
      }
      return text;
    };
    await read(': connected');
    app.remote.observe({ type: 'run_start', roomId: 'a', runId: 'r', startedAt: 1, leadProvider: 'claude' });
    app.remote.observe({ type: 'command_requested', roomId: 'a', request: { id: 'c1', roomId: 'a', providerId: 'claude', command: 'npm i', cwd: '/', requestedAt: 1 } });
    app.remote.observe({ type: 'progress', roomId: 'a', providerId: 'claude', text: 'x'.repeat(2000) });
    app.remote.observe({ type: 'cost_updated', costs: {} as never });
    app.remote.observe({ type: 'run_complete', roomId: 'a', stopped: true });
    await read('"state":"stopped"');
    expect(text).toContain('event: run\ndata: {"type":"run","roomId":"a","state":"started"}');
    expect(text).toContain('event: command\n');
    const live = JSON.parse(text.split('event: live\ndata: ')[1].split('\n')[0]);
    expect(live.text.length).toBeLessThanOrEqual(601);
    expect(text).not.toContain('cost');

    app.remote.removePhone(app.remote.status().phones[0].id);
    expect(await read('event: removed')).toContain('event: removed');
    expect((await reader.read()).done).toBe(true);
  });
});
