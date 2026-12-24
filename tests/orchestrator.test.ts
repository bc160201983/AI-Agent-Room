import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { OrchestratorEngine, SUMMARY_TIME_MS } from '../electron/orchestrator/orchestratorEngine';
import { ProviderRunner } from '../electron/providers/providerRegistry';
import { CompletionRequest, CompletionResponse, ProviderError } from '../electron/providers/types';
import { SecretAndDataStore } from '../electron/services/secretStore';
import { TerminalService } from '../electron/services/terminalService';
import { WorkspaceService } from '../electron/services/workspaceService';
import { CliStatus, ProviderId, ProviderTestResult, StreamEvent } from '../shared/types';

const tempDirs: string[] = [];

function createTestHarness(
  handler: (
    providerId: ProviderId,
    req: Omit<
      CompletionRequest,
      'providerId' | 'mode' | 'model' | 'reasoningEffort' | 'apiKey' | 'baseUrl' | 'cliPath'
    >
  ) => Promise<CompletionResponse>,
  options: { readOnlyWorkspace?: boolean } = {}
) {
  const dataDir = fs.mkdtempSync(path.join(os.tmpdir(), 'ai-room-data-'));
  const wsDir = fs.mkdtempSync(path.join(os.tmpdir(), 'ai-room-ws-'));
  tempDirs.push(dataDir, wsDir);

  const store = new SecretAndDataStore(dataDir);
  const settings = store.getSettings();
  settings.providers.claude.enabled = true;
  settings.providers.claude.mode = 'api';
  settings.providers.chatgpt.enabled = true;
  settings.providers.chatgpt.mode = 'api';
  settings.providers.gemini.enabled = true;
  settings.providers.gemini.mode = 'api';
  store.saveSettings(settings);

  const events: StreamEvent[] = [];
  const registry: ProviderRunner = {
    complete: handler,
    detectClis: async () => ({}) as Record<ProviderId, CliStatus>,
    testConnection: async (): Promise<ProviderTestResult> => ({
      ok: true,
      latencyMs: 10,
      message: 'OK',
    }),
    listOllamaModels: async () => [],
    listProviderModels: async () => [],
  };

  const engine = new OrchestratorEngine(
    store,
    registry,
    new WorkspaceService(),
    new TerminalService(),
    (ev) => events.push(ev)
  );
  const room = store.createRoom('Test Room', wsDir, Boolean(options.readOnlyWorkspace));
  return { store, engine, room, events, wsDir };
}

afterEach(() => {
  for (const d of tempDirs.splice(0)) {
    fs.rmSync(d, { recursive: true, force: true });
  }
});

describe('OrchestratorEngine', () => {
  it('allows lead model to consult another model when stuck and incorporate answer', async () => {
    let claudeCalls = 0;
    const { engine, room } = createTestHarness(async (providerId) => {
      if (providerId === 'claude') {
        claudeCalls++;
        if (claudeCalls === 1) {
          return {
            text: 'Checking with ChatGPT.',
            toolCalls: [
              {
                id: 'tc-1',
                name: 'consult_model',
                arguments: {
                  target_provider: 'chatgpt',
                  question: 'How to fix ECONNRESET?',
                  reason: 'stuck on network error',
                },
              },
            ],
            inputTokens: 100,
            outputTokens: 40,
            rawModel: 'claude-sonnet-4-20250514',
          };
        }
        return {
          text: 'Resolved using exponential backoff suggested by ChatGPT.',
          toolCalls: [],
          inputTokens: 120,
          outputTokens: 50,
          rawModel: 'claude-sonnet-4-20250514',
        };
      }
      return {
        text: 'Use retry with exponential backoff.',
        toolCalls: [],
        inputTokens: 80,
        outputTokens: 30,
        rawModel: 'gpt-4.1',
      };
    });

    const updated = await engine.sendUserMessage(room.id, 'Fix ECONNRESET');
    const lastMsg = updated.messages[updated.messages.length - 1];
    expect(lastMsg.role).toBe('assistant');
    expect(lastMsg.consultations).toHaveLength(1);
    expect(lastMsg.consultations![0].toProvider).toBe('chatgpt');
    expect(lastMsg.consultations![0].answer).toContain('exponential backoff');
    expect(lastMsg.content).toContain('Resolved using exponential backoff');
  });

  it('auto-summons All-Hands War Room when lead spends maxLeadStepsBeforeCollaborate without fixing', async () => {
    const { store, engine, room, events } = createTestHarness(async (providerId, req) => {
      if (providerId === 'claude') {
        return {
          text: 'Still searching...',
          toolCalls: [
            {
              id: `search-${Math.random()}`,
              name: 'search_in_files',
              arguments: { query: 'missing_symbol' },
            },
          ],
          inputTokens: 60,
          outputTokens: 20,
          rawModel: 'claude-sonnet-4-20250514',
        };
      }
      if (req.systemPrompt.includes('War Room Coordinator')) {
        return {
          text: 'Unified War Room Fix: split command submission into lock-free per-queue rings.',
          toolCalls: [],
          inputTokens: 90,
          outputTokens: 40,
          rawModel: providerId,
        };
      }
      return {
        text: `Root cause diagnosed by ${providerId}: single command mutex bottleneck.`,
        toolCalls: [],
        inputTokens: 70,
        outputTokens: 30,
        rawModel: providerId,
      };
    });

    const settings = store.getSettings();
    settings.maxLeadStepsBeforeCollaborate = 2;
    settings.escalationStrategy = 'war_room';
    store.saveSettings(settings);

    const updated = await engine.sendUserMessage(room.id, 'Fix command thread bottleneck');
    const lastMsg = updated.messages[updated.messages.length - 1];
    expect(lastMsg.warRoom).toBeDefined();
    expect(lastMsg.warRoom!.entries).toHaveLength(2); // chatgpt + gemini
    expect(lastMsg.warRoom!.synthesis?.content).toContain('lock-free per-queue rings');
    expect(events.some((e) => e.type === 'escalation_triggered' && e.to === 'war_room')).toBe(true);
  });

  it('blocks propose_file_edit when room is locked Read-Only', async () => {
    let claudeTurn = 0;
    let sawBlockedToolResult = false;
    const { engine, room, wsDir } = createTestHarness(
      async (providerId, req) => {
        if (providerId === 'claude') {
          claudeTurn++;
          if (claudeTurn === 1) {
            return {
              text: 'Attempting edit',
              toolCalls: [
                {
                  id: 'ro-1',
                  name: 'propose_file_edit',
                  arguments: {
                    path: 'dont_touch.rs',
                    new_content: 'modified',
                    explanation: 'Should be blocked',
                  },
                },
              ],
              inputTokens: 50,
              outputTokens: 20,
              rawModel: 'claude-sonnet-4-20250514',
            };
          }
          const toolMsg = req.messages.find((m) => m.role === 'tool');
          if (toolMsg?.content.includes('READ-ONLY') || toolMsg?.content.includes('Read-Only')) {
            sawBlockedToolResult = true;
          }
          return {
            text: 'Workspace is read-only; here is the recommended patch instead.',
            toolCalls: [],
            inputTokens: 50,
            outputTokens: 20,
            rawModel: 'claude-sonnet-4-20250514',
          };
        }
        return { text: 'ok', toolCalls: [], inputTokens: 10, outputTokens: 10, rawModel: providerId };
      },
      { readOnlyWorkspace: true }
    );

    const updated = await engine.sendUserMessage(room.id, 'Edit dont_touch.rs');
    expect(sawBlockedToolResult).toBe(true);
    expect(updated.diffProposals).toHaveLength(0);
    expect(fs.existsSync(path.join(wsDir, 'dont_touch.rs'))).toBe(false);
  });

  it('compacts long rooms into a rolling brief to keep context fresh', async () => {
    const { store, engine, room } = createTestHarness(async (providerId) => ({
      text: 'Summary: 1) Command queue analyzed 2) Avoid global lock 3) Ready for ring buffer.',
      toolCalls: [],
      inputTokens: 40,
      outputTokens: 25,
      rawModel: providerId,
    }));

    const populated = store.getRoom(room.id)!;
    for (let i = 0; i < 8; i++) {
      populated.messages.push({
        id: `msg-${i}`,
        role: i % 2 === 0 ? 'user' : 'assistant',
        providerId: i % 2 === 0 ? undefined : 'claude',
        content: `Turn ${i}: ${'detail '.repeat(400)}`,
        timestamp: Date.now(),
      });
    }
    store.saveRoom(populated);

    const before = engine.getContextHealth(room.id);
    const { room: compactedRoom, health: after } = await engine.compactRoomContext(room.id, {
      keepRecent: 2,
    });

    expect(compactedRoom.memory.rollingBrief).toContain('ring buffer');
    expect(compactedRoom.compactedBeforeMessageId).toBe('msg-6');
    expect(after.usedTokens).toBeLessThan(before.usedTokens);
    expect(compactedRoom.messages.some((m) => Boolean(m.compactionMarker))).toBe(true);
  });

  it('uses the quick summary when the agent writing one takes too long', async () => {
    let asked = 0;
    const { store, engine, room } = createTestHarness(async (_providerId, req) => {
      asked++;
      return new Promise<CompletionResponse>((_resolve, reject) =>
        req.signal?.addEventListener('abort', () => reject(new Error('Stopped'))));
    });
    const populated = store.getRoom(room.id)!;
    for (let i = 0; i < 8; i++) {
      populated.messages.push({ id: `msg-${i}`, role: i % 2 === 0 ? 'user' : 'assistant', providerId: i % 2 === 0 ? undefined : 'claude',
        content: `Turn ${i}: the ring buffer`, timestamp: Date.now() });
    }
    store.saveRoom(populated);
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    try {
      const compacting = engine.compactRoomContext(room.id, { keepRecent: 2 });
      await vi.advanceTimersByTimeAsync(SUMMARY_TIME_MS - 1000);
      let done = false;
      void compacting.then(() => { done = true; });
      await vi.advanceTimersByTimeAsync(0);
      expect(done).toBe(false);
      await vi.advanceTimersByTimeAsync(1000);
      const { room: compacted } = await compacting;
      expect(asked).toBe(1);
      expect(compacted.memory.rollingBrief).toContain('Compacted turns:');
      expect(compacted.memory.rollingBrief).toContain('Turn 5: the ring buffer');
      expect(compacted.compactedBeforeMessageId).toBe('msg-6');
    } finally {
      vi.useRealTimers();
    }
  });

  it('enforces maxHandoffsPerTurn circuit breaker', async () => {
    const { store, engine, room } = createTestHarness(async (providerId) => {
      if (providerId === 'claude') {
        return {
          text: '',
          toolCalls: [
            {
              id: `tc-${Math.random()}`,
              name: 'consult_model',
              arguments: {
                target_provider: 'chatgpt',
                question: 'Need another check',
                reason: 'loop check',
              },
            },
          ],
          inputTokens: 50,
          outputTokens: 20,
          rawModel: 'claude-sonnet-4-20250514',
        };
      }
      return {
        text: 'Advice given.',
        toolCalls: [],
        inputTokens: 40,
        outputTokens: 20,
        rawModel: 'gpt-4.1',
      };
    });

    const settings = store.getSettings();
    settings.maxHandoffsPerTurn = 1;
    settings.maxToolSteps = 3;
    store.saveSettings(settings);

    const updated = await engine.sendUserMessage(room.id, 'Keep consulting');
    const lastMsg = updated.messages[updated.messages.length - 1];
    expect(lastMsg.consultations).toHaveLength(1);
  });

  it('triggers auto-fallback on retryable HTTP 429 rate limit', async () => {
    const { engine, room, events } = createTestHarness(async (providerId) => {
      if (providerId === 'claude') {
        throw new ProviderError('Rate limited', { statusCode: 429, retryable: true, isRateLimit: true });
      }
      return {
        text: 'Handled seamlessly by ChatGPT fallback.',
        toolCalls: [],
        inputTokens: 60,
        outputTokens: 25,
        rawModel: 'gpt-4.1',
      };
    });

    const updated = await engine.sendUserMessage(room.id, 'Hello');
    const lastMsg = updated.messages[updated.messages.length - 1];
    expect(lastMsg.providerId).toBe('chatgpt');
    expect(lastMsg.isFallback?.from).toBe('claude');
    expect(events.some((e) => e.type === 'fallback_triggered')).toBe(true);
  });

  it('runs Council mode in parallel and synthesizes via Judge', async () => {
    const { engine, room } = createTestHarness(async (providerId, req) => {
      const isJudge = req.systemPrompt.includes('Council Judge');
      return {
        text: isJudge ? 'Final unified verdict.' : `Proposal from ${providerId}`,
        toolCalls: [],
        inputTokens: 50,
        outputTokens: 25,
        rawModel: providerId,
      };
    });

    const updated = await engine.sendUserMessage(room.id, 'Compare SQLite vs Postgres', {
      modeOverride: 'council',
    });
    const lastMsg = updated.messages[updated.messages.length - 1];
    expect(lastMsg.council?.entries).toHaveLength(3);
    expect(lastMsg.council?.entries.every((e) => e.status === 'done')).toBe(true);
    expect(lastMsg.council?.synthesis?.content).toBe('Final unified verdict.');
  });

  it('proposes diff edit and automatically runs Auto Code Review from another model', async () => {
    let claudeTurn = 0;
    const { engine, room } = createTestHarness(async (providerId) => {
      if (providerId === 'claude') {
        claudeTurn++;
        if (claudeTurn === 1) {
          return {
            text: 'Proposing edit.',
            toolCalls: [
              {
                id: 'edit-1',
                name: 'propose_file_edit',
                arguments: {
                  path: 'src/math.ts',
                  new_content: 'export const add = (a: number, b: number) => a + b;\n',
                  explanation: 'Add helper',
                },
              },
            ],
            inputTokens: 80,
            outputTokens: 30,
            rawModel: 'claude-sonnet-4-20250514',
          };
        }
        return {
          text: 'Proposed src/math.ts edit.',
          toolCalls: [],
          inputTokens: 80,
          outputTokens: 20,
          rawModel: 'claude-sonnet-4-20250514',
        };
      }
      return {
        text: 'VERDICT: APPROVED\n- Clean pure function.',
        toolCalls: [],
        inputTokens: 40,
        outputTokens: 15,
        rawModel: 'gpt-4.1',
      };
    });

    const updated = await engine.sendUserMessage(room.id, 'Create add helper');
    expect(updated.diffProposals).toHaveLength(1);
    expect(updated.diffProposals[0].review?.verdict).toBe('approved');
    expect(updated.diffProposals[0].review?.reviewerProvider).not.toBe('claude');
  });

  it('executes 3-stage Role Pipeline mode', async () => {
    const { engine, room } = createTestHarness(async (providerId) => ({
      text: `Output by ${providerId}`,
      toolCalls: [],
      inputTokens: 40,
      outputTokens: 20,
      rawModel: providerId,
    }));

    const updated = await engine.sendUserMessage(room.id, 'Build auth module', {
      modeOverride: 'pipeline',
    });
    const assistantMsgs = updated.messages.filter((m) => m.role === 'assistant');
    expect(assistantMsgs).toHaveLength(3);
    expect(assistantMsgs[0].content).toContain('Stage 1');
    expect(assistantMsgs[2].content).toContain('Stage 3');
  });

  it('enforces budget cap before paid API calls', async () => {
    const { store, engine, room, events } = createTestHarness(async (providerId) => ({
      text: `Reply from ${providerId}`,
      toolCalls: [],
      inputTokens: 1000,
      outputTokens: 1000,
      rawModel: providerId,
    }));

    const settings = store.getSettings();
    settings.sessionBudgetUsd = 0.001;
    store.saveSettings(settings);
    const costs = store.getCosts();
    costs.totalCostUsd = 0.002;
    store.saveCosts(costs);

    const updated = await engine.sendUserMessage(room.id, 'Should be blocked');
    const sysMsg = updated.messages[updated.messages.length - 1];
    expect(sysMsg.role).toBe('system');
    expect(sysMsg.content).toContain('budget cap');
    expect(events.some((e) => e.type === 'run_error')).toBe(true);
  });
});
