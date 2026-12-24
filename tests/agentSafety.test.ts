import { afterEach, describe, expect, it, vi } from 'vitest';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { CostTracker } from '../electron/orchestrator/costTracker';
import { OrchestratorEngine } from '../electron/orchestrator/orchestratorEngine';
import { runWithTimeBox } from '../electron/orchestrator/runManager';
import type { ProviderRunner } from '../electron/providers/providerRegistry';
import { CUT_OFF_CALL, type CompletionResponse, type ParsedToolCall } from '../electron/providers/types';
import { SecretAndDataStore } from '../electron/services/secretStore';
import { TerminalService } from '../electron/services/terminalService';
import { WorkspaceService } from '../electron/services/workspaceService';
import type { AppSettings, CommandRequest, StreamEvent } from '../shared/types';
import { commandSize, visibleCommand } from '../src/activity';

const dirs: string[] = [];
function temp() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'room-safety-'));
  dirs.push(dir);
  return dir;
}
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  for (const dir of dirs.splice(0)) fs.rmSync(dir, { recursive: true, force: true });
});

function setup(complete: ProviderRunner['complete'], options: Partial<AppSettings> = {}) {
  const store = new SecretAndDataStore(temp());
  const settings = store.getSettings();
  for (const p of Object.values(settings.providers)) p.mode = 'api';
  store.saveSettings({ ...settings, ...options });
  const root = temp();
  fs.writeFileSync(path.join(root, 'sample.txt'), 'original');
  const room = store.createRoom('Safety', root);
  const events: StreamEvent[] = [];
  const listeners = new Set<(request: CommandRequest) => void>();
  const terminal = new TerminalService();
  const command = vi.spyOn(terminal, 'runCommand').mockImplementation(async o => ({
    command: o.command, exitCode: 0, runId: 'fake', stdout: 'command output', stderr: '', durationMs: 1,
  }));
  const unused = async (): Promise<never> => { throw new Error('Unexpected provider operation'); };
  const engine = new OrchestratorEngine(store,
    { complete, detectClis: unused, testConnection: unused, listOllamaModels: unused, listProviderModels: unused },
    new WorkspaceService(), terminal, event => {
      events.push(event);
      if (event.type === 'command_requested') for (const notify of listeners) notify(event.request);
    });
  const asked = () => new Promise<CommandRequest>(resolve => {
    const once = (request: CommandRequest) => { listeners.delete(once); resolve(request); };
    listeners.add(once);
  });
  return { store, root, room, engine, events, command, asked, listeners };
}
const reply = (text: string, toolCalls: ParsedToolCall[] = [], extra: Partial<CompletionResponse> = {}): CompletionResponse =>
  ({ text, toolCalls, rawModel: 'gpt-4.1', inputTokens: 5, outputTokens: 5, ...extra });
const run = (command: string, id = 'cmd'): ParsedToolCall => ({ id, name: 'run_command', arguments: { command } });

describe('Command approval', () => {
  it('waits for approval and then runs exactly what was shown', async () => {
    const s = setup(async (_id, req) => req.messages.at(-1)?.role === 'tool' ? reply('Finished') : reply('', [run('npm test -- --run')]));
    const asked = s.asked();
    const task = s.engine.sendUserMessage(s.room.id, 'Run the tests');
    const request = await asked;
    expect(request).toMatchObject({ roomId: s.room.id, providerId: 'claude', command: 'npm test -- --run', cwd: s.root });
    expect(s.command).not.toHaveBeenCalled();
    // A reloaded window can still find the request.
    expect(s.engine.commandRequests()).toEqual([request]);
    expect(s.engine.answerCommand('another-id', true)).toBe(false);
    expect(s.command).not.toHaveBeenCalled();
    expect(s.engine.answerCommand(request.id, true)).toBe(true);
    expect(s.engine.answerCommand(request.id, true)).toBe(false);
    const saved = await task;
    expect(s.command).toHaveBeenCalledTimes(1);
    expect(s.command.mock.calls[0][0]).toMatchObject({ command: 'npm test -- --run', cwd: s.root });
    expect(saved.messages.at(-1)).toMatchObject({ content: 'Finished', steps: [{ kind: 'command', state: 'done', detail: 'Exit 0' }] });
    expect(s.engine.commandRequests()).toEqual([]);
    expect(s.events.filter(e => e.type === 'command_resolved'))
      .toEqual([{ type: 'command_resolved', roomId: s.room.id, requestId: request.id }]);
  });

  it('never runs a declined command, tells the agent and does not ask again for it', async () => {
    let round = 0;
    const results: string[] = [];
    const s = setup(async (id, req) => {
      expect(id).toBe('claude');
      const last = req.messages.at(-1)!;
      if (last.role === 'tool') results.push(last.content);
      return ++round <= 3 ? reply('', [run('del /s *')]) : reply('That needs your approval.');
    }, { maxLeadStepsBeforeCollaborate: 1 });
    let questions = 0;
    s.listeners.add(request => { questions++; queueMicrotask(() => s.engine.answerCommand(request.id, false)); });
    const saved = await s.engine.sendUserMessage(s.room.id, 'Clean up');
    expect(s.command).not.toHaveBeenCalled();
    expect(questions).toBe(1);
    expect(results).toHaveLength(3);
    expect(results.every(r => r.includes('declined this command'))).toBe(true);
    expect(saved.messages.at(-1)!.steps!.map(x => [x.state, x.detail])).toEqual(Array(3).fill(['skipped', 'Declined']));
    // Declining is the user's choice, so it doesn't call in the team.
    expect(s.events.some(e => e.type === 'escalation_triggered')).toBe(false);
  });

  it('treats anything other than an explicit yes as a no', async () => {
    const s = setup(async (_id, req) => req.messages.at(-1)?.role === 'tool' ? reply('Done') : reply('', [run('echo a')]));
    s.listeners.add(request => queueMicrotask(() => s.engine.answerCommand(request.id, 'yes' as unknown as boolean)));
    await s.engine.sendUserMessage(s.room.id, 'Go');
    expect(s.command).not.toHaveBeenCalled();
  });

  it('asks separately for each command', async () => {
    const s = setup(async (_id, req) => req.messages.at(-1)?.role === 'tool' ? reply('Done') : reply('', [run('first', 'a'), run('second', 'b')]));
    s.listeners.add(request => queueMicrotask(() => s.engine.answerCommand(request.id, request.command === 'second')));
    await s.engine.sendUserMessage(s.room.id, 'Go');
    expect(s.command.mock.calls.map(c => c[0].command)).toEqual(['second']);
  });

  it('clears the request when the run stops, and a late approval does nothing', async () => {
    const s = setup(async () => reply('', [run('echo late')]));
    const asked = s.asked();
    const task = s.engine.sendUserMessage(s.room.id, 'Go');
    const request = await asked;
    s.engine.abortRoom(s.room.id);
    await task;
    expect(s.engine.commandRequests()).toEqual([]);
    expect(s.engine.answerCommand(request.id, true)).toBe(false);
    expect(s.command).not.toHaveBeenCalled();
    expect(s.events.some(e => e.type === 'command_resolved')).toBe(true);
    expect(s.store.getRoom(s.room.id)!.messages.at(-1)!.steps!.at(-1)!.state).toBe('stopped');
  });

  it('does not count waiting time against the lead', async () => {
    const s = setup(async (_id, req) => req.messages.at(-1)?.role === 'tool' ? reply('Finished') : reply('', [run('echo ok')]),
      { maxLeadSecondsBeforeCollaborate: 45 });
    const start = Date.now();
    const clock = vi.spyOn(Date, 'now').mockReturnValue(start);
    s.listeners.add(request => {
      clock.mockReturnValue(start + 10 * 60_000);
      queueMicrotask(() => s.engine.answerCommand(request.id, true));
    });
    const saved = await s.engine.sendUserMessage(s.room.id, 'Go');
    expect(saved.messages.at(-1)!.content).toBe('Finished');
    const elapsed = s.events.flatMap(e => e.type === 'status' && e.elapsedMs !== undefined ? [e.elapsedMs] : []);
    expect(elapsed).toEqual([0, 0]);
  });

  it('shows hidden and reordering characters, and the size of long commands', () => {
    expect(visibleCommand('echo ok\r\necho\tb')).toBe('echo ok\necho\tb');
    expect(visibleCommand('a\u202Eb\u200Bc\rd\u00A0e\u001B')).toBe('a\\u{202E}b\\u{200B}c\\u{D}d\\u{A0}e\\u{1B}');
    expect(commandSize('npm test')).toBe('');
    expect(commandSize('echo ok' + '\n'.repeat(30) + 'del x')).toBe('31 lines, 42 characters');
  });
});

describe('Incomplete replies', () => {
  it('marks a cut-off answer in the chat and closes an open code block', async () => {
    const s = setup(async () => reply('Here is the file:\n```ts\nconst a = 1;', [], { truncated: true }));
    const saved = await s.engine.sendUserMessage(s.room.id, 'Write it');
    expect(saved.messages.at(-1)!.content).toBe(
      'Here is the file:\n```ts\nconst a = 1;\n```\n\n**Reply cut off.** The model reached its output limit. Ask it to continue.');
  });

  it('explains an empty reply that used the whole limit', async () => {
    const s = setup(async () => reply('', [], { truncated: true }));
    await s.engine.sendUserMessage(s.room.id, 'Write it');
    expect(s.events).toContainEqual(expect.objectContaining({
      type: 'run_error', error: expect.stringContaining('output limit before it wrote an answer') }));
    expect(s.store.getCosts().totalCostUsd).toBeGreaterThan(0);
  });

  it.each(['run_command', 'propose_file_edit', 'read_file'])('does not act on an incomplete %s call', async name => {
    let told = '';
    const s = setup(async (_id, req) => {
      const last = req.messages.at(-1)!;
      if (last.role !== 'tool') return reply('', [{ id: 'x', name, arguments: {}, error: CUT_OFF_CALL }], { truncated: true });
      told = last.content;
      return reply('Explained instead');
    });
    const saved = await s.engine.sendUserMessage(s.room.id, 'Change it');
    expect(told).toBe(CUT_OFF_CALL);
    expect(s.command).not.toHaveBeenCalled();
    expect(s.events.some(e => e.type === 'command_requested')).toBe(false);
    expect(saved.diffProposals).toEqual([]);
    expect(saved.messages.at(-1)!.content).toBe('Explained instead');
  });

  it('does not apply an edit when the approving review was cut off', async () => {
    const s = setup(async (id, req) => {
      if (id !== 'claude') return reply('VERDICT: APPROVED\nBut there is one serious', [], { truncated: true });
      return req.messages.at(-1)?.role === 'tool' ? reply('Done') : reply('', [{ id: 'e', name: 'propose_file_edit',
        arguments: { path: 'sample.txt', new_content: 'changed', explanation: 'Update' } }]);
    }, { autoApplyEdits: true });
    const saved = await s.engine.sendUserMessage(s.room.id, 'Change it');
    expect(saved.diffProposals[0]).toMatchObject({ status: 'pending', review: { verdict: 'comment' } });
    expect(fs.readFileSync(path.join(s.root, 'sample.txt'), 'utf8')).toBe('original');
  });
});

describe('Reply length and budget', () => {
  function tracker(sessionBudgetUsd: number) {
    const store = new SecretAndDataStore(temp());
    const settings = store.getSettings();
    store.saveSettings({ ...settings, sessionBudgetUsd, taskBudgetUsd: 0 });
    const costs = new CostTracker(store);
    return (id: 'claude' | 'chatgpt' | 'openrouter', model: string, reasoningEffort: 'default' | 'high' | 'max' = 'default') =>
      costs.reserve('room', { ...settings.providers[id], mode: 'api', model, reasoningEffort }, {}).maxOutputTokens!;
  }

  it('leaves room for a long answer and reasoning, within what the model supports', () => {
    const limit = tracker(0);
    expect(limit('claude', 'default')).toBe(48_384);
    expect(limit('chatgpt', 'gpt-5.5', 'max')).toBe(81_152);
    expect(limit('openrouter', 'anthropic/claude-sonnet-5.5', 'high')).toBe(48_384);
    expect(limit('chatgpt', 'gpt-4o')).toBe(16_384);
  });

  it('shortens the limit as the budget runs low so several agents can still reply', () => {
    const limit = tracker(0.4);
    const limits = [1, 2, 3].map(() => limit('claude', 'default'));
    expect(limits[0]).toBeLessThan(21_000);
    expect(limits[0]).toBeGreaterThan(limits[1]);
    expect(limits[2]).toBeGreaterThanOrEqual(4096);
  });
});

describe('Saved settings', () => {
  it('moves retired models to current ones and keeps other choices', () => {
    const store = new SecretAndDataStore(temp());
    const settings = store.getSettings();
    settings.providers.claude.model = 'claude-sonnet-4-20250514';
    settings.providers.openrouter.model = 'anthropic/claude-sonnet-4';
    store.saveSettings(settings);
    expect(store.getSettings().providers.claude.model).toBe('claude-sonnet-5-5');
    expect(store.getSettings().providers.openrouter.model).toBe('anthropic/claude-sonnet-5.5');
    settings.providers.claude.model = 'claude-opus-4-8';
    store.saveSettings(settings);
    expect(store.getSettings().providers.claude.model).toBe('claude-opus-4-8');
  });
});

describe('Lead time limit', () => {
  const wait = (seconds: number) => vi.advanceTimersByTimeAsync(seconds * 1000);
  const edit: ParsedToolCall = { id: 'e', name: 'propose_file_edit',
    arguments: { path: 'sample.txt', new_content: 'changed', explanation: 'Update' } };
  const escalated = (events: StreamEvent[]) => events.some(e => e.type === 'escalation_triggered');
  const fakeClock = () => vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] });

  it('lets a long edit finish, and leaves time for the steps after it', async () => {
    fakeClock();
    let reviewed = false;
    const s = setup(async (id, req) => {
      if (id !== 'claude') {
        reviewed = true;
        await wait(60);
        return reply('VERDICT: CHANGES_REQUESTED\nAdd a test.');
      }
      if (req.messages.at(-1)?.role === 'tool') {
        await wait(20);
        req.signal!.throwIfAborted();
        return reply('Finished');
      }
      await wait(10);
      for (let i = 0; i < 20; i++) { req.onWriting!(); await wait(10); }
      req.signal!.throwIfAborted();
      return reply('', [edit]);
    }, { maxLeadSecondsBeforeCollaborate: 45, autoReviewEdits: true });
    const saved = await s.engine.sendUserMessage(s.room.id, 'Rewrite the file');
    expect(reviewed).toBe(true);
    expect(saved.diffProposals).toHaveLength(1);
    expect(saved.messages.at(-1)!.content).toBe('Finished');
    expect(escalated(s.events)).toBe(false);
  });

  it('still calls in the team when the lead is quiet for too long', async () => {
    fakeClock();
    let stopped = false;
    const s = setup(async (id, req) => {
      if (id !== 'claude' || stopped) return reply('Try this');
      await wait(46);
      stopped = req.signal!.aborted;
      req.signal!.throwIfAborted();
      return reply('Too late');
    }, { maxLeadSecondsBeforeCollaborate: 45 });
    await s.engine.sendUserMessage(s.room.id, 'Find the bug');
    expect(stopped).toBe(true);
    expect(s.events).toContainEqual(expect.objectContaining({
      type: 'escalation_triggered', reason: expect.stringContaining('Time-box reached (45s') }));
  });

  // Each step is seconds to wait, then what the model does.
  async function attempt(...steps: Array<[number, boolean?]>) {
    fakeClock();
    let stoppedAt: number | undefined;
    const start = Date.now();
    const result = await runWithTimeBox(new AbortController().signal, 45_000, async (signal, writing) => {
      signal.addEventListener('abort', () => { stoppedAt = (Date.now() - start) / 1000; });
      for (const [seconds, active] of steps) {
        await wait(seconds);
        signal.throwIfAborted();
        if (active !== undefined) writing(active);
      }
      return 'done';
    });
    return { stoppedAt, value: result.value, timedOut: result.timedOut, writing: result.writingMs / 1000 };
  }

  it('stops a reply that goes quiet after the limit', async () => {
    expect(await attempt([40, true], [10, true], [100])).toEqual({ stoppedAt: 65, value: undefined, timedOut: true, writing: 10 });
  });

  it('does not treat an early sentence or project reading as writing', async () => {
    expect(await attempt([1, true], [2, false], [100])).toMatchObject({ stoppedAt: 45, timedOut: true, writing: 0 });
    expect(await attempt([1, true], [30, true], [100])).toMatchObject({ stoppedAt: 46, timedOut: true, writing: 0 });
  });

  it('counts only the writing as writing', async () => {
    expect(await attempt([30], [1, true], [10, true], [10, true], [10, true], [1])).toEqual(
      { stoppedAt: undefined, value: 'done', timedOut: false, writing: 30 });
  });

  it('stops as soon as the writing ends when the time is up', async () => {
    expect(await attempt([40, true], [10, true], [2, false], [100])).toMatchObject({ stoppedAt: 55, timedOut: true, writing: 10 });
    expect(await attempt([44, true], [2, false], [100])).toMatchObject({ stoppedAt: 46, timedOut: true, writing: 0 });
  });

  it('stops at once with the run, even while writing', async () => {
    const parent = new AbortController();
    await expect(runWithTimeBox(parent.signal, 45_000, async (signal, writing) => {
      writing();
      parent.abort();
      signal.throwIfAborted();
    })).rejects.toThrow(/abort/i);
  });
});
