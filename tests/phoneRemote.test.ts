import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { OrchestratorEngine } from '../electron/orchestrator/orchestratorEngine';
import { PhoneRemote, tailscaleAddress, type PhoneHost } from '../electron/services/phoneRemote';
import { SecretAndDataStore } from '../electron/services/secretStore';
import { TerminalService } from '../electron/services/terminalService';
import { WorkspaceService } from '../electron/services/workspaceService';
import type { CommandRequest, Room, WorkstreamTask } from '../shared/types';

// Real connections take a while when this computer is busy.
vi.setConfig({ testTimeout: 20_000 });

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

// A port nothing uses. Other tests and programs open ports at the same time, so a guess can be taken.
const freePort = () => new Promise<number>((resolve, reject) => {
  const server = net.createServer().once('error', reject);
  server.listen(0, '127.0.0.1', () => {
    const { port } = server.address() as net.AddressInfo;
    server.close(() => resolve(port));
  });
});

async function until<T>(read: () => T | undefined | false, ms = 8000): Promise<T> {
  const end = Date.now() + ms;
  for (;;) {
    const value = read();
    if (value) return value;
    if (Date.now() > end) throw new Error('Timed out');
    await new Promise(resolve => setTimeout(resolve, 20));
  }
}

// A fake app: rooms, runs and approvals the phone can see and change.
async function setup(options: { address?: string | undefined } = {}) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'phone-'));
  dirs.push(dir);
  const port = await freePort();
  fs.writeFileSync(path.join(dir, 'phone.json'), JSON.stringify({ enabled: false, port, phones: [] }));
  const rooms = new Map<string, Room>([['a', room('a')], ['b', room('b', { updatedAt: 5 })]]);
  const busy = new Set<string>();
  const commands: CommandRequest[] = [];
  const calls: string[] = [];
  const notes: string[] = [];
  let listening = true;
  let readAtOnce = false;
  const host: PhoneHost = {
    rooms: async () => [...rooms.values()],
    room: id => rooms.get(id),
    busy: id => busy.has(id),
    commands: () => commands,
    send: async (roomId, text) => { calls.push('send ' + roomId + ': ' + text); },
    note: (roomId, note) => {
      calls.push('note ' + roomId + ': ' + note.text);
      notes.push(note.id);
      if (readAtOnce) remote.observe({ type: 'note_read', roomId, messageId: 'm', noteIds: [note.id] });
      return listening;
    },
    stop: roomId => { calls.push('stop ' + roomId); busy.delete(roomId); },
    answer: (id, approved) => { calls.push('answer ' + id + ' ' + approved); },
  };
  const address = 'address' in options ? options.address : '127.0.0.1';
  let found = address;
  const remote = new PhoneRemote(dir, host, () => found);
  remotes.push(remote);
  const base = 'http://127.0.0.1:' + port + '/api';
  return {
    dir, port, rooms, busy, commands, calls, notes, remote, base,
    setFound: (next: string | undefined) => { found = next; },
    listen: (next: boolean) => { listening = next; },
    readAtOnce: (next: boolean) => { readAtOnce = next; },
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
  const app = await setup();
  await app.remote.setEnabled(true);
  const { body } = await app.pair();
  // Everything that arrives on an open line.
  const line = async (route = '/events') => {
    const res = await fetch(app.base + route, { headers: { Authorization: 'Bearer ' + body.key } });
    const reader = res.body!.getReader();
    const decoder = new TextDecoder();
    const got = { text: '', ended: false, type: res.headers.get('content-type'), count: (part: string) => got.text.split(part).length - 1 };
    void (async () => {
      for (;;) {
        const { value, done } = await reader.read().catch(() => ({ value: undefined, done: true }));
        if (done) break;
        got.text += decoder.decode(value, { stream: true });
      }
      got.ended = true;
    })();
    await until(() => got.text.includes(': connected'));
    return got;
  };
  const run = (roomId: string) => { app.busy.add(roomId); app.remote.observe({ type: 'run_start', roomId, runId: 'r', startedAt: 1, leadProvider: 'claude' }); };
  const end = (roomId: string, stopped?: boolean) => { app.busy.delete(roomId); app.remote.observe({ type: 'run_complete', roomId, stopped }); };
  return { ...app, key: body.key!, line, run, end };
}

describe('phone access', () => {
  it('finds the Tailscale address and nothing else', () => {
    const row = (address: string) => ({ address, family: 'IPv4', internal: false, netmask: '', mac: '', cidr: null }) as os.NetworkInterfaceInfo;
    expect(tailscaleAddress({ Ethernet: [row('192.168.1.20')], Tailscale: [row('100.101.5.7')] })).toBe('100.101.5.7');
    expect(tailscaleAddress({ Ethernet: [row('100.130.0.1'), row('10.0.0.4')] })).toBeUndefined();
    expect(tailscaleAddress({ eth0: [row('100.64.0.9')], tailscale0: [row('100.88.1.2')] })).toBe('100.88.1.2');
    expect(tailscaleAddress({ Tailscale: [{ ...row('100.70.0.1'), internal: true }] })).toBeUndefined();
    // Mobile networks and other VPNs hand out the same addresses, and nothing may listen there.
    for (const platform of ['win32', 'linux', 'darwin']) {
      expect(tailscaleAddress({ 'Mobile Broadband': [row('100.72.10.4')], CloudflareWARP: [row('100.96.0.7')] }, platform)).toBeUndefined();
    }
    // A Mac gives every VPN a name like this.
    expect(tailscaleAddress({ en0: [row('100.72.10.4')], utun4: [row('100.88.1.2')] }, 'darwin')).toBe('100.88.1.2');
    expect(tailscaleAddress({ utun4: [row('100.88.1.2')] }, 'linux')).toBeUndefined();
  });

  it('stays off until turned on, and waits for Tailscale', async () => {
    const app = await setup({ address: undefined });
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

  it('listens again after everything was stopped, as on a Mac whose window opens again', async () => {
    const app = await paired();
    const line = await app.line();
    app.remote.stopAll();
    await until(() => line.ended);
    await expect(fetch(app.base + '/hello')).rejects.toThrow();
    // Also when it is stopped while it is still starting.
    app.remote.start();
    app.remote.stopAll();
    app.remote.start();
    await until(() => app.remote.status().state === 'listening');
    expect((await app.call(app.key, '/rooms')).status).toBe(200);
    app.remote.start();
    app.remote.stopAll();
    await new Promise(resolve => setTimeout(resolve, 100));
    expect(app.remote.status().state).toBe('waiting');
    await expect(fetch(app.base + '/hello')).rejects.toThrow();
  });

  it('pairs a phone only with the code shown on the PC', async () => {
    const app = await setup();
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
    const app = await setup();
    await app.remote.setEnabled(true);
    const code = app.remote.pairCode().code!;
    const wrong = code.value === 'AAAAAAAA' ? 'BBBBBBBB' : 'AAAAAAAA';
    for (let i = 0; i < 5; i++) await app.pair(wrong);
    expect(app.remote.status().code).toBeUndefined();
    expect((await app.pair(code.value)).res.status).toBe(403);
  });

  it('drops the code after ten minutes', async () => {
    const app = await setup();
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
    await until(() => again.status().state === 'listening');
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
    app.listen(false);
    expect((await app.call(app.key, '/rooms/a/messages', { text: 'And green', now: true })).status).toBe(409);
  });

  it('sends a message that the agents finished without reading as the next one', async () => {
    const app = await paired();
    const tell = (text: string) => app.call(app.key, '/rooms/a/messages', { text, now: true });
    app.run('a');
    await tell('Use blue');
    await tell('Then test it');
    // An agent read the first one, so only the second is left.
    app.remote.observe({ type: 'note_read', roomId: 'a', messageId: 'm', noteIds: [app.notes[0]] });
    app.end('a');
    await until(() => app.calls.includes('send a: Then test it'));
    expect(app.calls.filter(call => call.startsWith('send'))).toEqual(['send a: Then test it']);

    // A message waiting on this PC started other work first. Its agents get it, once they can read.
    app.calls.length = 0;
    app.run('a');
    await tell('Use port 3000');
    app.end('a');
    app.run('a');
    app.listen(false);
    await until(() => app.calls.length > 1);
    app.listen(true);
    await until(() => app.calls.length > 2);
    await new Promise(resolve => setTimeout(resolve, 700));
    expect(app.calls).toEqual(Array(app.calls.length).fill('note a: Use port 3000'));
    app.remote.observe({ type: 'note_read', roomId: 'a', messageId: 'm', noteIds: [app.notes.at(-1)!] });
    app.end('a');

    // The next message from a device takes it along.
    app.calls.length = 0;
    app.run('a');
    await tell('One');
    app.end('a');
    await app.call(app.key, '/rooms/a/messages', { text: 'Two' });
    await new Promise(resolve => setTimeout(resolve, 700));
    expect(app.calls).toEqual(['note a: One', 'send a: One\n\nTwo']);

    // Nothing is left of one that was read at once, or that the agents could not take, which the device was told.
    app.calls.length = 0;
    app.run('a');
    app.readAtOnce(true);
    await tell('Three');
    app.readAtOnce(false);
    app.listen(false);
    expect((await tell('Four')).status).toBe(409);
    app.end('a');
    await new Promise(resolve => setTimeout(resolve, 700));
    expect(app.calls).toEqual(['note a: Three', 'note a: Four']);
  });

  it('loses no message when the real engine\'s agent answers in one step', async () => {
    const app = await setup();
    const store = new SecretAndDataStore(path.join(app.dir, 'data'));
    const unused = async (): Promise<never> => { throw new Error('Not expected'); };
    const steps: (() => void)[] = [];
    const complete = async () => {
      await new Promise<void>(resolve => steps.push(resolve));
      return { text: 'Done', toolCalls: [], rawModel: 'fixture', inputTokens: 1, outputTokens: 1 };
    };
    const engine: OrchestratorEngine = new OrchestratorEngine(store, { complete, detectClis: unused, listOllamaModels: unused, listProviderModels: unused, testConnection: unused },
      new WorkspaceService(), new TerminalService(), event => remote.observe(event));
    const remote: PhoneRemote = new PhoneRemote(app.dir, {
      rooms: async () => await store.loadHistory() as Room[], room: id => store.getRoom(id), busy: id => engine.isRunning(id), commands: () => engine.commandRequests(),
      send: (id, text) => engine.sendUserMessage(id, text), note: (id, note) => engine.addNote(id, note), stop: id => engine.abortRoom(id), answer: () => undefined,
    }, () => '127.0.0.1');
    remotes.push(remote);
    await remote.setEnabled(true);
    const key = (await app.pair(remote.pairCode().code!.value)).body.key!;
    const { id } = store.createRoom('Shop', null, false);
    const said = () => store.getRoom(id)!.messages.map(m => m.role + ' ' + m.content);

    expect((await app.call(key, '/rooms/' + id + '/messages', { text: 'Rename the parser' })).status).toBe(202);
    await until(() => steps.length === 1);
    expect((await app.call(key, '/rooms/' + id + '/messages', { text: 'Call it reader', now: true })).status).toBe(200);
    steps[0]();
    await until(() => steps.length === 2);
    expect(said().slice(0, 3)).toEqual(['user Rename the parser', 'assistant Done', 'user Call it reader']);

    // Stopped, it is shown instead of sent.
    expect((await app.call(key, '/rooms/' + id + '/messages', { text: 'Then test it', now: true })).status).toBe(200);
    expect((await app.call(key, '/rooms/' + id + '/stop', {})).status).toBe(200);
    const { body } = await app.call(key, '/rooms/' + id);
    expect((body.messages as { content: string }[]).at(-1)!.content).toMatch(/stopped before the agents read this message.*: Then test it$/);
    expect(said().join()).not.toContain('Then test it');
  });

  it('shows a message nobody read in the room when the work was stopped or failed', async () => {
    const app = await paired();
    const contents = async (route: string) => {
      const { body } = await app.call(app.key, route);
      return ((body.room as Room | undefined)?.messages ?? body.messages as { role: string; content: string }[]).map(m => m.role + ' ' + m.content);
    };
    app.run('a');
    await app.call(app.key, '/rooms/a/messages', { text: 'Use blue', now: true });
    app.end('a', true);
    const lost = 'system The work stopped before the agents read this message from Pixel 10. Send it again if you still need it: Use blue';
    expect(await contents('/rooms/a')).toEqual(['user Fix the login page', lost]);
    expect(await contents('/rooms/a/full')).toEqual(['user Fix the login page', lost]);
    expect((await app.call(app.key, '/rooms/a')).body.earlier).toBe(0);

    app.run('b');
    await app.call(app.key, '/rooms/b/messages', { text: 'Use red', now: true });
    app.remote.observe({ type: 'run_error', roomId: 'b', error: 'No credit' });
    app.end('b');
    expect((await contents('/rooms/b'))[1]).toMatch(/read this message from Pixel 10.*: Use red$/);
    // It stays where it happened when the room goes on.
    app.rooms.get('a')!.messages.push({ id: 'later', role: 'user', content: 'Go on', timestamp: Date.now() + 1000 });
    expect(await contents('/rooms/a')).toEqual(['user Fix the login page', lost, 'user Go on']);
    await new Promise(resolve => setTimeout(resolve, 700));
    expect(app.calls.filter(call => call.startsWith('send'))).toEqual([]);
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

  it('packs a long answer for a device that asks for it, and only then', async () => {
    const app = await paired();
    app.rooms.get('a')!.messages[0].content = 'Fix the login page. '.repeat(500);
    const ask = (route: string, encoding?: string) => new Promise<{ packed: boolean; body: Buffer }>((resolve, reject) => {
      http.get(app.base + route, { headers: { Authorization: 'Bearer ' + app.key, ...(encoding && { 'Accept-Encoding': encoding }) } }, res => {
        const chunks: Buffer[] = [];
        res.on('data', chunk => chunks.push(chunk)).on('end', () => resolve({ packed: res.headers['content-encoding'] === 'gzip', body: Buffer.concat(chunks) }));
      }).on('error', reject);
    });
    const plain = await ask('/rooms/a/full');
    expect(plain.packed).toBe(false);
    expect(JSON.parse(plain.body.toString()).room.id).toBe('a');
    const packed = await ask('/rooms/a/full', 'gzip');
    expect(packed.packed).toBe(true);
    expect(packed.body.length).toBeLessThan(plain.body.length / 5);
    expect((await ask('/rooms/a/full', 'deflate, gzip;q=0')).packed).toBe(false);
    expect((await ask('/hello', 'gzip')).packed).toBe(false);
    // The client on another PC unpacks it by itself.
    expect((await app.call(app.key, '/rooms/a/full')).body.busy).toBe(false);
  });

  it('sends another PC only the changes its messages link to', async () => {
    const app = await paired();
    const change = (id: string) => ({ id, filePath: id + '.ts', originalContent: '', newContent: 'x' }) as never;
    const old = Array.from({ length: 200 }, (_, i) => ({ id: 'm' + i, role: 'assistant' as const, content: 'x', timestamp: 2 + i }));
    app.rooms.set('a', room('a', {
      diffProposals: ['old', 'shown', 'council', 'step'].map(change),
      messages: [{ id: 'first', role: 'assistant', content: 'x', timestamp: 1, diffProposalIds: ['old'] }, ...old.slice(3),
        { id: 'x', role: 'assistant', content: 'x', timestamp: 300, diffProposalIds: ['shown'] },
        { id: 'y', role: 'assistant', content: '', timestamp: 301, council: { entries: [{ diffProposalIds: ['council'] }] } as never },
        { id: 'z', role: 'assistant', content: 'x', timestamp: 302, steps: [{ id: 's', providerId: 'claude', kind: 'edit', target: 'a', state: 'done', startedAt: 1, proposalId: 'step' }] }],
    }));
    const { body } = await app.call(app.key, '/rooms/a/full');
    expect(body.earlier).toBe(1);
    expect((body.room as Room).diffProposals.map(p => p.id)).toEqual(['shown', 'council', 'step']);
    expect(app.rooms.get('a')!.diffProposals).toHaveLength(4);
  });

  it('says once that a run failed, and that the next one finished', async () => {
    const app = await paired();
    const line = await app.line();
    app.run('a');
    app.remote.observe({ type: 'run_error', roomId: 'a', error: 'No credit' });
    app.end('a');
    await until(() => line.text.includes('run_ended'));
    expect(line.text).toContain('"state":"failed","error":"No credit"');
    expect(line.text).not.toContain('finished');
    app.run('a');
    app.end('a');
    await until(() => line.text.includes('finished'));
    // A problem outside a run, such as in the terminal, says nothing about the next one.
    app.remote.observe({ type: 'run_error', roomId: 'b', error: 'Not a run' });
    app.run('b');
    app.end('b');
    await until(() => line.count('finished') === 2);
  });

  it('sends the text being written at a gentle pace, and only for rooms the phone opened', async () => {
    const app = await paired();
    const phone = await app.line();
    const pc = await app.line('/events?full=1');
    app.run('a');
    app.run('b');
    await app.call(app.key, '/rooms/a');
    const write = (roomId: string, text: string) => app.remote.observe({ type: 'progress', roomId, providerId: 'claude', text, at: 1 });
    for (let i = 0; i < 100; i++) { write('a', 'word '.repeat(i)); write('b', 'word '.repeat(i)); }
    await until(() => phone.text.includes('event: live') && pc.count('event: stream') === 2);
    await new Promise(resolve => setTimeout(resolve, 300));
    expect(phone.count('event: live')).toBe(1);
    expect(phone.text).toContain('"type":"live","roomId":"a"');
    // Another PC gets the whole text, and has no use for the short form.
    expect(pc.count('event: stream')).toBe(2);
    expect(pc.text).not.toContain('event: live');
    // What was written is in the reply now, so nothing about it comes after the reply.
    write('a', 'the end');
    app.remote.observe({ type: 'message_updated', roomId: 'a', message: app.rooms.get('a')!.messages[0] });
    await until(() => phone.text.includes('message_updated'));
    expect(phone.text.indexOf('the end')).toBeGreaterThan(0);
    expect(phone.text.indexOf('the end')).toBeLessThan(phone.text.indexOf('message_updated'));
  });

  it('keeps nothing for a phone that stopped reading, and still tells it what matters', async () => {
    const app = await paired();
    await app.call(app.key, '/rooms/a');
    const socket = net.connect(app.port, '127.0.0.1');
    socket.on('error', () => undefined);
    await new Promise(resolve => socket.once('connect', resolve));
    socket.write('GET /api/events?full=1 HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer ' + app.key + '\r\n\r\n');
    const streams = (app.remote as unknown as { streams: Set<{ res: http.ServerResponse }> }).streams;
    const stream = await until(() => [...streams][0]);
    socket.pause();
    app.run('a');
    const flush = () => (app.remote as unknown as { flush: () => void }).flush();
    for (let i = 0; i < 200; i++) {
      app.remote.observe({ type: 'progress', roomId: 'a', providerId: 'claude', text: 'x'.repeat(200_000), at: i });
      flush();
      if (i % 10 === 0) await new Promise(resolve => setTimeout(resolve, 1));
    }
    // 40 MB was written, and the system takes a few of them.
    expect(stream.res.writableLength).toBeLessThan(1_000_000);
    const before = stream.res.writableLength;
    app.end('a');
    expect(stream.res.writableLength).toBeGreaterThan(before);
    socket.destroy();
    await until(() => !streams.size);
  });

  it('tells devices when the list of rooms changed', async () => {
    const app = await paired();
    const line = await app.line();
    app.remote.roomsChanged('new');
    await until(() => line.text.includes('event: room\ndata: {"type":"room","roomId":"new"'));
  });

  it('streams events to paired phones and ends the stream when a phone is removed', async () => {
    const app = await paired();
    await app.call(app.key, '/rooms/a');
    const line = await app.line();
    expect(line.type).toMatch(/text\/event-stream/);
    app.remote.observe({ type: 'run_start', roomId: 'a', runId: 'r', startedAt: 1, leadProvider: 'claude' });
    app.remote.observe({ type: 'command_requested', roomId: 'a', request: { id: 'c1', roomId: 'a', providerId: 'claude', command: 'npm i', cwd: '/', requestedAt: 1 } });
    app.remote.observe({ type: 'progress', roomId: 'a', providerId: 'claude', text: 'x'.repeat(2000) });
    app.remote.observe({ type: 'cost_updated', costs: {} as never });
    app.remote.observe({ type: 'run_complete', roomId: 'a', stopped: true });
    await until(() => line.text.includes('"state":"stopped"'));
    const { text } = line;
    expect(text).toContain('event: run\ndata: {"type":"run","roomId":"a","state":"started"}');
    expect(text).toContain('event: command\n');
    const live = JSON.parse(text.split('event: live\ndata: ')[1].split('\n')[0]);
    expect(live.text.length).toBeLessThanOrEqual(601);
    expect(text).not.toContain('cost');

    app.remote.removePhone(app.remote.status().phones[0].id);
    await until(() => line.ended);
    expect(line.text).toContain('event: removed');
  });
});
