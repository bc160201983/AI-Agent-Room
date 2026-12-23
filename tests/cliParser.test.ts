import { describe, expect, it } from 'vitest';
import { buildCliArgs, parseCliToolCalls } from '../electron/providers/cliAdapters';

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

  it('ignores malformed JSON blocks without crashing', () => {
    const raw = 'Before\n<<<TOOL_CALL>>>{not valid json<<<END_TOOL_CALL>>>\nAfter';
    const parsed = parseCliToolCalls(raw);
    expect(parsed.toolCalls).toHaveLength(0);
    expect(parsed.cleanText).toContain('{not valid json');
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
