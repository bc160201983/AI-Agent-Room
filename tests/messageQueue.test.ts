import { afterEach, describe, expect, it, vi } from 'vitest';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { OrchestratorEngine } from '../electron/orchestrator/orchestratorEngine';
import { buildCleanHistory } from '../electron/orchestrator/contextManager';
import { runClaudeApi, runGeminiApi } from '../electron/providers/apiAdapters';
import { SecretAndDataStore } from '../electron/services/secretStore';
import { WorkspaceService } from '../electron/services/workspaceService';
import { TerminalService } from '../electron/services/terminalService';
import type { CompletionRequest } from '../electron/providers/types';
import type { ProviderRunner } from '../electron/providers/providerRegistry';
import type { StreamEvent } from '../shared/types';
import { cleanQueues, maxQueued } from '../shared/attachments';

const dirs: string[] = [];
afterEach(() => {
  vi.unstubAllGlobals();
  for (const dir of dirs.splice(0)) fs.rmSync(dir, { recursive: true, force: true });
});
function tempDir() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'room-queue-'));
  dirs.push(dir);
  return dir;
}

function harness(complete: ProviderRunner['complete']) {
  const store = new SecretAndDataStore(path.join(tempDir(), 'data'));
  const unused = async (): Promise<never> => { throw new Error('Not expected'); };
  const provider: ProviderRunner = { complete, detectClis: unused, listOllamaModels: unused, listProviderModels: unused, testConnection: unused };
  const room = store.createRoom('Queue', null, false);
  const events: StreamEvent[] = [];
  const engine = new OrchestratorEngine(store, provider, new WorkspaceService(), new TerminalService(), e => events.push(e));
  return { store, room, events, engine };
}
const reply = (text: string) => ({ text, toolCalls: [], rawModel: 'fixture', inputTokens: 1, outputTokens: 1 });
// One step that uses a tool, so the agent comes back for another step.
const toolStep = () => ({ ...reply('Looking first'), toolCalls: [{ id: 'c1', name: 'read_file', arguments: {}, error: 'No path given' }] });
// What the engine asks an agent for. The router adds the agent's own settings.
type Asked = Parameters<ProviderRunner['complete']>[1];
const copy = (req: Asked) => ({ ...req, messages: req.messages.map(m => ({ ...m })) });
const noteEvents = (events: StreamEvent[]) => events.filter(e => e.type === 'note_read');

describe('Messages sent while an agent works', () => {
  it('reach the agent before its next step, without stopping the current one', async () => {
    let release!: () => void;
    const held = new Promise<void>(resolve => { release = resolve; });
    const requests: Asked[] = [];
    const { store, room, events, engine } = harness(async (_id, req) => {
      requests.push(copy(req));
      if (requests.length === 1) { await held; return toolStep(); }
      return reply('Renamed it to reader');
    });
    // Nothing is working yet.
    expect(engine.addNote(room.id, { id: 'early', text: 'Too early' })).toBe(false);
    const sending = engine.sendUserMessage(room.id, 'Rename the parser');
    await vi.waitFor(() => expect(requests).toHaveLength(1));
    expect(engine.addNote(room.id, { id: 'n1', text: '  Call it reader  ' })).toBe(true);
    expect(engine.addNote(room.id, { id: 'n1', text: 'Same message again' })).toBe(true);
    expect(engine.addNote(room.id, { id: 'blank', text: '   ' })).toBe(false);
    release();
    await sending;

    expect(requests).toHaveLength(2);
    const sent = requests[1].messages;
    expect(sent.at(-2)).toMatchObject({ role: 'tool', toolCallId: 'c1' });
    expect(sent.at(-1)).toMatchObject({ role: 'user', note: true });
    expect(sent.at(-1)!.content).toContain('While you were working, the user sent this message.');
    expect(sent.at(-1)!.content).toContain('Call it reader');
    expect(sent.filter(m => m.content.includes('Same message again'))).toHaveLength(0);

    const message = store.getRoom(room.id)!.messages.at(-1)!;
    expect(message.content).toContain('Renamed it to reader');
    expect(message.notes).toEqual([{ id: 'n1', text: 'Call it reader', at: expect.any(Number) }]);
    expect(noteEvents(events)).toEqual([{ type: 'note_read', roomId: room.id, messageId: message.id, noteIds: ['n1'] }]);
    // The run is over, so a new message waits in the queue instead.
    expect(engine.addNote(room.id, { id: 'late', text: 'Too late' })).toBe(false);
  });

  it('leaves a message unread when the agent finishes first, and never passes it to a later run', async () => {
    let release!: () => void;
    const held = new Promise<void>(resolve => { release = resolve; });
    const requests: Asked[] = [];
    const { store, room, events, engine } = harness(async (_id, req) => {
      requests.push(copy(req));
      if (requests.length === 1) await held;
      return reply('Answer ' + requests.length);
    });
    const first = engine.sendUserMessage(room.id, 'Quick question');
    await vi.waitFor(() => expect(requests).toHaveLength(1));
    expect(engine.addNote(room.id, { id: 'n1', text: 'Also check the tests' })).toBe(true);
    release();
    await first;
    expect(store.getRoom(room.id)!.messages.at(-1)!.notes).toBeUndefined();
    expect(noteEvents(events)).toHaveLength(0);
    // The window sends it as the next message. The engine doesn't keep a copy.
    await engine.sendUserMessage(room.id, 'Next question');
    expect(requests[1].messages.some(m => m.content.includes('Also check the tests'))).toBe(false);
  });

  it('gathers several messages into one before the next step', async () => {
    let release!: () => void;
    const held = new Promise<void>(resolve => { release = resolve; });
    const requests: Asked[] = [];
    const { store, room, engine } = harness(async (_id, req) => {
      requests.push(copy(req));
      if (requests.length === 1) { await held; return toolStep(); }
      return reply('Done');
    });
    const sending = engine.sendUserMessage(room.id, 'Refactor');
    await vi.waitFor(() => expect(requests).toHaveLength(1));
    engine.addNote(room.id, { id: 'a', text: 'Keep the old name as an alias' });
    engine.addNote(room.id, { id: 'b', text: 'And update the README' });
    release();
    await sending;
    const notes = requests[1].messages.filter(m => m.note);
    expect(notes).toHaveLength(1);
    expect(notes[0].content).toContain('the user sent these messages');
    expect(notes[0].content).toMatch(/Keep the old name as an alias\s+And update the README/);
    expect(store.getRoom(room.id)!.messages.at(-1)!.notes!.map(n => n.id)).toEqual(['a', 'b']);
  });

  it('are refused while the Council answers, which has no steps to read them between', async () => {
    let release!: () => void;
    const held = new Promise<void>(resolve => { release = resolve; });
    let calls = 0;
    const { room, engine } = harness(async (_id, req) => {
      calls++;
      if (!req.systemPrompt.includes('Council Judge')) await held;
      return reply('Council answer');
    });
    const sending = engine.sendUserMessage(room.id, 'Compare approaches', { modeOverride: 'council' });
    await vi.waitFor(() => expect(calls).toBeGreaterThan(0));
    expect(engine.addNote(room.id, { id: 'n1', text: 'Prefer the smaller change' })).toBe(false);
    release();
    await sending;
  });

  it('stay in the conversation for later messages, before the reply they shaped', () => {
    const room = harness(async () => reply('')).room;
    room.messages = [
      { id: 'u', role: 'user', content: 'Rename the parser', timestamp: 1 },
      { id: 'a', role: 'assistant', providerId: 'claude', content: 'Renamed it to reader', timestamp: 2,
        notes: [{ id: 'n1', text: 'Call it reader', at: 3 }] },
      { id: 'u2', role: 'user', content: 'Thanks. Now add tests', timestamp: 4 },
    ];
    const history = buildCleanHistory(room, 100_000, '');
    const texts = history.map(m => m.role + ': ' + m.content);
    const noteAt = texts.findIndex(t => t.includes('Call it reader'));
    expect(noteAt).toBeGreaterThan(texts.findIndex(t => t.includes('Rename the parser')));
    expect(noteAt).toBeLessThan(texts.findIndex(t => t.includes('Renamed it to reader')));
    expect(history[noteAt]).toMatchObject({ role: 'user' });
  });
});

describe('How adapters send a message from the user after tool results', () => {
  type Body = Record<string, any>;
  function api(replyBody: unknown) {
    const sent: Body[] = [];
    vi.stubGlobal('fetch', vi.fn(async (_url: string, init: RequestInit) => {
      sent.push(JSON.parse(String(init.body)));
      return new Response(JSON.stringify(replyBody), { status: 200, headers: { 'content-type': 'application/json' } });
    }));
    return sent;
  }
  function request(providerId: 'claude' | 'gemini', model: string): CompletionRequest {
    const image = path.join(tempDir(), 'shot.png');
    fs.writeFileSync(image, Buffer.from([137, 80, 78, 71, 1, 2, 3]));
    return {
      providerId, mode: 'api', model, apiKey: 'test-key', systemPrompt: 'S',
      images: [{ path: image, mime: 'image/png' }] as CompletionRequest['images'],
      messages: [
        { role: 'user', content: 'Fix what the screenshot shows' },
        { role: 'assistant', content: 'Looking', toolCalls: [{ id: 'c1', name: 'read_file', arguments: { path: 'a.ts' },
          ...(providerId === 'gemini' && { gemini: { id: 'c1' } }) }] },
        { role: 'tool', toolCallId: 'c1', toolName: 'read_file', content: 'file text' },
        { role: 'user', content: 'The user says: use tabs', note: true },
      ],
    };
  }

  it('Claude gets it in the same turn as the results, and the images stay on the request', async () => {
    const sent = api({ content: [{ type: 'text', text: 'OK' }], stop_reason: 'end_turn' });
    await runClaudeApi(request('claude', 'claude-opus-5-6'));
    const messages = sent[0].messages as Body[];
    expect(messages.map(m => m.role)).toEqual(['user', 'assistant', 'user']);
    expect(messages[0].content.map((b: Body) => b.type)).toEqual(['image', 'text']);
    expect(messages[2].content.map((b: Body) => b.type)).toEqual(['tool_result', 'text']);
    expect(messages[2].content[1].text).toBe('The user says: use tabs');
  });

  it('Gemini gets it in the same turn as the results, and the images stay on the request', async () => {
    const sent = api({ candidates: [{ content: { parts: [{ text: 'OK' }] }, finishReason: 'STOP' }] });
    await runGeminiApi(request('gemini', 'gemini-3.8-flash'));
    const contents = sent[0].contents as Body[];
    expect(contents.map(c => c.role)).toEqual(['user', 'model', 'user']);
    expect(contents[0].parts.some((p: Body) => p.inlineData)).toBe(true);
    expect(contents[2].parts.map((p: Body) => Object.keys(p)[0])).toEqual(['functionResponse', 'text']);
    expect(contents[2].parts.some((p: Body) => p.inlineData)).toBe(false);
  });
});

describe('Saved waiting messages', () => {
  const file = (kind: 'text' | 'image', extra: object = {}) => kind === 'text'
    ? { name: 'notes.md', size: 5, data: 'hello', kind, truncated: false, ...extra }
    : { name: 'shot.png', size: 3, data: 'iVBO', kind, mime: 'image/png', ...extra };

  it('keep their text and files, and drop anything damaged', () => {
    const queues = cleanQueues({
      room1: [
        { id: 'a', text: 'First', files: [] },
        { id: 'b', text: '', files: [file('text'), file('image'), file('image', { mime: 'image/gif' }), { name: 'x' }] },
        { id: 'c', text: '   ', files: [] },
        { text: 'No id', files: [] },
        'not a message',
      ],
      room2: 'not a list',
      room3: [],
    });
    expect(Object.keys(queues)).toEqual(['room1']);
    expect(queues.room1.map(q => q.id)).toEqual(['a', 'b']);
    expect(queues.room1[1].files).toEqual([file('text'), file('image')]);
    expect(cleanQueues(null)).toEqual({});
    expect(cleanQueues([])).toEqual({});
    const many = Array.from({ length: maxQueued + 5 }, (_, i) => ({ id: String(i), text: 'm' + i, files: [] }));
    expect(cleanQueues({ room1: many }).room1).toHaveLength(maxQueued);
  });

  it('are saved apart from the room, survive a restart and forget rooms that are gone', () => {
    const dir = path.join(tempDir(), 'data');
    const store = new SecretAndDataStore(dir);
    const room = store.createRoom('Queue', null, false);
    const other = store.createRoom('Other', null, false);
    expect(store.getQueues()).toEqual({});
    const saved = store.saveQueues({
      [room.id]: [{ id: 'a', text: 'Check the tests', files: [file('image')] }],
      [other.id]: [{ id: 'b', text: 'Later', files: [] }],
      missing: [{ id: 'c', text: 'For a room that was never made', files: [] }],
    });
    expect(Object.keys(saved).sort()).toEqual([room.id, other.id].sort());
    expect(JSON.stringify(store.getRoom(room.id))).not.toContain('Check the tests');

    const reopened = new SecretAndDataStore(dir);
    expect(reopened.getQueues()[room.id]).toEqual([{ id: 'a', text: 'Check the tests', files: [file('image')] }]);
    reopened.deleteRoom(other.id);
    expect(Object.keys(reopened.getQueues())).toEqual([room.id]);
    expect(reopened.saveQueues({})).toEqual({});
    expect(new SecretAndDataStore(dir).getQueues()).toEqual({});
  });
});
