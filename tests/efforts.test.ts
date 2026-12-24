import { afterEach, describe, expect, it, vi } from 'vitest';
import { runClaudeApi, runGeminiApi, runOllamaApi, runOpenAiCompatibleApi } from '../electron/providers/apiAdapters';
import { buildCliArgs } from '../electron/providers/cliAdapters';
import type { CompletionRequest } from '../electron/providers/types';
import { effectiveEffort, effortLevels, REASONING_EFFORTS, usesAgy } from '../shared/pricing';
import { effortName } from '../shared/workstream';
import { createDefaultSettings } from '../shared/pricing';
import type { ProviderId, ReasoningEffort } from '../shared/types';

afterEach(() => vi.unstubAllGlobals());

type Body = Record<string, any>;
function api(reply: unknown) {
  const sent: Body[] = [];
  vi.stubGlobal('fetch', vi.fn(async (_url: string, init: RequestInit) => {
    sent.push(JSON.parse(String(init.body)));
    return new Response(JSON.stringify(reply), { status: 200, headers: { 'content-type': 'application/json' } });
  }));
  return sent;
}
const request = (providerId: ProviderId, mode: 'api' | 'cli', model: string, reasoningEffort: ReasoningEffort): CompletionRequest =>
  ({ providerId, mode, model, reasoningEffort, apiKey: 'test-key', systemPrompt: 'S', messages: [{ role: 'user', content: 'Hi' }] });
const efforts = REASONING_EFFORTS.map(e => e.id);

// The level each adapter really sends for a choice, read from its request.
const budgets: Record<number, ReasoningEffort> = { 2048: 'low', 8192: 'medium', 16384: 'high', 24_576: 'xhigh' };
async function sentByApi(providerId: ProviderId, model: string, effort: ReasoningEffort): Promise<string> {
  const req = { ...request(providerId, 'api', model, effort), maxOutputTokens: 60_000 };
  if (providerId === 'claude') {
    const sent = api({ content: [{ type: 'text', text: 'OK' }], stop_reason: 'end_turn' });
    await runClaudeApi(req);
    return sent[0].output_config?.effort ?? 'default';
  }
  if (providerId === 'gemini') {
    const sent = api({ candidates: [{ content: { parts: [{ text: 'OK' }] }, finishReason: 'STOP' }] });
    await runGeminiApi(req);
    const thinking = sent[0].generationConfig?.thinkingConfig;
    return !thinking ? 'default' : thinking.thinkingLevel?.toLowerCase() ?? budgets[thinking.thinkingBudget];
  }
  if (providerId === 'ollama') {
    const sent = api({ message: { content: 'OK' }, done: true });
    await runOllamaApi(req);
    // The request is the same at every level, so the level has no effect.
    const plain = api({ message: { content: 'OK' }, done: true });
    await runOllamaApi({ ...req, reasoningEffort: 'default' });
    return JSON.stringify(sent[0]) === JSON.stringify(plain[0]) ? 'default' : 'changed';
  }
  const sent = api({ choices: [{ finish_reason: 'stop', message: { content: 'OK' } }] });
  await runOpenAiCompatibleApi(req, 'API', 'https://example.test/v1');
  return sent[0].reasoning_effort ?? 'default';
}
function sentByCli(providerId: ProviderId, model: string, effort: ReasoningEffort, binary?: string): string {
  const args = buildCliArgs(request(providerId, 'cli', model, effort), binary);
  const flag = args.indexOf('--effort');
  if (flag >= 0) return args[flag + 1];
  const codex = args.find(a => a.startsWith('model_reasoning_effort='));
  if (codex) return codex.slice('model_reasoning_effort='.length).replace(/"/g, '');
  // Antigravity model names that carry an effort level get the chosen level in place of their own.
  const name = args.includes('--model') ? args[args.indexOf('--model') + 1] : '';
  return effort !== 'default' && /-(low|medium|high|xhigh|max)$/.test(name) ? name.split('-').pop()! : 'default';
}

describe('Effort levels shown for each agent and model', () => {
  const apiCases: Array<[ProviderId, string]> = [
    ['claude', 'default'], ['claude', 'claude-opus-5-6'], ['claude', 'claude-sonnet-5-6'], ['claude', 'claude-opus-5-5'],
    ['claude', 'claude-haiku-5-5'], ['claude', 'fable'], ['claude', 'claude-opus-4-8'], ['claude', 'claude-opus-4-6'], ['claude', 'claude-sonnet-4-6'],
    ['chatgpt', 'default'], ['chatgpt', 'gpt-4o'], ['chatgpt', 'gpt-6.3-astra'], ['openrouter', 'anthropic/claude-sonnet-5.5'],
    ['gemini', 'default'], ['gemini', 'gemini-4-neon'], ['gemini', 'gemini-4-carbon'], ['gemini', 'gemini-2.5-flash-lite'],
    ['ollama', 'llama3.2'],
  ];
  it.each(apiCases)('match what the %s API adapter sends for %s', async (providerId, model) => {
    const levels = effortLevels(providerId, { mode: 'api', model });
    for (const effort of efforts) {
      const shown = effectiveEffort(providerId, { mode: 'api', model, reasoningEffort: effort });
      expect([effort, shown, await sentByApi(providerId, model, effort)]).toEqual([effort, shown, shown]);
      // Every level offered is sent as itself.
      if (levels.includes(effort)) expect(shown).toBe(effort);
    }
  });

  const cliCases: Array<[ProviderId, string, string | undefined]> = [
    ['claude', 'default', undefined], ['claude', 'claude-opus-5-6', undefined], ['claude', 'claude-opus-4-6', undefined],
    ['chatgpt', 'default', undefined], ['chatgpt', 'gpt-6.3-astra', undefined],
    ['gemini', 'default', 'agy'], ['gemini', 'gemini-4-neon-high', 'agy'], ['gemini', 'gemini-4-carbon-high', 'agy'],
    ['gemini', 'claude-opus-5-5-high', 'agy'], ['gemini', 'default', 'gemini'],
  ];
  it.each(cliCases)('match what the %s CLI is given for %s (%s)', (providerId, model, binary) => {
    const agy = binary !== 'gemini';
    const levels = effortLevels(providerId, { mode: 'cli', model }, agy);
    for (const effort of efforts) {
      const shown = effectiveEffort(providerId, { mode: 'cli', model, reasoningEffort: effort }, agy);
      expect([effort, sentByCli(providerId, model, effort, binary)]).toEqual([effort, shown]);
      if (levels.includes(effort)) expect(shown).toBe(effort);
    }
  });

  it('offers each model the levels its provider documents', () => {
    const shown = (providerId: ProviderId, mode: 'api' | 'cli', model: string, agy = true) => effortLevels(providerId, { mode, model }, agy).join(' ');
    const all = 'default low medium high xhigh max';
    // Claude 4.7 and later, including Opus 5.6 and Sonnet 5.6, have all five levels. Claude 4.6 has max but not xhigh.
    for (const model of ['claude-opus-5-6', 'claude-sonnet-5-6', 'claude-opus-5-5', 'claude-haiku-5-5', 'claude-opus-4-7', 'default'])
      expect(shown('claude', 'api', model)).toBe(all);
    expect(shown('claude', 'api', 'claude-sonnet-4-6')).toBe('default low medium high max');
    // Claude Code and Codex take every level: claude --help lists low to max, and codex debug models lists them for each model.
    expect(shown('claude', 'cli', 'claude-opus-4-6')).toBe(all);
    expect(shown('chatgpt', 'cli', 'gpt-6.3-astra')).toBe(all);
    expect(shown('chatgpt', 'api', 'gpt-6.3-astra')).toBe('default low medium high xhigh');
    // OpenAI refuses an effort for its older models, which is also what the API uses when none is chosen.
    for (const model of ['default', '', 'gpt-4.1', 'gpt-4o']) expect(shown('chatgpt', 'api', model)).toBe('default');
    expect(shown('gemini', 'cli', 'default')).toBe(all);
    expect(shown('gemini', 'cli', 'default', false)).toBe('default');
    expect(shown('ollama', 'api', 'llama3.2')).toBe('default');
    expect(shown('gemini', 'api', 'gemini-4-carbon')).toBe('default low medium high');
  });

  it('keeps the saved choice and shows the level it runs at', () => {
    expect(effectiveEffort('claude', { mode: 'api', model: 'claude-opus-4-6', reasoningEffort: 'xhigh' })).toBe('high');
    expect(effectiveEffort('chatgpt', { mode: 'api', model: 'gpt-6', reasoningEffort: 'max' })).toBe('xhigh');
    expect(effectiveEffort('chatgpt', { mode: 'cli', model: 'default', reasoningEffort: 'max' })).toBe('max');
    expect(effectiveEffort('ollama', { mode: 'api', model: 'llama3.2', reasoningEffort: 'high' })).toBe('default');
    expect(effectiveEffort('claude', { mode: 'api', model: 'default', reasoningEffort: 'bogus' as ReasoningEffort })).toBe('default');
    // The workstream label follows the same rule once it knows the agent's mode.
    const settings = createDefaultSettings();
    settings.providers.chatgpt.mode = 'api';
    const choice = { providerId: 'chatgpt' as const, model: 'gpt-6', reasoningEffort: 'max' as const };
    expect([effortName(choice), effortName(choice, settings)]).toEqual(['Max', 'XHigh']);
    expect(usesAgy({ path: 'C:\\tools\\agy.exe' })).toBe(true);
    expect(usesAgy({ path: '/usr/bin/gemini' })).toBe(false);
    expect(usesAgy(undefined)).toBe(true);
  });
});
