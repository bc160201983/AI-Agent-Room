import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { OrchestratorEngine } from '../electron/orchestrator/orchestratorEngine';
import { WAITS } from '../electron/orchestrator/patience';
import { RUN, splitEnding } from '../electron/orchestrator/workstream';
import { CLI_TIMES, cliFailure, runCliProvider } from '../electron/providers/cliAdapters';
import { ProviderError, type CompletionRequest, type ParsedToolCall } from '../electron/providers/types';
import { SecretAndDataStore } from '../electron/services/secretStore';
import { TerminalService } from '../electron/services/terminalService';
import { WorkspaceService } from '../electron/services/workspaceService';
import type { AgentChoice, ProviderId, StreamEvent, WorkstreamSetup } from '../shared/types';

const waits = structuredClone(WAITS), times = { ...CLI_TIMES }, limits = { ...RUN };
const dirs: string[] = [];
beforeEach(() => { Object.assign(WAITS, { limit: [20], outage: [10, 20], other: [10, 10, 10], look: 5 }); });
afterEach(() => {
  Object.assign(WAITS, structuredClone(waits));
  Object.assign(CLI_TIMES, times);
  Object.assign(RUN, limits);
  vi.restoreAllMocks();
  for (const dir of dirs.splice(0)) fs.rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
});
function folder() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'room-runs-'));
  dirs.push(dir);
  return dir;
}

let ids = 0;
const call = (name: string, args: Record<string, unknown> = {}): ParsedToolCall => ({ id: 'r' + ++ids, name, arguments: args });
const reply = (text: string, ...toolCalls: ParsedToolCall[]) => ({ text, toolCalls, inputTokens: 1, outputTokens: 1, rawModel: '' });
type Req = Omit<CompletionRequest, 'providerId' | 'mode' | 'model'>;
type Script = (req: Req, round: number, provider: ProviderId) => ReturnType<typeof reply> | Promise<ReturnType<typeof reply>>;
const choice = (providerId: ProviderId, model = 'default'): AgentChoice => ({ providerId, model, reasoningEffort: 'default' });
const last = (req: Req) => req.messages.at(-1)!.content;
const add = (tasks: string) => call('add_tasks', { tasks });
const run = (task: number) => call('run_task', { task, instructions: 'Go' });
const ends = { goal: '<<<RUN_ENDS: goal met>>>', user: '<<<RUN_ENDS: needs user>>>', asked: '<<<RUN_ENDS: user asked>>>' };
const limit = () => new ProviderError("Claude CLI failed: You've hit your session limit · resets 3am", { retryable: true, isRateLimit: true });

function setup(orchestrator: Script, agent: Script, { summary = () => reply('Not summarized'), ...options }: Partial<WorkstreamSetup> & { summary?: Script } = {}) {
  const store = new SecretAndDataStore(folder());
  const root = folder();
  fs.writeFileSync(path.join(root, 'a.ts'), 'one\n');
  const calls: { part: string; provider: ProviderId; model: string }[] = [];
  const counts: Record<string, number> = {};
  const events: StreamEvent[] = [];
  const unused = async (): Promise<never> => { throw new Error('Not expected'); };
  const engine = new OrchestratorEngine(store, {
    complete: async (provider, req, cfg) => {
      const part = req.systemPrompt.includes('You are the ORCHESTRATOR') ? 'orchestrator' : req.systemPrompt.startsWith('Distill') ? 'summary' : 'agent';
      calls.push({ part, provider, model: cfg!.model });
      const round = counts[part] = (counts[part] ?? 0) + 1;
      return { orchestrator, agent, summary }[part](req, round, provider);
    },
    detectClis: unused, listOllamaModels: unused, listProviderModels: unused, testConnection: unused,
  }, new WorkspaceService(), new TerminalService(), e => events.push(e));
  const room = store.createWorkstream({ name: 'Runs', template: 'general', goal: 'Reach 60 FPS', workspacePath: root, autonomy: 'full',
    orchestrator: choice('gemini'), agent: choice('chatgpt'), ...options });
  const current = () => store.getRoom(room.id)!;
  return { store, engine, events, calls, room, current, tasks: () => current().workstream!.tasks,
    start: (text = 'Start') => engine.sendUserMessage(room.id, text),
    parts: (part: string) => calls.filter(c => c.part === part).map(c => c.provider),
    steps: () => current().messages.flatMap(m => m.steps ?? []) };
}

it('shows the orchestrator and its agents the pictures they open, and the files the user named', async () => {
  const place = folder();
  const notes = path.join(place, 'notes.md'), shot = path.join(place, 'shot.png');
  fs.writeFileSync(notes, 'Earlier findings');
  fs.writeFileSync(shot, Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), Buffer.alloc(30, 1)]));
  const got: Record<string, CompletionRequest['messages']> = {};
  const look = (req: Req, part: string, ...then: ParsedToolCall[]) => {
    const results = req.messages.filter(m => m.role === 'tool' && m.toolName === 'read_file');
    if (results.length) got[part] ??= results;
    return results.length ? undefined : reply('', call('read_file', { path: notes }), call('read_file', { path: shot }), call('read_file', { path: path.join(place, 'other.md') }), ...then);
  };
  const s = setup((req, round) => look(req, 'orchestrator', add('One')) ?? (round === 2 ? reply('', run(1)) : reply('Done.\n' + ends.goal)),
    req => look(req, 'agent') ?? reply('Looked.'), { goal: 'Read ' + notes + ' and look at `' + shot + '`.' });
  fs.writeFileSync(path.join(place, 'other.md'), 'Never named');
  await s.start();
  for (const part of ['orchestrator', 'agent']) {
    expect(got[part].map(m => m.content)).toEqual(['Earlier findings', expect.stringContaining('is attached to this result'), expect.stringContaining('outside the project folder')]);
    expect(got[part].map(m => m.image?.mime)).toEqual([undefined, 'image/png', undefined]);
  }
  expect(s.steps().filter(step => step.target === shot).map(step => step.detail)).toEqual(['Picture · 1 KB', 'Picture · 1 KB']);
});

describe('A run goes on until the goal is met', () => {
  it('has no limit on steps while agents finish their turns', async () => {
    expect(RUN.stepsWithoutWork).toBe(80);
    RUN.stepsWithoutWork = 8;
    const total = 25;
    const s = setup((_req, round) => round === 1 ? reply('', add('One')) : round <= total ? reply('', run(1)) : reply('All done.\n' + ends.goal), () => reply('Did a part.'));
    const room = await s.start();
    expect(s.parts('orchestrator')).toHaveLength(total + 1);
    expect(s.parts('agent')).toHaveLength(total - 1);
    expect(room.messages.at(-1)).toMatchObject({ content: 'All done.' });
    expect(room.messages.some(m => m.stepLimit)).toBe(false);
  });

  it('stops an orchestrator that goes in circles, after telling it once', async () => {
    RUN.stepsWithoutWork = 10;
    const seen: { told: string; tools: boolean; system: string }[] = [];
    const s = setup((req, round) => {
      seen.push({ told: last(req), tools: !!req.tools, system: req.systemPrompt });
      return req.tools ? reply('', call('list_files', { offset: round })) : reply('Nothing got done.');
    }, () => reply(''));
    const room = await s.start();
    expect(seen).toHaveLength(10);
    expect(seen.filter(x => x.told.includes('No agent has finished a turn in the last 5 steps'))).toHaveLength(1);
    expect(seen.at(-1)).toMatchObject({ tools: false, system: expect.stringContaining('because no agent has finished a turn in the last 10 steps') });
    expect(room.messages.at(-1)).toMatchObject({ content: 'Nothing got done.', stepLimit: 10, circling: true });
  });

  it('does not count agents that cannot run at all as work', async () => {
    RUN.stepsWithoutWork = 10;
    const s = setup((req, round) => round === 1 ? reply('', add('One')) : req.tools ? reply('', run(1)) : reply('The agent never ran.'),
      () => { throw new Error('Not signed in'); });
    const room = await s.start();
    expect(s.parts('orchestrator')).toHaveLength(10);
    expect(room.messages.at(-1)).toMatchObject({ circling: true });
  });

  it('checks the goal once the list is finished, and goes on with what is missing', async () => {
    const told: string[] = [];
    const s = setup((req, round) => {
      told.push(last(req));
      if (round === 1) return reply('', add('Reach 30 FPS'), run(1));
      if (round === 2) return reply('30 FPS is reached.');
      if (round === 3) return reply('', add('Reach 60 FPS'), run(2));
      return reply(round === 4 ? '60 FPS is reached and measured.' : ends.goal);
    }, () => reply('Measured.'));
    const room = await s.start();
    expect(told[2]).toContain('the run only ends when the goal is met');
    expect(told[4]).toContain('the run only ends when the goal is met');
    expect(told).toHaveLength(5);
    expect(s.tasks().map(t => t.status)).toEqual(['done', 'done']);
    // Its report stays as it wrote it. The line that ends the run is only for the app.
    expect(room.messages.at(-1)!.content).toBe('60 FPS is reached and measured.');
    expect(JSON.stringify(room.messages)).not.toContain('RUN_ENDS');
  });

  it('answers “Shall I continue?” by itself, and goes on after an announcement', async () => {
    const told: string[] = [];
    const s = setup((req, round) => {
      told.push(last(req));
      return [reply('', add('One\nTwo\nThree'), run(1)), reply('One is done. Shall I continue with TASK-2?'), reply('', run(2)),
        reply('Next I will start TASK-3.'), reply('TASK-3 is next.'), reply('', run(3))][round - 1] ?? reply('Everything is checked. ' + ends.goal);
    }, () => reply('Did it.'));
    await s.start();
    expect(told[2]).toContain('still to do: TASK-2, TASK-3');
    expect(told[2]).toContain('You don’t need permission to continue.');
    expect(told).toHaveLength(7);
    expect(s.tasks().map(t => t.status)).toEqual(['done', 'done', 'done']);
  });

  it('does the other tasks before it waits for the user, and does not take “goal met” with tasks left', async () => {
    const told: string[] = [];
    const s = setup((req, round) => {
      told.push(last(req));
      return [reply('', add('One\nTwo')), reply('I need the disc for TASK-1. ' + ends.user), reply('', run(2)),
        reply('Goal met. ' + ends.goal), reply('Please insert the disc. ' + ends.user)][round - 1];
    }, () => reply('Did it.'));
    const room = await s.start();
    expect(told[2]).toContain('If one has to wait for the user, do the others first.');
    expect(told[4]).toContain('still to do: TASK-1.');
    expect(told).toHaveLength(5);
    expect(room.messages.at(-1)!.content).toContain('Please insert the disc.');
  });

  it('tries blocked tasks another way before it ends', async () => {
    let told = '';
    const s = setup((req, round) => {
      if (round === 3) told = last(req);
      return [reply('', add('One'), run(1)), reply('It cannot be done. ' + ends.goal), reply('', run(1))][round - 1] ?? reply('It works now. ' + ends.goal);
    }, (_req, round) => { if (round === 1) throw new Error('Crashed'); return reply('Did it.'); });
    await s.start();
    expect(told).toContain('These tasks are blocked: TASK-1.');
    expect(s.tasks()[0].status).toBe('done');
  });

  it('answers a question about finished work without going on', async () => {
    const s = setup((_req, round) => round === 1 ? reply('', add('One'), run(1)) : round === 2 ? reply('Done. ' + ends.goal) : reply('It took one task.'), () => reply('Did it.'));
    await s.start();
    await s.start('How long did it take?');
    expect(s.parts('orchestrator')).toHaveLength(3);
  });

  it('stops for the user’s message, and otherwise goes on after reading it', async () => {
    for (const [note, answer, status] of [['Stop now.', ends.asked, 'todo'], ['Use small commits.', '', 'done']] as const) {
      const told: string[] = [];
      let s!: ReturnType<typeof setup>;
      s = setup((req, round) => {
        told.push(last(req));
        if (round === 1) return reply('', add('One\nTwo'), run(1));
        if (round === 2) return reply('Understood.');
        return round === 3 ? answer ? reply(answer) : reply('', run(2)) : reply('Done. ' + ends.goal);
      }, (_req, round) => { if (round === 1) s.engine.addNote(s.room.id, { id: 'n', text: note }); return reply('Did it.'); });
      await s.start();
      expect(told[1]).toContain('and end with ' + ends.asked);
      expect(told[2]).toContain('Did you stop because of the user’s message?');
      expect(told[2]).not.toContain('permission');
      expect(s.tasks()[1].status).toBe(status);
    }
  });

  it('suggests another way for a task that takes many turns', async () => {
    const told: string[] = [];
    const s = setup((req, round) => { told.push(last(req)); return round === 1 ? reply('', add('One')) : round < 7 ? reply('', run(1)) : reply('Stopped. ' + ends.asked); },
      (req, round) => req.tools ? reply('', call('list_files', { offset: round })) : reply('Half done.'));
    s.store.saveSettings({ ...s.store.getSettings(), maxToolSteps: 2 });
    await s.start();
    expect(told.map(t => /TASK-1 has had (\d) turns/.exec(t)?.[1])).toEqual([undefined, undefined, undefined, undefined, undefined, '4', '5']);
  });

  it('reads how a run ends', () => {
    expect(splitEnding('Done.\n\n`<<<RUN_ENDS: goal met>>>`')).toEqual({ words: 'Done.', why: 'goal met' });
    expect(splitEnding('<<<run_ends: Needs User (disc)>>>')).toEqual({ words: '', why: 'needs user' });
    expect(splitEnding('The run ends when the goal is met.')).toEqual({ words: 'The run ends when the goal is met.', why: undefined });
  });
});

describe('Limits and outages', () => {
  it('make the orchestrator wait and carry on, with one line that says so', async () => {
    let failures = 0;
    const s = setup((_req, round) => {
      if (round === 1) return reply('', add('One'), run(1));
      if (failures++ < 4) throw limit();
      return reply('Done. ' + ends.goal);
    }, () => reply('Did it.'), { orchestrator: choice('claude'), agent: choice('claude') });
    const room = await s.start();
    expect(room.messages.at(-1)!.content).toBe('Done.');
    expect(s.steps().filter(x => x.kind === 'consult')).toMatchObject([
      { target: 'Claude again when its limit resets', state: 'done', detail: 'Answering again' }]);
    const shown = s.events.flatMap(e => e.type === 'work_step' && e.step.state === 'running' && e.step.detail ? [e.step.detail] : []);
    expect(shown[0]).toMatch(/^Next try at .+ · Claude CLI failed: You've hit your session limit · resets 3am$/);
    expect(s.events.some(e => e.type === 'run_error')).toBe(false);
  });

  it('let another agent on the team stand in, never one outside it', async () => {
    const s = setup((_req, round, provider) => {
      if (provider === 'gemini') throw limit();
      return round <= 2 ? reply('', add('One'), run(1)) : reply('Done. ' + ends.goal);
    }, (_req, _round, provider) => { if (provider === 'chatgpt') throw limit(); return reply('Did it.'); },
    { agent: choice('chatgpt', 'gpt-x'), agents: [choice('chatgpt', 'gpt-x'), choice('claude', 'opus-x')] });
    const settings = s.store.getSettings();
    for (const id of ['openrouter', 'ollama'] as const) Object.assign(settings.providers[id], { enabled: true });
    s.store.saveSettings(settings);
    await s.start();
    expect(new Set(s.calls.map(c => c.provider))).toEqual(new Set(['gemini', 'chatgpt', 'claude']));
    // The stand-in uses the model chosen for it in this workstream, and the report names it.
    expect(s.calls.filter(c => c.part === 'agent').at(-1)).toMatchObject({ provider: 'claude', model: 'opus-x' });
    expect(s.current().messages.find(m => m.workstream?.by === 'agent')).toMatchObject({ providerId: 'claude', content: 'Did it.' });
    expect(s.tasks()[0].status).toBe('done');
  });

  it('keep a task’s work so far while its agent waits', async () => {
    let after: string[] = [];
    const s = setup((_req, round) => round === 1 ? reply('', add('One'), run(1)) : reply('Done. ' + ends.goal), (req, round) => {
      if (round === 1) return reply('Reading.', call('read_file', { path: 'a.ts' }));
      if (round === 2) throw limit();
      after = req.messages.map(m => m.content);
      return reply('Did it.');
    });
    await s.start();
    expect(after.join('\n')).toContain('one');
    expect(s.tasks()[0]).toMatchObject({ status: 'done', result: 'Did it.' });
  });

  it('end the wait when the user picks another orchestrator or agent', async () => {
    WAITS.limit = [60_000];
    const pick = (s: ReturnType<typeof setup>) => setTimeout(() => s.store.patchRoom(s.room.id, { workstream: {
      orchestrator: choice('claude'), agent: choice('claude'), agents: [choice('claude')] } }), 30);
    const s: ReturnType<typeof setup> = setup((_req, round, provider) => {
      if (provider === 'claude') return reply('Taking over.');
      if (round === 1) pick(s);
      throw limit();
    }, () => reply(''));
    const room = await s.start();
    expect(room.messages.at(-1)).toMatchObject({ providerId: 'claude', content: 'Taking over.' });
    expect(s.steps().find(x => x.kind === 'consult')).toMatchObject({ state: 'stopped' });

    let told = '';
    const t: ReturnType<typeof setup> = setup((req, round) => {
      if (round === 2) told = req.messages.map(m => m.content).join('\n');
      return round === 1 ? reply('', add('One'), run(1)) : round === 2 ? reply('', run(1)) : reply('Done. ' + ends.goal);
    }, (_req, _round, provider) => { if (provider === 'chatgpt') { pick(t); throw limit(); } return reply('Did it.'); });
    await t.start();
    expect(told).toContain('TASK-1 failed');
    expect(t.parts('agent')).toEqual(['chatgpt', 'claude']);
    expect(t.tasks()[0].status).toBe('done');
  }, 10_000);

  it('can be stopped while they wait', async () => {
    WAITS.limit = [60_000];
    const s = setup(() => { throw limit(); }, () => reply(''), { orchestrator: choice('claude'), agent: choice('claude') });
    const running = s.start();
    await vi.waitFor(() => expect(s.events.some(e => e.type === 'work_step' && e.step.kind === 'consult')).toBe(true));
    s.engine.abortRoom(s.room.id);
    await running;
    expect(s.steps().at(-1)).toMatchObject({ kind: 'consult', state: 'stopped' });
    await new Promise(resolve => setTimeout(resolve, 50));
    expect(s.calls).toHaveLength(1);
  });

  it('do not hide errors that stay, or that keep coming back', async () => {
    const run = async (error: () => Error) => {
      const s = setup(() => { throw error(); }, () => reply(''), { orchestrator: choice('claude'), agent: choice('claude') });
      const room = await s.start();
      return { calls: s.calls.length, content: room.messages.at(-1)!.content };
    };
    expect(await run(() => new ProviderError('Please run /login', { retryable: false }))).toMatchObject({ calls: 1, content: expect.stringContaining('/login') });
    expect(await run(() => new ProviderError('Claude CLI timed out.', { retryable: true }))).toMatchObject({ calls: 4, content: expect.stringContaining('timed out') });
  });

  it('pass over a stand-in that cannot run, and report the first problem', async () => {
    const s = setup((_req, _round, provider) => {
      throw provider === 'gemini' ? new ProviderError('Gemini is slow today', { retryable: true }) : new Error('Claude is not installed');
    }, () => reply(''), { agent: choice('claude') });
    const room = await s.start();
    expect(room.messages.at(-1)!.content).toContain('Gemini is slow today');
    expect(s.parts('orchestrator').slice(0, 3)).toEqual(['gemini', 'claude', 'gemini']);
  });

  it('are told apart from errors that stay', () => {
    const kind = (text: string) => { const f = cliFailure(text); return f.isRateLimit ? 'limit' : f.isOutage ? 'outage' : f.retryable ? 'other' : 'stays'; };
    expect(["You've hit your session limit · resets 3am", "You've hit your usage limit. Upgrade to Pro, or try again in 3 hours.", 'Claude AI usage limit reached|1798', 'API Error: 429', 'Quota exceeded'].map(kind))
      .toEqual(Array(5).fill('limit'));
    expect(['API Error: 529 {"type":"overloaded_error"}', 'API Error: Connection error.', 'stream disconnected before completion', 'getaddrinfo ENOTFOUND api.example.com', 'API Error: 500'].map(kind))
      .toEqual(Array(5).fill('outage'));
    expect(['The CLI response ended early.', 'Request timed out', 'You exceeded your current quota: insufficient_quota'].map(kind)).toEqual(Array(3).fill('other'));
    expect(['Please run /login', "unknown option '--foo'", 'The model is not supported when using Codex', 'Read 500 lines', 'This exceeds the context limit'].map(kind)).toEqual(Array(5).fill('stays'));
  });
});

describe('The chat of a long run', () => {
  // About 1,200 tokens each, so the default budget of 16,000 gets crowded after some ten reports.
  const report = (round: number) => 'Report ' + round + '. ' + 'measured '.repeat(530);
  const works = (total: number): Script => (_req, round) => round === 1 ? reply('', add('One')) : round <= total ? reply('', run(1)) : reply('All done.\n' + ends.goal);
  const markers = (room: { messages: { compactionMarker?: unknown }[] }) => room.messages.filter(m => m.compactionMarker).length;
  const settled = () => new Promise(resolve => setTimeout(resolve, 5));

  it('is summarized by itself while the agents keep working', async () => {
    let highest = 0;
    const seen: number[] = [];
    const s = setup(async (req, round, provider) => {
      await settled();
      highest = Math.max(highest, s.engine.getContextHealth(s.room.id).ratio);
      seen.push(req.messages.length);
      // Its own instructions stay the same, so nothing it knows is lost or sent twice.
      expect(req.systemPrompt).not.toContain('Summary ');
      return works(31)(req, round, provider);
    }, (_req, round) => reply(report(round)), { summary: (req, round) => {
      expect(last(req)).toContain('[CHATGPT]: Report');
      if (round > 1) expect(last(req)).toContain('Existing Brief:\nSummary ' + (round - 1));
      return reply('Summary ' + round);
    } });
    const room = await s.start();
    const summaries = s.parts('summary').length;
    expect(s.parts('agent').length).toBe(30);
    expect(room.messages.at(-1)!.content).toBe('All done.');
    expect(summaries).toBeGreaterThan(2);
    expect(summaries).toBeLessThan(8);
    expect(markers(room)).toBe(summaries);
    expect(room.memory.rollingBrief).toBe('Summary ' + summaries);
    expect(highest).toBeLessThan(1);
    // Every report is still in the room, and the orchestrator's own conversation only grew.
    for (let i = 1; i <= 30; i++) expect(room.messages.some(m => m.content.startsWith('Report ' + i + '.'))).toBe(true);
    expect(seen).toEqual([...seen].sort((a, b) => a - b));
    // The live view belongs to the agents at work.
    expect(s.events.some(e => e.type === 'status' && e.text.startsWith('Compacting'))).toBe(false);
    expect(s.events.some(e => e.type === 'run_error')).toBe(false);
  });

  it('does not hold up the work, and is saved only between steps', async () => {
    let finish!: () => void;
    let atWork = false;
    // Whether an agent was working each time a summary was saved.
    const saved: boolean[] = [];
    const s = setup((req, round, provider) => works(25)(req, round, provider), async (_req, round) => {
      atWork = true;
      // The summary is ready while an agent works, and this agent then saves something in the room itself.
      if (round === 18) { finish(); await settled(); }
      await settled();
      atWork = false;
      return round === 18 ? reply('', call('record_dead_end', { dead_end: 'A global lock was too slow' })) : reply(report(round));
    }, { summary: () => new Promise(resolve => { finish = () => resolve(reply('Slow summary')); }) });
    const push = s.events.push.bind(s.events);
    s.events.push = (...items) => { for (const e of items) if (e.type === 'context_compacted') saved.push(atWork); return push(...items); };
    const room = await s.start();
    expect(room.messages.at(-1)!.content).toBe('All done.');
    expect(s.parts('agent').length).toBeGreaterThan(20);
    expect(saved).toEqual([false]);
    expect(room.memory.rollingBrief).toBe('Slow summary');
    expect(room.memory.deadEnds.join()).toContain('A global lock');
    expect(s.events.some(e => e.type === 'run_error')).toBe(false);
  });

  it('stays as it is when no agent can summarize it, and the work goes on', async () => {
    const s = setup(async (req, round, provider) => { await settled(); return works(24)(req, round, provider); }, (_req, round) => reply(report(round)),
      { summary: () => { throw limit(); } });
    const room = await s.start();
    expect(room.messages.at(-1)!.content).toBe('All done.');
    expect(markers(room)).toBe(0);
    expect(room.memory.rollingBrief).toBe('');
    // It asks again only after a few more messages, not at every step. Each try may pass to the other agent on the team.
    expect(s.parts('summary').length).toBeGreaterThan(2);
    expect(s.parts('summary').length).toBeLessThan(20);
    // Only the team is asked.
    expect(new Set(s.parts('summary'))).toEqual(new Set(['gemini', 'chatgpt']));
    // The next message summarizes the room before it starts, in the quick way if it has to.
    await s.start('Go on');
    expect(markers(s.current())).toBe(1);
    expect(s.current().memory.rollingBrief).toContain('Compacted turns:');
  });

  it('is left alone after Stop, and when summaries are off', async () => {
    let finish!: () => void;
    let stopped = false;
    const s = setup(works(30), async (_req, round) => { await settled(); return reply(report(round)); }, { summary: req => new Promise((resolve, reject) => {
      finish = () => resolve(reply('Too late'));
      req.signal!.addEventListener('abort', () => { stopped = true; reject(new Error('Stopped')); });
      s.engine.abortRoom(s.room.id);
    }) });
    await s.start();
    const given = s.parts('agent').length;
    finish();
    await settled();
    expect(stopped).toBe(true);
    expect(given).toBeLessThan(15);
    expect(s.parts('agent').length).toBe(given);
    expect(s.current().messages.some(m => m.content.startsWith('All done.'))).toBe(false);
    expect(markers(s.current())).toBe(0);
    expect(s.current().memory.rollingBrief).toBe('');

    const off = setup(works(20), (_req, round) => reply(report(round)));
    off.store.saveSettings({ ...off.store.getSettings(), autoCompactContext: false });
    expect(markers(await off.start())).toBe(0);
    expect(off.parts('summary')).toEqual([]);
  });

  it('keeps a summary that is ready when the run ends, and drops an unfinished one', async () => {
    const at = (round: number, ready: boolean) => {
      let ended = false;
      const s = setup(async (req, n, provider) => { await settled(); return works(round)(req, n, provider); }, (_req, n) => reply(report(n)), { summary: req => ready ? reply('Ready') : new Promise((_resolve, reject) => {
        req.signal!.addEventListener('abort', () => { ended = true; reject(new Error('Ended')); });
      }) });
      return s.start().then(room => ({ room, ended }));
    };
    const kept = await at(11, true);
    expect(kept.room.messages.at(-1)!.content).toBe('All done.');
    expect(kept.room.memory.rollingBrief).toBe('Ready');
    const dropped = await at(14, false);
    expect(dropped.room.messages.at(-1)!.content).toBe('All done.');
    expect(dropped.ended).toBe(true);
    expect(markers(dropped.room)).toBe(0);
  });
});

describe('A CLI that stays open after its answer', () => {
  // A stand-in for Claude Code: it writes the lines, then stays open or exits with a code.
  function cli(lines: unknown[], end: string) {
    const dir = folder();
    const script = path.join(dir, 'cli.js');
    fs.writeFileSync(script, '#!/usr/bin/env node\nprocess.stdin.resume();\n' + lines.map(l => 'console.log(' + JSON.stringify(JSON.stringify(l)) + ');\n').join('') + end);
    if (process.platform !== 'win32') { fs.chmodSync(script, 0o755); return script; }
    const cmd = path.join(dir, 'claude.cmd');
    fs.writeFileSync(cmd, '@"' + process.execPath + '" "%~dp0cli.js"\r\n');
    return cmd;
  }
  const ask = (cliPath: string) => runCliProvider({ providerId: 'claude', mode: 'cli', model: 'default', cliPath, systemPrompt: '', messages: [{ role: 'user', content: 'Hi' }],
    onWork: () => () => {} });
  const answer = { type: 'result', subtype: 'success', result: 'The whole answer.' };

  it('keeps the answer and closes the CLI', async () => {
    CLI_TIMES.linger = 300;
    const started = Date.now();
    expect((await ask(cli([answer], 'setInterval(() => {}, 1000);'))).text).toBe('The whole answer.');
    expect(Date.now() - started).toBeLessThan(8000);
  }, 15_000);

  it('keeps the answer when the time limit closes it', async () => {
    CLI_TIMES.linger = 60_000;
    CLI_TIMES.silent = 1500;
    expect((await ask(cli([answer], 'setInterval(() => {}, 1000);'))).text).toBe('The whole answer.');
  }, 15_000);

  it('still reports a CLI that goes silent before it answers', async () => {
    CLI_TIMES.silent = 1500;
    await expect(ask(cli([], 'setInterval(() => {}, 1000);'))).rejects.toMatchObject({ message: 'Claude CLI timed out.', retryable: true });
  }, 15_000);

  it('reports what the agent said instead of warnings beside it', async () => {
    const error = ask(cli([{ type: 'result', subtype: 'success', is_error: true, result: "You've hit your session limit · resets 3am" }],
      'console.error("(node) Warning: something old"); process.exitCode = 1; process.stdin.pause();'));
    await expect(error).rejects.toMatchObject({ message: "Claude CLI failed: You've hit your session limit · resets 3am", isRateLimit: true, retryable: true });
  }, 15_000);
});
