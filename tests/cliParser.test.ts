import { describe, expect, it } from 'vitest';
import { buildCliArgs, parseCliToolCalls } from '../electron/providers/cliAdapters';
import { UNREADABLE_CALL } from '../electron/providers/types';

describe('parseCliToolCalls', () => {
  it('extracts structured tool calls and strips markers from clean text', () => {
    const raw = [
      'Let me ask ChatGPT for a second opinion on this race condition.',
      '',
      '<<<TOOL_CALL>>>',
      '{"name":"consult_model","arguments":{"target_provider":"chatgpt","question":"Why does lock fail?","reason":"stuck on mutex"}}',
      '<<<END_TOOL_CALL>>>',
      '',
      'Waiting for teammate reply.',
    ].join('\n');

    const parsed = parseCliToolCalls(raw);
    expect(parsed.toolCalls).toHaveLength(1);
    expect(parsed.toolCalls[0].name).toBe('consult_model');
    expect(parsed.toolCalls[0].arguments.target_provider).toBe('chatgpt');
    expect(parsed.cleanText).not.toContain('<<<TOOL_CALL>>>');
    expect(parsed.cleanText).toContain('Let me ask ChatGPT');
    expect(parsed.cleanText).toContain('Waiting for teammate reply.');
  });

  it('tells the agent about a request that cannot be read, so it can send it again', () => {
    const parsed = parseCliToolCalls('Before\n<<<TOOL_CALL>>>{not valid json<<<END_TOOL_CALL>>>\nAfter');
    expect(parsed).toMatchObject({ cleanText: 'Before\n\nAfter', toolCalls: [{ name: 'tool', arguments: {}, error: UNREADABLE_CALL }] });
    // A pattern such as \d is easy to get wrong in JSON written by hand.
    const edit = '{"name": "propose_file_edit", "arguments": {"path": "a.ts", "new_content": "/\\d+/"}}';
    expect(parseCliToolCalls('<<<TOOL_CALL>>>' + edit + '<<<END_TOOL_CALL>>>').toolCalls).toMatchObject([{ name: 'propose_file_edit', error: UNREADABLE_CALL }]);
    // Cut off in the middle, or only without its end.
    expect(parseCliToolCalls('Editing.\n<<<TOOL_CALL>>>\n' + edit.slice(0, 60))).toMatchObject({ cleanText: 'Editing.', toolCalls: [{ name: 'propose_file_edit', error: UNREADABLE_CALL }] });
    expect(parseCliToolCalls('<<<TOOL_CALL>>>```json\n{"name":"b"}\n```').toolCalls).toEqual([{ id: expect.any(String), name: 'b', arguments: {} }]);
    // Talking about the format is not a request.
    const words = 'Write <<<TOOL_CALL>>> your JSON <<<END_TOOL_CALL>>> to use one, and never leave <<<TOOL_CALL>>> open.';
    expect(parseCliToolCalls(words)).toEqual({ cleanText: words, toolCalls: [] });
  });

  it('builds exact Claude and Codex CLI flags for model selection and xhigh reasoning effort', () => {
    const claudeArgs = buildCliArgs({
      providerId: 'claude',
      mode: 'cli',
      model: 'opus',
      reasoningEffort: 'xhigh',
      readOnly: true,
      systemPrompt: '',
      messages: [],
    });
    expect(claudeArgs).toContain('--model');
    expect(claudeArgs).toContain('opus');
    expect(claudeArgs).toContain('--effort');
    expect(claudeArgs).toContain('xhigh');
    expect(claudeArgs).toContain('--tools');
    expect(claudeArgs).toContain('Read,Grep,Glob');

    const codexArgs = buildCliArgs({
      providerId: 'chatgpt',
      mode: 'cli',
      model: 'default',
      reasoningEffort: 'xhigh',
      readOnly: true,
      systemPrompt: '',
      messages: [],
    });
    expect(codexArgs).not.toContain('-m');
    expect(codexArgs).toContain('-s');
    expect(codexArgs).toContain('read-only');
    expect(codexArgs).toContain('approval_policy="never"');
    expect(codexArgs).toContain('model_reasoning_effort="xhigh"');

    const codexWritableArgs = buildCliArgs({
      providerId: 'chatgpt',
      mode: 'cli',
      model: 'gpt-6.3-astra',
      reasoningEffort: 'high',
      readOnly: false,
      systemPrompt: '',
      messages: [],
    });
    expect(codexWritableArgs).toContain('-s');
    expect(codexWritableArgs).toContain('workspace-write');

    const geminiArgs = buildCliArgs({
      providerId: 'gemini',
      mode: 'cli',
      model: 'default',
      readOnly: true,
      systemPrompt: '',
      messages: [],
    });
    expect(geminiArgs).toContain('--approval-mode');
    expect(geminiArgs).toContain('plan');
    expect(geminiArgs).not.toContain('-m');

    const agyArgs = buildCliArgs(
      {
        providerId: 'gemini',
        mode: 'cli',
        model: 'gemini-4-neon-high',
        reasoningEffort: 'xhigh',
        readOnly: true,
        systemPrompt: '',
        messages: [],
      },
      'C:\\Users\\me\\AppData\\Local\\agy\\bin\\agy.exe'
    );
    expect(agyArgs).toContain('--input-format');
    expect(agyArgs).toContain('--output-format');
    expect(agyArgs).toContain('stream-json');
    expect(agyArgs).toContain('--mode');
    expect(agyArgs).toContain('plan');
    expect(agyArgs).toContain('--settings');
    expect(agyArgs.some((a) => a.includes('command(*)') && a.includes('write_file(*)'))).toBe(true);
    expect(agyArgs).toContain('--model');
    // Effort suffix rewritten cleanly without conflicting --effort flag
    expect(agyArgs).toContain('gemini-4-neon-xhigh');
    expect(agyArgs).not.toContain('--effort');
    expect(agyArgs).toContain('-p');

    const agyDefaultArgs = buildCliArgs(
      {
        providerId: 'gemini',
        mode: 'cli',
        model: 'default',
        reasoningEffort: 'xhigh',
        readOnly: true,
        systemPrompt: '',
        messages: [],
      },
      'C:\\Users\\me\\AppData\\Local\\agy\\bin\\agy.exe'
    );
    expect(agyDefaultArgs).not.toContain('--model');
    expect(agyDefaultArgs).toContain('--effort');
    expect(agyDefaultArgs).toContain('xhigh');
  });
});
