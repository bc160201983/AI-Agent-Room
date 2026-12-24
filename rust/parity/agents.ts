// Writes what the TypeScript app sends to its agents and makes of their answers, so the Rust tests can check that they
// do the same. No agent takes part: a script plays the command-line programs, and web requests never leave this file.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { runClaudeApi, runGeminiApi, runOllamaApi, runOpenAiCompatibleApi } from '../../electron/providers/apiAdapters';
import { buildCliArgs, buildCliPrompt, cliFailure, detectInstalledClis, listAgyModels, parseCliToolCalls, runCliProvider } from '../../electron/providers/cliAdapters';
import { CliEvents } from '../../electron/providers/cliEvents';
import { ProviderError, type ChatTurnMessage, type CompletionRequest, type CompletionResponse, type ToolDefinition } from '../../electron/providers/types';
import { makePlan } from '../../shared/plans';
import type { ProviderId } from '../../shared/types';

type Json = Record<string, any>;
// A request as both sides build it. `watch` names the callbacks that are set.
type Ask = Partial<Omit<CompletionRequest, 'providerId'>> & { providerId: ProviderId; watch?: string };

const imageFolder = fs.mkdtempSync(path.join(os.tmpdir(), 'agents-parity-'));
const picture = path.join(imageFolder, 'a b.png');
fs.writeFileSync(picture, Buffer.from([137, 80, 78, 71, 0, 255]));
const image = { path: picture, mime: 'image/png' as const };

const tool = (name: string, properties: Json = { path: { type: 'string', description: 'P' }, lines: { type: 'number', description: 'L' } }, required?: string[]): ToolDefinition =>
  ({ name, description: name + ' it', parameters: { type: 'object', properties, ...(required ? { required } : {}) } as never });
const reads = [tool('read_file', undefined, ['path']), tool('list_files', {})];
const edits = [...reads, tool('propose_file_edit', undefined, ['path', 'lines'])];
const user = (content: string, extra: Json = {}): ChatTurnMessage => ({ role: 'user', content, ...extra });
const result = (id: string, content = 'file ' + id): ChatTurnMessage => ({ role: 'tool', toolCallId: id, toolName: 'read_file', content });

function request(ask: Ask) {
  const events: unknown[] = [];
  let steps = 0;
  const wants = (name: string) => (ask.watch ?? '').includes(name);
  const { watch, ...rest } = ask;
  const req: CompletionRequest = {
    mode: 'api', model: 'default', systemPrompt: 'System é', messages: [user('Hello')], ...rest,
    ...(wants('progress') && { onProgress: (text: string) => { events.push(['progress', text]); }, onWriting: () => { events.push(['writing']); } }),
    ...(wants('work') && { onWork: (kind: string, target: string) => {
      const id = ++steps;
      events.push(['step', id, kind, target]);
      return (detail: string, state: string) => { events.push(['done', id, detail, state]); };
    } }),
    ...(wants('plan') && { onPlan: (plan: never) => { events.push(['plan', makePlan(ask.providerId, plan, 1)]); } }),
  };
  return { req, events, ask: { mode: 'api', model: 'default', systemPrompt: 'System é', messages: [user('Hello')], ...ask } };
}
const failed = (error: any) => error instanceof ProviderError
  ? { message: error.message, retryable: error.retryable, status: error.statusCode ?? null, rateLimit: error.isRateLimit, outage: error.isOutage }
  : { other: String(error) };

// ---- What goes to a command-line program ----

const programs: Record<string, string[]> = { claude: ['claude'], chatgpt: ['codex'], gemini: ['C:\\x\\agy.exe', 'C:\\x\\gemini.cmd'] };
const args = Object.entries(programs).flatMap(([id, list]) => list.flatMap(program =>
  ['', 'default', 'opus', ' gemini-4-neon-high ', 'gemini-4-hydrogen-LOW', 'gemini-4-carbon-medium', 'claude-opus-5-5-high', 'gemini-3.8-flash'].flatMap(model =>
    (['default', 'low', 'xhigh', 'max'] as const).flatMap(reasoningEffort => ['', 'progress work', 'work plan'].flatMap(watch => [true, false].map(readOnly => {
      const extra = readOnly ? { cwd: 'C:\\my app' } : { images: [image, { ...image, path: image.path + '2' }] };
      const { req, ask } = request({ providerId: id as ProviderId, mode: 'cli', model, reasoningEffort, watch, readOnly, ...extra });
      return { program, ask, args: buildCliArgs(req, program) };
    }))))));

const longTalk: ChatTurnMessage[] = [user('Fix it 😀'), { role: 'assistant', content: 'Looking', toolCalls: [{ id: '1', name: 'read_file', arguments: { path: 'a"b\n', n: 5, half: .5, deep: { x: [null, true] } } }, { id: '2', name: 'list_files', arguments: {} }] },
  result('1', 'text\n'), { role: 'tool', content: 'no name' }, user('Also this', { note: true })];
const prompts = [
  { providerId: 'claude' }, { providerId: 'claude', tools: edits, messages: longTalk }, { providerId: 'chatgpt', images: [image], tools: [tool('odd', { a: {} })] }, { providerId: 'gemini', images: [image], messages: longTalk },
].map(extra => { const { req, ask } = request({ mode: 'cli', ...extra } as Ask); return { ask, prompt: buildCliPrompt(req) }; });

const call = (name: string, input: unknown = {}) => '<<<TOOL_CALL>>>\n' + JSON.stringify({ name, arguments: input }) + '\n<<<END_TOOL_CALL>>>';
const toolTexts = ['', 'Plain', 'A\n\n\n\nB', call('a'), 'Hi\n\n' + call(' a ', { x: 1, y: { z: 'é' } }) + '\n\n\n' + call('b') + '\nBye', call('a', 'text'), '<<<TOOL_CALL>>>{"name":"a"}<<<END_TOOL_CALL>>>', 'x <<<END_TOOL_CALL>>> y',
  '<<<TOOL_CALL>>>words<<<END_TOOL_CALL>>>', '  ' + call('a', { code: '<<<TOOL_CALL>>>' }) + '  '].map(text => ({ text, ...parseCliToolCalls(text) }));

const failures = ['429', 'Error 4290', 'HTTP 429 insufficient_quota', 'Rate limited', 'rate-limit', 'Too many requests', 'quota', 'quotas', "You've hit your session limit", 'You have reached your 5-hour usage limit.', 'exceeded your. limit', 'weekly limit',
  'Your credit balance is too low', 'Overloaded', 'internal server error', 'API Error: 500', 'API Error: 404', 'HTTP code: 503', 'status 5000', 'status 529 x', 'ECONNRESET', 'XECONNRESET', 'stream disconnected before completion', 'Connection refused', 'Connection timed out',
  'fetch failed', 'network error', 'Request timeout', 'temporarily unavailable', 'returned no answer', 'The CLI response ended early.', 'Not logged in', 'model not found', ''].map(text => ({ text, ...cliFailure(text) }));

// ---- What a command-line program reports ----

const line = (event: unknown) => JSON.stringify(event) + '\n';
const lines = (...events: unknown[]) => events.map(line).join('');
type Stream = { providerId: ProviderId; name: string; watch?: string; cwd?: string; nativeReview?: boolean; steps: Array<string | true> };
const both = 'progress work plan';

const claudeText = (text: string) => ({ type: 'stream_event', event: { type: 'content_block_delta', delta: { type: 'text_delta', text } } });
const claudeStart = { type: 'stream_event', event: { type: 'message_start' } };
const claudeUse = (id: string, name: string, input: unknown) => ({ type: 'assistant', message: { model: 'claude-x', content: [{ type: 'tool_use', id, name, input }] } });
const claudeResult = (id: string, structured?: unknown, is_error?: boolean) => ({ type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: id, is_error }] }, tool_use_result: structured });
const claudeDone = (text: string, extra: Json = {}) => ({ type: 'result', subtype: 'success', result: text, usage: { input_tokens: 12, output_tokens: 3 }, ...extra });
const commands = ['ls -la', 'Get-ChildItem src', 'rg --files', 'cat a.ts', "cat 'my file.ts'", 'Get-Content -Raw -LiteralPath "C:\\p\\x y.ts"', 'cat -n a.ts', 'cat $(x)', 'rg -n "a b" src', 'grep -r --include foo', "Select-String 'x|y'", 'npm test', 'bash -lc "cat b.ts"', 'curl http://key', '', 'tools', 'catalog x'];

const agy = (step: Json) => ({ event: 'step_update', step_update: { conversation_id: 'c1', ...step } });
const agyInit = { event: 'init', conversation_id: 'c1', init: { model: 'gemini-9' } };
const agySays = (step_index: number, text_delta: string) => agy({ step_index, step_type: 'agent_response', text_delta });
const agyTool = (step_index: number, tool_name: string, parameters: Json, state?: string, info: Json = {}) => agy({ step_index, step_type: 'tool', tool_name, state, tool_info: { parameters, ...info } });
const agyDone = (response: string, extra: Json = {}) => ({ event: 'result', result: { conversation_id: 'c1', status: 'SUCCESS', response, usage: { input_tokens: 40, output_tokens: 4 }, ...extra } });
const denied = { denied_actions: [{ action: 'read_file(C:\\key)' }] };

const codex = (stage: string, item: Json) => ({ type: 'item.' + stage, item });
const geminiSays = (content: string, delta = true) => ({ type: 'message', role: 'assistant', content, delta });

const streams: Stream[] = [
  { providerId: 'claude', name: 'reply with reads', watch: both, cwd: 'C:\\Work\\App', steps: [
    '{"type":"system"}\nnot json\n{broken\n\n' + lines(claudeStart, claudeText('Loo'), claudeText('king 😀'), claudeUse('1', 'Read', { file_path: 'c:\\work\\app\\src\\a.ts', offset: 5, limit: 10 }), claudeUse('1', 'Read', { file_path: 'again' })),
    lines(claudeUse('2', 'Read', { file_path: 'C:\\Other\\key.txt', offset: '3', limit: '2' }), claudeUse('3', 'Grep', { pattern: 'x y' }), claudeUse('4', 'Glob', {}), claudeUse('5', 'Read', {}), claudeUse('6', 'WebSearch', { query: 'z' })),
    lines(claudeResult('1'), claudeResult('2', undefined, true), claudeResult('9'), claudeStart, claudeText('Done. '), claudeText('Yes'), claudeDone('Done. Yes')),
  ] },
  ...commands.map(command => ({ providerId: 'claude' as const, name: 'command ' + command, watch: 'work', cwd: 'C:\\p', steps: [lines(claudeUse('1', 'Bash', { command }), claudeResult('1'), claudeDone('ok'))] })),
  { providerId: 'claude', name: 'subagents are left out', watch: both, steps: [lines({ ...claudeUse('1', 'Read', { file_path: 'a' }), parent_tool_use_id: 'x' }, claudeDone('ok'))] },
  { providerId: 'claude', name: 'cut into pieces', watch: both, steps: [...line(claudeText('é😀 text')).match(/.{1,7}/gsu)!, ...(line(claudeDone('é😀 text')).match(/.{1,9}/gsu)!)] },
  { providerId: 'claude', name: 'hidden request', watch: 'progress', steps: [lines(claudeText('See '), claudeText('it. <<<TOOL_CALL>>>{"na'), claudeText('me":"a"}<<<END_TOOL_CALL>>>'), claudeDone('See it. <<<TOOL_CALL>>>{"name":"a"}<<<END_TOOL_CALL>>>'))] },
  { providerId: 'claude', name: 'error', steps: [lines(claudeDone('Limit reached', { is_error: true }))] },
  { providerId: 'claude', name: 'error without words', steps: [lines({ type: 'result', subtype: 'error_max_turns' })] },
  { providerId: 'claude', name: 'ended early', watch: 'work', steps: [lines(claudeText('Half'), claudeUse('1', 'Bash', { command: 'npm test' }))] },
  { providerId: 'claude', name: 'last line without an end', steps: [JSON.stringify(claudeDone('ok'))] },
  { providerId: 'claude', name: 'old to-do list', watch: both, steps: [lines(
    claudeUse('1', 'TodoWrite', { todos: [{ content: 'One', status: 'in_progress', activeForm: 'Doing one' }, { content: 'Two', status: 'pending' }, { content: 'Odd', status: 'strange' }] }), claudeResult('1'),
    claudeUse('2', 'TodoWrite', { todos: [{ content: 'Rejected', status: 'pending' }] }), claudeResult('2', undefined, true), claudeUse('3', 'TodoWrite', { todos: 'none' }), claudeResult('3'),
    claudeUse('4', 'TodoWrite', { todos: [{ content: 'One', status: 'in_progress', activeForm: 'Doing one' }, { content: 'Two', status: 'pending' }, { content: 'Odd', status: 'strange' }] }), claudeResult('4'), claudeDone('ok'))] },
  { providerId: 'claude', name: 'tasks', watch: both, steps: [lines(
    claudeUse('1', 'TaskCreate', { subject: 'One', activeForm: 'Doing one' }), claudeResult('1', { task: { id: '7', subject: 'One!' } }), claudeUse('2', 'TaskCreate', { subject: 'Two' }), claudeResult('2', { task: { id: '8' } }),
    claudeUse('3', 'TaskCreate', { subject: 'Lost' }), claudeResult('3', {}), claudeUse('4', 'TaskUpdate', { taskId: '7', status: 'in_progress' }), claudeResult('4', { success: true }), claudeUse('5', 'TaskUpdate', { taskId: '7', status: 'completed', subject: 'Uno' }), claudeResult('5', { success: false }),
    claudeUse('6', 'TaskUpdate', { taskId: '8', status: 'odd', subject: 'Zwei', activeForm: 'Doing two' }), claudeResult('6', {}), claudeUse('7', 'TaskList', {}), claudeResult('7', { tasks: [{ id: '8', subject: 'Zwei', status: 'completed' }, { id: '7', subject: 'One', status: 'bad' }, { id: '9', subject: 'New', status: 'pending' }] }),
    claudeUse('8', 'TaskUpdate', { taskId: '8', status: 'deleted' }), claudeResult('8', {}), claudeUse('9', 'TaskUpdate', { taskId: 'gone', status: 'completed' }), claudeResult('9', {}), claudeDone('ok'))] },
  { providerId: 'claude', name: 'two results in one message', watch: both, steps: [lines(claudeUse('1', 'TaskCreate', { subject: 'One' }), claudeUse('2', 'Read', { file_path: '/etc/x' }),
    { type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: '1' }, { type: 'tool_result', tool_use_id: '2' }] }, tool_use_result: { task: { id: '1' } } }, claudeDone('ok'))] },

  { providerId: 'chatgpt', name: 'reply with commands', watch: both, cwd: 'C:\\p', steps: [lines({ type: 'thread.started' }, codex('started', { id: '1', type: 'command_execution', command: 'bash -lc "cat src/a.ts"' }), codex('updated', { id: '1', type: 'command_execution', command: 'x' }),
    codex('completed', { id: '1', type: 'command_execution', command: 'x', exit_code: 0 }), codex('completed', { id: '2', type: 'command_execution', command: 'npm test', exit_code: 1 }), codex('started', { id: '3', type: 'mcp_tool_call', server: 'steroids', tool: 'edit' }),
    codex('completed', { id: '3', type: 'mcp_tool_call', error: { message: 'offline' } }), codex('completed', { id: '4', type: 'mcp_tool_call', status: 'completed' }), codex('completed', { id: '5', type: 'agent_message', text: 'Done' }), { type: 'turn.completed', usage: { input_tokens: 9, output_tokens: 1 } })] },
  { providerId: 'chatgpt', name: 'requests in earlier messages', watch: both, steps: [lines(codex('completed', { type: 'agent_message', text: 'I ask. ' + call('a') + call('b') }), codex('completed', { type: 'agent_message', text: 'Still waiting ' + call('b').replace(/\s/g, '') }), codex('completed', { type: 'agent_message', text: 'Sorry' }), { type: 'turn.completed' })] },
  { providerId: 'chatgpt', name: 'to-do list', watch: both, steps: [lines(codex('started', { type: 'todo_list', items: [{ text: 'A', completed: false }, { text: 'B', completed: true }] }), codex('updated', { type: 'todo_list', items: [{ text: 'A', completed: false }, { text: 'B', completed: true }] }), codex('completed', { type: 'todo_list', items: [{ text: 'A', completed: true }, {}] }), { type: 'turn.completed' })] },
  { providerId: 'chatgpt', name: 'failed', steps: [lines({ type: 'turn.failed', error: { message: 'stream disconnected' } })] },
  { providerId: 'chatgpt', name: 'failed without words', steps: [lines({ type: 'turn.failed' })] },

  { providerId: 'gemini', name: 'agy reply', watch: both, cwd: 'C:\\p', steps: [lines(agyInit, { ...agyInit, conversation_id: 'c2' }, agySays(1, 'I will look'), agyTool(2, 'view_file', { AbsolutePath: 'C:\\p\\a.ts', StartLine: 3, EndLine: 9 }), agyTool(2, 'view_file', { AbsolutePath: 'C:\\p\\a.ts', StartLine: 3, EndLine: 9 }, 'DONE'), agyTool(2, 'view_file', {}, 'DONE'),
    agyTool(3, 'list_dir', { DirectoryPath: 'C:\\p\\src' }, 'ERROR'), agyTool(4, 'grep_search', { Query: 'q' }, 'CANCELLED'), agyTool(5, 'run_command', { CommandLine: 'npm test' }, 'DONE', { error: 'x' }), agyTool(6, 'find_by_name', {}), agyTool(7, 'read_file', { path: 'b.ts', offset: 2, limit: 2, EndLine: 0 }, 'DONE'),
    agyTool(8, 'unknown', {}, 'DONE'), { ...agy({ step_index: 9, step_type: 'agent_response', text_delta: 'Other' }), step_update: { conversation_id: 'c9', step_index: 9, step_type: 'agent_response', text_delta: 'Other' } }, agySays(9, 'Final '), agySays(9, 'answer'), agyDone('Final answer'), agySays(10, 'late'))] },
  { providerId: 'gemini', name: 'agy text only in steps', watch: 'progress', steps: [lines(agyInit, agySays(1, 'First'), agySays(2, 'Second'), agyDone(''))] },
  { providerId: 'gemini', name: 'agy empty', steps: [lines(agyInit, agyDone(' ')), true] },
  { providerId: 'gemini', name: 'agy error', steps: [lines(agyInit, agyDone('', { status: 'ERROR', error: 'Quota' }))] },
  { providerId: 'gemini', name: 'agy error object', steps: [lines(agyInit, agyDone('Text', { status: 'success', error: { message: 'Bad' } }))] },
  { providerId: 'gemini', name: 'agy other state', steps: [lines(agyInit, agyDone('Text', { status: 'CANCELLED' }))] },
  { providerId: 'gemini', name: 'agy blocked read, then an answer', watch: both, steps: [lines(agyInit, agyTool(1, 'view_file', { Path: 'k' }), agyDone('', denied)), true, lines(agySays(2, 'So'), agyDone('So far', { usage: { input_tokens: 90, output_tokens: 9 } })), true] },
  { providerId: 'gemini', name: 'agy blocked read, then nothing', watch: both, steps: [lines(agyInit, agyDone('', denied)), true, lines(agyDone(''))] },
  { providerId: 'gemini', name: 'agy blocked but answered', steps: [lines(agyInit, agyDone('Fine', denied)), true] },
  { providerId: 'gemini', name: 'agy other denied action', steps: [lines(agyInit, agyDone('', { denied_actions: [{ action: 'command(x)' }] })), true] },
  { providerId: 'gemini', name: 'agy review asks for a room tool', watch: 'work', nativeReview: true, steps: [lines(agyInit, agyDone(call('list_files'))), true, lines(agyDone('Here'))] },
  { providerId: 'gemini', name: 'agy asks for a room tool', nativeReview: false, steps: [lines(agyInit, agyDone(call('list_files'))), true] },

  { providerId: 'gemini', name: 'gemini reply', watch: both, steps: [lines({ type: 'init', model: 'g' }, geminiSays('Let me'), { type: 'tool_use', tool_id: '1', tool_name: 'read_file', parameters: { path: 'a' } }, { type: 'tool_result', tool_id: '1', status: 'success' }, { type: 'tool_use', tool_id: '2', tool_name: 'list_directory', parameters: { dir_path: 'src' } },
    { type: 'tool_result', tool_id: '2', status: 'error' }, { type: 'tool_use', tool_id: '3', tool_name: 'write_todos', parameters: { todos: [{ description: 'A', status: 'in_progress' }] } }, { type: 'tool_result', tool_id: '3', status: 'success' }, { type: 'tool_use', tool_id: '4', tool_name: 'write_todos', parameters: { todos: [{ description: 'B' }] } },
    { type: 'tool_result', tool_id: '4', status: 'error' }, geminiSays('Whole', false), geminiSays(' more'), { type: 'message', role: 'user', content: 'x' }, { type: 'result', status: 'success', stats: { input: 5, output: 6 } })] },
  { providerId: 'gemini', name: 'gemini error', steps: [lines({ type: 'result', status: 'error', error: { message: 'Bad' } })] },
  { providerId: 'gemini', name: 'gemini error without words', steps: [lines({ type: 'result', status: 'error' })] },
];
const streamed = streams.map(({ steps, name, nativeReview, ...ask }) => {
  const { req, events } = request({ ...ask, mode: 'cli' });
  const reader = new CliEvents({ ...req, nativeReview });
  const states = steps.map(step => {
    const followUp = step === true ? reader.beginAnswerFollowUp() : (reader.write(step), null);
    return { followUp, complete: reader.turnComplete, answerOnly: reader.answerOnly, blocked: reader.blocked };
  });
  return { name, ask, nativeReview: !!nativeReview, steps, states, end: reader.end(), events };
});

// ---- Whole runs, with a script that plays the program ----

const player = path.join(imageFolder, 'player.mjs');
fs.writeFileSync(player, `
import fs from 'node:fs'; import path from 'node:path'; import readline from 'node:readline';
const [folder, ...args] = process.argv.slice(2);
let input = ''; let ended = false; let wake = () => {};
process.stdin.setEncoding('utf8').on('data', text => { input += text; wake(); }).on('end', () => { ended = true; wake(); });
const until = async ready => { while (!ready()) await new Promise(done => { wake = done; }); };
const seen = text => fs.writeFileSync(path.join(folder, 'seen.json'), JSON.stringify({ args, input: text }));
let read = 0; seen('');
for (const step of JSON.parse(fs.readFileSync(path.join(folder, 'script.json'), 'utf8'))) {
  const [[kind, value]] = Object.entries(step);
  if (kind === 'line') { await until(() => ended || input.indexOf('\\n', read) >= 0); const at = input.indexOf('\\n', read); read = at < 0 ? input.length : at + 1; seen(input.slice(0, read)); }
  if (kind === 'all') { await until(() => ended); seen(input); }
  if (kind === 'out') await new Promise(done => process.stdout.write(value, done));
  if (kind === 'err') await new Promise(done => process.stderr.write(value, done));
  if (kind === 'exit') process.exit(value);
}
process.exit(0);
`);
interface Run { name: string; program: 'claude' | 'codex' | 'agy' | 'gemini'; ask: Ask; script: Json[] }
const quote = 'say "hi" & 50% <go> é';
const runs: Run[] = [
  { name: 'claude answers', program: 'claude', ask: { providerId: 'claude', watch: both, readOnly: true, model: 'opus', reasoningEffort: 'high', tools: reads, messages: longTalk }, script: [{ all: 1 }, { out: lines(claudeUse('1', 'Read', { file_path: 'a.ts' }), claudeResult('1'), claudeDone('Yes ' + call('read_file', { path: 'a' }))) }] },
  { name: 'claude in plain text', program: 'claude', ask: { providerId: 'claude', messages: [user(quote)] }, script: [{ all: 1 }, { out: ' Fine é\n\n\n\n' }, { out: call('a') + '\n' }] },
  { name: 'claude says nothing', program: 'claude', ask: { providerId: 'claude' }, script: [{ out: ' \n' }] },
  { name: 'claude reports a limit', program: 'claude', ask: { providerId: 'claude', watch: 'work' }, script: [{ err: 'a warning' }, { out: lines(claudeDone("You've hit your weekly limit · resets 5pm", { is_error: true })) }, { exit: 1 }] },
  { name: 'claude ends early', program: 'claude', ask: { providerId: 'claude', watch: 'work' }, script: [{ out: lines(claudeText('Half')) }] },
  { name: 'claude ends early with a reason', program: 'claude', ask: { providerId: 'claude', watch: 'work' }, script: [{ err: 'x'.repeat(600) + ' API Error: 529\n' }, { exit: 3 }] },
  { name: 'claude ends without words', program: 'claude', ask: { providerId: 'claude' }, script: [{ exit: 7 }] },
  { name: 'codex answers', program: 'codex', ask: { providerId: 'chatgpt', watch: both, readOnly: true, model: 'gpt-6', reasoningEffort: 'max', tools: edits, images: [image] }, script: [{ all: 1 }, { out: lines(codex('completed', { type: 'agent_message', text: call('list_files') }), codex('completed', { type: 'agent_message', text: 'Waiting' }), { type: 'turn.completed', usage: { input_tokens: 100, output_tokens: 7 } }) }] },
  { name: 'codex refuses the model', program: 'codex', ask: { providerId: 'chatgpt', watch: 'work' }, script: [{ out: lines({ type: 'turn.failed', error: { message: "The 'x' model is not supported when using Codex with a ChatGPT account." } }) }, { exit: 1 }] },
  { name: 'agy answers', program: 'agy', ask: { providerId: 'gemini', watch: both, model: 'gemini-4-neon-high', reasoningEffort: 'max', readOnly: true, tools: edits }, script: [{ line: 1 }, { out: lines(agyInit, agySays(1, 'Hi'), agyDone('Hi ' + call('propose_file_edit', { path: 'a' }))) }, { all: 1 }] },
  { name: 'agy reviews by itself', program: 'agy', ask: { providerId: 'gemini', watch: 'work', readOnly: true, cwd: '<folder>', tools: reads }, script: [{ line: 1 }, { out: lines(agyInit, agyDone(call('list_files'))) }, { line: 1 }, { out: lines(agyDone('Reviewed')) }, { all: 1 }] },
  { name: 'agy only asks', program: 'agy', ask: { providerId: 'gemini', readOnly: true, cwd: '<folder>', tools: reads }, script: [{ line: 1 }, { out: lines(agyInit, agyDone(call('list_files'))) }, { line: 1 }, { out: lines(agyDone(call('list_files'))) }, { all: 1 }] },
  { name: 'agy blocked twice', program: 'agy', ask: { providerId: 'gemini' }, script: [{ line: 1 }, { out: lines(agyInit, agyDone('', denied)) }, { line: 1 }, { out: lines(agyDone('')) }, { all: 1 }] },
  { name: 'agy gives no answer', program: 'agy', ask: { providerId: 'gemini' }, script: [{ line: 1 }, { out: lines(agyInit, agyDone('')) }, { all: 1 }] },
  { name: 'gemini without its support', program: 'gemini', ask: { providerId: 'gemini' }, script: [{ err: 'This client is no longer supported for Gemini Code Assist.' }, { exit: 1 }] },
  { name: 'gemini with images', program: 'gemini', ask: { providerId: 'gemini', watch: 'work', images: [image], model: 'gemini-3.8-flash' }, script: [{ all: 1 }, { out: lines({ type: 'init', model: '' }, geminiSays('Ok'), { type: 'result', status: 'success', stats: { input_tokens: 8, output_tokens: 9 } }) }] },
  { name: 'gemini produced nothing', program: 'gemini', ask: { providerId: 'gemini' }, script: [{ out: 'jetski: no output produced\n' }] },
  { name: 'gemini knows its model', program: 'gemini', ask: { providerId: 'gemini', watch: 'progress work', model: '' }, script: [{ out: lines(geminiSays('Ok'), { type: 'result' }) }] },
];
function stage(program: string, script: Json[]) {
  const folder = fs.mkdtempSync(path.join(imageFolder, 'run-'));
  fs.writeFileSync(path.join(folder, 'script.json'), JSON.stringify(script));
  const file = path.join(folder, program + '.cmd');
  fs.writeFileSync(file, `@"${process.execPath}" "${player}" "${folder}" %*\r\n`);
  return { folder, file };
}
const whole = await Promise.all(runs.map(async ({ name, program, ask, script }) => {
  const { folder, file } = stage(program, script);
  const cwd = ask.cwd ? folder : undefined;
  const { req, events, ask: full } = request({ ...ask, mode: 'cli' });
  const answer = await runCliProvider({ ...req, cwd, cliPath: file }).then(reply => ({ reply }), error => ({ error: failed(error) }));
  const seen = JSON.parse(fs.readFileSync(path.join(folder, 'seen.json'), 'utf8'));
  // Pieces of plain text can arrive together, so only events in a fixed order are kept.
  return { name, program, ask: full, script, seen, ...answer, events: ask.watch?.includes('work') ? events : null };
}));

const version = stage('agy', [{ out: '1.2.3 \nmore\n' }]), models = stage('agy', [{ out: 'Fetching models\ngemini-4-neon-high   Gemini 4\n  gemini-x\tX\r\n\nA line of words\nplain\n' }]), noVersion = stage('codex', [{ out: 'x' }, { exit: 1 }]), quiet = stage('claude', [{ err: '9.9 (Claude Code)\n' }]);
const found = Object.values(await detectInstalledClis({ claude: quiet.file, chatgpt: noVersion.file, gemini: version.file }));
const agyModels = [await listAgyModels(models.file), await listAgyModels(quiet.file)];

// ---- Web requests ----

interface Answer { status?: number; json?: unknown; text?: string; events?: unknown[]; ndjson?: unknown[] }
let answers: { status: number; type: string; body: string }[] = [];
let sent: Json[] = [];
globalThis.fetch = (async (url: string, init: RequestInit = {}) => {
  sent.push({ url: String(url), headers: init.headers ?? {}, body: init.body ? JSON.parse(String(init.body)) : null });
  const { status, type, body } = answers[sent.length - 1];
  return new Response(body, { status, headers: { 'content-type': type } });
}) as never;
const plain = ({ status = 200, json, text, events, ndjson }: Answer) => events ? { status, type: 'text/event-stream; charset=utf-8', body: events.map(e => 'event: x\ndata: ' + JSON.stringify(e) + '\n\n').join('') + (text ?? '') }
  : ndjson ? { status, type: 'application/x-ndjson', body: ndjson.map(e => JSON.stringify(e)).join('\n') } : { status, type: 'application/json', body: text ?? JSON.stringify(json) };
const api: Json[] = [];
const run = (req: CompletionRequest) => req.providerId === 'claude' ? runClaudeApi(req) : req.providerId === 'gemini' ? runGeminiApi(req) : req.providerId === 'ollama' ? runOllamaApi(req)
  : req.providerId === 'chatgpt' ? runOpenAiCompatibleApi(req, 'ChatGPT API', 'https://api.openai.com/v1') : runOpenAiCompatibleApi(req, 'OpenRouter API', 'https://openrouter.ai/api/v1');
async function web(name: string, ask: Ask, ...replies: Answer[]) {
  answers = replies.map(plain);
  sent = [];
  const { req, events, ask: full } = request({ apiKey: 'test-key', ...ask });
  const answer: { reply?: CompletionResponse; error?: unknown } = await run(req).then(reply => ({ reply }), error => ({ error: failed(error) }));
  api.push(structuredClone({ name, ask: full, answers, sent, ...answer, events }));
  return answer.reply!;
}
const turn = (res: CompletionResponse): ChatTurnMessage => ({ role: 'assistant', content: res.text, ...(res.toolCalls.length && { toolCalls: res.toolCalls }), ...(res.replay && { replay: res.replay }) });

const live = 'progress';
const claude = (extra: Partial<Ask> = {}): Ask => ({ providerId: 'claude', ...extra });
const ok = { json: { model: 'claude-real', content: [{ type: 'text', text: 'OK' }], stop_reason: 'end_turn', usage: { input_tokens: 3, output_tokens: 1 } } };
for (const model of ['default', 'opus', 'claude-opus-4-6', 'claude-haiku-4-5', 'claude-3-opus-20240229'])
  for (const reasoningEffort of ['default', 'low', 'high', 'xhigh', 'max'] as const)
    for (const maxOutputTokens of [undefined, 2000, 4096, 200_000]) await web('claude effort', claude({ model, reasoningEffort, maxOutputTokens }), ok);
await web('claude without a key', claude({ apiKey: undefined }));
await web('claude images', claude({ images: [image, image], messages: [user('Old'), { role: 'assistant', content: 'x' }, user('Look'), { role: 'assistant', content: ' ' }, user('Note', { note: true })] }), ok);
await web('claude estimates', claude({ tools: edits, messages: longTalk }), { json: { content: [{ type: 'text', text: ' A ' }, { type: 'text', text: ' ' }, { type: 'text', text: 'B' }] } });
await web('claude declines', claude(), { json: { content: [{ type: 'text', text: 'Part' }], stop_reason: 'refusal', stop_details: { category: 'cyber' } } });
await web('claude declines without a reason', claude(), { json: { stop_reason: 'refusal' } });
const thinks = (id: string) => ({ events: [
  { type: 'message_start', message: { model: 'claude-real', usage: { input_tokens: 5, cache: 1 } } }, { type: 'ping' }, { type: 'content_block_start', index: 0, content_block: { type: 'thinking', thinking: '', signature: '' } },
  { type: 'content_block_delta', index: 0, delta: { type: 'thinking_delta', thinking: 'Hm' } }, { type: 'content_block_delta', index: 0, delta: { type: 'signature_delta', signature: 'sig-' + id } }, { type: 'content_block_stop', index: 0 },
  { type: 'content_block_start', index: 1, content_block: { type: 'text', text: '' } }, { type: 'content_block_delta', index: 1, delta: { type: 'text_delta', text: 'Let me ' } }, { type: 'content_block_delta', index: 1, delta: { type: 'text_delta', text: 'see é😀' } },
  { type: 'content_block_start', index: 2, content_block: { type: 'tool_use', id, name: 'read_file', input: {} } }, { type: 'content_block_delta', index: 2, delta: { type: 'input_json_delta', partial_json: '{"path":' } }, { type: 'content_block_delta', index: 2, delta: { type: 'input_json_delta', partial_json: '"a","n":[1,2.5]}' } },
  { type: 'content_block_start', index: 3, content_block: { type: 'tool_use', id: id + '-b', name: 'list_files', input: {} } }, { type: 'message_delta', delta: { stop_reason: 'tool_use' }, usage: { output_tokens: 9 } }, { type: 'message_stop' },
] });
for (const model of ['default', 'claude-haiku-4-5']) {
  const base = claude({ model, tools: reads, watch: live, reasoningEffort: 'low', maxOutputTokens: 9000 });
  const first = await web('claude thinks', base, thinks('one'));
  const messages = [user('Hello'), turn(first), result('one'), result('one-b'), user('Also', { note: true })];
  const second = await web('claude thinks on', { ...base, messages }, thinks('two'));
  const later = [...messages, turn(second), result('two'), result('two-b')];
  await web('claude thinks further', { ...base, messages: later }, ok);
  await web('claude with new instructions', { ...base, messages: later, systemPrompt: 'Changed' }, ok);
  await web('claude for its last answer', { ...base, messages, tools: undefined, closedTools: reads }, ok);
  await web('claude after another agent', { ...base, messages: messages.map(m => ({ ...m, replay: undefined })) }, ok);
}
await web('claude cut off in a call', claude({ tools: reads, watch: live }), { events: [{ type: 'message_start', message: {} }, { type: 'content_block_start', index: 0, content_block: { type: 'thinking', thinking: 'x' } }, { type: 'content_block_start', index: 1, content_block: { type: 'tool_use', id: 'a', name: 'read_file', input: {} } },
  { type: 'content_block_delta', index: 1, delta: { type: 'input_json_delta', partial_json: '{"pa' } }, { type: 'message_delta', delta: { stop_reason: 'max_tokens' } }, { type: 'message_stop' }] });
await web('claude garbles a call', claude({ tools: reads, watch: live }), { events: [{ type: 'content_block_start', index: 0, content_block: { type: 'tool_use', id: 'a', name: 'read_file', input: {} } }, { type: 'content_block_delta', index: 0, delta: { type: 'input_json_delta', partial_json: '{"pa' } }, { type: 'message_stop' }] });
await web('claude breaks off', claude({ watch: live }), { events: [{ type: 'message_start', message: {} }] });
await web('claude reports an error while writing', claude({ watch: live }), { events: [{ type: 'message_start', message: {} }, { type: 'error', error: { type: 'overloaded_error', message: 'Overloaded' } }] });
await web('claude streams nothing', claude({ watch: live }), { events: [] , text: 'data: [DONE]\n\n' });
for (const [status, body] of [[400, '{"error":{"message":"Bad"}}'], [401, '{"message":"No"}'], [404, ''], [408, 'late'], [429, '{"error":{"message":"slow down"}}'], [429, '{"error":{"message":"x","code":"insufficient_quota"}}'], [500, '<html>'], [501, 'x'], [503, '{}'], [529, 'y'.repeat(400)]] as const)
  await web('claude HTTP ' + status, claude(), { status, text: body });
await web('claude answers with something else', claude(), { text: 'Not JSON' });

const gpt = (extra: Partial<Ask> = {}): Ask => ({ providerId: 'chatgpt', ...extra });
const said = (message: Json, finish_reason = 'stop', extra: Json = {}) => ({ json: { choices: [{ finish_reason, message }], ...extra } });
const made = (id: string | undefined, name: string, args?: string) => ({ ...(id && { id }), function: { name, arguments: args } });
await web('chatgpt', gpt({ messages: longTalk, tools: edits, reasoningEffort: 'max' }), said({ content: ' Hi ' }, 'stop', { model: 'gpt-real', usage: { prompt_tokens: 8, completion_tokens: 2 } }));
await web('chatgpt with its own address', gpt({ baseUrl: 'https://proxy.example/v1//', images: [image], model: 'gpt-6', reasoningEffort: 'low', maxOutputTokens: 500 }), said({ content: null, tool_calls: [made('a', 'x', '{"a":1}'), made('b', '', ''), made('c', 'y', ''), made('d', 'z', '[1]'), made('e', 'w', '{')] }));
await web('chatgpt cut off', gpt(), said({ content: '', tool_calls: [made('a', 'x', '{'), made('b', 'y', '{}')] }, 'length'));
await web('chatgpt without a key', gpt({ apiKey: '' }));
await web('openrouter without a key', gpt({ providerId: 'openrouter', apiKey: '' }));
const part = (delta: Json, finish_reason: string | null = null) => ({ model: 'm', choices: [{ index: 0, delta, finish_reason }] });
const calling = (index: number, args: string, id?: string, name?: string) => part({ tool_calls: [{ index, ...(id && { id }), function: { ...(name && { name }), arguments: args } }] });
await web('chatgpt live', gpt({ watch: live, tools: reads }), { events: [part({ role: 'assistant', content: '' }), part({ content: 'A' }), part({ content: 'B é' }), calling(0, '', 'one', 'read_file'), calling(0, '{"path"'), calling(0, ':"a"}'), calling(1, '{}', 'two', 'list_files'), part({}, 'tool_calls'), { choices: [], usage: { prompt_tokens: 5, completion_tokens: 6, cost: 3 } }], text: 'data: [DONE]\n\ndata: {"choices":[{"delta":{"content":"late"}}]}\n\n' });
for (const usage of [{ prompt_tokens: 10, completion_tokens: 5, cost: .0012 }, { prompt_tokens: 10, completion_tokens: 5, cost: .0001, cost_details: { upstream_inference_cost: .002 } }, { cost: null }])
  await web('openrouter charges', gpt({ providerId: 'openrouter', model: 'vendor/one', watch: live }), { events: [part({ content: 'OK' }, 'stop'), { choices: [], usage }] });
const tooLarge = { status: 400, json: { error: { message: 'max_tokens is too large: 48384. This model supports at most 16384.' } } };
await web('chatgpt smaller limit', gpt({ maxOutputTokens: 48_384 }), tooLarge, said({ content: 'OK' }));
await web('chatgpt no smaller limit', gpt({ maxOutputTokens: 4096 }), tooLarge);
await web('chatgpt too large twice', gpt({ maxOutputTokens: 48_384 }), tooLarge, tooLarge);
await web('chatgpt unknown model', gpt({ maxOutputTokens: 48_384 }), { status: 400, json: { error: { message: 'Unknown model' } } });

const gem = (extra: Partial<Ask> = {}): Ask => ({ providerId: 'gemini', tools: reads, ...extra });
const gave = (...parts: unknown[]) => ({ candidates: [{ content: { parts }, finishReason: 'STOP' }] });
const wants = (id: string | undefined, thoughtSignature?: string) => ({ functionCall: { ...(id && { id }), name: 'read_file', args: { path: 'a.ts' } }, ...(thoughtSignature && { thoughtSignature }) });
for (const model of ['default', 'gemini-2.5-flash', 'gemini-2.5-flash-lite', 'gemini-4-neon', 'gemini-4-carbon', 'gemini-helium', 'gemini-flash-latest', 'odd/mo del é'])
  for (const reasoningEffort of ['default', 'low', 'medium', 'high', 'max'] as const) await web('gemini effort', gem({ model, reasoningEffort, maxOutputTokens: reasoningEffort === 'low' ? undefined : 9000 }), { json: gave({ text: 'Done' }) });
for (const watch of ['', live]) {
  const answer = (...parts: unknown[]) => watch ? { events: [...parts.map(p => ({ candidates: [{ content: { parts: [p] } }] })), { candidates: [{ content: { parts: [{ text: '' }] }, finishReason: 'STOP' }], usageMetadata: { promptTokenCount: 7, candidatesTokenCount: 2, thoughtsTokenCount: 30 } }] } : { json: gave(...parts) };
  const first = await web('gemini calls', gem({ watch }), answer({ text: 'Private', thought: true }, { text: 'Looking' }, wants('one', 'sig-1'), wants('two')));
  const messages = [user('Hello'), turn(first), result('one'), result('two', '{"ok":true}'), user('Also', { note: true })];
  const second = await web('gemini calls again', gem({ watch, messages }), answer(wants('three', 'sig-2'), wants(undefined)));
  await web('gemini ends', gem({ watch, messages: [...messages, turn(second), result('three')], images: [image] }), answer({ text: 'A' }, { text: 'B' }));
}
for (const model of ['default', 'gemini-2.5-flash-lite']) await web('gemini after another agent', gem({ model, messages: longTalk }), { json: gave({ text: 'Done' }) });
for (const finishReason of ['MALFORMED_FUNCTION_CALL', 'SAFETY', 'MISSING_THOUGHT_SIGNATURE', 'STOP']) await web('gemini stops: ' + finishReason, gem(), { json: { candidates: [{ content: {}, finishReason }] } });
await web('gemini cut off', gem({ watch: live }), { events: [{ candidates: [{ content: { parts: [{ text: 'A' }] }, finishReason: 'MAX_TOKENS' }] }] });
await web('gemini smaller limit', gem({ maxOutputTokens: 70_000, reasoningEffort: 'high' }), { status: 400, json: { error: { message: 'maxOutputTokens must be lower' } } }, { json: gave({ text: 'OK' }) });
await web('gemini without a key', gem({ apiKey: undefined }));

const llama = (extra: Partial<Ask> = {}): Ask => ({ providerId: 'ollama', apiKey: undefined, model: 'llama', ...extra });
await web('ollama', llama({ messages: longTalk, tools: reads, images: [image] }), { json: { model: 'llama:7b', message: { content: ' Hi ', tool_calls: [{ function: { name: 'read_file', arguments: { path: 'a' } } }, { function: {} }] }, prompt_eval_count: 4, eval_count: 2 } });
await web('ollama live', llama({ watch: live, baseUrl: 'http://pc:11434/', model: '' }), { ndjson: [{ model: 'l', message: { content: 'A' } }, { message: { content: 'B', tool_calls: [{ function: { name: 'x' } }] } }, { message: { content: '' }, done: true, done_reason: 'length', eval_count: 5 }] });
await web('ollama breaks off', llama({ watch: live }), { ndjson: [{ message: { content: 'A' } }] });
await web('ollama error', llama(), { status: 404, json: { error: 'model not found' } });

// IDs made on the way are different every time. Their stand-in has the same length, because it counts as tokens.
const text = JSON.stringify({ image: picture, args, prompts, toolTexts, failures, streamed, whole, found, agyModels, api }, null, 1)
  .replace(/[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[0-9a-f]{4}-[0-9a-f]{12}/g, '00000000-0000-4000-8000-000000000000');
const local = (folder: string) => JSON.stringify(folder).slice(1, -1);
fs.writeFileSync(new URL('../agents/tests/parity.json', import.meta.url), text.replaceAll(new RegExp(local(imageFolder).replace(/[\\^$.*+?()[\]{}|]/g, '\\$&') + '(\\\\\\\\run-[^\\\\"]+)?', 'g'), (_, run) => run ? '<folder>' : '<images>') + '\n');
fs.rmSync(imageFolder, { recursive: true, force: true });
