import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { createDefaultSettings } from '../shared/pricing';
import type { AppNotification, AppSettings, Room, RoomMessage, StreamEvent } from '../shared/types';
import { OrchestratorEngine } from '../electron/orchestrator/orchestratorEngine';
import { sideAgent } from '../electron/orchestrator/sideChat';
import { NotificationCenter } from '../electron/services/notificationCenter';
import { SecretAndDataStore } from '../electron/services/secretStore';
import { TerminalService } from '../electron/services/terminalService';
import { WorkspaceService } from '../electron/services/workspaceService';
import { insideProject } from '../electron/services/editors';

const dirs: string[] = [];
afterEach(() => { vi.restoreAllMocks(); for (const dir of dirs.splice(0)) fs.rmSync(dir, { recursive: true, force: true }); });
function folder() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'room-features-'));
  dirs.push(dir);
  return dir;
}
let ids = 0;
const message = (role: RoomMessage['role'], content: string, extra: Partial<RoomMessage> = {}): RoomMessage =>
  ({ id: 'm' + ++ids, role, content, timestamp: Date.now(), ...extra } as RoomMessage);

function center(options: { away?: boolean; settings?: Partial<AppSettings>; rooms?: Room[] } = {}) {
  const dir = folder();
  const toasts: Array<{ item: AppNotification; sound: boolean }> = [];
  const events: StreamEvent[] = [];
  let attention = 0;
  const state = { away: options.away ?? false };
  const settings = { ...createDefaultSettings(), ...options.settings };
  const deps = {
    dataDir: dir, settings: () => settings, room: (id: string) => options.rooms?.find(r => r.id === id),
    away: () => state.away, toast: (item: AppNotification, sound: boolean) => toasts.push({ item, sound }),
    attention: () => { attention++; }, emit: (e: StreamEvent) => events.push(e),
  };
  return { make: () => new NotificationCenter(deps), toasts, events, state, dir, attention: () => attention };
}

describe('Notifications', () => {
  const room = { id: 'r1', name: 'Payments', messages: [message('user', 'Fix it'), message('assistant', 'Fixed the **rounding** bug in `pay.ts`.', { providerId: 'claude' })] } as Room;

  it('keeps alerts for rooms you are not looking at, newest first, and across restarts', () => {
    const c = center({ rooms: [room] });
    const alerts = c.make();
    alerts.setVisible('r1');
    alerts.observe({ type: 'run_complete', roomId: 'r1' });
    expect(alerts.list()).toEqual([]);
    alerts.setVisible('other');
    alerts.observe({ type: 'run_complete', roomId: 'r1' });
    alerts.observe({ type: 'command_requested', roomId: 'r1', request: { id: 'c', roomId: 'r1', providerId: 'chatgpt', command: 'npm test', cwd: '.', requestedAt: 1 } });
    const [approval, finished] = alerts.list();
    expect(approval).toMatchObject({ kind: 'approval', title: 'ChatGPT wants to run a command', body: 'Payments: npm test', read: false });
    expect(finished).toMatchObject({ kind: 'finished', title: 'Claude replied in Payments', body: 'Fixed the rounding bug in pay.ts.', roomId: 'r1' });
    expect(c.toasts).toEqual([]);
    expect(c.events.at(-1)).toMatchObject({ type: 'notifications' });
    expect(c.make().list()).toHaveLength(2);
    expect(alerts.markRead().every(item => item.read)).toBe(true);
    expect(alerts.clear(approval.id)).toHaveLength(1);
    expect(alerts.clear()).toEqual([]);
    expect(c.make().list()).toEqual([]);
  });

  it('shows desktop alerts only while you are away, with sound only when chosen', () => {
    const c = center({ away: true, rooms: [room], settings: { notifications: { ...createDefaultSettings().notifications, sound: true } } });
    const alerts = c.make();
    alerts.setVisible('r1');
    alerts.observe({ type: 'command_requested', roomId: 'r1', request: { id: 'c', roomId: 'r1', providerId: 'claude', command: 'ls', cwd: '.', requestedAt: 1 } });
    alerts.observe({ type: 'run_error', roomId: 'r1', error: 'Rate limited' });
    // A failed run doesn't also say it finished.
    alerts.observe({ type: 'run_complete', roomId: 'r1' });
    alerts.observe({ type: 'run_complete', roomId: 'r1', stopped: true });
    expect(c.toasts.map(t => [t.item.kind, t.sound])).toEqual([['approval', true], ['failed', false]]);
    expect(c.attention()).toBe(1);
    expect(alerts.list().map(a => a.title)).toEqual(['Payments stopped with an error', 'Claude wants to run a command']);
  });

  it('follows the settings for each kind of alert', () => {
    const base = createDefaultSettings().notifications;
    const off = center({ away: true, rooms: [room], settings: { notifications: { ...base, desktop: false, kinds: { ...base.kinds, finished: false } } } });
    const alerts = off.make();
    alerts.observe({ type: 'run_complete', roomId: 'r1' });
    alerts.observe({ type: 'run_error', roomId: 'r1', error: 'x' });
    expect(alerts.list().map(a => a.kind)).toEqual(['failed']);
    expect(off.toasts).toEqual([]);
    const none = center({ settings: { notifications: { ...base, enabled: false } } }).make();
    expect(none.add({ kind: 'update', title: 'Codex CLI 0.179.0 is available', body: '' })).toBeUndefined();
  });

  it('ignores a damaged notifications file', () => {
    const c = center();
    fs.writeFileSync(path.join(c.dir, 'notifications.json'), '{not json');
    expect(c.make().list()).toEqual([]);
  });
});

describe('Forks and the archive', () => {
  it('copies a room up to a reply without touching the original', () => {
    const store = new SecretAndDataStore(folder());
    const root = folder();
    const source = store.createRoom('Payments', root, false);
    const one = message('user', 'First'), two = message('assistant', 'Plan A', { providerId: 'claude' }), three = message('user', 'Go on'), four = message('assistant', 'Done', { providerId: 'claude' });
    store.saveRoom({ ...source, messages: [one, two, three, four], memory: { ...source.memory, goal: 'Fix rounding' }, testCommand: 'npm test', leadProvider: 'chatgpt' });
    const fork = store.forkRoom(source.id, two.id);
    expect(fork).toMatchObject({ name: 'Fork of Payments', workspacePath: root, leadProvider: 'chatgpt', testCommand: 'npm test',
      forkedFrom: { roomId: source.id, name: 'Payments', messageId: two.id, messageCount: 2 } });
    expect(fork.id).not.toBe(source.id);
    expect(fork.messages.map(m => m.content)).toEqual(['First', 'Plan A']);
    expect(fork.memory.goal).toBe('Fix rounding');
    expect(fork.diffProposals).toEqual([]);
    expect(store.getRoom(source.id)!.messages).toHaveLength(4);
    expect(store.getRoom(fork.id)!.forkedFrom!.name).toBe('Payments');
    // A fork of a fork is named after the original.
    expect(store.forkRoom(fork.id, two.id).name).toBe('Fork 2 of Payments');
    expect(store.forkRoom(source.id, four.id).name).toBe('Fork 3 of Payments');
    expect(() => store.forkRoom(source.id, 'missing')).toThrow('no longer in the room');
  });

  it('does not fork workstreams', () => {
    const store = new SecretAndDataStore(folder());
    const stream = store.createWorkstream({ name: 'S', template: 'general', goal: 'g', workspacePath: folder(), autonomy: 'low',
      orchestrator: { providerId: 'claude', model: 'x', reasoningEffort: 'default' }, agent: { providerId: 'chatgpt', model: 'y', reasoningEffort: 'default' } });
    expect(() => store.forkRoom(stream.id, 'any')).toThrow('Workstreams can’t be forked');
  });

  it('deletes only archived rooms, permanently', () => {
    const store = new SecretAndDataStore(folder());
    const keep = store.createRoom('Keep', null, false);
    const gone = store.createRoom('Gone', null, false);
    store.deleteRoom(gone.id);
    expect(store.archivedRooms().map(r => r.name)).toEqual(['Gone']);
    store.purgeArchived(gone.id);
    expect(store.archivedRooms()).toEqual([]);
    expect(() => store.restoreRoom(gone.id)).toThrow();
    expect(() => store.purgeArchived(keep.id)).toThrow('no longer in the archive');
    expect(store.getRoom(keep.id)!.name).toBe('Keep');
  });
});

describe('Side chat in ordinary rooms', () => {
  function engine(answer: (prompt: string, question: string) => string | Promise<string>) {
    const store = new SecretAndDataStore(folder());
    const events: StreamEvent[] = [];
    const settings = store.getSettings();
    store.saveSettings({ ...settings, providers: { ...settings.providers, ollama: { ...settings.providers.ollama, enabled: true } } });
    const seen: string[] = [];
    const run = new OrchestratorEngine(store, {
      complete: async (provider, req) => {
        seen.push(provider);
        return { text: await answer(req.systemPrompt, req.messages.at(-1)!.content as string), toolCalls: [], inputTokens: 1, outputTokens: 1, rawModel: '' };
      },
      detectClis: async () => { throw new Error('unused'); }, listOllamaModels: async () => [], listProviderModels: async () => [], testConnection: async () => { throw new Error('unused'); },
    }, new WorkspaceService(), new TerminalService(), e => events.push(e));
    const room = store.createRoom('Chat', null, false);
    store.saveRoom({ ...room, leadProvider: 'ollama', messages: [message('user', 'Make a plan'), message('assistant', 'Step one: rename the table.', { providerId: 'ollama' })] });
    return { store, run, room, events, seen };
  }

  it('answers beside the chat using the room’s lead agent and keeps the main chat unchanged', async () => {
    const s = engine((prompt, question) => {
      expect(prompt).toContain('in a side chat');
      expect(prompt).toContain('Step one: rename the table.');
      return 'You asked: ' + question;
    });
    const updated = await s.run.askSide(s.room.id, 'What is step one?');
    expect(updated.side!.map(m => [m.role, m.content])).toEqual([['user', 'What is step one?'], ['assistant', 'You asked: What is step one?']]);
    expect(updated.messages).toHaveLength(2);
    expect(s.seen).toEqual(['ollama']);
    expect(s.events.filter(e => e.type === 'room_updated')).toHaveLength(2);
    // The side chat survives a reload.
    expect(s.store.getRoom(s.room.id)!.side).toHaveLength(2);
  });

  it('can be stopped', async () => {
    let started!: () => void;
    const begun = new Promise<void>(resolve => { started = resolve; });
    const s = engine(() => { started(); return new Promise<string>(() => undefined); });
    const asking = s.run.askSide(s.room.id, 'Slow question');
    await begun;
    expect(s.run.stopSide(s.room.id)).toBe(true);
    const done = await asking;
    expect(done.side!.at(-1)!.content).toBe('Stopped before an answer arrived.');
    expect(s.run.stopSide(s.room.id)).toBe(false);
  });

  it('falls back to the first connected agent', () => {
    const settings = createDefaultSettings();
    const room = { leadProvider: 'openrouter' } as Room;
    const team = { ...settings, providers: { ...settings.providers, openrouter: { ...settings.providers.openrouter, enabled: false } } };
    expect(sideAgent(room, team)).toBe(Object.values(team.providers).filter(p => p.enabled).sort((a, b) => a.fallbackPriority - b.fallbackPriority)[0]?.id);
  });
});

describe('Opening project files in an editor', () => {
  it('only opens paths inside the project', () => {
    const root = folder();
    fs.writeFileSync(path.join(root, 'a.ts'), '');
    expect(insideProject(root, 'a.ts')).toBe(path.join(root, 'a.ts'));
    expect(insideProject(root)).toBe(path.resolve(root));
    expect(() => insideProject(root, '../outside.ts')).toThrow('outside the open project');
    expect(() => insideProject(root, path.join(os.tmpdir(), 'x'))).toThrow('outside the open project');
    expect(() => insideProject(root, 'missing.ts')).toThrow('no longer exists');
  });
});
