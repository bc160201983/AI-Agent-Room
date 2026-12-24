import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { runsWithoutAsking } from '../shared/autonomy';
import { taskState, workstreamStats } from '../shared/workstream';
import { OrchestratorEngine } from '../electron/orchestrator/orchestratorEngine';
import { parseTasks, stoppedPartway } from '../electron/orchestrator/workstream';
import type { CompletionRequest, ParsedToolCall } from '../electron/providers/types';
import { SecretAndDataStore } from '../electron/services/secretStore';
import { TerminalService } from '../electron/services/terminalService';
import { WorkspaceService } from '../electron/services/workspaceService';
import type { Autonomy, ProviderId, StreamEvent, WorkstreamSetup } from '../shared/types';

const dirs: string[] = [];
afterEach(() => { vi.restoreAllMocks(); for (const dir of dirs.splice(0)) fs.rmSync(dir, { recursive: true, force: true }); });
function folder() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'room-stream-'));
  dirs.push(dir);
  return dir;
}

let ids = 0;
const call = (name: string, args: Record<string, unknown> = {}): ParsedToolCall => ({ id: 'c' + ++ids, name, arguments: args });
const reply = (text: string, ...toolCalls: ParsedToolCall[]) => ({ text, toolCalls, inputTokens: 1, outputTokens: 1, rawModel: '' });
type Script = (req: Omit<CompletionRequest, 'providerId' | 'mode' | 'model'>, round: number) => ReturnType<typeof reply> | Promise<ReturnType<typeof reply>>;

function setup(orchestrator: Script, agent: Script, options: Partial<WorkstreamSetup> & { side?: Script } = {}) {
  const store = new SecretAndDataStore(folder());
  const root = folder();
  fs.writeFileSync(path.join(root, 'a.ts'), 'one\n');
  fs.writeFileSync(path.join(root, 'old.ts'), 'old\n');
  const calls: { part: string; provider: ProviderId; model: string; effort: string }[] = [];
  const counts: Record<string, number> = {};
  const unused = async (): Promise<never> => { throw new Error('Not expected'); };
  const events: StreamEvent[] = [];
  const terminal = new TerminalService();
  const command = vi.spyOn(terminal, 'runCommand').mockImplementation(async o => ({
    runId: o.runId!, command: o.command, exitCode: 0, stdout: 'ran ' + o.command, stderr: '', durationMs: 1 }));
  const engine = new OrchestratorEngine(store, {
    complete: async (provider, req, cfg) => {
      const part = req.systemPrompt.includes('in a side chat') ? 'side' : req.systemPrompt.includes('You are the ORCHESTRATOR') ? 'orchestrator' : 'agent';
      calls.push({ part, provider, model: cfg!.model, effort: cfg!.reasoningEffort });
      const round = counts[part] = (counts[part] ?? 0) + 1;
      return ({ orchestrator, agent, side: options.side ?? unused } as Record<string, Script>)[part](req, round);
    },
    detectClis: unused, listOllamaModels: unused, listProviderModels: unused, testConnection: unused,
  }, new WorkspaceService(), terminal, e => events.push(e));
  const room = store.createWorkstream({
    name: 'Digits', template: 'general', goal: 'Use digits everywhere', workspacePath: root, autonomy: 'low',
    orchestrator: { providerId: 'gemini', model: 'gemini-x', reasoningEffort: 'high' },
    agent: { providerId: 'chatgpt', model: 'gpt-x', reasoningEffort: 'medium' }, ...options,
  });
  const stream = () => store.getRoom(room.id)!.workstream!;
  const start = (text = 'Start') => engine.sendUserMessage(room.id, text);
  const asked = (answer: boolean) => {
    const seen: string[] = [];
    const push = events.push.bind(events);
    events.push = (...items) => {
      for (const e of items) if (e.type === 'command_requested') {
        seen.push(e.request.command);
        queueMicrotask(() => engine.answerCommand(e.request.id, answer));
      }
      return push(...items);
    };
    return seen;
  };
  return { store, root, engine, events, calls, room, stream, start, command, asked };
}
const last = (req: { messages: { content: string }[] }) => req.messages.at(-1)!.content;
// How an orchestrator ends a run.
const met = '\n<<<RUN_ENDS: goal met>>>', needsUser = '\n<<<RUN_ENDS: needs user>>>', userAsked = '\n<<<RUN_ENDS: user asked>>>';

describe('Workstreams', () => {
  it('plans tasks, gives them to the other model and checks the result', async () => {
    const s = setup((req, round) => {
      if (round === 1) {
        expect(req.systemPrompt).toContain('Use digits everywhere');
        expect(req.tools!.map(t => t.name)).toEqual(expect.arrayContaining(['add_tasks', 'run_task', 'update_task', 'read_file', 'run_command']));
        expect(req.tools!.map(t => t.name)).not.toContain('edit_file');
        return reply('I will do this in two steps.', call('add_tasks', { tasks: '1. Change a.ts | Replace the word\n- Remove old.ts | Nothing uses it' }));
      }
      if (round === 2) return reply('', call('run_task', { task: 1, instructions: 'Replace one with 1 in a.ts.' }));
      if (round === 3) {
        expect(last(req)).toContain('TASK-1 is marked done');
        expect(last(req)).toContain('Changed a.ts');
        expect(last(req)).toContain('- a.ts (applied)');
        return reply('', call('read_file', { path: 'a.ts' }));
      }
      if (round === 4) {
        expect(last(req)).toContain('1');
        return reply('', call('run_task', { task: 'TASK-2', instructions: 'Delete it.' }));
      }
      return reply('Both changes are in. I read a.ts to check it.');
    }, (req, round) => {
      const names = req.tools?.map(t => t.name);
      expect(names).toEqual(expect.arrayContaining(['edit_file', 'delete_file', 'rename_file', 'run_command']));
      expect(names).not.toContain('consult_model');
      if (round === 1) {
        expect(req.messages).toHaveLength(1);
        expect(last(req)).toContain('Your task (TASK-1): Change a.ts');
        expect(last(req)).toContain('Replace one with 1 in a.ts.');
        return reply('', call('edit_file', { path: 'a.ts', old_text: 'one', new_text: '1', explanation: 'Digits' }));
      }
      if (round === 3) {
        expect(last(req)).toContain('Finished before this');
        return reply('', call('delete_file', { path: 'old.ts', explanation: 'Unused' }));
      }
      return reply(round === 2 ? 'Changed a.ts.' : 'Removed old.ts.');
    }, { autonomy: 'medium' });
    const room = await s.start();
    expect(fs.readdirSync(s.root)).toEqual(['a.ts']);
    expect(fs.readFileSync(path.join(s.root, 'a.ts'), 'utf8')).toBe('1\n');
    expect(room.workstream!.tasks.map(t => [t.number, t.title, t.status, t.result])).toEqual([
      [1, 'Change a.ts', 'done', 'Changed a.ts.'], [2, 'Remove old.ts', 'done', 'Removed old.ts.']]);
    expect(room.messages.filter(m => m.role === 'assistant').map(m => m.workstream?.by === 'agent' ? m.workstream.label : m.workstream?.by)).toEqual([
      'orchestrator', 'TASK-1 · Change a.ts', 'orchestrator', 'TASK-2 · Remove old.ts', 'orchestrator']);
    expect(room.messages.at(-1)!.content).toBe('Both changes are in. I read a.ts to check it.');
    expect(new Set(s.calls.map(c => [c.part, c.provider, c.model, c.effort].join(' ')))).toEqual(new Set([
      'orchestrator gemini gemini-x high', 'agent chatgpt gpt-x medium']));
    // No separate reviewer is paid for here, because the orchestrator checks the work.
    expect(room.diffProposals.every(p => p.status === 'applied' && !p.review)).toBe(true);
    expect(room.memory.filesChanged.sort()).toEqual(['a.ts', 'old.ts']);
    expect(workstreamStats(room, false)).toMatchObject({ total: 2, files: 2, counts: { todo: 0, doing: 0, blocked: 0, done: 2 },
      byRole: [{ title: 'Orchestrator', choice: { providerId: 'gemini' } }, { title: 'Agent', choice: { providerId: 'chatgpt' } }] });
  });

  it('can use two models from the same provider', async () => {
    const s = setup((_req, round) => round === 1 ? reply('', call('add_tasks', { tasks: 'One' }), call('run_task', { task: 1, instructions: 'Go' })) : reply('Done.' + met),
      () => reply('Did it.'), { orchestrator: { providerId: 'claude', model: 'opus', reasoningEffort: 'high' }, agent: { providerId: 'claude', model: 'haiku', reasoningEffort: 'low' } });
    await s.start();
    expect(s.calls.map(c => c.part + ' ' + c.model + ' ' + c.effort)).toEqual(['orchestrator opus high', 'agent haiku low', 'orchestrator opus high']);
  });

  it('keeps deletes for the user at Low autonomy', async () => {
    const s = setup((_req, round) => round === 1 ? reply('', call('add_tasks', { tasks: 'Remove' }), call('run_task', { task: 1, instructions: 'Go' })) : reply('Waiting for you.'),
      (_req, round) => round === 1 ? reply('', call('delete_file', { path: 'old.ts', explanation: 'Unused' })) : reply('Asked to delete it.'));
    const room = await s.start();
    expect(room.diffProposals).toMatchObject([{ status: 'pending', newContent: null, reviewNote: expect.stringContaining('Low autonomy') }]);
    expect(fs.existsSync(path.join(s.root, 'old.ts'))).toBe(true);
  });

  it('sends the orchestrator back to unfinished tasks, and lets it stop when it keeps stopping', async () => {
    const prompts: string[] = [];
    const s = setup((req, round) => {
      prompts.push(last(req));
      return round === 1 ? reply('', call('add_tasks', { tasks: 'One\nTwo' })) : reply('Next I will do TASK-1.');
    }, () => reply('Not expected'));
    const room = await s.start();
    expect(prompts).toHaveLength(5);
    for (const prompt of prompts.slice(2)) expect(prompt).toContain('still to do: TASK-1, TASK-2');
    // Its repeated announcement shows once.
    expect(room.messages.at(-1)!.content).toBe('Next I will do TASK-1.');
    expect(room.workstream!.tasks.every(t => t.status === 'todo')).toBe(true);
    // It is asked once whether a question can wait. The second time, it is a real stop.
    const q = setup((_req, round) => round === 1 ? reply('', call('add_tasks', { tasks: 'One' })) : reply('Which database should I use?'), () => reply(''));
    const answer = await q.start();
    expect(q.calls).toHaveLength(3);
    expect(answer.messages.at(-1)!.content).toBe('Which database should I use?');
  });

  it('reports a failed task to the orchestrator and marks it blocked', async () => {
    let told = '';
    const s = setup((req, round) => {
      if (round === 1) return reply('', call('add_tasks', { tasks: 'One' }), call('run_task', { task: 1, instructions: 'Go' }));
      told ||= last(req);
      return reply('The agent is unavailable.');
    }, () => { throw new Error('Budget cap reached'); });
    const room = await s.start();
    expect(told).toContain('TASK-1 failed: Budget cap reached');
    expect(room.workstream!.tasks[0]).toMatchObject({ status: 'blocked', result: 'Budget cap reached' });
    expect(room.messages.find(m => m.workstream?.by === 'agent')!.content).toContain('could not finish');
  });

  it('keeps a task open when the agent runs out of steps', async () => {
    let told = '';
    const s = setup((req, round) => {
      if (round === 1) return reply('', call('add_tasks', { tasks: 'One' }), call('run_task', { task: 1, instructions: 'Go' }));
      told ||= last(req);
      return reply('Shall I continue?');
    }, (req, round) => req.tools ? reply('', call('list_files', { offset: round })) : reply('Half done.'));
    s.store.saveSettings({ ...s.store.getSettings(), maxToolSteps: 5 });
    const room = await s.start();
    expect(told).toContain('is not finished');
    expect(room.workstream!.tasks[0]).toMatchObject({ status: 'todo', result: 'Half done.' });
    expect(s.events.some(e => e.type === 'escalation_triggered')).toBe(false);
  });

  it('stops an agent that keeps rereading, and says so to the orchestrator and the next attempt', async () => {
    let told = '', history = '', brief = '';
    const s = setup((req, round) => {
      if (round === 1) return reply('', call('add_tasks', { tasks: 'One' }), call('run_task', { task: 1, instructions: 'Go' }));
      if (round === 2) { told = last(req); return reply('Stopping here.'); }
      if (round === 3) return reply('', call('run_task', { task: 1, instructions: 'Make the change' }));
      history ||= round > 4 ? req.messages.map(m => m.content).join('\n') : '';
      return reply('Finished.' + met);
    }, (req, round) => {
      if (!req.tools) return reply('Still reading.');
      if (round > 6) { brief = req.messages[0].content; return reply('Did it.'); }
      const again = () => call('read_file', { path: 'a.ts', start_line: 1, end_line: 1 });
      return round === 1 ? reply('', again()) : reply('', again(), again());
    });
    await s.start();
    expect(told).toContain('TASK-1 is not finished. The agent kept asking for what it had already read, so it was stopped.');
    expect(told).toContain('give it to another agent on the team');
    expect(s.store.getRoom(s.room.id)!.messages.filter(m => m.workstream?.by === 'agent').map(m => [m.content, m.rereading, m.stepLimit]))
      .toEqual([['Still reading.', true, 6], ['Did it.', undefined, undefined]]);
    // On a later turn, the orchestrator reads the stopped report with the reason.
    await s.start('What happened?');
    expect(history).toContain('(stopped early: it kept rereading what it had already read)');
    expect(brief).toContain('did not finish: it kept rereading what it had already read, so it was stopped. Read only what you still need, then make the change.');
    expect(s.stream().tasks[0]).toMatchObject({ status: 'done', result: 'Did it.' });
  });

  it('shortens the orchestrator’s conversation when it grows too long, and carries on with the tasks', async () => {
    let after: { tools: boolean; first: string; size: number } | undefined;
    let reread = '';
    const report = 'Did it.' + ' The check passed.'.repeat(40);
    const s = setup((req, round) => {
      const long = 'Notes ' + round + ' ' + 'x'.repeat(150_000);
      if (round === 1) return reply(long, call('add_tasks', { tasks: 'One\nTwo' }), call('run_task', { task: 1, instructions: 'Go' }));
      if (round === 2) return reply(long, call('read_file', { path: 'a.ts' }));
      if (round === 3) return reply(long, call('read_file', { path: 'old.ts' }));
      if (round === 4) {
        after = { tools: !!req.tools, first: req.messages.map(m => m.content).join('\n'), size: req.messages.reduce((sum, m) => sum + m.content.length, 0) };
        return reply('', call('read_file', { path: 'a.ts' }), call('run_task', { task: 2, instructions: 'Go' }));
      }
      reread ||= req.messages.filter(m => m.role === 'tool').at(-2)?.content ?? '';
      return reply('Finished.');
    }, () => reply(report));
    await s.start();
    expect(after!.tools).toBe(true);
    // What it read is no longer in the conversation, so reading it again is not a repeat.
    expect(reread).toContain('one');
    expect(reread).not.toContain('already');
    expect(after!.size).toBeLessThan(200_000);
    expect(after!.first).toContain('2 earlier steps were shortened to one line each');
    // Enough of each task's report stays for the orchestrator to know how it went.
    expect(after!.first).toMatch(new RegExp('- run_task 1: .*' + report.slice(0, 700).replace(/\./g, '\\.')));
    expect(after!.first).toContain('The tasks now:\nTASK-1 [done] One');
    expect(after!.first).toContain('TASK-2 [todo] Two');
    expect(s.stream().tasks.map(t => t.status)).toEqual(['done', 'done']);
    const orchestrator = s.store.getRoom(s.room.id)!.messages.filter(m => m.workstream?.by === 'orchestrator');
    expect(orchestrator.some(m => m.stepLimit)).toBe(false);
    expect(orchestrator.flatMap(m => m.steps ?? []).filter(step => step.kind === 'memory').map(step => step.detail))
      .toEqual(['Shortened 2 earlier steps to make room']);
  });

  it('reads again freely after a command, which may have changed files', async () => {
    const results: string[] = [];
    const s = setup((_req, round) => round === 1 ? reply('', call('add_tasks', { tasks: 'One' }), call('run_task', { task: 1, instructions: 'Go' })) : reply('Finished.'),
      (req, round) => {
        if (round > 1) results.push(last(req));
        if (round === 1 || round === 3) return reply('', call('read_file', { path: 'a.ts', start_line: 1, end_line: 1 }));
        if (round === 2) return reply('', call('run_command', { command: 'npm run format' }));
        return reply('Done.');
      });
    s.asked(true);
    await s.start();
    expect(results[1]).toContain('ran npm run format');
    expect(results[2]).toContain('one');
    expect(results[2]).not.toContain('already');
  });

  it('puts a stopped task back on the list and picks it up again', async () => {
    let reached!: () => void;
    const working = new Promise<void>(resolve => { reached = resolve; });
    const s = setup((_req, round) => round === 1 ? reply('', call('add_tasks', { tasks: 'One' }), call('run_task', { task: 1, instructions: 'Go' }))
      : round === 2 ? reply('', call('run_task', { task: 1, instructions: 'Continue' })) : reply('Finished.'),
    (_req, round) => { if (round > 1) return reply('Did it.'); reached(); return new Promise(() => {}); });
    const task = s.start();
    await working;
    expect(s.stream().tasks[0].status).toBe('doing');
    expect(taskState(s.stream().tasks[0], false)).toBe('todo');
    s.engine.abortRoom(s.room.id);
    await task;
    expect(s.stream().tasks[0].status).toBe('todo');
    await s.start('Continue');
    expect(s.stream().tasks[0]).toMatchObject({ status: 'done', result: 'Did it.' });
  });

  it('continues a stopped task where it left off', async () => {
    let reached!: () => void;
    const working = new Promise<void>(resolve => { reached = resolve; });
    const seen: { system: string; history: string; last: string }[] = [];
    let brief = '';
    const s = setup((req, round) => {
      seen.push({ system: req.systemPrompt, history: req.messages.map(m => m.content).join('\n'), last: last(req) });
      if (round === 1) return reply('', call('add_tasks', { tasks: 'Benchmark\nProfile' }), call('run_task', { task: 1, instructions: 'Run three pairs' }));
      // Right after the stop, the model doubts its tools and asks instead of carrying on.
      if (round === 2) return reply('The room tools are not listed. Can you reconnect them?');
      if (round === 3) return reply('', call('run_task', { task: 1, instructions: 'Run the pairs that are left' }));
      return reply('Stopping for now?' + needsUser);
    }, (req, round) => {
      if (round === 1) return reply('Pair 1 is done: 172 ms per frame.', call('list_files', {}));
      if (round === 2) { reached(); return new Promise(() => {}); }
      brief = req.messages.map(m => m.content).join('\n');
      return reply('Pairs 2 and 3 are done.');
    });
    const task = s.start();
    await working;
    s.engine.abortRoom(s.room.id);
    await task;
    const stopped = s.stream().tasks[0];
    expect(stopped).toMatchObject({ status: 'todo', agent: 'chatgpt' });
    expect(stopped.stoppedAt).toEqual(expect.any(Number));
    expect(stoppedPartway(stopped)).toBe(true);

    await s.start('Continue with the remaining tasks.');
    // The orchestrator learns where the run stopped, and its history shows what it did.
    expect(seen[1].system).toContain('The last run was stopped while TASK-1 was in progress');
    expect(seen[1].system).toContain('Stopped partway: the run was stopped while ChatGPT worked on it.');
    expect(seen[1].system).toContain('They work in every reply, also after the user stopped a run');
    expect(seen[1].history).toContain('[Gemini]: (No written reply. Room tools used: 2 tasks (Added to the list); run_task TASK-1 · Benchmark (Given to ChatGPT).)');
    expect(seen[1].history).toContain('Report on TASK-1 · Benchmark (stopped before the task finished):\nPair 1 is done');
    // Its question does not end the run while the stopped task waits.
    expect(seen[2].last).toContain('TASK-1 stopped partway when the last run was stopped');
    // The agent carries on from its earlier report.
    expect(brief).toContain('Run the pairs that are left');
    expect(brief).toContain('An earlier attempt at this task did not finish: the run was stopped while it worked. Continue from where it left off');
    expect(brief).toContain('Its report so far:\nPair 1 is done: 172 ms per frame.');
    const done = s.stream().tasks[0];
    expect(done).toMatchObject({ status: 'done', result: 'Pairs 2 and 3 are done.' });
    expect(done.stoppedAt).toBeUndefined();
    // Once the stopped task is out again, a question ends the run as usual, after it is asked about the other task once.
    expect(seen).toHaveLength(5);
    expect(seen[4].last).toContain('still to do: TASK-2.');
    expect(seen[3].last).toContain('TASK-1 is marked done');
  });

  it('lets the orchestrator read messages sent while the work runs', async () => {
    const told: string[] = [];
    const saw: string[] = [];
    let s!: ReturnType<typeof setup>;
    s = setup((req, round) => {
      told.push(last(req));
      if (round === 1) {
        // Only the orchestrator is at work: it reads this before its next turn, and the agent does not get it.
        expect(s.engine.addNote(s.room.id, { id: 'n0', text: 'Keep the old benchmark files.' })).toBe(true);
        return reply('', call('add_tasks', { tasks: 'Bench\nProfile' }), call('run_task', { task: 1, instructions: 'Run three pairs' }));
      }
      if (round === 2) return reply('', call('update_task', { task: 1, status: 'todo', note: 'Stopped by the user after pair 1.' }));
      return reply('Stopped as you asked. Pair 1 is done, pairs 2 and 3 are left.' + userAsked);
    }, (req, round) => {
      saw.push(req.messages.map(m => m.content).join('\n'));
      if (round === 1) {
        expect(s.engine.addNote(s.room.id, { id: 'n1', text: 'Stop and save your work.' })).toBe(true);
        return reply('Pair 1 is done.', call('list_files', {}));
      }
      if (round === 2) return reply('Saving.', call('list_files', { offset: 1 }));
      return reply('Saved STATE.md and stopped. Pairs 2 and 3 are left.');
    });
    const room = await s.start();
    expect(saw[0]).not.toContain('Keep the old benchmark files.');
    expect(saw[1]).toContain('Stop and save your work.');
    // The agent reads it once.
    expect(saw[2].split('Stop and save your work.')).toHaveLength(2);
    expect(told[1]).toContain('While the work ran, the user sent these messages.');
    expect(told[1]).toContain('Keep the old benchmark files.\n\nStop and save your work.');
    expect(told[1]).toContain('If the user asks to stop or pause, give out no more tasks');
    // It stops for the user, without being told to carry on with the tasks left.
    expect(told).toHaveLength(3);
    expect(room.workstream!.tasks.map(t => t.status)).toEqual(['todo', 'todo']);
    expect(room.workstream!.tasks[0].result).toBe('Stopped by the user after pair 1.');
    // Each message shows once: where an agent read it, or else on the orchestrator's reply.
    const shown = room.messages.filter(m => m.notes?.length).map(m => [m.workstream?.by, m.notes!.map(n => n.id).join()]);
    expect(shown).toEqual([['agent', 'n1'], ['orchestrator', 'n0']]);
    const read = s.events.filter(e => e.type === 'note_read').map(e => e.type === 'note_read' && e.noteIds.join());
    expect(read).toEqual(['n1', 'n0,n1']);
    // Nobody reads messages once the run is over.
    expect(s.engine.addNote(s.room.id, { id: 'n2', text: 'Late' })).toBe(false);
  });

  it('gives an agent its earlier report when a finished task runs again', async () => {
    let brief = '';
    const s = setup((_req, round) => round === 1 ? reply('', call('add_tasks', { tasks: 'Bench' }), call('run_task', { task: 1, instructions: 'Go' }))
      : round === 2 ? reply('', call('run_task', { task: 1, instructions: 'Run the two pairs that are left' })) : reply('Finished.'),
    (req, round) => {
      if (round === 2) brief = req.messages.map(m => m.content).join('\n');
      return reply(round === 1 ? 'Stopped as asked. Pair 1 is done, pairs 2 and 3 are left.' : 'Pairs 2 and 3 are done.');
    });
    await s.start();
    expect(brief).toContain('An earlier attempt at this task ended with the report below. Continue from where it left off');
    expect(brief).toContain('Its report:\nStopped as asked. Pair 1 is done');
  });

  it('tells agents the CLI’s plan mode is no limit, and corrects an agent that said it could not write', async () => {
    const briefs: string[] = [];
    let lead = '';
    const s = setup((req, round) => {
      if (round === 1) lead = req.systemPrompt;
      return round === 1 ? reply('', call('add_tasks', { tasks: 'Bench' }), call('run_task', { task: 1, instructions: 'Go' }))
        : round === 2 ? reply('', call('run_task', { task: 1, instructions: 'Again' })) : reply('Finished.');
    }, (req, round) => {
      if (round === 1) {
        expect(req.systemPrompt).toContain('Your CLI’s own edit and shell tools are off on purpose');
        expect(req.systemPrompt).toContain('It does not limit what you may do for your task.');
      }
      if (!req.messages.some(m => m.role === 'tool')) briefs.push(req.messages[0].content);
      return reply(round === 1 ? 'Gemini is in plan mode (read-only), so I cannot write files.' : 'Done.');
    });
    await s.start();
    expect(lead).toContain('an agent that says it cannot write files or run commands, or that its role does not allow changes, is mistaken');
    expect(lead).toContain('If the user asks for another agent or orchestrator by name, call use_agent.');
    expect(briefs).toHaveLength(2);
    expect(briefs[0]).not.toContain('It was wrong');
    expect(briefs[1]).toContain('That attempt said it could not change files or run commands. It was wrong');
  });

  it('leaves the plan mode note out for API agents and read-only rooms', async () => {
    const prompts: string[] = [];
    const s = setup((_req, round) => round === 1 ? reply('', call('add_tasks', { tasks: 'One' }), call('run_task', { task: 1, instructions: 'Go' })) : reply('Finished.'),
      req => { prompts.push(req.systemPrompt); return reply('Read it.'); });
    const settings = s.store.getSettings();
    settings.providers.chatgpt.mode = 'api';
    s.store.saveSettings(settings);
    await s.start();
    s.store.patchRoom(s.room.id, { readOnlyWorkspace: true });
    settings.providers.chatgpt.mode = 'cli';
    s.store.saveSettings(settings);
    await s.engine.sendUserMessage(s.room.id, 'Again');
    expect(prompts.length).toBeGreaterThan(0);
    for (const prompt of prompts) expect(prompt).not.toContain('Your CLI’s own edit and shell tools are off');
  });

  it('applies an orchestrator and agents saved during a run from the next step', async () => {
    let s!: ReturnType<typeof setup>;
    const seen: string[] = [];
    s = setup((req, round) => {
      if (round === 2) seen.push(req.systemPrompt, last(req));
      return round === 1 ? reply('', call('add_tasks', { tasks: 'One\nTwo' }), call('run_task', { task: 1, instructions: 'Go' }))
        : round === 2 ? reply('', call('run_task', { task: 2, instructions: 'Go' })) : reply('Finished.' + met);
    }, (_req, round) => {
      // The user saves new settings while the first task works.
      if (round === 1) s.store.patchRoom(s.room.id, { workstream: {
        orchestrator: { providerId: 'claude', model: 'opus-x', reasoningEffort: 'xhigh' },
        agent: { providerId: 'claude', model: 'opus-x', reasoningEffort: 'xhigh' }, agents: [{ providerId: 'claude', model: 'opus-x', reasoningEffort: 'xhigh' }],
      } });
      return reply('Done.');
    });
    await s.start();
    expect(s.calls.filter(c => c.part === 'orchestrator').map(c => c.provider + ' ' + c.model)).toEqual(['gemini gemini-x', 'claude opus-x', 'claude opus-x']);
    // The task already at work finished with its agent. The next one went to the new agent.
    expect(s.calls.filter(c => c.part === 'agent').map(c => c.provider + ' ' + c.effort)).toEqual(['chatgpt medium', 'claude xhigh']);
    expect(s.stream().tasks.map(t => t.agent)).toEqual(['chatgpt', 'claude']);
    expect(seen[0]).toContain('The agent is Claude (Claude · opus-x).');
    expect(seen[1]).toContain('Orchestrator: Claude · opus-x. Agents that can take tasks: Claude · opus-x.');
    expect(seen[1]).toContain('The user changed the workstream’s settings while it ran.');
    expect(seen[1]).toContain('You are the orchestrator now, taking over from Gemini');
    expect(s.store.getRoom(s.room.id)!.messages.filter(m => m.workstream?.by === 'orchestrator').map(m => m.providerId)).toEqual(['gemini', 'claude', 'claude']);
  });

  it('switches the orchestrator or the agent when the user asks for one by name', async () => {
    const results: string[] = [];
    const s = setup((req, round) => {
      if (round > 1) results.push(req.messages.filter(m => m.role === 'tool').map(m => m.content).join('\n'));
      return round === 1 ? reply('Switching.', call('add_tasks', { tasks: 'One' }), call('use_agent', { agent: 'claude', for: 'orchestrator' }))
        : round === 2 ? reply('', call('use_agent', { agent: 'claude', for: 'tasks' }), call('run_task', { task: 1, instructions: 'Go', agent: 'claude' }))
        : reply('Finished.' + met);
    }, () => reply('Done.'));
    await s.start('Use Claude and continue');
    expect(results[0]).toContain('The user asked for Claude as the orchestrator. From the next step, it plans and checks');
    expect(results[1]).toContain('Claude is now the main agent and can take tasks, beside ChatGPT. Give it the next task with run_task');
    expect(s.calls.filter(c => c.part === 'orchestrator').map(c => c.provider)).toEqual(['gemini', 'claude', 'claude']);
    expect(s.calls.filter(c => c.part === 'agent').map(c => c.provider)).toEqual(['claude']);
    // Claude uses the model set for it in Settings, and ChatGPT can still take tasks.
    expect(s.stream()).toMatchObject({ orchestrator: { providerId: 'claude' }, agent: { providerId: 'claude' } });
    expect(s.stream().agents!.map(a => a.providerId)).toEqual(['claude', 'chatgpt']);
    // Each orchestrator writes in its own message.
    const leads = s.store.getRoom(s.room.id)!.messages.filter(m => m.workstream?.by === 'orchestrator');
    expect(leads.map(m => m.providerId + ': ' + m.content)).toEqual(['gemini: Switching.', 'claude: ', 'claude: Finished.']);
  });

  it('switches to an agent named in a message sent while the work runs', async () => {
    let s!: ReturnType<typeof setup>;
    let answer = '';
    s = setup((req, round) => {
      if (round === 2) answer = req.messages.filter(m => m.role === 'tool').map(m => m.content).join('\n');
      return round === 1 ? reply('', call('add_tasks', { tasks: 'One' }), call('run_task', { task: 1, instructions: 'Go' }))
        : round === 2 ? reply('', call('use_agent', { agent: 'claude', for: 'tasks' })) : reply('Finished.');
    }, () => {
      expect(s.engine.addNote(s.room.id, { id: 'n1', text: 'Switch to Claude after this task.' })).toBe(true);
      return reply('Done.');
    });
    await s.start();
    expect(answer).not.toContain('has not asked');
    expect(s.stream().agent.providerId).toBe('claude');
  });

  it('won’t let the orchestrator change the team on its own', async () => {
    let answer = '';
    const s = setup((req, round) => {
      if (round === 2) answer = last(req);
      return round === 1 ? reply('', call('use_agent', { agent: 'claude', for: 'orchestrator' })) : reply('Finished.');
    }, () => reply('Done.'));
    await s.start('Gemini keeps failing, try something else');
    expect(answer).toContain('The user has not asked for Claude, so the team stays as it is.');
    expect(s.stream()).toMatchObject({ orchestrator: { providerId: 'gemini' }, agent: { providerId: 'chatgpt' } });
    expect(s.calls.map(c => c.provider)).toEqual(['gemini', 'gemini']);
  });

  it('knows a task from an older workstream was stopped partway', () => {
    const task = { id: 't', number: 1, title: 'One', details: '', costUsd: 0, createdAt: 1 };
    expect(stoppedPartway({ ...task, status: 'todo', startedAt: 2 })).toBe(true);
    expect(stoppedPartway({ ...task, status: 'todo' })).toBe(false);
    expect(stoppedPartway({ ...task, status: 'todo', startedAt: 2, result: 'Half done.' })).toBe(false);
    expect(stoppedPartway({ ...task, status: 'done', startedAt: 2, finishedAt: 3 })).toBe(false);
  });

  it('answers clearly when a chosen model is not connected', async () => {
    const s = setup(() => reply(''), () => reply(''));
    const settings = s.store.getSettings();
    settings.providers.chatgpt.enabled = false;
    s.store.saveSettings(settings);
    const room = await s.start();
    expect(room.messages.at(-1)!.content).toContain('The agent uses ChatGPT, which is not connected');
    expect(s.calls).toHaveLength(0);
  });

  it('checks the setup and only lets known fields change later', () => {
    const s = setup(() => reply(''), () => reply(''));
    const base = { name: '', template: 'general' as const, autonomy: 'low' as const, orchestrator: s.stream().orchestrator, agent: s.stream().agent };
    expect(() => s.store.createWorkstream({ ...base, goal: ' ', workspacePath: s.root })).toThrow('Describe the goal');
    expect(() => s.store.createWorkstream({ ...base, goal: 'Go', workspacePath: '' })).toThrow('Choose the folder');
    expect(s.store.createWorkstream({ ...base, goal: 'First line\nSecond', workspacePath: s.root }).name).toBe('First line');
    s.store.patchRoom(s.room.id, { workstream: { autonomy: 'high', tasks: 'nope' } as never });
    expect(s.stream()).toMatchObject({ autonomy: 'high', tasks: [], goal: 'Use digits everywhere' });
    // The goal is also in shared memory, which every agent reads.
    expect(s.store.patchRoom(s.room.id, { workstream: { goal: 'New goal' } })).toMatchObject({ memory: { goal: 'New goal' }, workstream: { goal: 'New goal' } });
    // Ordinary rooms don't become workstreams.
    const plain = s.store.createRoom('Plain', s.root);
    expect(s.store.patchRoom(plain.id, { workstream: { autonomy: 'high' } }).workstream).toBeUndefined();
  });

  it('reads tasks however a model lists them', () => {
    expect(parseTasks('- One | do it | well\n2) **Two**\nTASK-3: Three\n\n3D view | render')).toEqual([
      { title: 'One', details: 'do it | well' }, { title: 'Two', details: '' }, { title: 'Three', details: '' }, { title: '3D view', details: 'render' }]);
  });
});

describe('Autonomy', () => {
  const go = (level: Autonomy, commands: string[], part: 'agent' | 'orchestrator' = 'agent') => {
    const runs = commands.map(command => call('run_command', { command }));
    return setup((_req, round) => round === 1 ? part === 'orchestrator' ? reply('', ...runs)
      : reply('', call('add_tasks', { tasks: 'One' }), call('run_task', { task: 1, instructions: 'Go' })) : reply('Done.'),
    (_req, round) => round === 1 ? reply('', ...runs) : reply('Ran them.'), { autonomy: level });
  };
  it.each([
    ['low', ['npm test', 'echo hi', 'rm -rf src']],
    ['medium', ['echo hi', 'rm -rf src']],
    ['high', ['rm -rf src']],
  ] as const)('at %s asks only for what it says', async (level, expected) => {
    for (const part of ['agent', 'orchestrator'] as const) {
      const s = go(level, ['npm test', 'echo hi', 'rm -rf src'], part);
      const seen = s.asked(false);
      const room = await s.start();
      expect(seen).toEqual(expected);
      const ran = ['npm test', 'echo hi', 'rm -rf src'].filter(c => !(expected as readonly string[]).includes(c));
      expect(s.command.mock.calls.map(c => c[0].command)).toEqual(ran);
      // Every command stays visible afterwards, whether or not it was asked about.
      const steps = room.messages.flatMap(m => m.steps ?? []).filter(x => x.kind === 'command');
      expect(steps.map(x => x.command)).toEqual(['npm test', 'echo hi', 'rm -rf src']);
      expect(steps.filter(x => x.output).map(x => x.output)).toEqual(ran.map(c => 'ran ' + c));
    }
  });
  it('follows a change made while the agents are working', async () => {
    const s = setup((_req, round) => round === 1 ? reply('', call('run_command', { command: 'npm test' }))
      : round === 2 ? (s.store.patchRoom(s.room.id, { workstream: { autonomy: 'low' } }), reply('', call('run_command', { command: 'npm run build' }))) : reply('Done.'),
    () => reply(''), { autonomy: 'high' });
    const seen = s.asked(true);
    await s.start();
    expect(seen).toEqual(['npm run build']);
    expect(s.command).toHaveBeenCalledTimes(2);
  });
  it('never applies to ordinary rooms', () => {
    expect(runsWithoutAsking(undefined, 'npm test')).toBe(false);
  });
  it.each(['npm test', 'npm run build', 'npm test -- --run src/a.test.ts', 'cargo test --all', 'pytest -q', 'git status', 'git diff --stat', 'node --version'])
  ('treats "%s" as routine', command => {
    expect(runsWithoutAsking('low', command)).toBe(false);
    expect(runsWithoutAsking('medium', command)).toBe(true);
  });
  it.each(['npm install left-pad', 'npx tsc --noEmit', 'npm run dev', 'npm test && echo done', 'git add .', 'eslint src', 'node scripts/check.js', 'python manage.py test', 'python -m http.server', 'cargo run', 'go run ./cmd', 'npm ci', 'npm run format', 'mkdir src/x', 'cat src/a.ts', 'npm run start', 'npx vitest run', 'echo "hello"', 'npm test 2>&1',
    'Get-ChildItem src', 'Get-Content src/a.ts | Select-String total', 'Set-Location src', 'New-Item src/x', 'rg "\\bword" src', 'npx tsx scripts/a.ts', 'pnpm exec tsc --noEmit', 'Write-Output done'])
  ('lets only High run "%s"', command => {
    expect([runsWithoutAsking('medium', command), runsWithoutAsking('high', command)]).toEqual([false, true]);
  });
  it.each([
    'rm -rf .', 'npm test && rm -rf src', 'npm test; del a.ts', 'npm test | sh', 'npm test\nrm a', 'git push', 'git push --force origin main', 'git reset --hard', 'git clean -fd',
    'git -c core.pager=evil log', 'git diff --output=a.ts', 'npm publish', 'npm run deploy', 'npm run db:reset', 'npm install -g x', 'pip install --system x', 'curl https://example.com', 'node -e "x"', 'python -c "x"',
    'cat ../secret', 'type C:\\Users\\me\\x', 'cat ~/.ssh/id_rsa', 'cat /etc/passwd', 'npm test --prefix ../other', 'echo $HOME', 'echo %PATH%', 'echo `rm a`', 'echo x > a.ts', 'npm test ^& del a', '"r"m a', 'r""m a',
    'C:\\Windows\\System32\\format.com D:', './tools/rm.exe a', 'cmd /c del a', 'powershell Remove-Item a', 'FOO=1 npm test', 'find . -name a -delete', 'npm test \u202e', 'gh pr merge', 'docker system prune', 'npx rimraf dist',
    'npx -y rimraf dist', 'pnpm dlx rimraf dist', 'npm exec -- rimraf dist', 'npx -c "del a"', 'del/f a', 'del,a', '@del a', 'if exist a del a', 'time rm a',
    'python -c"import os"', 'python3.12 -cprint(1)', 'py -c x', 'node -e"x"', 'node --eval=x', 'node -pe x', 'node -r ./evil a.js', 'ruby -ex', 'php -rx', 'perl -pi -e x a', 'sed -i s/a/b/ a',
    'npx --call=node', 'npx -ccalc', 'npx del-cli dist', 'npx trash-cli a', 'dotnet nuget push a.nupkg', 'gem push a.gem', 'pip install requests', 'python -m pip install x', 'cargo install x', 'go install ./cmd',
    'npm config set registry x', 'git rm a', 'git mv a b', 'git apply x', 'git pull', 'git init', 'git stash', 'svn commit', 'git --git-dir=x status', '{rm,-rf,a}', '\\rm -rf a', 'rd/s/q src', 'type nul > a.ts',
    '(rm a)', 'cp a b', 'mv a b', ' ', 'sudo npm test',
    '& { Remove-Item victim -Recurse }', '[IO.Directory]::Delete("src", 1)', 'Get-ChildItem | ForEach-Object {del x}', 'Rename-Item a.txt b.txt', 'mi a b', 'rni a b', 'clc a.ts', 'Restart-Computer', 'Stop-Computer', 'Clear-RecycleBin', 'Add-Content a.ts x', 'Invoke-Command x', 'Get-Content \\Users\\me\\.ssh\\config', 'Set-ItemProperty HKCU:\\Software\\x a 1', 'Get-ItemProperty HKCU:\\Software', 'Get-ChildItem Env:', 'Get-Item Registry::HKEY_USERS', 'yarn global add x', 'npm install --location=global x', 'npx tsx -e "x"', 'pnpm exec node -e "x"', 'uv run python -c "x"', 'tsx --eval x', 'python manage.py flush --noinput', 'pytest --basetemp=src', 'pytest -q --basetemp src', 'go test -exec=rm ./...', 'rg x \\Users\\me',
  ])('always asks about %j', command => {
    expect(runsWithoutAsking('medium', command)).toBe(false);
    expect(runsWithoutAsking('high', command)).toBe(false);
  });
});

describe('Side chat', () => {
  it('answers while the work continues, without touching it', async () => {
    let finish!: () => void;
    let reached!: () => void;
    const working = new Promise<void>(resolve => { reached = resolve; });
    const s = setup((_req, round) => round === 1 ? reply('', call('add_tasks', { tasks: 'One' }), call('run_task', { task: 1, instructions: 'Go' })) : reply('Finished.'),
      () => { reached(); return new Promise(resolve => { finish = () => resolve(reply('Did it.')); }); },
      { side: (req, round) => {
        expect(req.systemPrompt).toContain('TASK-1 [doing] (ChatGPT) One');
        expect(req.tools!.map(t => t.name).sort()).toEqual(['list_files', 'pass_to_orchestrator', 'read_file', 'read_project', 'search_in_files']);
        if (round === 2) expect(req.messages.map(m => m.content)).toEqual(['How far?', 'One task is running.', 'And now?']);
        return reply(round === 1 ? 'One task is running.' : 'Still running.');
      } });
    const task = s.start();
    await working;
    const before = s.events.length;
    await s.engine.askSide(s.room.id, 'How far?');
    await s.engine.askSide(s.room.id, 'And now?');
    // The main view gets no progress or end-of-run events from the side chat.
    expect(new Set(s.events.slice(before).map(e => e.type))).toEqual(new Set(['workstream_updated', 'cost_updated']));
    expect(s.stream().side.map(m => m.content)).toEqual(['How far?', 'One task is running.', 'And now?', 'Still running.']);
    finish();
    const room = await task;
    expect(room.messages.at(-1)!.content).toBe('Finished.');
    expect(room.workstream).toMatchObject({ tasks: [{ status: 'done' }] });
    expect(room.workstream!.side).toHaveLength(4);
    expect(room.messages.some(m => m.content.includes('How far?'))).toBe(false);
  });
  it('passes an instruction to the orchestrator at work, once, word for word', async () => {
    let finish!: () => void;
    let reached!: () => void;
    let told = '';
    const working = new Promise<void>(resolve => { reached = resolve; });
    const s = setup((req, round) => {
      if (round === 2) told = last(req);
      return round === 1 ? reply('', call('add_tasks', { tasks: 'One\nTwo' }), call('run_task', { task: 1, instructions: 'Go' }))
        : round === 2 ? reply('', call('update_task', { task: 2, status: 'removed' })) : reply('Finished without task 2.');
    }, () => { reached(); return new Promise(resolve => { finish = () => resolve(reply('Did it.')); }); },
    { side: (req, round) => {
      if (round === 1) expect(req.systemPrompt).toContain('call pass_to_orchestrator');
      return round === 1 ? reply('', call('pass_to_orchestrator'), call('pass_to_orchestrator')) : reply('Passed on: task 2 will be skipped.');
    } });
    const task = s.start();
    await working;
    await s.engine.askSide(s.room.id, 'Skip task 2, it is not needed.');
    expect(s.stream().side.map(m => [m.content, m.passed])).toEqual([['Skip task 2, it is not needed.', 'read'], ['Passed on: task 2 will be skipped.', undefined]]);
    finish();
    const room = await task;
    expect(told).toContain('While the work ran, the user sent this message.');
    expect(told.split('Skip task 2, it is not needed.')).toHaveLength(2);
    expect(room.workstream!.tasks.map(t => t.title)).toEqual(['One']);
  });

  it('starts the work with an instruction when it is not running', async () => {
    let asked = '';
    const s = setup(req => { asked = last(req); return reply('Claude takes the tasks from now on.'); }, () => reply(''),
      { side: (_req, round) => round === 1 ? reply('', call('pass_to_orchestrator')) : reply('Sent. The orchestrator is on it.') });
    // Even with one step, the side chat gets a step to pass the message on and one to answer.
    const settings = s.store.getSettings();
    settings.maxToolSteps = 1;
    s.store.saveSettings(settings);
    await s.engine.askSide(s.room.id, 'Use Claude for the tasks');
    expect(s.stream().side[0]).toMatchObject({ content: 'Use Claude for the tasks', passed: 'started' });
    await vi.waitFor(() => expect(s.store.getRoom(s.room.id)!.messages.at(-1)!.content).toBe('Claude takes the tasks from now on.'));
    await vi.waitFor(() => expect(s.engine.isRunning(s.room.id)).toBe(false));
    expect(asked).toContain('Use Claude for the tasks');
    expect(s.store.getRoom(s.room.id)!.messages.filter(m => m.role === 'user').map(m => m.content)).toEqual(['Use Claude for the tasks']);
  });

  it('can be stopped, and refuses a second question until then', async () => {
    let reached!: () => void;
    const thinking = new Promise<void>(resolve => { reached = resolve; });
    const s = setup(() => reply(''), () => reply(''), { side: () => { reached(); return new Promise(() => {}); } });
    const first = s.engine.askSide(s.room.id, 'Why?');
    await thinking;
    await expect(s.engine.askSide(s.room.id, 'Hello?')).rejects.toThrow('Wait for the current answer');
    expect(s.engine.stopSide(s.room.id)).toBe(true);
    await first;
    expect(s.stream().side.map(m => m.content)).toEqual(['Why?', 'Stopped before an answer arrived.']);
    expect(s.engine.stopSide(s.room.id)).toBe(false);
  });
});
