import { openedPictures, pictureData, pictureGone } from './pictures';
import { readStream } from './stream';
import crypto from 'node:crypto';
import { claudeApiModel, claudeVersion, geminiApiModel, modelOutputLimit, ModelRate, withoutEffort } from '../../shared/pricing';
import {
  CompletionRequest,
  CompletionResponse,
  CUT_OFF_CALL,
  ParsedToolCall,
  ProviderError,
  UNREADABLE_CALL,
  isRetryableHttpStatus,
} from './types';

// Attach images once, to the current user turn, even during multi-step tool calls.
function turnImages(req: CompletionRequest, message: CompletionRequest['messages'][number]) {
  if (!req.images?.length || req.messages.slice().reverse().find(m => m.role === 'user' && !m.note) !== message) return [];
  return req.images.map(pictureData);
}

// A tool result's words, and the picture it shows.
function toolResult(message: CompletionRequest['messages'][number], opened: ReturnType<typeof openedPictures>) {
  const image = opened.get(message);
  return { text: message.content + (message.image && !image ? pictureGone : ''), picture: image && pictureData(image) };
}

function estimateTokensFromText(text: string): number {
  return Math.max(1, Math.ceil(text.length / 4));
}

async function fetchJsonWithHandling(
  url: string,
  init: RequestInit,
  providerLabel: string,
  { onProgress, onWriting }: Pick<CompletionRequest, 'onProgress' | 'onWriting'>
): Promise<unknown> {
  let response: Response;
  try {
    response = await fetch(url, init);
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    const isAbort = err instanceof Error && err.name === 'AbortError';
    throw new ProviderError(`${providerLabel} network error: ${msg}`, {
      retryable: !isAbort,
      isOutage: !isAbort,
    });
  }

  if (response.ok && onProgress && response.body && /event-stream|ndjson/.test(response.headers.get('content-type') || '')) {
    try {
      return await readStream(response.body, onProgress, onWriting);
    } catch (err) {
      init.signal?.throwIfAborted();
      throw new ProviderError(providerLabel + ' stream error. ' + (err instanceof Error ? err.message : String(err)),
        { retryable: true });
    }
  }
  const rawText = await response.text();
  let parsed: unknown = null;
  try {
    parsed = rawText ? JSON.parse(rawText) : {};
  } catch {
    parsed = { rawText };
  }

  if (!response.ok) {
    const errObj = parsed as { error?: { message?: string }; message?: string };
    const detail = errObj?.error?.message || errObj?.message || rawText.slice(0, 300);
    throw new ProviderError(`${providerLabel} HTTP ${response.status}: ${detail}`, {
      statusCode: response.status,
      retryable: isRetryableHttpStatus(response.status),
      // An account without credit doesn't recover by waiting.
      isRateLimit: response.status === 429 && !/insufficient_quota/i.test(rawText),
      isOutage: response.status >= 500 && isRetryableHttpStatus(response.status),
    });
  }

  return parsed;
}

const SMALL_OUTPUT_LIMIT = 4096;

// Some models and accounts allow less output than requested. Try once more with a smaller limit.
async function withOutputLimit<T>(limit: number | undefined, send: (limit?: number) => Promise<T>): Promise<T> {
  try {
    return await send(limit);
  } catch (error) {
    const tooLarge = error instanceof ProviderError && [400, 402, 422].includes(error.statusCode ?? 0) &&
      /max_?(completion_|output_)?tokens|maxOutputTokens|maximum context length|maximum .*(output|completion) tokens/i.test(error.message);
    if (!tooLarge || !limit || limit <= SMALL_OUTPUT_LIMIT) throw error;
    return send(SMALL_OUTPUT_LIMIT);
  }
}

type ClaudeBlock = {
  type: string;
  text?: string;
  id?: string;
  name?: string;
  input?: Record<string, unknown>;
  signature?: string;
  data?: string;
  unreadable?: boolean;
};

const isThinking = (block: { type: string }) => block.type === 'thinking' || block.type === 'redacted_thinking';

export async function runClaudeApi(req: CompletionRequest): Promise<CompletionResponse> {
  if (!req.apiKey) {
    throw new ProviderError('Anthropic API key is missing. Add it in Settings or switch Claude to Local CLI.', {
      retryable: false,
    });
  }

  const model = claudeApiModel(req.model);
  const history = req.messages.some(m => m.toolCalls?.length);
  const tools = req.tools?.length ? req.tools : history ? req.closedTools : undefined;
  const body: Record<string, unknown> = {
    model,
    stream: Boolean(req.onProgress),
    system: req.systemPrompt,
    ...(tools?.length ? {
      tools: tools.map(t => ({ name: t.name, description: t.description, input_schema: t.parameters,
        // Send long inputs, such as whole files, as they are written.
        ...(req.onProgress ? { eager_input_streaming: true } : {}) })),
    } : {}),
  };
  // Earlier tool calls still need their definitions after the model can no longer use them.
  if (tools?.length && tools !== req.tools) body.tool_choice = { type: 'none' };

  // Claude 4.6 and later choose how much to think. Earlier models need a token budget.
  const adaptive = claudeVersion(model) >= 406;
  const prefix = (messages: unknown[]) =>
    crypto.createHash('sha256').update(JSON.stringify([body.system, body.tools, messages])).digest('hex');
  const messages: Array<{ role: 'user' | 'assistant'; content: string | unknown[] }> = [];
  const opened = openedPictures(req);
  let afterTool = false;
  for (const m of req.messages) {
    if (m.role === 'tool') {
      const { text, picture } = toolResult(m, opened);
      const result = { type: 'tool_result', tool_use_id: m.toolCallId || 'tool-call', content: picture ? [{ type: 'text', text },
        { type: 'image', source: { type: 'base64', media_type: picture.mimeType, data: picture.data } }] : text };
      // Results for one set of tool calls belong in a single message.
      if (afterTool) (messages.at(-1)!.content as unknown[]).push(result);
      else messages.push({ role: 'user', content: [result] });
      afterTool = true;
      continue;
    }
    const joinResults = afterTool;
    afterTool = false;
    if (m.role === 'user' && m.note && joinResults) {
      // A message the user sent while the agent worked follows the results in the same turn.
      (messages.at(-1)!.content as unknown[]).push({type:'text', text:m.content});
      continue;
    }
    if (m.role === 'user') {
      const images = turnImages(req, m);
      messages.push({role: 'user', content: images.length ? [
        ...images.map(img => ({type:'image', source:{type:'base64', media_type:img.mimeType, data:img.data}})),
        {type:'text', text:m.content},
      ] : m.content});
      continue;
    }
    // Current models reject earlier thinking if anything before it has changed since.
    const keepThinking = !adaptive || m.replay?.prefix === prefix(messages);
    const content = m.replay ? m.replay.content.filter(block => keepThinking || !isThinking(block)) : [
      ...(m.content.trim() ? [{ type: 'text', text: m.content }] : []),
      ...(m.toolCalls || []).map(tc => ({ type: 'tool_use', id: tc.id, name: tc.name, input: tc.arguments })),
    ];
    if (content.length) messages.push({ role: 'assistant', content });
  }
  body.messages = messages;

  const budgets: Record<string, number> = { low: 2048, medium: 6144, high: 16384, xhigh: 32768, max: 49152 };
  const effort = req.reasoningEffort && req.reasoningEffort !== 'default' ? req.reasoningEffort : undefined;
  const budget = effort ? budgets[effort] : 0;
  const limit = Math.min(req.maxOutputTokens ?? budget + 4096, modelOutputLimit('claude', model));
  body.max_tokens = limit;
  if (effort && adaptive) {
    body.thinking = { type: 'adaptive' };
    // Extra high arrived after 4.6.
    body.output_config = { effort: effort === 'xhigh' && claudeVersion(model) === 406 ? 'high' : effort };
  } else if (effort && limit > 2048 && req.messages.every(m => !m.toolCalls?.length || m.replay?.content.some(isThinking))) {
    // With a token budget, tool calls from an agent without thinking can't be continued.
    body.thinking = { type: 'enabled', budget_tokens: Math.min(budget, limit - 1024) };
  }

  const data = (await fetchJsonWithHandling(
    'https://api.anthropic.com/v1/messages',
    {
      method: 'POST',
      headers: {
        'content-type': 'application/json',
        'x-api-key': req.apiKey,
        'anthropic-version': '2023-06-01',
      },
      body: JSON.stringify(body),
      signal: req.signal,
    },
    'Claude API', req
  )) as {
    model?: string;
    stop_reason?: string;
    stop_details?: { category?: string | null } | null;
    content?: ClaudeBlock[];
    usage?: { input_tokens?: number; output_tokens?: number };
  };

  if (data.stop_reason === 'refusal') {
    const category = data.stop_details?.category;
    throw new ProviderError('Claude declined this request' + (category ? ' (' + category + ')' : '') +
      '. Rephrase it or choose another model.', { retryable: false });
  }

  const truncated = data.stop_reason === 'max_tokens' || data.stop_reason === 'model_context_window_exceeded';
  const blocks = (data.content || []).filter(block => block.type !== 'text' || block.text?.trim());
  const toolCalls: ParsedToolCall[] = [];
  const content = blocks.map(({ unreadable, ...block }, i) => {
    if (block.type !== 'tool_use' || !block.name) return block;
    const call: ParsedToolCall = { id: block.id || crypto.randomUUID(), name: block.name, arguments: block.input || {} };
    if (truncated && i === blocks.length - 1) call.error = CUT_OFF_CALL;
    else if (unreadable) call.error = UNREADABLE_CALL;
    toolCalls.push(call);
    return { ...block, id: call.id, input: call.arguments };
  });

  const thinking = content.filter(isThinking);
  const text = blocks.filter(block => block.type === 'text').map(block => block.text).join('\n').trim();
  return {
    text,
    toolCalls,
    truncated,
    // A thinking block that was cut off has no signature and can't be sent back.
    replay: thinking.length && thinking.every(block => block.signature || block.data)
      ? { prefix: prefix(messages), content } : undefined,
    inputTokens: data.usage?.input_tokens ?? estimateTokensFromText(req.systemPrompt + JSON.stringify(req.messages) + JSON.stringify(req.tools || [])),
    outputTokens: data.usage?.output_tokens ?? estimateTokensFromText(text),
    rawModel: data.model || model,
  };
}

export async function runOpenAiCompatibleApi(
  req: CompletionRequest,
  label: string,
  defaultBaseUrl: string
): Promise<CompletionResponse> {
  if (!req.apiKey && req.providerId !== 'ollama') {
    throw new ProviderError(
      `${label} API key is missing. Add it in Settings${req.providerId === 'chatgpt' ? ' or switch ChatGPT to Local Codex CLI' : ''}.`,
      { retryable: false }
    );
  }

  const baseUrl = (req.baseUrl || defaultBaseUrl).replace(/\/+$/, '');
  const openAiMessages: Array<Record<string, unknown>> = [
    { role: 'system', content: req.systemPrompt },
  ];

  const opened = openedPictures(req);
  // Tool results can't hold pictures here, so they follow once all results of the step are in.
  let pictures: unknown[] = [];
  const showPictures = () => {
    if (pictures.length) openAiMessages.push({role:'user', content:[{type:'text', text:'The pictures you opened, in order:'}, ...pictures]});
    pictures = [];
  };
  for (const m of req.messages) {
    if (m.role !== 'tool') showPictures();
    if (m.role === 'user') {
      const images = turnImages(req, m);
      openAiMessages.push({role:'user', content:images.length ? [
        {type:'text', text:m.content},
        ...images.map(img => ({type:'image_url', image_url:{url:'data:' + img.mimeType + ';base64,' + img.data}})),
      ] : m.content});
    } else if (m.role === 'assistant') {
      const msg: Record<string, unknown> = {
        role: 'assistant',
        content: m.content || null,
      };
      if (m.toolCalls?.length) {
        msg.tool_calls = m.toolCalls.map((tc) => ({
          id: tc.id,
          type: 'function',
          function: {
            name: tc.name,
            arguments: JSON.stringify(tc.arguments),
          },
        }));
      }
      openAiMessages.push(msg);
    } else if (m.role === 'tool') {
      const { text, picture } = toolResult(m, opened);
      openAiMessages.push({
        role: 'tool',
        tool_call_id: m.toolCallId || 'tool-call',
        content: text,
      });
      if (picture) pictures.push({type:'image_url', image_url:{url:'data:' + picture.mimeType + ';base64,' + picture.data}});
    }
  }
  showPictures();

  const body: Record<string, unknown> = {
    model: req.model && req.model !== 'default' ? req.model : 'gpt-4.1',
    messages: openAiMessages,
    ...(req.onProgress ? { stream: true, stream_options: { include_usage: true } } : {}),
  };

  if (req.reasoningEffort && req.reasoningEffort !== 'default' && !withoutEffort(req.providerId, req.model || '')) {
    body.reasoning_effort = req.reasoningEffort === 'max' ? 'xhigh' : req.reasoningEffort;
  }

  if (req.tools?.length) {
    body.tools = req.tools.map((t) => ({
      type: 'function',
      function: {
        name: t.name,
        description: t.description,
        parameters: t.parameters,
      },
    }));
  }

  const headers: Record<string, string> = {
    'content-type': 'application/json',
  };
  if (req.apiKey) {
    headers.Authorization = `Bearer ${req.apiKey}`;
  }
  if (req.providerId === 'openrouter') {
    headers['HTTP-Referer'] = 'https://ai-agent-room.local';
    headers['X-Title'] = 'AI Agent Room';
  }

  const data = (await withOutputLimit(req.maxOutputTokens, limit => fetchJsonWithHandling(
    `${baseUrl}/chat/completions`,
    {
      method: 'POST',
      headers,
      body: JSON.stringify({ ...body, ...(limit ? { max_completion_tokens: limit } : {}) }),
      signal: req.signal,
    },
    label, req
  ))) as {
    model?: string;
    choices?: Array<{
      finish_reason?: string;
      message?: {
        content?: string | null;
        tool_calls?: Array<{
          id?: string;
          function?: { name?: string; arguments?: string };
        }>;
      };
    }>;
    usage?: { prompt_tokens?: number; completion_tokens?: number; cost?: number;
      cost_details?: { upstream_inference_cost?: number | null } };
  };

  const choiceMsg = data.choices?.[0]?.message;
  const text = (choiceMsg?.content || '').trim();
  const toolCalls: ParsedToolCall[] = [];

  const truncated = data.choices?.[0]?.finish_reason === 'length';
  const calls = choiceMsg?.tool_calls || [];

  for (const [i, tc] of calls.entries()) {
    if (!tc.function?.name) continue;
    const call: ParsedToolCall = { id: tc.id || crypto.randomUUID(), name: tc.function.name, arguments: {} };
    try {
      const args: unknown = tc.function.arguments ? JSON.parse(tc.function.arguments) : {};
      if (!args || typeof args !== 'object' || Array.isArray(args)) throw new Error('Expected an object.');
      call.arguments = args as Record<string, unknown>;
    } catch {
      call.error = UNREADABLE_CALL;
    }
    if (truncated && i === calls.length - 1) call.error = CUT_OFF_CALL;
    toolCalls.push(call);
  }

  return {
    text,
    toolCalls,
    truncated,
    inputTokens: data.usage?.prompt_tokens ?? estimateTokensFromText(req.systemPrompt + JSON.stringify(req.messages) + JSON.stringify(req.tools || [])),
    outputTokens: data.usage?.completion_tokens ?? estimateTokensFromText(text),
    rawModel: data.model || req.model,
    // With your own provider key, OpenRouter reports that provider's charge separately.
    costUsd: req.providerId === 'openrouter' && typeof data.usage?.cost === 'number'
      ? data.usage.cost + (data.usage.cost_details?.upstream_inference_cost ?? 0) : undefined,
  };
}

const PRICE_LIST_MS = 60 * 60 * 1000;
let priceList: { url: string; expires: number; rates: Promise<Map<string, ModelRate>> } | undefined;

// OpenRouter offers hundreds of models and publishes their prices. Needs no key and sends no user data.
export function openRouterRates(baseUrl = 'https://openrouter.ai/api/v1'): Promise<Map<string, ModelRate>> {
  const url = baseUrl.replace(/\/+$/, '') + '/models';
  if (priceList?.url === url && priceList.expires > Date.now()) return priceList.rates;
  const load = async () => {
    const rates = new Map<string, ModelRate>();
    const res = await fetch(url, { signal: AbortSignal.timeout(5000) });
    if (!res.ok) throw new Error('OpenRouter prices are unavailable.');
    const { data } = (await res.json()) as { data?: Array<{ id?: string; pricing?: { prompt?: string; completion?: string } }> };
    for (const { id, pricing } of data ?? []) {
      const input = Number(pricing?.prompt) * 1_000_000, output = Number(pricing?.completion) * 1_000_000;
      // Routers report -1 because the price depends on the model they choose.
      if (id && input >= 0 && output >= 0) rates.set(id.toLowerCase(), { input, output });
    }
    return rates;
  };
  const entry = { url, expires: Date.now() + PRICE_LIST_MS, rates: load().catch(() => {
    // Use the local table for now and ask again in a minute.
    entry.expires = Date.now() + 60_000;
    return new Map<string, ModelRate>();
  }) };
  priceList = entry;
  return entry.rates;
}

// Google's documented stand-in for calls that Gemini didn't make, such as those of an agent it takes over from.
const UNSIGNED_CALL = 'skip_thought_signature_validator';

// Gemini 3 and later take a thinking level. Earlier models take a token budget. Each rejects the other.
function geminiThinking(model: string, current: boolean, effort: string) {
  if (!current) return { thinkingBudget: { low: 2048, medium: 8192, high: 16384 }[effort] ?? 24_576 };
  if (effort === 'low' || effort === 'medium') return { thinkingLevel: effort.toUpperCase() };
  const extra = effort !== 'high' && /gemini-(4-(neon|hydrogen)|helium)/i.test(model);
  return { thinkingLevel: extra ? 'XHIGH' : 'HIGH' };
}

export async function runGeminiApi(req: CompletionRequest): Promise<CompletionResponse> {
  if (!req.apiKey) {
    throw new ProviderError('Gemini API key is missing. Add it in Settings or install Gemini CLI.', {
      retryable: false,
    });
  }

  const model = geminiApiModel(req.model);
  // Names without a version, such as gemini-flash-latest, point to current models.
  const current = Number(/gemini-(\d+)/i.exec(model)?.[1] ?? 3) >= 3;
  const contents: Array<{ role: 'user' | 'model'; parts: unknown[] }> = [];
  const ids = new Set<string>();
  const opened = openedPictures(req);
  let afterTool = false;

  for (const m of req.messages) {
    const grouped = afterTool;
    afterTool = m.role === 'tool';
    if (m.role === 'user') {
      const parts = [{text:m.content}, ...turnImages(req,m).map(inlineData => ({inlineData}))];
      // A message the user sent while the agent worked follows the results in the same turn.
      if (grouped && m.note) contents.at(-1)!.parts.push(...parts);
      else contents.push({role:'user', parts});
    } else if (m.role === 'assistant') {
      const parts: unknown[] = [];
      if (m.content) parts.push({ text: m.content });
      if (m.toolCalls?.length) {
        const signed = m.toolCalls.some(tc => tc.gemini?.signature);
        m.toolCalls.forEach(({ name, arguments: args, gemini }, i) => {
          if (gemini?.id) ids.add(gemini.id);
          // Current models reject a step if its first call has no signature.
          const signature = gemini?.signature ?? (current && !signed && i === 0 ? UNSIGNED_CALL : undefined);
          parts.push({
            functionCall: { ...(gemini?.id ? { id: gemini.id } : {}), name, args },
            ...(signature ? { thoughtSignature: signature } : {}),
          });
        });
      }
      contents.push({ role: 'model', parts: parts.length ? parts : [{ text: '' }] });
    } else if (m.role === 'tool') {
      const { text, picture } = toolResult(m, opened);
      let responseObj: Record<string, unknown>;
      try {
        responseObj = JSON.parse(text) as Record<string, unknown>;
      } catch {
        responseObj = { result: text };
      }
      const part = {
        functionResponse: {
          ...(m.toolCallId && ids.has(m.toolCallId) ? { id: m.toolCallId } : {}),
          name: m.toolName || 'tool',
          response: responseObj,
        },
      };
      // Results for one set of calls belong together.
      const parts = picture ? [part, { inlineData: picture }] : [part];
      if (grouped) contents.at(-1)!.parts.push(...parts);
      else contents.push({ role: 'user', parts });
    }
  }

  const body: Record<string, unknown> = {
    systemInstruction: { parts: [{ text: req.systemPrompt }] },
    contents,
  };

  if (req.reasoningEffort && req.reasoningEffort !== 'default') {
    body.generationConfig = { thinkingConfig: geminiThinking(model, current, req.reasoningEffort) };
  }

  if (req.tools?.length) {
    body.tools = [
      {
        functionDeclarations: req.tools.map((t) => ({
          name: t.name,
          description: t.description,
          parameters: t.parameters,
        })),
      },
    ];
  }

  const method = req.onProgress ? 'streamGenerateContent?alt=sse' : 'generateContent';
  const url = `https://generativelanguage.googleapis.com/v1beta/models/${encodeURIComponent(model)}:${method}`;
  const data = (await withOutputLimit(req.maxOutputTokens, limit => fetchJsonWithHandling(
    url,
    {
      method: 'POST',
      headers: {
        'content-type': 'application/json',
        'x-goog-api-key': req.apiKey!,
      },
      body: JSON.stringify(limit
        ? { ...body, generationConfig: { ...(body.generationConfig as object), maxOutputTokens: limit } } : body),
      signal: req.signal,
    },
    'Gemini API', req
  ))) as {
    candidates?: Array<{
      finishReason?: string;
      content?: {
        parts?: Array<{
          text?: string;
          thought?: boolean;
          thoughtSignature?: string;
          functionCall?: { id?: string; name?: string; args?: Record<string, unknown> };
        }>;
      };
    }>;
    usageMetadata?: { promptTokenCount?: number; candidatesTokenCount?: number; thoughtsTokenCount?: number };
  };

  const parts = data.candidates?.[0]?.content?.parts || [];
  const textParts: string[] = [];
  const toolCalls: ParsedToolCall[] = [];

  for (const part of parts) {
    if (part.text) {
      if (!part.thought) textParts.push(part.text);
    } else if (part.functionCall?.name) {
      const { id, name, args } = part.functionCall;
      toolCalls.push({
        id: id || crypto.randomUUID(),
        name,
        arguments: args || {},
        ...(id || part.thoughtSignature ? { gemini: { id, signature: part.thoughtSignature } } : {}),
      });
    }
  }

  const text = textParts.join('\n').trim();
  const reason = data.candidates?.[0]?.finishReason;
  if (!text && !toolCalls.length && reason && !['STOP', 'MAX_TOKENS'].includes(reason)) {
    throw new ProviderError('Gemini stopped without an answer (' + reason.toLowerCase().replace(/_/g, ' ') + '). Try again.',
      { retryable: /CALL|SIGNATURE/.test(reason) });
  }
  return {
    text,
    toolCalls,
    truncated: reason === 'MAX_TOKENS',
    inputTokens: data.usageMetadata?.promptTokenCount ?? estimateTokensFromText(req.systemPrompt + JSON.stringify(req.messages) + JSON.stringify(req.tools || [])),
    outputTokens: (data.usageMetadata?.candidatesTokenCount ?? estimateTokensFromText(text)) + (data.usageMetadata?.thoughtsTokenCount ?? 0),
    rawModel: model,
  };
}

// Ollama drops the oldest messages without a word when a request is larger than its context, which is small by default.
// The size grows in large steps because a new one makes Ollama load the model again.
function ollamaContext(req: CompletionRequest) {
  const size = (req.systemPrompt + JSON.stringify(req.messages) + JSON.stringify(req.tools || [])).length;
  let context = 8192;
  while (context < size / 3 + 4096 && context < 131_072) context *= 2;
  return context;
}

export async function runOllamaApi(req: CompletionRequest): Promise<CompletionResponse> {
  const baseUrl = (req.baseUrl || 'http://127.0.0.1:11434').replace(/\/+$/, '');
  const messages: Array<Record<string, unknown>> = [
    { role: 'system', content: req.systemPrompt },
  ];

  for (const m of req.messages) {
    if (m.role === 'tool') {
      messages.push({ role: 'user', content: `Tool (${m.toolName || 'tool'}) output:\n${m.content}` });
    } else {
      const images = m.role === 'user' ? turnImages(req, m) : [];
      messages.push({role:m.role, content:m.content, ...(images.length ? {images:images.map(img => img.data)} : {}),
        ...(m.toolCalls?.length ? {tool_calls:m.toolCalls.map(call => ({function:{name:call.name, arguments:call.arguments}}))} : {})});
    }
  }

  const body: Record<string, unknown> = {
    model: req.model || 'llama3.2',
    messages,
    stream: Boolean(req.onProgress),
    options: { num_ctx: ollamaContext(req) },
  };

  if (req.tools?.length) {
    body.tools = req.tools.map((t) => ({
      type: 'function',
      function: {
        name: t.name,
        description: t.description,
        parameters: t.parameters,
      },
    }));
  }

  const data = (await fetchJsonWithHandling(
    `${baseUrl}/api/chat`,
    {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(body),
      signal: req.signal,
    },
    'Ollama', req
  )) as {
    model?: string;
    message?: {
      content?: string;
      tool_calls?: Array<{ function?: { name?: string; arguments?: Record<string, unknown> } }>;
    };
    done_reason?: string;
    prompt_eval_count?: number;
    eval_count?: number;
  };

  const text = (data.message?.content || '').trim();
  const toolCalls: ParsedToolCall[] = (data.message?.tool_calls || [])
    .filter((tc) => Boolean(tc.function?.name))
    .map((tc) => ({
      id: crypto.randomUUID(),
      name: tc.function!.name!,
      arguments: tc.function!.arguments || {},
    }));

  return {
    text,
    toolCalls,
    truncated: data.done_reason === 'length',
    inputTokens: data.prompt_eval_count ?? estimateTokensFromText(req.systemPrompt + JSON.stringify(req.messages) + JSON.stringify(req.tools || [])),
    outputTokens: data.eval_count ?? estimateTokensFromText(text),
    rawModel: data.model || req.model,
  };
}

export async function listOllamaModels(baseUrl = 'http://127.0.0.1:11434'): Promise<string[]> {
  const normalized = baseUrl.replace(/\/+$/, '');
  try {
    const res = await fetch(`${normalized}/api/tags`);
    if (!res.ok) return [];
    const data = (await res.json()) as { models?: Array<{ name?: string }> };
    return (data.models || []).map((m) => m.name).filter((n): n is string => Boolean(n));
  } catch {
    return [];
  }
}

export async function listRemoteApiModels(
  providerId: 'claude' | 'chatgpt' | 'gemini' | 'openrouter',
  apiKey: string,
  baseUrl?: string
): Promise<string[]> {
  if (!apiKey.trim()) return [];
  try {
    if (providerId === 'claude') {
      const res = await fetch('https://api.anthropic.com/v1/models?limit=100', {
        headers: {
          'x-api-key': apiKey,
          'anthropic-version': '2023-06-01',
        },
      });
      if (!res.ok) return [];
      const data = (await res.json()) as { data?: Array<{ id?: string }> };
      return (data.data || []).map((m) => m.id).filter((id): id is string => Boolean(id));
    }

    if (providerId === 'gemini') {
      const res = await fetch('https://generativelanguage.googleapis.com/v1beta/models?pageSize=100', {
        headers: { 'x-goog-api-key': apiKey },
      });
      if (!res.ok) return [];
      const data = (await res.json()) as {
        models?: Array<{ name?: string; supportedGenerationMethods?: string[] }>;
      };
      return (data.models || [])
        .filter((m) => !m.supportedGenerationMethods || m.supportedGenerationMethods.includes('generateContent'))
        .map((m) => (m.name || '').replace(/^models\//, ''))
        .filter(Boolean);
    }

    const root = (
      baseUrl ||
      (providerId === 'openrouter' ? 'https://openrouter.ai/api/v1' : 'https://api.openai.com/v1')
    ).replace(/\/+$/, '');
    const res = await fetch(`${root}/models`, {
      headers: { Authorization: `Bearer ${apiKey}` },
    });
    if (!res.ok) return [];
    const data = (await res.json()) as { data?: Array<{ id?: string }> };
    return (data.data || [])
      .map((m) => m.id)
      .filter((id): id is string => Boolean(id))
      .slice(0, 120);
  } catch {
    return [];
  }
}
