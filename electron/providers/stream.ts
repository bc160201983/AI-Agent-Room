// Convert incremental API events to the same response shapes used by non-streaming requests.
type Json = Record<string, any>;

async function* events(body: ReadableStream<Uint8Array>) {
  const reader = body.getReader();
  const decoder = new TextDecoder();
  let pending = '';
  try {
    for (;;) {
      const { done, value } = await reader.read();
      pending += decoder.decode(value, { stream: !done });
      const lines = pending.split(/\r?\n/);
      pending = done ? '' : lines.pop() || '';
      for (const line of lines) {
        const data = line.replace(/^data:\s*/, '').trim();
        if (!data || data.startsWith(':') || data.startsWith('event:')) continue;
        if (data === '[DONE]') { yield { doneMarker: true } as Json; return; }
        if (!data.startsWith('{')) continue;
        const event = JSON.parse(data) as Json;
        if (event.error) throw new Error(event.error.message || String(event.error));
        yield event;
      }
      if (done) break;
    }
  } finally { reader.releaseLock(); }
}

export async function readStream(body: ReadableStream<Uint8Array>, progress: (text: string) => void, writing?: () => void) {
  const result: Json = {};
  const blocks: Json[] = [], tools: Json[] = [], parts: Json[] = [];
  const args = new Map<number,string>();
  let text = '', format = '', completed = false, finish: string | undefined;
  const append = (delta?: string) => {
    if (delta) { text += delta; writing?.(); progress(text); }
  };
  for await (const item of events(body)) {
    if (item.doneMarker || item.type === 'message_stop' || item.done === true ||
        item.choices?.[0]?.finish_reason || item.candidates?.[0]?.finishReason) completed = true;
    finish = item.choices?.[0]?.finish_reason || item.candidates?.[0]?.finishReason || finish;
    if (item.model) result.model = item.model;
    if (item.choices) {
      format = 'openai';
      if (item.usage) result.usage = item.usage;
      const delta = item.choices[0]?.delta;
      append(delta?.content);
      for (const tool of delta?.tool_calls || []) {
        writing?.();
        const entry = tools[tool.index ?? 0] ??= { function: { name: '', arguments: '' } };
        if (tool.id) entry.id = tool.id;
        entry.function.name += tool.function?.name || '';
        entry.function.arguments += tool.function?.arguments || '';
      }
    } else if (item.type) {
      format = 'claude';
      if (item.type === 'message_start') Object.assign(result, item.message);
      if (item.type === 'message_delta') Object.assign(result, item.delta);
      if (item.usage) result.usage = { ...result.usage, ...item.usage };
      if (item.type === 'content_block_start') {
        blocks[item.index] = item.content_block;
        if (item.content_block.type === 'tool_use') writing?.();
      }
      if (item.type === 'content_block_delta') {
        if (item.delta.text) {
          blocks[item.index].text += item.delta.text;
          append(item.delta.text);
        }
        for (const key of ['thinking', 'signature']) {
          if (item.delta[key]) blocks[item.index][key] = (blocks[item.index][key] || '') + item.delta[key];
        }
        if (item.delta.partial_json) {
          args.set(item.index, (args.get(item.index) || '') + item.delta.partial_json);
          writing?.();
        }
      }
    } else if (item.candidates || item.usageMetadata) {
      format = 'gemini';
      if (item.usageMetadata) result.usageMetadata = item.usageMetadata;
      for (const part of item.candidates?.[0]?.content?.parts || []) {
        if (part.text && !part.thought) append(part.text);
        if (part.functionCall) { parts.push(part); writing?.(); }
      }
    } else if (item.message) {
      format = 'ollama';
      Object.assign(result, item);
      append(item.message.content);
      if (item.message.tool_calls?.length) { tools.push(...item.message.tool_calls); writing?.(); }
    }
  }
  if (!completed) throw new Error('The response stream ended early. Please retry.');
  if (format === 'claude') {
    for (const [i, json] of args) {
      // A reply that reaches its output limit can end in the middle of a tool call.
      try { blocks[i].input = JSON.parse(json); } catch { blocks[i].unreadable = true; }
    }
    result.content = blocks.filter(Boolean);
  } else if (format === 'gemini') {
    result.candidates = [{ finishReason: finish, content: { parts: [{ text }, ...parts] } }];
  } else if (format === 'openai') {
    result.choices = [{ finish_reason: finish, message: { content: text, tool_calls: tools.filter(Boolean) } }];
  } else if (format === 'ollama') result.message = { content: text, tool_calls: tools };
  else throw new Error('The provider returned no response.');
  return result;
}
