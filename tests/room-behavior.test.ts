// Optional regression checks for AI Agent Room. Put this file under tests/.
// Each assertion describes desired behavior. Uses disposable data, fake providers and a stub terminal.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { OrchestratorEngine } from '../electron/orchestrator/orchestratorEngine';
import type { ProviderRunner } from '../electron/providers/providerRegistry';
import type { CompletionResponse, ParsedToolCall } from '../electron/providers/types';
import { SecretAndDataStore } from '../electron/services/secretStore';
import { TerminalService } from '../electron/services/terminalService';
import { WorkspaceService } from '../electron/services/workspaceService';
import type { AppSettings, StreamEvent } from '../shared/types';

const scratch = new Set<string>();
function tempDir() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'agent-room-review-'));
  scratch.add(dir);
  return dir;
}
afterEach(() => {
  vi.restoreAllMocks();
  for (const dir of scratch) fs.rmSync(dir, { recursive: true, force: true });
  scratch.clear();
});

function reply(text: string, toolCalls: ParsedToolCall[] = []): CompletionResponse {
  return { text, toolCalls, rawModel: 'gpt-4.1', inputTokens: 50, outputTokens: 20 };
}

function suggest() {
  return reply('Proposing an update.', [{
    id: 'edit',
    name: 'propose_file_edit',
    arguments: { path: 'sample.txt', new_content: 'updated-file-fixture', explanation: 'Update' },
  }]);
}

function fixture(complete: ProviderRunner['complete'], options: Partial<AppSettings> = {}) {
  const store = new SecretAndDataStore(tempDir());
  const settings = store.getSettings();
  for (const p of Object.values(settings.providers)) p.mode = 'api';
  store.saveSettings({ ...settings, ...options });
  const root = tempDir();
  const room = store.createRoom('Review', root);
  const events: StreamEvent[] = [];
  const terminal = new TerminalService();
  const command = vi.spyOn(terminal, 'runCommand').mockImplementation(async (opts) => ({
    command: opts.command, exitCode: 0, runId: 'fake', stdout: 'simulated success', stderr: '', durationMs: 1,
  }));
  const unused = async (): Promise<never> => { throw new Error('Unexpected provider operation'); };
  const runner: ProviderRunner = {
    complete, detectClis: unused, testConnection: unused, listOllamaModels: unused, listProviderModels: unused,
  };
  const engine = new OrchestratorEngine(store, runner, new WorkspaceService(), terminal, e => events.push(e));
  return { store, root, room, engine, events, command };
}

describe('Preserving user work', () => {
  it('keeps a manual edit made while a proposal was awaiting approval', () => {
    const root = tempDir();
    const file = path.join(root, 'sample.txt');
    const workspace = new WorkspaceService();
    fs.writeFileSync(file, 'original');
    const p = workspace.createDiffProposal(root, 'sample.txt', 'proposed', 'claude', 'room', 'Update');
    fs.writeFileSync(file, 'manual change');
    try { workspace.applyProposal(root, p); } catch { /* a conflict is acceptable */ }
    expect(fs.readFileSync(file, 'utf8')).toBe('manual change');
  });

  it('keeps subsequent user work when reverting a newly created file', () => {
    const root = tempDir();
    const file = path.join(root, 'sample.txt');
    const workspace = new WorkspaceService();
    const p = workspace.createDiffProposal(root, 'sample.txt', 'initial', 'claude', 'room', 'Create');
    const applied = workspace.applyProposal(root, p);
    fs.writeFileSync(file, 'user changed the file');
    try { workspace.revertProposal(root, applied); } catch { /* a conflict is acceptable */ }
    expect(fs.existsSync(file) && fs.readFileSync(file, 'utf8')).toBe('user changed the file');
  });

  it.each(['review error', 'comment only', 'ambiguous verdict'])('leaves a proposal pending on %s', async scenario => {
    let leadCalls = 0;
    const { engine, room, root } = fixture(async id => {
      if (id === 'claude') return ++leadCalls === 1 ? suggest() : reply('Finished');
      if (scenario === 'review error') throw new Error('Reviewer unavailable');
      return reply(scenario === 'comment only' ? 'Please add tests' : 'NOT APPROVED');
    }, { autoApplyEdits: true, autoReviewEdits: true });
    const result = await engine.sendUserMessage(room.id, 'Suggest a change');
    expect.soft(result.diffProposals[0]?.status).toBe('pending');
    expect(fs.existsSync(path.join(root, 'sample.txt'))).toBe(false);
  });

  it('honors Stop during automatic review', async () => {
    let reviewStarted!: () => void;
    const started = new Promise<void>(resolve => { reviewStarted = resolve; });
    const { engine, room, root } = fixture(async (id, req) => {
      if (id === 'claude') return suggest();
      return new Promise<never>((_, reject) => {
        req.signal!.addEventListener('abort', () => reject(new Error('Stopped')), { once: true });
        reviewStarted();
      });
    }, { autoApplyEdits: true, autoReviewEdits: true });
    const running = engine.sendUserMessage(room.id, 'Review this change');
    await started;
    expect(engine.abortRoom(room.id)).toBe(true);
    await running;
    expect(fs.existsSync(path.join(root, 'sample.txt'))).toBe(false);
  });

  it('preserves a goal edited while an assistant reply is in progress', async () => {
    const { store, engine, room } = fixture(async () => {
      const latest = store.getRoom(room.id)!;
      store.saveRoom({ ...latest, memory: { ...latest.memory, goal: 'saved during reply' } });
      return reply('Done');
    });
    await engine.sendUserMessage(room.id, 'Work on this');
    expect(store.getRoom(room.id)!.memory.goal).toBe('saved during reply');
  });

  it('does not resurrect a room deleted while a provider was working', async () => {
    const { store, engine, room } = fixture(async () => {
      store.deleteRoom(room.id);
      return reply('Late reply');
    });
    store.createRoom('Keep this other room');
    await engine.sendUserMessage(room.id, 'Work on this');
    expect(store.listRooms().some(r => r.id === room.id)).toBe(false);
  });

  it('never replaces unreadable room history with a newly created default room', () => {
    const data = tempDir();
    const file = path.join(data, 'rooms.json');
    const incomplete = '[{"id":"existing-room","messages":[';
    fs.writeFileSync(file, incomplete);
    try { new SecretAndDataStore(data).listRooms(); } catch { /* explicit recovery is acceptable */ }
    expect(fs.readFileSync(file, 'utf8') === incomplete).toBe(true);
  });
});

describe('Collaboration and execution limits', () => {
  it('charges every handoff to the same per-turn limit', async () => {
    let calls = 0;
    const { engine, room, events } = fixture(async id => {
      // Bound the fake provider even if the app fails to enforce the cap.
      if (++calls > 3) return reply('Done');
      const target = id === 'claude' ? 'chatgpt' : 'claude';
      return reply('Passing along', [{
        id: String(calls), name: 'request_handoff',
        arguments: { target_provider: target, reason: 'new lead', summary: 'continue' },
      }]);
    }, { maxHandoffsPerTurn: 1 });
    await engine.sendUserMessage(room.id, 'Coordinate a solution');
    expect(events.filter(e => e.type === 'escalation_triggered')).toHaveLength(1);
  });

  it('includes the handoff summary in the new lead request', async () => {
    let received = '';
    const { engine, room } = fixture(async (id, req) => {
      if (id === 'claude') return reply('Passing along', [{
        id: 'handoff', name: 'request_handoff',
        arguments: { target_provider: 'chatgpt', reason: 'new lead', summary: 'UNIQUE_HANDOFF_MARKER' },
      }]);
      received = req.systemPrompt + JSON.stringify(req.messages);
      return reply('Done');
    });
    await engine.sendUserMessage(room.id, 'Coordinate a solution');
    expect(received.includes('UNIQUE_HANDOFF_MARKER')).toBe(true);
  });

  it('keeps a Council run within the advertised session cap, including concurrent requests', async () => {
    const models = { claude: 'claude-sonnet-4', chatgpt: 'gpt-4.1', gemini: 'gemini-2.5-pro' };
    const { engine, room, store } = fixture(async id => ({
      ...reply('Proposal'), rawModel: models[id as keyof typeof models], inputTokens: 1000, outputTokens: 1000,
    }), { sessionBudgetUsd: 0.02 });
    await engine.sendUserMessage(room.id, 'Compare', { modeOverride: 'council' });
    expect(store.getCosts().totalCostUsd).toBeLessThanOrEqual(0.02);
  });

  it('sends the original constraints to the Council judge', async () => {
    let judge = '';
    const { engine, room } = fixture(async (_id, req) => {
      if (req.systemPrompt.includes('Council Judge')) judge = req.systemPrompt + JSON.stringify(req.messages);
      return reply('Use option A');
    });
    await engine.sendUserMessage(room.id, 'Choose a design with REQUIREMENT_789', { modeOverride: 'council' });
    expect(judge.includes('REQUIREMENT_789')).toBe(true);
  });

  it('retries a failed War Room entry via the action wired to its Retry button', async () => {
    let failedOnce = false;
    const { engine, room } = fixture(async id => {
      if (id === 'chatgpt' && !failedOnce) {
        failedOnce = true;
        throw new Error('Temporary failure');
      }
      return reply('Resolved');
    });
    const result = await engine.escalateToWarRoom(room.id, undefined, 'Check this problem');
    const message = result.messages.at(-1)!;
    expect(message.warRoom?.entries.find(e => e.providerId === 'chatgpt')?.status).toBe('error');
    const retried = await engine.retryCouncilEntry(room.id, message.id, 'chatgpt');
    expect(retried.messages.at(-1)?.warRoom?.entries.find(e => e.providerId === 'chatgpt')?.status).toBe('done');
  });

  it('stops a Council retry without losing the previous answer, comparison or concurrent edits', async () => {
    let retry = false;
    let ready!: () => void;
    const started = new Promise<void>(resolve => { ready = resolve; });
    const { engine, room, store, events } = fixture(async (id, req) => {
      if (!retry) return reply(req.systemPrompt.includes('Council Judge') ? 'Combined result' : 'Original ' + id);
      req.onWork!('read', 'sample.txt');
      return new Promise<never>((_, reject) => {
        req.signal!.addEventListener('abort', () => reject(req.signal!.reason), {once:true});
        ready();
      });
    });
    const original = await engine.sendUserMessage(room.id, 'Compare', {modeOverride:'council'});
    const msg = original.messages.at(-1)!;
    expect(msg.council?.synthesis?.content).toBe('Combined result');
    retry = true;
    events.length = 0;
    const run = engine.retryCouncilEntry(room.id, msg.id, 'gemini');
    await started;
    store.patchRoom(room.id, { memory: { goal:'Changed during retry' } });
    expect(engine.abortRoom(room.id)).toBe(true);
    expect(engine.abortRoom(room.id)).toBe(false);
    const result = await run;
    expect(result.messages.at(-1)?.council).toEqual(msg.council);
    expect(result.messages.at(-1)?.steps?.at(-1)?.state).toBe('stopped');
    expect(result.memory.goal).toBe('Changed during retry');
    expect(store.getRoom(room.id)).toEqual(result);
    expect(events.filter(e => e.type === 'run_complete')).toHaveLength(1);
    expect(events.some(e => e.type === 'run_error')).toBe(false);
    expect(events.filter(e => e.type === 'status').at(-1)).toMatchObject({text:'Stopped'});
  });

  it('keeps a late cancelled retry from overwriting the next answer', async () => {
    let attempts = 0;
    let release!: (response: CompletionResponse) => void;
    let ready!: () => void;
    const started = new Promise<void>(resolve => { ready = resolve; });
    const { engine, room, store, events } = fixture(async (id, req) => {
      if (id !== 'chatgpt' || req.systemPrompt.includes('Council Judge')) return reply('Other answer');
      if (++attempts === 1) throw new Error('Unavailable');
      if (attempts === 2) return new Promise(resolve => { release = resolve; ready(); });
      return reply('New answer');
    });
    const first = await engine.sendUserMessage(room.id, 'Compare', {modeOverride:'council'});
    const msg = first.messages.at(-1)!;
    const run = engine.retryCouncilEntry(room.id, msg.id, 'chatgpt');
    await started;
    engine.abortRoom(room.id);
    // The IPC result must settle even though the old provider is still waiting.
    const cancelled = await run;
    expect(cancelled).toEqual(store.getRoom(room.id));
    const stopped = cancelled.messages.at(-1)!.council!;
    expect(stopped.entries.find(e => e.providerId === 'chatgpt')?.status).toBe('stopped');
    expect(stopped.synthesis).toEqual(msg.council!.synthesis);
    const next = await engine.retryCouncilEntry(room.id, msg.id, 'chatgpt');
    release(reply('Stale answer'));
    await new Promise<void>(resolve => setImmediate(resolve));
    expect(store.getRoom(room.id)).toEqual(next);
    const group = next.messages.at(-1)!.council!;
    expect(group.entries.find(e => e.providerId === 'chatgpt')).toMatchObject({status:'done', content:'New answer'});
    expect(group.synthesis).toBeUndefined();
    expect(events.some(e => e.type === 'run_error')).toBe(false);
  });

  it('reports a provider abort when the room was never stopped', async () => {
    let fail = false;
    const { engine, room, events } = fixture(async () => {
      if (fail) throw new DOMException('Provider disconnected', 'AbortError');
      return reply('Answer');
    });
    const first = await engine.sendUserMessage(room.id, 'Compare', {modeOverride:'council'});
    fail = true;
    await expect(engine.synthesizeCouncilMessage(room.id, first.messages.at(-1)!.id)).rejects.toThrow('Provider disconnected');
    expect(events).toContainEqual({type:'run_error', roomId:room.id, error:'Provider disconnected'});
  });

  it('retains cancellation of a new run after its predecessor finishes cleanup', async () => {
    const resolvers: Array<(value: CompletionResponse) => void> = [];
    const { engine, room } = fixture(() => new Promise(resolve => { resolvers.push(resolve); }));
    const first = engine.sendUserMessage(room.id, 'First');
    engine.abortRoom(room.id);
    const second = engine.sendUserMessage(room.id, 'Second');
    resolvers[0](reply('Delayed'));
    await first;
    const stoppedSecond = engine.abortRoom(room.id);
    resolvers[1](reply('Done'));
    await second;
    expect(stoppedSecond).toBe(true);
  });
});

async function pipelineExample() {
  let builderInput = '';
  let reviewerInput = '';
  let leadCalls = 0;
  const { engine, room, root, command } = fixture(async (id, req) => {
    const input = req.systemPrompt + JSON.stringify(req.messages);
    if (id === 'gemini') return reply('Plan to update sample.txt');
    if (id === 'claude') {
      if (++leadCalls === 1) {
        builderInput = input;
        return suggest();
      }
      return reply('I proposed the change.');
    }
    reviewerInput = input;
    return reply('Review completed.');
  }, { autoRunTestAfterBuild: true, autoApplyEdits: false, autoReviewEdits: false });
  fs.writeFileSync(path.join(root, 'sample.txt'), 'ATTACHED_FILE_MARKER');
  const result = await engine.sendUserMessage(room.id, 'Improve this file', {
    attachedFiles: ['sample.txt'], modeOverride: 'pipeline',
  });
  expect(result.diffProposals[0].status).toBe('pending');
  return { builderInput, reviewerInput, command };
}

describe('Pipeline evidence', () => {
  it('retains attached content for the builder after planning', async () => {
    const { builderInput } = await pipelineExample();
    expect(builderInput.includes('ATTACHED_FILE_MARKER')).toBe(true);
  });

  it('includes proposed code in the final review', async () => {
    const { reviewerInput } = await pipelineExample();
    expect(reviewerInput.includes('updated-file-fixture')).toBe(true);
  });

  it('does not report a test of unchanged files as verification of a pending diff', async () => {
    const { command, reviewerInput } = await pipelineExample();
    const reportForUnchangedWorkspace = command.mock.calls.length > 0 && reviewerInput.includes('simulated success');
    expect(reportForUnchangedWorkspace).toBe(false);
  });
});

describe('Workspace search and slices', () => {
  it('can read a source line that search located after the first 180 KiB', () => {
    const root = tempDir();
    const workspace = new WorkspaceService();
    fs.writeFileSync(path.join(root, 'large.txt'), ('A'.repeat(99) + '\n').repeat(2000) + 'UNIQUE_2001');
    const [hit] = workspace.searchInFiles(root, 'UNIQUE_2001');
    expect(hit.line).toBe(2001);
    const slice = workspace.readFile(root, hit.filePath, { startLine: hit.line, endLine: hit.line });
    expect(slice.content).toContain('UNIQUE_2001');
  });
});
