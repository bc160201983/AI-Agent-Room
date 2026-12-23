import { afterEach, describe, expect, it, vi } from 'vitest';
import { EventEmitter } from 'node:events';
import { PassThrough } from 'node:stream';
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { CliEvents } from '../electron/providers/cliEvents';
import { buildCliArgs, runCliProvider } from '../electron/providers/cliAdapters';
import { WorkLog } from '../electron/orchestrator/workLog';
import { OrchestratorEngine } from '../electron/orchestrator/orchestratorEngine';
import { SecretAndDataStore } from '../electron/services/secretStore';
import { WorkspaceService } from '../electron/services/workspaceService';
import { TerminalService } from '../electron/services/terminalService';
import type { CompletionRequest } from '../electron/providers/types';
import type { ProviderRunner } from '../electron/providers/providerRegistry';
import type { AgentPlan, ProviderId, RoomMessage, StreamEvent } from '../shared/types';
import { MAX_PLAN_STEPS, makePlan, mergePlan, newerPlans, planProgress, type PlanUpdate } from '../shared/plans';

vi.mock('node:child_process', async importOriginal => ({
  ...await importOriginal<typeof import('node:child_process')>(), spawn: vi.fn(),
}));

const dirs: string[] = [];
afterEach(() => {
  vi.clearAllMocks();
  for (const dir of dirs.splice(0)) fs.rmSync(dir, { recursive: true, force: true });
});

// A CLI stream fed in small pieces, the way stdout arrives, with the plan events the room receives.
function cli(providerId: ProviderId) {
  const controller = new AbortController();
  const message: RoomMessage = { id: 'msg', role: 'assistant', content: '', timestamp: 0 };
  const events: Extract<StreamEvent, { type: 'plan_updated' }>[] = [];
  const log = new WorkLog('room', message, controller.signal, event => {
    if (event.type === 'plan_updated') events.push(event);
  });
  const parser = new CliEvents({
    providerId, signal: controller.signal,
    onWork: (kind, target) => log.start(providerId, kind, target),
    onPlan: plan => log.plan(providerId, plan),
  });
  function send(...items: unknown[]) {
    const text = items.map(item => JSON.stringify(item)).join('\r\n') + '\r\n';
    for (let i = 0; i < text.length; i += 11) parser.write(text.slice(i, i + 11));
  }
  const statuses = () => events.map(e => e.plan.steps.map(step => step.status));
  return { controller, message, events, parser, send, statuses };
}

const todoWrite = (id: string, todos: object[], extra: object = {}) =>
  ({ type: 'assistant', ...extra, message: { model: 'fixture', content: [{ type: 'tool_use', id, name: 'TodoWrite', input: { todos } }] } });
const toolResult = (id: string, failed = false) =>
  ({ type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: id, content: failed ? 'Rejected' : 'Todos updated', ...(failed && { is_error: true }) }] } });
const todo = (content: string, status: string, activeForm = content) => ({ content, status, activeForm });
// Claude Code 2.1.356 keeps its list with the Task tools. Shapes follow a real run and sdk-tools.d.ts.
const taskUse = (id: string, name: string, input: object, extra: object = {}) =>
  ({ type: 'assistant', ...extra, message: { model: 'fixture', content: [{ type: 'tool_use', id, name, input }] } });
const taskResult = (id: string, result: object, failed = false, extra: object = {}) =>
  ({ type: 'user', ...extra, tool_use_result: result,
    message: { content: [{ type: 'tool_result', tool_use_id: id, content: 'Task updated', ...(failed && { is_error: true }) }] } });
const created = (taskId: string, subject: string) => ({ task: { id: taskId, subject, description: subject } });
const updated = (taskId: string, success = true) => ({ success, taskId, updatedFields: ['status'] });

describe('Plan updates from CLI agents', () => {
  it('follows Claude Code’s to-do list and ignores rejected calls and sub-agents', () => {
    const c = cli('claude');
    c.send(todoWrite('t1', [todo('Read the parser', 'in_progress', 'Reading the parser'), todo('Add tests', 'pending'), todo('Run checks', 'pending')]));
    expect(c.events).toHaveLength(0); // Waits for the tool result.
    c.send(toolResult('t1'));
    expect(c.events).toHaveLength(1);
    expect(c.events[0]).toMatchObject({ roomId: 'room', messageId: 'msg', plan: { providerId: 'claude', source: 'claude' } });
    expect(c.events[0].plan.steps[0]).toEqual({ text: 'Read the parser', status: 'in_progress', activeText: 'Reading the parser' });
    // activeForm equal to the step adds nothing.
    expect(c.events[0].plan.steps[1]).toEqual({ text: 'Add tests', status: 'pending' });

    c.send(todoWrite('t2', [todo('Rejected list', 'completed')]), toolResult('t2', true));
    c.send(todoWrite('sub', [todo('Sub-agent step', 'pending')], { parent_tool_use_id: 'agent' }),
      { type: 'user', parent_tool_use_id: 'agent', message: { content: [{ type: 'tool_result', tool_use_id: 'sub', content: 'ok' }] } });
    expect(c.events).toHaveLength(1);

    const next = [todo('Read the parser', 'completed'), todo('Add tests', 'in_progress', 'Adding tests'), todo('Run checks', 'pending')];
    c.send(todoWrite('t3', next), toolResult('t3'), todoWrite('t4', next), toolResult('t4'));
    expect(c.statuses()).toEqual([['in_progress', 'pending', 'pending'], ['completed', 'in_progress', 'pending']]);
    c.send({ type: 'result', subtype: 'success', result: 'Finished' });
    expect(c.parser.end()).toMatchObject({ text: 'Finished', error: '' });
    // The plan is saved on the message and no activity row is added for it.
    expect(c.message.plans).toEqual([c.events[1].plan]);
    expect(c.message.steps).toBeUndefined();
  });

  it('follows Claude Code’s Task tools one task at a time', () => {
    const c = cli('claude');
    const shown = () => c.events.at(-1)!.plan.steps.map(step => [step.text, step.status, step.activeText ?? '']);
    c.send(taskUse('c1', 'TaskCreate', { subject: 'List the files', description: 'd', activeForm: 'Listing the files' }));
    expect(c.events).toHaveLength(0); // Waits for the result, which holds the task's id.
    c.send(taskResult('c1', created('1', 'List the files')),
      taskUse('c2', 'TaskCreate', { subject: 'Read notes', description: 'd' }), taskResult('c2', created('2', 'Read notes')));
    expect(shown()).toEqual([['List the files', 'pending', 'Listing the files'], ['Read notes', 'pending', '']]);
    expect(c.events[0].plan.steps[0].id).toBe('1');

    c.send(taskUse('u1', 'TaskUpdate', { taskId: '1', status: 'in_progress' }), taskResult('u1', updated('1')));
    expect(shown()[0]).toEqual(['List the files', 'in_progress', 'Listing the files']);
    // A rejected call, a failed update, an unknown task and a sub-agent's task change nothing.
    c.send(taskUse('u2', 'TaskUpdate', { taskId: '2', status: 'completed' }), taskResult('u2', {}, true),
      taskUse('u3', 'TaskUpdate', { taskId: '2', status: 'completed' }), taskResult('u3', updated('2', false)),
      taskUse('u4', 'TaskUpdate', { taskId: '9', status: 'completed' }), taskResult('u4', updated('9')),
      taskUse('s1', 'TaskCreate', { subject: 'Sub-agent task', description: 'd' }, { parent_tool_use_id: 'agent' }),
      taskResult('s1', created('3', 'Sub-agent task'), false, { parent_tool_use_id: 'agent' }));
    expect(c.events).toHaveLength(3);
    // A create whose result has no id cannot be followed, so it is left out.
    c.send(taskUse('c3', 'TaskCreate', { subject: 'No id', description: 'd' }), taskResult('c3', {}));
    expect(c.events).toHaveLength(3);

    c.send(taskUse('u5', 'TaskUpdate', { taskId: '1', status: 'completed', subject: 'List src' }), taskResult('u5', updated('1')),
      taskUse('u6', 'TaskUpdate', { taskId: '2', status: 'in_progress', activeForm: 'Reading notes' }), taskResult('u6', updated('2')));
    expect(shown()).toEqual([['List src', 'completed', 'Listing the files'], ['Read notes', 'in_progress', 'Reading notes']]);
    // TaskList reports the whole list, and a deleted task leaves it.
    c.send(taskUse('l1', 'TaskList', {}), taskResult('l1', { tasks: [
      { id: '2', subject: 'Read notes', status: 'completed', blockedBy: [] }, { id: '1', subject: 'List src', status: 'completed', blockedBy: [] }] }));
    expect(shown()).toEqual([['Read notes', 'completed', 'Reading notes'], ['List src', 'completed', 'Listing the files']]);
    c.send(taskUse('u7', 'TaskUpdate', { taskId: '1', status: 'deleted' }), taskResult('u7', updated('1')));
    expect(shown()).toEqual([['Read notes', 'completed', 'Reading notes']]);
    expect(c.events.every(e => e.plan.source === 'claude' && !e.plan.doneOnly)).toBe(true);
    expect(c.message.steps).toBeUndefined();
  });

  it('shows Codex’s to-do list with only the done state it reports', () => {
    const c = cli('chatgpt');
    const list = (...done: boolean[]) => ({ id: 'item_2', type: 'todo_list',
      items: ['Read the parser', 'Write tests', 'Run checks'].map((text, i) => ({ text, completed: done[i] })) });
    c.send({ type: 'thread.started', thread_id: 'fixture' }, { type: 'turn.started' },
      { type: 'item.started', item: list(false, false, false) },
      { type: 'item.updated', item: list(true, false, false) },
      { type: 'item.updated', item: list(true, true, false) },
      { type: 'item.completed', item: list(true, true, false) },
      { type: 'item.completed', item: { id: 'item_3', type: 'agent_message', text: 'Answer' } },
      { type: 'turn.completed', usage: { input_tokens: 5, output_tokens: 2 } });
    expect(c.statuses()).toEqual([
      ['pending', 'pending', 'pending'], ['completed', 'pending', 'pending'], ['completed', 'completed', 'pending']]);
    expect(c.events.every(e => e.plan.doneOnly && e.plan.source === 'codex')).toBe(true);
    expect(c.events.flatMap(e => e.plan.steps).some(step => step.status === 'in_progress')).toBe(false);
    expect(c.parser.end()).toMatchObject({ text: 'Answer', error: '' });
  });

  it('reads Gemini CLI’s write_todos only when the call succeeds', () => {
    const c = cli('gemini');
    const call = (tool_id: string, todos: object[]) => ({ type: 'tool_use', tool_name: 'write_todos', tool_id, parameters: { todos } });
    c.send({ type: 'init', model: 'gemini-2.5-pro' },
      call('w1', [{ description: 'Find the bug', status: 'completed' }, { description: 'Old idea', status: 'cancelled' },
        { description: 'Needs a log file', status: 'blocked' }, { description: 'Fix it', status: 'in_progress' }]),
      { type: 'tool_result', tool_id: 'w1', status: 'success', output: 'Set 4 todo(s)' },
      // Gemini CLI's plan approval mode denies the tool. Nothing changes.
      call('w2', [{ description: 'Denied', status: 'pending' }]),
      { type: 'tool_result', tool_id: 'w2', status: 'error', error: { message: 'Denied by policy' } },
      { type: 'result', status: 'success', stats: {} });
    expect(c.statuses()).toEqual([['completed', 'cancelled', 'blocked', 'in_progress']]);
    expect(planProgress(c.events[0].plan)).toMatchObject({ done: 1, total: 3, current: { text: 'Fix it' } });
  });

  it('reports no plan for Antigravity, which has no to-do list in its output', () => {
    const c = cli('gemini');
    c.send({ event: 'init', conversation_id: 'c', init: { model: 'fixture' } },
      { event: 'step_update', step_update: { conversation_id: 'c', step_index: 1, step_type: 'tool', state: 'DONE',
        tool_name: 'task_boundary', tool_info: { parameters: { TaskName: 'Planning', TaskStatus: 'Reading files' } } } },
      { event: 'result', result: { conversation_id: 'c', status: 'SUCCESS', response: 'Done' } });
    expect(c.events).toHaveLength(0);
    expect(c.parser.end()).toMatchObject({ text: 'Done', error: '' });
  });

  it('stops reporting once the run is stopped', () => {
    const c = cli('claude');
    c.controller.abort();
    c.send(todoWrite('t1', [todo('Late', 'pending')]), toolResult('t1'));
    expect(c.events).toHaveLength(0);
    const log = new WorkLog('room', c.message, c.controller.signal, () => { throw new Error('No events after Stop'); });
    log.plan('claude', { source: 'claude', steps: [{ text: 'Late', status: 'pending' }] });
    expect(c.message.plans).toBeUndefined();
  });
});

describe('Plan records', () => {
  it('keeps a bounded copy of what the agent sent', () => {
    const update: PlanUpdate = { source: 'claude', steps: [
      { text: '  Many   spaces ', status: 'pending' },
      { text: '', status: 'pending' },
      { text: 'Bad status', status: 'done' as never },
      { text: 'x'.repeat(400), status: 'completed', activeText: 'x'.repeat(400) },
      ...Array.from({ length: 60 }, (_, i) => ({ text: 'Step ' + i, status: 'pending' as const })),
    ] };
    const plan = makePlan('claude', update, 7);
    expect(plan.steps).toHaveLength(MAX_PLAN_STEPS);
    expect(plan.more).toBe(62 - MAX_PLAN_STEPS);
    expect(plan.steps[0]).toEqual({ text: 'Many spaces', status: 'pending' });
    expect(plan.steps[1].text).toHaveLength(300);
    expect(plan.steps[1].activeText).toBeUndefined();
    expect(plan).toMatchObject({ providerId: 'claude', source: 'claude', updatedAt: 7 });
    expect(plan.doneOnly).toBeUndefined();
  });

  it('keeps one plan per agent and the newer copy when a saved room arrives late', () => {
    const plan = (providerId: ProviderId, updatedAt: number, text = 'Step'): AgentPlan =>
      ({ providerId, source: 'claude', updatedAt, steps: [{ text, status: 'pending' }] });
    const merged = mergePlan(mergePlan([plan('claude', 1)], plan('chatgpt', 2)), plan('claude', 3, 'Newer'));
    expect(merged.map(p => [p.providerId, p.steps[0].text])).toEqual([['claude', 'Newer'], ['chatgpt', 'Step']]);
    const saved = [plan('claude', 5, 'Saved'), plan('chatgpt', 1, 'Old')];
    const live = [plan('claude', 4, 'Live'), plan('chatgpt', 6, 'Live'), plan('gemini', 2)];
    expect(newerPlans(saved, live)!.map(p => p.steps[0].text)).toEqual(['Saved', 'Live', 'Step']);
    expect(newerPlans(saved, undefined)).toBe(saved);
  });
});

describe('Plans through the real CLI adapter', () => {
  function simulate(lines: unknown[]) {
    vi.mocked(spawn).mockImplementationOnce(() => {
      const child = Object.assign(new EventEmitter(), { stdout: new PassThrough(), stderr: new PassThrough(), stdin: new PassThrough() });
      queueMicrotask(() => {
        const data = Buffer.from(lines.map(line => JSON.stringify(line)).join('\n') + '\n');
        for (let i = 0; i < data.length; i += 9) child.stdout.write(data.subarray(i, i + 9));
        child.emit('close', 0);
      });
      return child as unknown as ReturnType<typeof spawn>;
    });
  }
  const base = (providerId: ProviderId, cliPath: string, plans: PlanUpdate[]): CompletionRequest => ({
    providerId, cliPath, mode: 'cli', model: 'default', readOnly: true, systemPrompt: 'S', messages: [{ role: 'user', content: 'Hi' }],
    onWork: () => () => {}, onPlan: plan => plans.push(plan),
  });

  it('gives Claude Code its to-do tool only when the plan is shown, and relays the list', async () => {
    const plans: PlanUpdate[] = [];
    simulate([todoWrite('t1', [todo('Inspect', 'in_progress'), todo('Answer', 'pending')]), toolResult('t1'),
      { type: 'result', subtype: 'success', result: 'Done' }]);
    const reply = await runCliProvider(base('claude', 'claude.exe', plans));
    expect(reply.text).toBe('Done');
    expect(vi.mocked(spawn).mock.calls[0][1]).toEqual(
      expect.arrayContaining(['--tools', 'Read,Grep,Glob,TodoWrite,TaskCreate,TaskUpdate,TaskList,TaskGet']));
    expect(plans).toEqual([{ source: 'claude', steps: [
      { text: 'Inspect', status: 'in_progress', activeText: 'Inspect' }, { text: 'Answer', status: 'pending', activeText: 'Answer' }] }]);
    // Calls that do not show a plan keep the read-only tools exactly as before.
    const { onPlan: _unused, ...plain } = base('claude', 'claude.exe', []);
    expect(buildCliArgs(plain)).toEqual(expect.arrayContaining(['--tools', 'Read,Grep,Glob']));
  });

  it('relays Codex’s to-do list from codex exec --json', async () => {
    const plans: PlanUpdate[] = [];
    const item = { id: 'item_0', type: 'todo_list', items: [{ text: 'Inspect', completed: true }, { text: 'Answer', completed: false }] };
    simulate([{ type: 'item.started', item }, { type: 'item.completed', item: { id: 'item_1', type: 'agent_message', text: 'Done' } },
      { type: 'turn.completed', usage: { input_tokens: 1, output_tokens: 1 } }]);
    const reply = await runCliProvider(base('chatgpt', 'codex.exe', plans));
    expect(reply.text).toBe('Done');
    expect(vi.mocked(spawn).mock.calls[0][1]).toEqual(expect.arrayContaining(['-c', 'tools.update_plan.enabled=true']));
    expect(plans).toEqual([{ source: 'codex', doneOnly: true, steps: [{ text: 'Inspect', status: 'completed' }, { text: 'Answer', status: 'pending' }] }]);
    const { onPlan: _unused, ...plain } = base('chatgpt', 'codex.exe', []);
    expect(buildCliArgs(plain).join(' ')).not.toContain('update_plan');
  });
});

function harness(complete: ProviderRunner['complete']) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'room-plans-'));
  dirs.push(dir);
  const store = new SecretAndDataStore(path.join(dir, 'data'));
  const unused = async (): Promise<never> => { throw new Error('Not expected'); };
  const provider: ProviderRunner = { complete, detectClis: unused, listOllamaModels: unused, listProviderModels: unused, testConnection: unused };
  const room = store.createRoom('Plans', null, false);
  const events: StreamEvent[] = [];
  const engine = new OrchestratorEngine(store, provider, new WorkspaceService(), new TerminalService(), e => events.push(e));
  return { store, room, events, engine };
}
const reply = (text: string) => ({ text, toolCalls: [], rawModel: 'fixture', inputTokens: 1, outputTokens: 1 });
const steps = (...statuses: AgentPlan['steps'][number]['status'][]) =>
  statuses.map((status, i) => ({ text: 'Step ' + (i + 1), status }));
const planEvents = (events: StreamEvent[]) =>
  events.filter((e): e is Extract<StreamEvent, { type: 'plan_updated' }> => e.type === 'plan_updated');

describe('Plans in rooms', () => {
  it('streams the lead agent’s plan and saves its final state with the answer', async () => {
    const { store, room, events, engine } = harness(async (_id, req) => {
      req.onPlan?.({ source: 'claude', steps: steps('in_progress', 'pending') });
      req.onPlan?.({ source: 'claude', steps: steps('completed', 'completed') });
      return reply('All done');
    });
    await engine.sendUserMessage(room.id, 'Fix the parser');
    const message = store.getRoom(room.id)!.messages.at(-1)!;
    expect(message.content).toBe('All done');
    expect(message.plans).toHaveLength(1);
    expect(message.plans![0]).toMatchObject({ providerId: 'claude', steps: steps('completed', 'completed') });
    const updates = planEvents(events);
    expect(updates.map(e => e.plan.steps.map(s => s.status))).toEqual([['in_progress', 'pending'], ['completed', 'completed']]);
    expect(updates.every(e => e.messageId === message.id)).toBe(true);
  });

  it('keeps each Council member’s plan apart and leaves the judge out', async () => {
    const asked: ProviderId[] = [];
    const { store, room, events, engine } = harness(async (id, req) => {
      if (req.systemPrompt.includes('Council Judge')) {
        expect(req.onPlan).toBeUndefined();
        return reply('Combined');
      }
      asked.push(id);
      req.onPlan?.({ source: id === 'chatgpt' ? 'codex' : 'claude', steps: [{ text: 'Plan by ' + id, status: 'completed' }] });
      return reply('Answer from ' + id);
    });
    await engine.sendUserMessage(room.id, 'Compare approaches', { modeOverride: 'council' });
    const message = store.getRoom(room.id)!.messages.at(-1)!;
    expect(asked.length).toBeGreaterThan(1);
    expect(message.plans!.map(p => p.providerId).sort()).toEqual([...asked].sort());
    for (const plan of message.plans!) expect(plan.steps[0].text).toBe('Plan by ' + plan.providerId);
    expect(planEvents(events)).toHaveLength(asked.length);
  });

  it('shows Pipeline plans on the stage that made them', async () => {
    const { store, room, engine } = harness(async (_id, req) => {
      const stage = req.messages[0].content.startsWith('Stage 1') ? 'plan' : req.messages[0].content.startsWith('Stage 3') ? 'review' : 'build';
      req.onPlan?.({ source: 'claude', steps: [{ text: stage + ' step', status: 'completed' }] });
      return reply('Output for ' + stage);
    });
    await engine.sendUserMessage(room.id, 'Build auth module', { modeOverride: 'pipeline' });
    const stages = store.getRoom(room.id)!.messages.filter(m => m.role === 'assistant');
    expect(stages.map(m => m.plans?.[0]?.steps[0].text)).toEqual(['plan step', 'build step', 'review step']);
  });

  it('saves the last reported plan when the run is stopped', async () => {
    const { store, room, events, engine } = harness(async (_id, req) => {
      req.onPlan?.({ source: 'claude', steps: steps('completed', 'in_progress') });
      return new Promise((_, reject) => req.signal?.addEventListener('abort', () => reject(new Error('Stopped')), { once: true }));
    });
    const sending = engine.sendUserMessage(room.id, 'Long task').catch(() => undefined);
    await vi.waitFor(() => expect(planEvents(events)).toHaveLength(1));
    engine.abortRoom(room.id);
    await sending;
    const message = store.getRoom(room.id)!.messages.at(-1)!;
    expect(message.plans![0].steps.map(s => s.status)).toEqual(['completed', 'in_progress']);
  });
});
