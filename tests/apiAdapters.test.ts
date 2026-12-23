import { afterEach, describe, expect, it, vi } from 'vitest';
import { openRouterRates, runClaudeApi, runGeminiApi, runOllamaApi, runOpenAiCompatibleApi } from '../electron/providers/apiAdapters';
import type { ChatTurnMessage, CompletionRequest, CompletionResponse, ToolDefinition } from '../electron/providers/types';
import { claudeVersion, estimateCostUsd, geminiApiModel, modelOutputLimit, modelRate, PROVIDER_META, RETIRED_MODELS } from '../shared/pricing';

afterEach(() => vi.unstubAllGlobals());

type Body = Record<string, any>;
const tools: ToolDefinition[] = [{ name: 'read_file', description: 'Read', parameters: { type: 'object', properties: {} } }];

// Answers each request in turn and records the request bodies.
function api(...replies: Array<{ status?: number; json?: unknown; events?: unknown[]; ndjson?: unknown[] }>) {
  const sent: Body[] = [];
  vi.stubGlobal('fetch', vi.fn(async (_url: string, init: RequestInit) => {
    sent.push(JSON.parse(String(init.body)));
    const { status = 200, json, events, ndjson } = replies[sent.length - 1];
    if (events) return new Response(events.map(e => 'data: ' + JSON.stringify(e) + '\n\n').join(''),
      { status, headers: { 'content-type': 'text/event-stream' } });
    if (ndjson) return new Response(ndjson.map(e => JSON.stringify(e)).join('\n'),
      { status, headers: { 'content-type': 'application/x-ndjson' } });
    return new Response(JSON.stringify(json), { status, headers: { 'content-type': 'application/json' } });
  }));
  return sent;
}
function request(extra: Partial<CompletionRequest> = {}): CompletionRequest {
  return { providerId: 'claude', mode: 'api', model: 'default', apiKey: 'test-key', systemPrompt: 'System',
    messages: [{ role: 'user', content: 'Hello' }], ...extra };
}
const ok = { json: { content: [{ type: 'text', text: 'OK' }], stop_reason: 'end_turn' } };
const turn = (res: CompletionResponse): ChatTurnMessage =>
  ({ role: 'assistant', content: res.text, toolCalls: res.toolCalls, replay: res.replay });
const result = (id: string): ChatTurnMessage => ({ role: 'tool', toolCallId: id, toolName: 'read_file', content: 'file ' + id });

describe('Model prices', () => {
  const output = (id: 'claude' | 'chatgpt' | 'gemini' | 'openrouter', model: string) => estimateCostUsd(id, model, 'api', 0, 1_000_000);

  it('matches exact names, dated snapshots and effort levels', () => {
    expect(output('chatgpt', 'gpt-5.4')).toBe(15);
    expect(output('chatgpt', 'gpt-5.4-mini-2026-03-17')).toBe(4.5);
    expect(output('chatgpt', 'default')).toBe(8);
    expect(output('gemini', 'gemini-4-neon-high')).toBe(15);
    expect(output('gemini', 'gemini-3-flash-preview')).toBe(3);
    expect(output('openrouter', 'openai/gpt-6.2-sol')).toBe(10);
    expect(estimateCostUsd('chatgpt', 'gpt-5.5', 'api', 300_000, 0)).toBe(3);
  });

  it('prices unlisted models high enough that a cap stops early', () => {
    const listed = PROVIDER_META.chatgpt.models.filter(m => modelRate('chatgpt', m).listed && !m.includes('-pro'));
    for (const [id, model] of [['chatgpt', 'gpt-9-nova'], ['chatgpt', 'gpt-5.4-ultra'], ['openrouter', 'vendor/constructor'],
      ['claude', 'claude-sonnet-9']] as const) {
      expect(modelRate(id, model).listed).toBe(false);
      expect(output(id, model)).toBe(50);
      for (const known of listed) expect(output(id, model)).toBeGreaterThanOrEqual(output('chatgpt', known));
    }
    expect(output('gemini', 'gemini-9-xenon')).toBe(20);
    expect(output('chatgpt', 'gpt-9-pro')).toBe(180);
    expect(estimateCostUsd('chatgpt', 'gpt-9-nova', 'cli', 1_000_000, 1_000_000)).toBe(0);
  });

  it('reads current OpenRouter prices once and falls back when they are unavailable', async () => {
    const prices = { data: [
      { id: 'Vendor/One', pricing: { prompt: '0.0000005', completion: '0.000002' } },
      { id: 'openrouter/auto', pricing: { prompt: '-1', completion: '-1' } },
      { id: 'vendor/broken' },
    ] };
    const fetch = vi.fn(async () => new Response(JSON.stringify(prices)));
    vi.stubGlobal('fetch', fetch);
    const rates = await openRouterRates('https://one.example/v1/');
    expect([...rates.keys()]).toEqual(['vendor/one']);
    expect(rates.get('vendor/one')!.output).toBeCloseTo(2);
    await openRouterRates('https://one.example/v1');
    expect(fetch).toHaveBeenCalledTimes(1);
    vi.stubGlobal('fetch', vi.fn(async () => { throw new Error('offline'); }));
    expect((await openRouterRates('https://two.example/v1')).size).toBe(0);
  });

  it('reports what OpenRouter charged, including your own provider key', async () => {
    const reply = (usage: object) => ({ events: [{ choices: [{ delta: { content: 'OK' }, finish_reason: 'stop' }] }, { choices: [], usage }] });
    api(reply({ prompt_tokens: 10, completion_tokens: 5, cost: 0.0012 }),
      reply({ prompt_tokens: 10, completion_tokens: 5, cost: 0.0001, cost_details: { upstream_inference_cost: 0.002 } }),
      reply({ prompt_tokens: 10, completion_tokens: 5, cost: 9 }));
    const call = (providerId: 'openrouter' | 'chatgpt') =>
      runOpenAiCompatibleApi(request({ providerId, model: 'vendor/one', onProgress: () => {} }), 'Test', 'https://example.test/v1');
    expect((await call('openrouter')).costUsd).toBe(0.0012);
    expect((await call('openrouter')).costUsd).toBeCloseTo(0.0021);
    expect((await call('chatgpt')).costUsd).toBeUndefined();
  });
});

describe('Claude models', () => {
  it.each([['default', 'claude-sonnet-5-5'], ['', 'claude-sonnet-5-5'], ['sonnet', 'claude-sonnet-5-5'], ['opus', 'claude-opus-5-5'],
    ['haiku', 'claude-haiku-5-5'], ['fable', 'claude-fable-5-2'], ['claude-opus-4-8', 'claude-opus-4-8']])(
    'sends a full model ID for "%s"', async (model, expected) => {
      const sent = api(ok);
      await runClaudeApi(request({ model }));
      expect(sent[0].model).toBe(expected);
      expect(sent[0]).not.toHaveProperty('thinking');
      expect(sent[0]).not.toHaveProperty('output_config');
    });

  it('suggests current models and prices each one', () => {
    const names = PROVIDER_META.claude.models.filter(m => m !== 'default');
    expect(names.length).toBeGreaterThan(4);
    for (const name of names) expect(RETIRED_MODELS[name]).toBeUndefined();
    const price = (model: string, input = 0, output = 1_000_000) => estimateCostUsd('claude', model, 'api', input, output);
    expect(price('default')).toBe(10);
    expect(price('opus')).toBe(20);
    expect(price('claude-fable-5-2')).toBe(40);
    expect(price('claude-fable-5-1')).toBe(50);
    expect(price('claude-opus-4-8')).toBe(25);
    // Claude Opus 5.6 and Sonnet 5.6, released December 21, 2026, at $4 / $20 and $2 / $10.
    expect(names).toEqual(expect.arrayContaining(['claude-opus-5-6', 'claude-sonnet-5-6']));
    expect(price('claude-opus-5-6')).toBe(20);
    expect(price('claude-opus-5-6', 1_000_000, 0)).toBe(4);
    expect(price('claude-sonnet-5-6')).toBe(10);
    expect(estimateCostUsd('openrouter', 'anthropic/claude-opus-5.6', 'api', 0, 1_000_000)).toBe(20);
    expect(price('claude-haiku-5-5', 1000)).toBeCloseTo(0.5001);
    expect(price('claude-haiku-5-5', 200_000)).toBeCloseTo(2.6);
    expect(estimateCostUsd('openrouter', 'anthropic/claude-opus-5.5', 'api', 0, 1_000_000)).toBe(20);
  });

  it('reads versions and output limits from model names', () => {
    expect(['claude-opus-5-5', 'claude-sonnet-5', 'claude-haiku-4-5-20251001', 'claude-sonnet-4-20250514', 'claude-3-7-sonnet-latest',
      'anthropic/claude-sonnet-5.5', 'claude-opus-5-6'].map(claudeVersion)).toEqual([505, 500, 405, 400, 307, 505, 506]);
    expect(modelOutputLimit('claude', 'claude-opus-5-6')).toBe(128_000);
    expect(modelOutputLimit('claude', 'default')).toBe(128_000);
    expect(modelOutputLimit('claude', 'claude-haiku-4-5')).toBe(64_000);
    expect(modelOutputLimit('chatgpt', 'gpt-4o-mini')).toBe(16_384);
    expect(modelOutputLimit('openrouter', 'openai/gpt-4.1')).toBe(32_768);
  });

  it.each([['claude-opus-5-5', 'xhigh', 'xhigh'], ['sonnet', 'low', 'low'], ['claude-opus-4-6', 'xhigh', 'high'],
    ['claude-opus-4-6', 'max', 'max']] as const)(
    'uses adaptive thinking for %s at %s', async (model, reasoningEffort, effort) => {
      const sent = api(ok);
      await runClaudeApi(request({ model, reasoningEffort, maxOutputTokens: 48_000 }));
      expect(sent[0]).toMatchObject({ thinking: { type: 'adaptive' }, output_config: { effort }, max_tokens: 48_000 });
    });

  it('keeps token budgets for models that need them, inside the output limit', async () => {
    const sent = api(ok, ok);
    await runClaudeApi(request({ model: 'claude-haiku-4-5', reasoningEffort: 'max', maxOutputTokens: 81_000 }));
    await runClaudeApi(request({ model: 'claude-haiku-4-5', reasoningEffort: 'high', maxOutputTokens: 4096 }));
    expect(sent[0]).toMatchObject({ max_tokens: 64_000, thinking: { type: 'enabled', budget_tokens: 49_152 } });
    expect(sent[1].thinking.budget_tokens).toBe(3072);
    expect(sent[0]).not.toHaveProperty('output_config');
  });

  it('reports a declined request instead of returning a partial answer', async () => {
    api({ json: { content: [{ type: 'text', text: 'Partial' }], stop_reason: 'refusal', stop_details: { category: 'cyber' } } });
    await expect(runClaudeApi(request())).rejects.toMatchObject({
      retryable: false, message: expect.stringContaining('declined this request (cyber)') });
  });
});

describe('Claude tool conversations', () => {
  // Thinking arrives with an empty text and a signature on current models.
  const streamed = (id: string) => ({ events: [
    { type: 'message_start', message: { model: 'claude-sonnet-5-5', usage: { input_tokens: 5 } } },
    { type: 'content_block_start', index: 0, content_block: { type: 'thinking', thinking: '', signature: '' } },
    { type: 'content_block_delta', index: 0, delta: { type: 'signature_delta', signature: 'sig-' + id } },
    { type: 'content_block_start', index: 1, content_block: { type: 'tool_use', id, name: 'read_file', input: {} } },
    { type: 'content_block_delta', index: 1, delta: { type: 'input_json_delta', partial_json: '{"path":' } },
    { type: 'content_block_delta', index: 1, delta: { type: 'input_json_delta', partial_json: '"a"}' } },
    { type: 'content_block_start', index: 2, content_block: { type: 'tool_use', id: id + '-b', name: 'read_file', input: {} } },
    { type: 'message_delta', delta: { stop_reason: 'tool_use' }, usage: { output_tokens: 9 } }, { type: 'message_stop' },
  ] });
  const base = { tools, onProgress: () => {} };

  async function firstRound(model = 'default') {
    const sent = api(streamed('one'), streamed('two'), ok, ok);
    const start = request({ ...base, model });
    const first = await runClaudeApi(start);
    const messages = [...start.messages, turn(first), result('one'), result('one-b')];
    return { sent, first, messages };
  }

  it('sends thinking back unchanged and groups tool results', async () => {
    const { sent, first, messages } = await firstRound();
    expect(first.toolCalls.map(c => c.arguments)).toEqual([{ path: 'a' }, {}]);
    const second = await runClaudeApi(request({ ...base, messages }));
    expect(sent[1].messages).toHaveLength(3);
    expect(sent[1].messages[1].content).toEqual([
      { type: 'thinking', thinking: '', signature: 'sig-one' },
      { type: 'tool_use', id: 'one', name: 'read_file', input: { path: 'a' } },
      { type: 'tool_use', id: 'one-b', name: 'read_file', input: {} },
    ]);
    expect(sent[1].messages[2]).toEqual({ role: 'user', content: [
      { type: 'tool_result', tool_use_id: 'one', content: 'file one' },
      { type: 'tool_result', tool_use_id: 'one-b', content: 'file one-b' },
    ] });
    await runClaudeApi(request({ ...base, messages: [...messages, turn(second), result('two'), result('two-b')] }));
    expect(JSON.stringify(sent[2].messages).match(/sig-(one|two)/g)).toEqual(['sig-one', 'sig-two']);
  });

  it('drops old thinking when the instructions changed, but keeps the tool calls', async () => {
    const { sent, messages } = await firstRound();
    await runClaudeApi(request({ ...base, messages, systemPrompt: 'Changed' }));
    expect(JSON.stringify(sent[1].messages)).not.toContain('sig-one');
    expect(sent[1].messages[1].content.map((b: Body) => b.type)).toEqual(['tool_use', 'tool_use']);
  });

  it('always returns thinking to models that use a token budget', async () => {
    const model = 'claude-haiku-4-5';
    const { sent, messages } = await firstRound(model);
    await runClaudeApi(request({ ...base, model, reasoningEffort: 'low', messages, systemPrompt: 'Changed', maxOutputTokens: 8000 }));
    expect(sent[1].messages[1].content[0].type).toBe('thinking');
    expect(sent[1].thinking.type).toBe('enabled');
    // Another agent's tool calls have no thinking to return.
    const other = messages.map(m => ({ ...m, replay: undefined }));
    await runClaudeApi(request({ ...base, model, reasoningEffort: 'low', messages: other, maxOutputTokens: 8000 }));
    expect(sent[2]).not.toHaveProperty('thinking');
  });

  it('keeps tool definitions for the final answer without allowing more calls', async () => {
    const { sent, messages } = await firstRound();
    await runClaudeApi(request({ messages, closedTools: tools, onProgress: () => {} }));
    expect(sent[1].tools).toHaveLength(1);
    expect(sent[1].tool_choice).toEqual({ type: 'none' });
    await runClaudeApi(request({ closedTools: tools }));
    expect(sent[2]).not.toHaveProperty('tools');
  });
});

describe('Gemini requests', () => {
  const gemini = (extra: Partial<CompletionRequest> = {}) => request({ providerId: 'gemini', tools, ...extra });
  const reply = (...parts: unknown[]) => ({ candidates: [{ content: { parts }, finishReason: 'STOP' }] });
  const done = { json: reply({ text: 'Done' }) };
  const call = (id: string | undefined, thoughtSignature?: string) =>
    ({ functionCall: { ...(id ? { id } : {}), name: 'read_file', args: { path: 'a.ts' } }, ...(thoughtSignature ? { thoughtSignature } : {}) });

  it('uses Gemini 3.8 Flash by default and the models that replaced 2.5 Pro and 2.5 Flash', async () => {
    api(done, done, done, done);
    const url = async (model: string) => {
      expect((await runGeminiApi(gemini({ model }))).rawModel).toBe(geminiApiModel(model));
      return vi.mocked(fetch).mock.lastCall![0];
    };
    expect(await url('default')).toContain('/models/gemini-3.8-flash:generateContent');
    expect(await url('gemini-2.5-pro')).toContain('/models/gemini-3.8-flash:');
    expect(await url('gemini-2.5-flash')).toContain('/models/gemini-3.5-flash-lite:');
    expect(await url('gemini-4-neon')).toContain('/models/gemini-4-neon:');
    expect(modelRate('gemini', 'default')).toEqual(modelRate('gemini', 'gemini-3.8-flash'));
    expect(modelRate('gemini', 'default').listed).toBe(true);
  });

  it('sends a thinking level to current models and a budget to 2.5', async () => {
    const cases = [
      ['default', 'low', { thinkingLevel: 'LOW' }], ['default', 'medium', { thinkingLevel: 'MEDIUM' }],
      ['default', 'high', { thinkingLevel: 'HIGH' }], ['default', 'max', { thinkingLevel: 'HIGH' }],
      ['gemini-4-neon', 'xhigh', { thinkingLevel: 'XHIGH' }], ['gemini-4-carbon', 'xhigh', { thinkingLevel: 'HIGH' }],
      ['gemini-flash-latest', 'low', { thinkingLevel: 'LOW' }],
      ['gemini-2.5-flash-lite', 'medium', { thinkingBudget: 8192 }], ['gemini-2.5-flash-lite', 'max', { thinkingBudget: 24_576 }],
    ] as const;
    const sent = api(...cases.map(() => done), done);
    for (const [model, reasoningEffort, expected] of cases) {
      await runGeminiApi(gemini({ model, reasoningEffort, maxOutputTokens: 9000 }));
      expect(sent.at(-1)!.generationConfig).toEqual({ thinkingConfig: expected, maxOutputTokens: 9000 });
    }
    await runGeminiApi(gemini({ reasoningEffort: 'default' }));
    expect(sent.at(-1)).not.toHaveProperty('generationConfig');
  });

  for (const streaming of [false, true]) {
    it('returns signatures and IDs with every step' + (streaming ? ' when streaming' : ''), async () => {
      const answer = (...parts: unknown[]) => streaming
        ? { events: [...parts.map(part => ({ candidates: [{ content: { parts: [part] } }] })),
          { candidates: [{ content: { parts: [{ text: '' }] }, finishReason: 'STOP' }] }] }
        : { json: reply(...parts) };
      const sent = api(answer({ text: 'Private', thought: true }, { text: 'Looking' }, call('one', 'sig-1'), call('two')),
        answer(call('three', 'sig-2')), done);
      const options = { onProgress: streaming ? () => {} : undefined };
      const first = await runGeminiApi(gemini(options));
      expect(first.text).toBe('Looking');
      expect(first.toolCalls.map(c => c.id)).toEqual(['one', 'two']);
      const messages = [...request().messages, turn(first), result('one'), result('two')];
      const second = await runGeminiApi(gemini({ ...options, messages }));
      messages.push(turn(second), result('three'));
      await runGeminiApi(gemini({ messages }));
      const response = (id: string) => ({ functionResponse: { id, name: 'read_file', response: { result: 'file ' + id } } });
      expect(sent[2].contents).toEqual([
        { role: 'user', parts: [{ text: 'Hello' }] },
        { role: 'model', parts: [{ text: 'Looking' }, call('one', 'sig-1'), call('two')] },
        { role: 'user', parts: [response('one'), response('two')] },
        { role: 'model', parts: [call('three', 'sig-2')] },
        { role: 'user', parts: [response('three')] },
      ]);
    });
  }

  it('continues tool calls that another agent made', async () => {
    const other = (id: string) => ({ id, name: 'read_file', arguments: { path: 'a.ts' } });
    const messages: ChatTurnMessage[] = [...request().messages,
      { role: 'assistant', content: '', toolCalls: [other('a'), other('b')] }, result('a'), result('b')];
    const sent = api(done, done);
    await runGeminiApi(gemini({ messages }));
    expect(sent[0].contents[1].parts).toEqual([call(undefined, 'skip_thought_signature_validator'), call(undefined)]);
    expect(sent[0].contents[2].parts).toHaveLength(2);
    expect(sent[0].contents[2].parts[0].functionResponse).not.toHaveProperty('id');
    await runGeminiApi(gemini({ messages, model: 'gemini-2.5-flash-lite' }));
    expect(sent[1].contents[1].parts).toEqual([call(undefined), call(undefined)]);
  });

  it('explains a reply that stopped without an answer', async () => {
    const stopped = (finishReason: string) => ({ json: { candidates: [{ content: {}, finishReason }] } });
    api(stopped('MALFORMED_FUNCTION_CALL'), stopped('SAFETY'));
    await expect(runGeminiApi(gemini())).rejects.toMatchObject({ message: expect.stringContaining('malformed function call'), retryable: true });
    await expect(runGeminiApi(gemini())).rejects.toMatchObject({ message: expect.stringContaining('safety'), retryable: false });
  });
});

describe('Cut-off replies', () => {
  it('marks a Claude tool call that stopped partway through its input', async () => {
    api({ events: [
      { type: 'message_start', message: { usage: {} } },
      { type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } },
      { type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: 'Editing now' } },
      { type: 'content_block_start', index: 1, content_block: { type: 'tool_use', id: 'a', name: 'propose_file_edit', input: {} } },
      { type: 'content_block_delta', index: 1, delta: { type: 'input_json_delta', partial_json: '{"path":"a.ts","new_content":"half' } },
      { type: 'message_delta', delta: { stop_reason: 'max_tokens' } }, { type: 'message_stop' },
    ] });
    const res = await runClaudeApi(request({ tools, onProgress: () => {} }));
    expect(res).toMatchObject({ text: 'Editing now', truncated: true });
    expect(res.toolCalls[0]).toMatchObject({ name: 'propose_file_edit', arguments: {}, error: expect.stringContaining('output limit') });
  });

  it('marks cut-off and unreadable OpenAI tool calls', async () => {
    const call = (args: string, finish_reason: string) => ({ events: [
      { choices: [{ delta: { tool_calls: [{ index: 0, id: 'a', function: { name: 'run_command', arguments: args } }] } }] },
      { choices: [{ delta: {}, finish_reason }] },
    ] });
    api(call('{"command":"rm -r', 'length'), call('{"command":"dir"}', 'length'), call('{bad', 'tool_calls'),
      call('{"command":"dir"}', 'tool_calls'));
    const run = () => runOpenAiCompatibleApi(request({ providerId: 'chatgpt', onProgress: () => {} }), 'ChatGPT API', 'https://example.test');
    expect((await run()).toolCalls[0]).toMatchObject({ arguments: {}, error: expect.stringContaining('output limit') });
    expect((await run()).toolCalls[0].error).toContain('output limit');
    expect((await run()).toolCalls[0].error).toContain('not valid JSON');
    const fine = await run();
    expect(fine.truncated).toBe(false);
    expect(fine.toolCalls[0]).toEqual({ id: 'a', name: 'run_command', arguments: { command: 'dir' } });
  });

  it('recognizes the output limit from every provider', async () => {
    const onProgress = () => {};
    api({ events: [{ candidates: [{ content: { parts: [{ text: 'A' }] }, finishReason: 'MAX_TOKENS' }] }] },
      { ndjson: [{ message: { content: 'A' }, done: true, done_reason: 'length' }] },
      { json: { choices: [{ finish_reason: 'length', message: { content: 'A' } }] } },
      { json: { content: [{ type: 'text', text: 'A' }], stop_reason: 'model_context_window_exceeded' } });
    expect(await runGeminiApi(request({ onProgress }))).toMatchObject({ text: 'A', truncated: true });
    expect(await runOllamaApi(request({ onProgress }))).toMatchObject({ text: 'A', truncated: true });
    expect(await runOpenAiCompatibleApi(request(), 'API', 'https://example.test')).toMatchObject({ text: 'A', truncated: true });
    expect(await runClaudeApi(request())).toMatchObject({ text: 'A', truncated: true });
  });

  it('retries once with a smaller limit only when the limit was the problem', async () => {
    const tooLarge = { status: 400, json: { error: { message: 'max_tokens is too large: 48384. This model supports at most 16384.' } } };
    const good = { json: { choices: [{ finish_reason: 'stop', message: { content: 'OK' } }] } };
    const run = () => runOpenAiCompatibleApi(request({ maxOutputTokens: 48_384 }), 'API', 'https://example.test');
    let sent = api(tooLarge, good);
    expect((await run()).text).toBe('OK');
    expect(sent.map(b => b.max_completion_tokens)).toEqual([48_384, 4096]);
    sent = api(tooLarge, tooLarge);
    await expect(run()).rejects.toThrow(/too large/);
    expect(sent).toHaveLength(2);
    sent = api({ status: 400, json: { error: { message: 'Unknown model' } } });
    await expect(run()).rejects.toThrow(/Unknown model/);
    expect(sent).toHaveLength(1);
  });
});

describe('Writing signals', () => {
  async function count(run: (req: CompletionRequest) => Promise<unknown>, reply: { events?: unknown[]; ndjson?: unknown[] }) {
    const sent = api(reply);
    let writes = 0;
    await run(request({ tools, onProgress: () => {}, onWriting: () => { writes++; } }));
    return { writes, sent };
  }

  it('reports Claude text and tool input as it arrives, but not thinking', async () => {
    const { writes, sent } = await count(runClaudeApi, { events: [
      { type: 'message_start', message: { usage: {} } },
      { type: 'content_block_start', index: 0, content_block: { type: 'thinking', thinking: '' } },
      { type: 'content_block_delta', index: 0, delta: { type: 'thinking_delta', thinking: 'Considering' } },
      { type: 'content_block_start', index: 1, content_block: { type: 'text', text: '' } },
      { type: 'content_block_delta', index: 1, delta: { type: 'text_delta', text: 'Editing' } },
      { type: 'content_block_start', index: 2, content_block: { type: 'tool_use', id: 'a', name: 'read_file', input: {} } },
      { type: 'content_block_delta', index: 2, delta: { type: 'input_json_delta', partial_json: '{"path":' } },
      { type: 'content_block_delta', index: 2, delta: { type: 'input_json_delta', partial_json: '"a.ts"}' } },
      { type: 'message_delta', delta: { stop_reason: 'tool_use' } }, { type: 'message_stop' },
    ] });
    expect(writes).toBe(4);
    expect(sent[0].tools[0].eager_input_streaming).toBe(true);
  });

  it('asks for early tool input only when streaming', async () => {
    const sent = api(ok);
    await runClaudeApi(request({ tools }));
    expect(sent[0].tools[0]).not.toHaveProperty('eager_input_streaming');
  });

  it('reports output from the other providers', async () => {
    const openAi = (req: CompletionRequest) => runOpenAiCompatibleApi({ ...req, providerId: 'chatgpt' }, 'ChatGPT API', 'https://example.test');
    const call = (args: string) => ({ choices: [{ delta: { tool_calls: [{ index: 0, id: 'a', function: { name: '', arguments: args } }] } }] });
    expect((await count(openAi, { events: [{ choices: [{ delta: { reasoning: 'Thinking' } }] }, { choices: [{ delta: { content: 'Hi' } }] },
      call('{"a"'), call(':1}'), { choices: [{ delta: {}, finish_reason: 'tool_calls' }] }] })).writes).toBe(3);
    expect((await count(req => runGeminiApi({ ...req, providerId: 'gemini' }), { events: [
      { candidates: [{ content: { parts: [{ text: 'Thinking', thought: true }] } }] },
      { candidates: [{ content: { parts: [{ text: 'Hi' }, { functionCall: { name: 'read_file', args: {} } }] }, finishReason: 'STOP' }] },
    ] })).writes).toBe(2);
    expect((await count(req => runOllamaApi({ ...req, providerId: 'ollama' }), { ndjson: [
      { message: { content: '', thinking: 'Thinking' } }, { message: { content: 'Hi' } }, { message: { content: '' }, done: true },
    ] })).writes).toBe(1);
  });
});
