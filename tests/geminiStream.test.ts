import { afterEach, describe, expect, it, vi } from 'vitest';
import { EventEmitter } from 'node:events';
import { PassThrough } from 'node:stream';
import { spawn } from 'node:child_process';
import type { CompletionRequest } from '../electron/providers/types';
import { parseAgyStreamJson, runCliProvider } from '../electron/providers/cliAdapters';
import { CliEvents } from '../electron/providers/cliEvents';
import { recoverGeminiMessage } from '../electron/services/geminiHistory';
import type { RoomMessage } from '../shared/types';

vi.mock('node:child_process', async importOriginal => ({
  ...await importOriginal<typeof import('node:child_process')>(), spawn: vi.fn(),
}));
afterEach(() => vi.clearAllMocks());

const cwd = 'F:\\example';
const init = {event: 'init', conversation_id: 'example', init: {model: 'test-model', cwd, tools: ['read_file']}};
const step = (step_index: number, data: object) => ({
  event: 'step_update', step_update: {conversation_id: 'example', step_index, ...data},
});
const read = (state: string) => step(2, {
  step_type: 'tool', state, tool_name: 'read_file', tool_info: {
    parameters: {Path: cwd + '\\docs\\README.md', StartLine: 1, EndLine: 250},
    output: 'private tool output',
  },
});
const result = (response: string) => ({event: 'result', result: {
  conversation_id: 'example', status: 'SUCCESS', response, usage: {input_tokens: 100, output_tokens: 26},
}});
const stream = (...lines: unknown[]) => lines.map(line => JSON.stringify(line)).join('\r\n');
const empty = stream(init, step(0, {step_type: 'user_input', state: 'DONE', text_delta: 'private input'}),
  step(1, {step_type: 'agent_response', state: 'DONE'}), read('ACTIVE'), read('DONE'),
  step(3, {step_type: 'tool', tool_name: 'read_file', state: 'ERROR', tool_info: {
    parameters: {Path: 'F:\\other\\missing.md'}, error: 'private error',
  }}),
  {event:'result',result:{...result('').result,denied_actions:[{action:'read_file'}]}});

function simulate(text: string) {
  vi.mocked(spawn).mockImplementationOnce(() => {
    const child = Object.assign(new EventEmitter(), {
      stdout: new PassThrough(), stderr: new PassThrough(), stdin: new PassThrough(),
    });
    queueMicrotask(() => {
      const data = Buffer.from(text);
      for (let i = 0; i < data.length; i += 7) child.stdout.write(data.subarray(i, i+7));
      child.emit('close', 0);
    });
    return child as unknown as ReturnType<typeof spawn>;
  });
}

// The real stream stays open until the caller closes stdin. Reply to each
// newline-terminated prompt and stop on EOF, like agy --input-format stream-json.
function conversation(...replies: string[]) {
  const prompts: string[] = [];
  vi.mocked(spawn).mockImplementationOnce(() => {
    const child = Object.assign(new EventEmitter(), {
      stdout: new PassThrough(), stderr: new PassThrough(), stdin: new PassThrough(),
    });
    child.stdin.on('data', data => {
      const input = JSON.parse(data.toString());
      prompts.push(input.message.content);
      const reply = replies.shift();
      if (reply) queueMicrotask(() => {
        const bytes = Buffer.from(reply+'\r\n');
        for (let i = 0; i < bytes.length; i += 17) child.stdout.write(bytes.subarray(i,i+17));
      });
    });
    child.stdin.on('finish', () => setImmediate(() => child.emit('close',0)));
    return child as unknown as ReturnType<typeof spawn>;
  });
  return prompts;
}

const req: CompletionRequest = { providerId:'gemini', mode:'cli', model:'default', readOnly:true,
  systemPrompt:'test', messages:[], cliPath:'agy.exe', cwd };

describe('Antigravity response rendering', () => {
  it('never falls back to the event log after a successful empty result, even without activity listeners', async () => {
    simulate(empty);
    await expect(runCliProvider(req)).rejects.toThrow(/^Gemini returned no answer\. A file read was blocked\.$/);
  });

  it('keeps native project inspection in one Gemini process even if it requests a room listing', async () => {
    const calls = '<<<TOOL_CALL>>>{"name":"list_files","arguments":{"offset":122}}<<<END_TOOL_CALL>>>';
    const prompts = conversation(stream(init,read('ACTIVE'),read('DONE'),result(calls)),stream(result('Verified with README.')));
    const reply = await runCliProvider({...req,tools:[{name:'list_files', description:'Project listing',
      parameters:{type:'object',properties:{}}}]});
    expect(spawn).toHaveBeenCalledTimes(1);
    expect(prompts).toHaveLength(2);
    expect(prompts[0]).toContain('built-in read-only');
    expect(prompts[0]).not.toContain('<<<TOOL_CALL>>>');
    expect(prompts[1]).toContain('Do not retry any reads');
    expect(reply).toMatchObject({text:'Verified with README.', toolCalls:[]});
  });

  it('retains room tools when a writable Council can propose changes', async () => {
    const calls = '<<<TOOL_CALL>>>{"name":"propose_file_edit","arguments":{"path":"main.ts"}}<<<END_TOOL_CALL>>>';
    const prompts = conversation(stream(init,result(calls)));
    const reply = await runCliProvider({...req,tools:[{name:'propose_file_edit', description:'Propose a change',
      parameters:{type:'object',properties:{}}}]});
    expect(prompts).toHaveLength(1);
    expect(prompts[0]).toContain('<<<TOOL_CALL>>>');
    expect(reply.toolCalls[0].name).toBe('propose_file_edit');
  });

  it('asks once in the same session for an answer from completed reads and uses cumulative usage', async () => {
    const prompts = conversation(empty, stream(step(4,{step_type:'user_input',state:'DONE'}),
      step(5,{step_type:'agent_response',state:'DONE',text_delta:'Based on README.md.'}),
      {event:'result', result:{...result('').result, num_turns:2,usage:{input_tokens:135,output_tokens:40}}}));
    const log: string[] = [];
    const reply = await runCliProvider({...req, messages:[{role:'user',content:'Original question'}],
      onWork:(kind,target) => {
        log.push(kind+' '+target);
        return (_detail,state)=>log.push(state);
      }});
    expect(spawn).toHaveBeenCalledTimes(1);
    expect(prompts).toHaveLength(2);
    expect(prompts[0]).toContain('Original question');
    expect(prompts[1]).toContain('Do not retry any reads');
    expect(prompts[1]).not.toMatch(/Original question|private|missing.md|conversation_id/);
    expect(reply).toMatchObject({text:'Based on README.md.',inputTokens:135,outputTokens:40});
    expect(log).toEqual(['read docs/README.md','done','read missing.md','failed',
      'review available evidence after a blocked read','done']);
    const args = vi.mocked(spawn).mock.calls[0][1];
    expect(args).toContain('plan');
    expect(args).not.toContain('--dangerously-skip-permissions');
    expect(args).not.toContain('--continue');
  });

  it('stops after one follow-up when the model still gives no answer', async () => {
    const prompts = conversation(empty,empty);
    await expect(runCliProvider(req)).rejects.toThrow(/one follow-up/);
    expect(prompts).toHaveLength(2);
    expect(spawn).toHaveBeenCalledTimes(1);
  });

  it('keeps an answer despite a denied read and never prompts again on a valid reply', async () => {
    const prompts = conversation(stream(init,{event:'result',result:{
      ...result('Verified answer').result,denied_actions:[{action:'read_file(example)'}],
    }}));
    expect((await runCliProvider(req)).text).toBe('Verified answer');
    expect(prompts).toHaveLength(1);
  });

  it('ignores follow-up tool requests instead of dispatching another round of reads', async () => {
    const markup = '<<<TOOL_CALL>>>{"name":"read_file","arguments":{"path":"missing.md"}}<<<END_TOOL_CALL>>>';
    const prompts = conversation(empty, stream(result('Partial answer. '+markup)));
    expect(await runCliProvider(req)).toMatchObject({text:'Partial answer.',toolCalls:[]});
    expect(prompts).toHaveLength(2);
  });

  it('does not start a follow-up after the user stops the run', () => {
    const controller = new AbortController();
    const events = new CliEvents({...req,signal:controller.signal});
    events.write(empty+'\n');
    expect(events.turnComplete).toBe(true);
    controller.abort();
    expect(events.beginAnswerFollowUp()).toBe(false);
  });

  it('leaves command denials and provider failures alone', async () => {
    const denied = conversation(stream(init,{event:'result',result:{
      ...result('').result,denied_actions:[{action:'command(test)'}],
    }}));
    await expect(runCliProvider(req)).rejects.toThrow(/without returning an answer/);
    expect(denied).toHaveLength(1);
    const failed = conversation(stream(init,{event:'result',result:{
      ...result('').result,status:'ERROR',error:'Provider refused',denied_actions:[{action:'read_file'}],
    }}));
    await expect(runCliProvider(req)).rejects.toThrow(/Provider refused/);
    expect(failed).toHaveLength(1);
  });

  it('uses only the public response and emits separate file actions, even with fragmented JSON and Unicode', async () => {
    const actions: string[] = [], progress: string[] = [];
    simulate(stream(init, read('ACTIVE'), read('DONE'), read('DONE'),
      step(3, {step_type:'thinking',text_delta:'private reasoning'}),
      step(4, {step_type:'tool',tool_name:'grep_search',state:'DONE',tool_info:{parameters:{Query:'price'}}}),
      step(5, {step_type:'agent_response',text_delta:'Total ✓'}),
      result('**Total** ✓')));
    const answer = await runCliProvider({...req, onProgress: text => progress.push(text),
      onWork: (kind, target) => {
        actions.push(kind + ' ' + target);
        return (detail, status) => actions.push(status + ' ' + detail);
      }});
    expect(actions).toEqual(['read docs/README.md','done Lines 1–250','search price','done Completed']);
    expect(progress).toEqual(['Total ✓']);
    expect(answer).toMatchObject({text:'**Total** ✓',rawModel:'test-model (CLI)',inputTokens:100,outputTokens:26});
  });

  it('recovers streamed answer text only from the final response step and rejects truncated runs', () => {
    const data = stream(init, step(1, {step_type:'agent_response',text_delta:'Checking'}),
      read('DONE'), step(3,{step_type:'agent_response',text_delta:'Part '}),
      step(3,{step_type:'agent_response',text_delta:'two'}));
    expect(parseAgyStreamJson(data)).toMatchObject({error:expect.stringMatching(/early/)});
    expect(parseAgyStreamJson(data+'\n'+JSON.stringify(result('')))).toMatchObject({text:'Part two',error:''});
    expect(parseAgyStreamJson(stream(init,read('DONE'),result(''))).error).toMatch(/without returning an answer/);
  });

  it('repairs old Council cards on load and preserves other answers, ordinary JSON and user messages', () => {
    const card = {providerId: 'gemini' as const, mode: 'cli' as const, model:'default',
      content:empty, status:'done' as const, tokens:{input:0,output:0}, costUsd:0, durationMs:200};
    const message: RoomMessage = {id:'m',role:'assistant',timestamp:10,content:'Council',
      council:{workspacePath:cwd,entries:[card,{...card,providerId:'claude',content:'Original answer'}]}};
    const repaired = recoverGeminiMessage(message);
    expect(repaired.council?.entries[0]).toMatchObject({status:'error',content:'',error:expect.stringMatching(/blocked/)});
    expect(repaired.council?.entries[1].content).toBe('Original answer');
    expect(repaired.steps).toMatchObject([{target:'docs/README.md',state:'done'},{target:'missing.md',state:'failed'}]);
    expect(recoverGeminiMessage(repaired).steps).toHaveLength(2);
    expect(JSON.stringify(repaired)).not.toMatch(/step_update|private |conversation_id/);
    const user = {id:'u',role:'user' as const,content:empty,timestamp:0,providerId:'gemini' as const};
    expect(recoverGeminiMessage(user).content).toBe(empty);
    const json = '{"event":"result","result":"ordinary json"}';
    expect(recoverGeminiMessage({...user,role:'assistant',content:json}).content).toBe(json);
  });
});
