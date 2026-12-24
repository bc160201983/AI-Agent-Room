// Plays scripted rooms with the current app's engine and writes down what each agent was asked and what was saved, so
// the Rust tests can check that the Rust engine asks and saves the same. No real agent is involved.
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { OrchestratorEngine } from '../../electron/orchestrator/orchestratorEngine';
import { ProviderError, type ChatTurnMessage } from '../../electron/providers/types';
import { SecretAndDataStore } from '../../electron/services/secretStore';
import { TerminalService } from '../../electron/services/terminalService';
import { WorkspaceService } from '../../electron/services/workspaceService';
import type { ProviderId, Room } from '../../shared/types';

type Reply = {
  text?: string; tools?: [string, Record<string, unknown>, string?][]; truncated?: boolean;
  error?: string; retryable?: boolean; rateLimit?: boolean;
  // Done by the user while this reply is written.
  note?: string; stop?: boolean; patch?: Record<string, unknown>;
};
type Do = { send?: string; mode?: string; files?: string[]; side?: string; warRoom?: string; opinion?: ProviderId; handOff?: ProviderId; combine?: ProviderId; retry?: ProviderId; compact?: boolean;
  apply?: number; reject?: number; revert?: number; verify?: number };
interface Scenario {
  name: string; files?: Record<string, string>; git?: boolean; folder?: false; readOnly?: boolean; enabled?: ProviderId[]; settings?: Record<string, unknown>;
  room?: Record<string, unknown>; stream?: Record<string, unknown>; replies: Partial<Record<ProviderId | 'side', Reply[]>>; approve?: boolean[]; do: Do[];
}

const files = { 'src/cart.ts': 'export const total = (items) => items.length;\n', 'src/price.ts': 'export const price = 3;\nexport const tax = 1;\n', 'README.md': '# Shop\n' };
const long = (n: number, words = 'line') => Array.from({ length: n }, (_, i) => words + ' ' + (i + 1)).join('\n') + '\n';
const choice = (providerId: ProviderId, model = 'default', reasoningEffort = 'default') => ({ providerId, model, reasoningEffort });
const stream = (extra: Record<string, unknown> = {}) => ({ template: 'general', goal: 'Fix the cart', orchestrator: choice('gemini', 'gemini-x', 'high'), agents: [choice('claude', 'opus')], parallel: 1, autonomy: 'high', ...extra });
const edit = (path: string, old_text: string, new_text: string): [string, Record<string, unknown>] => ['edit_file', { path, old_text, new_text, explanation: 'Change ' + path }];
const met = '\n<<<RUN_ENDS: goal met>>>';
const words = (n: number) => 'word '.repeat(n);

const scenarios: Scenario[] = [
  { name: 'a plain answer', do: [{ send: 'Why is the total wrong?' }, { send: '@chatgpt: and the tax?' }, { send: '@ollama hello' }],
    replies: { claude: [{ text: 'It counts items.' }, { text: 'Ollama is off.' }], chatgpt: [{ text: 'It is fine.' }] } },
  { name: 'reading the project', files: { ...files, 'big.ts': long(600) }, do: [{ send: 'Look around', files: ['src/cart.ts', 'gone.ts'] }],
    replies: { claude: [
      { text: 'Looking.', tools: [['list_files', { recursive: true }], ['read_file', { path: 'src/cart.ts' }], ['search_in_files', { query: 'EXPORT' }], ['read_project', { directory: 'src' }], ['list_files', { filter: 'price' }]] },
      { tools: [['read_file', { path: 'big.ts', start_line: 100, end_line: 200 }], ['read_file', { path: './big.ts', start_line: 120, end_line: 150 }], ['read_file', { path: 'src/cart.ts' }], ['read_file', { path: 'gone.ts' }], ['read_file', { path: '.env' }], ['search_in_files', { query: 'nothing here', directory: 'src' }], ['search_in_files', { query: ' ' }]] },
      { tools: [['read_file', { path: 'big.ts' }], ['read_file', { path: 'big.ts', start_line: 9000 }], ['search_in_files', { query: 'line 1', offset: 30 }], ['nonsense', {}]] },
      { text: 'Seen enough.' }] } },
  { name: 'changes applied after review', settings: { autoApplyEdits: true }, do: [{ send: 'Fix the total' }],
    replies: { claude: [{ text: 'Fixing.', tools: [edit('src/cart.ts', 'items.length', 'items.reduce((a, b) => a + b, 0)'), ['propose_file_edit', { path: 'src/new.ts', new_content: 'export {};\n', explanation: 'New' }], ['delete_file', { path: 'README.md', explanation: 'Unused' }]] },
      { tools: [['run_command', { command: 'exit 0' }], ['run_command', { command: 'exit 3' }], ['run_command', { command: 'exit 3' }], ['run_command', { command: ' ' }]] }, { text: 'Done.' }],
      chatgpt: [{ text: 'VERDICT: APPROVED\nGood.' }, { text: 'VERDICT: APPROVED\nGood too.' }, { text: 'VERDICT: APPROVED\nFine.' }] }, approve: [true, true, false] },
  { name: 'changes that wait for the user', do: [{ send: 'Change things' }, { apply: 0 }, { reject: 1 }, { apply: 1 }, { revert: 0 }, { send: 'And now?' }],
    replies: { claude: [
      { tools: [edit('src/price.ts', 'price = 3', 'price = 4'), edit('src/price.ts', 'tax = 1', 'tax = 2'), ['rename_file', { path: 'src/cart.ts', new_path: 'src/basket.ts', explanation: 'Name' }], edit('src/price.ts', 'gone', 'x'), ['propose_file_edit', { path: 'src/price.ts' }], ['edit_file', { path: '../out.ts', old_text: 'a', new_text: 'b' }]] },
      { tools: [['read_file', { path: 'src/price.ts' }], edit('src/cart.ts', 'items', 'list'), edit('src/basket.ts', '(items)', '(list)'), ['read_file', { path: 'src/basket.ts', start_line: 1 }]] },
      { text: 'Waiting for you.' }, { text: 'Applied one, I see.' }],
      chatgpt: [{ text: 'VERDICT: CHANGES_REQUESTED\nMissing a test.' }, { text: 'Hm.' }, { text: 'VERDICT: APPROVED\nOk.' }] } },
  { name: 'a locked folder', readOnly: true, do: [{ send: 'Fix it' }], replies: { claude: [{ tools: [edit('src/cart.ts', 'items', 'list'), ['run_command', { command: 'npm test' }]] }, { text: 'Here is a patch.' }] } },
  { name: 'no folder', folder: false, do: [{ send: 'Hello' }], replies: { claude: [{ tools: [['read_file', { path: 'a' }], edit('a', 'b', 'c')] }, { text: 'Hi.' }] } },
  { name: 'a declined command', do: [{ send: 'Run it' }], approve: [false], replies: { claude: [{ tools: [['run_command', { command: 'npm run deploy now' }]] }, { tools: [['run_command', { command: 'npm run deploy now' }]] }, { text: 'I did not run it.' }] } },
  { name: 'commands without asking', room: { autoCommands: true }, do: [{ send: 'Run it' }], replies: { claude: [{ tools: [['run_command', { command: 'exit 0' }]] }, { text: 'Ran.' }] } },
  { name: 'asking and handing over', do: [{ send: 'Help me' }], settings: { maxHandoffsPerTurn: 2 },
    replies: { claude: [{ text: 'Asking.', tools: [['consult_model', { target_provider: 'gemini', question: 'Why?', code_or_context: 'let a;', reason: 'unsure' }]] },
      { tools: [['request_handoff', { target_provider: 'chatgpt', reason: 'better at this', summary: 'Tried a lot' }], ['read_file', { path: 'README.md' }]] }],
      gemini: [{ tools: [['read_file', { path: 'src/price.ts' }], ['read_file', { path: 'src/price.ts' }], ['run_command', { command: 'x' }]] }, { text: 'Because.' }],
      chatgpt: [{ tools: [['consult_model', { target_provider: 'claude', question: 'More?', reason: 'r' }], ['request_handoff', { target_provider: 'claude', reason: 'r', summary: 's' }]] }, { text: 'Solved.' }] } },
  { name: 'stuck, so everyone helps', do: [{ send: 'Solve it' }], room: { judgeProvider: 'claude' }, enabled: ['claude', 'gemini'], settings: { escalationStrategy: 'war_room' },
    replies: { claude: [{ text: 'I am stuck.' }], gemini: [{ text: 'Try this.' }] } },
  { name: 'a War Room', do: [{ send: 'Solve it' }, { warRoom: 'Look again' }], room: { judgeProvider: 'claude', memory: { invariants: ['Keep it small'], deadEnds: ['Guessing'] } }, settings: { maxLeadStepsBeforeCollaborate: 2 },
    replies: { claude: [{ tools: [['read_file', { path: 'README.md' }]] }, { tools: [['record_dead_end', { dead_end: 'The readme' }]] }, { text: 'One fix.' }, { text: 'Second fix.' }],
      gemini: [{ tools: [['read_file', { path: 'src/cart.ts' }], ['edit_file', { path: 'a' }]] }, { text: 'Cart.' }, { text: 'Cart again.' }], chatgpt: [{ error: 'Out of order' }, { error: 'Still' }] } },
  { name: 'one teammate helps', do: [{ send: 'Solve it' }], settings: { maxLeadStepsBeforeCollaborate: 1, escalationStrategy: 'teammate' },
    replies: { claude: [{ text: 'Reading.', tools: [['read_file', { path: 'README.md' }]] }], chatgpt: [{ text: 'It is the cart.' }] } },
  { name: 'a command that keeps failing', do: [{ send: 'Test it' }], room: { autoCommands: true }, settings: { escalationStrategy: 'teammate' },
    replies: { claude: [{ tools: [['run_command', { command: 'exit 4' }]] }, { tools: [['run_command', { command: 'exit 4' }]] }], chatgpt: [{ text: 'Exit 4 is odd.' }] } },
  { name: 'rereading is stopped', do: [{ send: 'Read' }], settings: { maxLeadStepsBeforeCollaborate: 50 },
    replies: { claude: [...Array.from({ length: 9 }, () => ({ tools: [['read_file', { path: 'README.md' }]] as [string, Record<string, unknown>][] })), { text: 'I give up.' }] } },
  { name: 'the last step', do: [{ send: 'Work' }], settings: { maxToolSteps: 4, maxLeadStepsBeforeCollaborate: 50 }, replies: { claude: [{ tools: [['list_files', {}]] }, { tools: [['read_file', { path: 'README.md' }]] }, { tools: [['read_file', { path: 'src/cart.ts' }]] }, { text: '', tools: [['list_files', {}]] }] } },
  { name: 'another agent stands in', do: [{ send: 'Hi' }, { send: 'Again' }], replies: { claude: [{ error: 'Limit reached', retryable: true, rateLimit: true }, { error: 'Bad key' }], chatgpt: [{ text: 'I can.' }] } },
  { name: 'nobody can answer', do: [{ send: 'Hi' }], replies: { claude: [{ error: 'First problem', retryable: true }], chatgpt: [{ error: 'Second' }], gemini: [{ error: 'Third' }] } },
  { name: 'replies that were cut off', do: [{ send: 'Write' }, { send: 'More' }], replies: { claude: [{ tools: [['edit_file', { path: 'a.ts' }, 'Cut off here'], ['run_command', {}, 'Cut']] }, { text: 'Some\n```ts\ncode', truncated: true }, { text: ' ', truncated: true }] } },
  { name: 'messages while it works', do: [{ send: 'Start' }, { send: 'Next' }], replies: { claude: [{ tools: [['read_file', { path: 'README.md' }]], note: 'Use euros' }, { text: 'Euros then.' }, { text: 'Yes.' }] } },
  { name: 'shared memory', do: [{ send: 'Remember' }], replies: { claude: [{ tools: [['update_memory', { goal: ' New goal ', add_invariant: 'Never break', add_decision: 'Use euros', add_blocker: 'No access', notes: 'n' }], ['record_dead_end', { dead_end: 'x' }], ['record_dead_end', { dead_end: 'x' }], ['record_dead_end', { dead_end: ' ' }]] },
    { tools: [['update_memory', { add_invariant: 'Never break', resolve_blocker: 'ACCESS' }]] }, { text: 'Remembered.' }] } },
  { name: 'a Council', do: [{ send: 'Compare', mode: 'council' }, { retry: 'chatgpt' }, { combine: 'chatgpt' }], room: { judgeProvider: 'gemini' }, enabled: ['claude', 'chatgpt', 'gemini'],
    replies: { claude: [{ text: 'A', tools: [edit('src/price.ts', '3', '5'), ['run_command', { command: 'x' }]] }, { text: 'Five.' }], chatgpt: [{ error: 'Busy', retryable: true }, { text: 'Six.' }, { text: 'Both fine.' }], gemini: [{ text: 'Seven.' }, { text: 'Claude wins.' }] } },
  { name: 'a pipeline', do: [{ send: 'Build it', mode: 'pipeline' }], room: { testCommand: 'exit 0' }, settings: { autoRunTestAfterBuild: true, autoApplyEdits: true },
    replies: { gemini: [{ text: 'The plan.' }], claude: [{ tools: [edit('src/price.ts', '3', '5')] }, { text: 'Built.' }], chatgpt: [{ text: 'VERDICT: APPROVED\nok' }, { text: 'Looks right.' }] } },
  { name: 'a long room is summarized', do: [{ send: 'Next' }], settings: { contextBudgetTokens: 4000 },
    room: { messages: Array.from({ length: 12 }, (_, i) => ({ id: 'm' + i, role: i % 2 ? 'assistant' : 'user', ...(i % 2 && { providerId: 'claude' }), content: 'Message ' + i + ' ' + words(250), timestamp: i })) },
    replies: { gemini: [{ text: ' A brief. ' }], claude: [{ text: 'Going on.' }] } },
  { name: 'a quick summary when no agent can', do: [{ compact: true }], enabled: ['claude'],
    room: { memory: { rollingBrief: 'Before this', deadEnds: ['a', 'b'] }, messages: Array.from({ length: 9 }, (_, i) => ({ id: 'm' + i, role: i % 2 ? 'assistant' : 'user', ...(i % 2 && { providerId: 'claude' }), content: 'Message  ' + i + '\n' + words(60), timestamp: i })) },
    replies: { claude: [{ error: 'No' }] } },
  { name: 'a long conversation is shortened', enabled: ['ollama'], room: { leadProvider: 'ollama' }, files: Object.fromEntries(Array.from({ length: 9 }, (_, i) => ['f' + i + '.ts', long(900, 'const row' + i + ' =')])), do: [{ send: 'Read it all' }],
    replies: { ollama: [...Array.from({ length: 9 }, (_, i) => ({ text: 'Step ' + i, tools: [['read_file', { path: 'f' + i + '.ts', start_line: 1, end_line: 700 }]] as [string, Record<string, unknown>][], ...(i === 3 && { note: 'Mind the rows' }) })), { text: 'Read.' }] } },
  { name: 'a second opinion and a hand over', do: [{ send: 'Go' }, { opinion: 'gemini' }, { handOff: 'chatgpt' }], replies: { claude: [{ text: 'My answer.' }], gemini: [{ text: 'It could be shorter.' }], chatgpt: [{ text: 'On it.' }] } },
  { name: 'a side chat', do: [{ send: 'Go' }, { side: ' What is going on? ' }, { side: 'And?' }], replies: { claude: [{ text: 'Working.' }, { tools: [['read_file', { path: 'README.md' }]] }, { text: 'It is a shop.' }, { text: 'Nothing else.' }] } },

  { name: 'a workstream', stream: stream(), do: [{ send: 'Start' }],
    replies: { gemini: [
      { text: 'Planning.', tools: [['list_files', { recursive: true }], ['add_tasks', { tasks: '1. Fix total | add up prices\n- **Tidy** | remove old code\nTASK-9: Docs' }]] },
      { tools: [['run_task', { task: 1, instructions: 'Use reduce' }]] },
      { tools: [['read_file', { path: 'src/cart.ts' }], ['run_command', { command: 'exit 0' }], ['update_task', { task: 3, status: 'removed' }], ['update_task', { task: 'TASK-2', status: 'odd' }], ['update_task', { task: 8, status: 'done' }], ['run_task', { task: 7, instructions: 'x' }]] },
      { tools: [['run_task', { task: 'TASK-2', instructions: 'Tidy up', agent: 'claude' }]] }, { text: 'All parts are done and checked.' + met }],
      claude: [{ text: 'Reading.', tools: [['read_file', { path: 'src/cart.ts' }]] }, { tools: [edit('src/cart.ts', 'items.length', 'items.reduce((a, b) => a + b, 0)'), ['run_command', { command: 'exit 0' }], ['consult_model', { target_provider: 'gemini', question: 'q', reason: 'r' }]] }, { text: 'Changed the total. Checked with exit 0.' }, { tools: [['delete_file', { path: 'README.md', explanation: 'old' }]] }, { text: 'Tidied.' }] } },
  { name: 'Low autonomy asks', stream: stream({ autonomy: 'low' }), approve: [true, false], do: [{ send: 'Start' }],
    replies: { gemini: [{ tools: [['add_tasks', { tasks: 'One' }], ['run_command', { command: 'exit 0' }]] }, { tools: [['run_task', { task: 1, instructions: 'Go' }]] }, { text: 'Done.' + met }],
      claude: [{ tools: [['delete_file', { path: 'README.md', explanation: 'old' }], ['run_command', { command: 'exit 1' }], edit('src/price.ts', '3', '4')] }, { text: 'Did what I could.' }] } },
  { name: 'an orchestrator that stops too early', stream: stream({ template: 'project' }), do: [{ send: 'Start' }],
    replies: { gemini: [{ tools: [['add_tasks', { tasks: 'One\nTwo' }]] }, { text: 'Next I will start.' }, { text: 'I am starting.' }, { tools: [['run_task', { task: 1, instructions: 'Go' }]] }, { text: 'Shall I continue?' }, { tools: [['run_task', { task: 2, instructions: 'Go' }]] },
      { text: 'Everything is finished.' }, { tools: [['add_tasks', { tasks: 'Three' }], ['run_task', { task: 3, instructions: 'Go' }]] }, { text: 'Everything is finished.' }, { text: 'Everything is finished.' + met }],
      claude: [{ text: 'One.' }, { text: 'Two.' }, { text: 'Three.' }] } },
  { name: 'a task that fails, is limited and runs again', stream: stream(), settings: { maxToolSteps: 3 }, do: [{ send: 'Start' }],
    replies: { gemini: [{ tools: [['add_tasks', { tasks: 'One | first' }], ['run_task', { task: 1, instructions: 'Go' }]] }, { text: 'It is blocked.' }, { tools: [['run_task', { task: 1, instructions: 'Again' }]] }, { tools: [['run_task', { task: 1, instructions: 'Third' }]] }, { tools: [['run_task', { task: 1, instructions: 'Fourth' }]] }, { tools: [['run_task', { task: 1, instructions: 'Improve it' }]] }, { text: 'Done.' + met }],
      claude: [{ error: 'Bad key' }, { text: 'I am in plan mode, so I cannot edit files.', tools: [['list_files', {}]] }, { tools: [['list_files', { directory: 'src' }]] }, { text: 'Out of steps.' }, { text: 'More.', tools: [['read_file', { path: 'README.md' }]] }, { error: 'Broken' }, { text: 'Now it works.' }, { text: 'Better.' }] } },
  { name: 'changes and messages during a workstream', stream: stream(), do: [{ send: 'Start' }],
    replies: { gemini: [{ tools: [['add_tasks', { tasks: 'One\nTwo' }]], note: 'Use euros please' }, { tools: [['use_agent', { agent: 'chatgpt', for: 'tasks' }], ['run_task', { task: 1, instructions: 'Go' }]], patch: { goal: 'Fix the cart and the tax', check: 'exit 0' } },
      { tools: [['run_task', { task: 2, instructions: 'Go' }]], note: 'Let codex take over the tasks' }, { tools: [['use_agent', { agent: 'chatgpt', for: 'tasks' }], ['use_agent', { agent: 'ollama', for: 'tasks' }], ['use_agent', { agent: 'chatgpt', for: 'tasks' }]] },
      { text: 'The user asked me to stop.\n<<<RUN_ENDS: user asked>>>' }],
      claude: [{ tools: [['read_file', { path: 'README.md' }]], note: 'Keep the API' }, { text: 'One is done.' }, { text: 'Two is done.' }] } },
  { name: 'another orchestrator takes over', stream: stream(), do: [{ send: 'Let claude take over as orchestrator' }],
    replies: { gemini: [{ text: 'Handing over.', tools: [['use_agent', { agent: 'claude', for: 'orchestrator' }]] }], claude: [{ text: 'I am here.' }] } },
  { name: 'stopped and continued', stream: stream(), do: [{ send: 'Start' }, { send: 'Continue' }],
    replies: { gemini: [{ text: 'Planning.', tools: [['add_tasks', { tasks: 'One\nTwo' }]] }, { tools: [['run_task', { task: 1, instructions: 'Go' }]] }, { text: 'Nothing left to say.' }, { tools: [['run_task', { task: 1, instructions: 'Go on' }]] }, { text: 'Two can wait.\n<<<RUN_ENDS: needs user>>>' }, { text: '<<<RUN_ENDS: needs user>>>' }],
      claude: [{ text: 'Half way.', tools: [['read_file', { path: 'README.md' }]] }, { stop: true }, { text: 'Finished it.' }] } },
  { name: 'a workstream from a room', stream: stream({ since: 5 }), room: { messages: [{ id: 'a', role: 'user', content: 'Earlier talk', timestamp: 1 }, { id: 'b', role: 'assistant', providerId: 'claude', content: 'Earlier answer', timestamp: 2 }] }, do: [{ send: 'Go' }], replies: { gemini: [{ text: 'What is the goal?' }] } },
  { name: 'questions beside a workstream', stream: stream(), do: [{ side: 'How is it going?' }, { side: 'Do the tax first' }], replies: { gemini: [{ text: 'Tax first. Which one?' }], side: [{ text: 'Not started.' }, { tools: [['pass_to_orchestrator', {}], ['pass_to_orchestrator', {}]] }, { text: 'It starts now.' }] } },
  { name: 'a locked workstream', readOnly: true, stream: stream({ check: 'exit 0', parallel: 3 }), do: [{ send: 'Look' }], replies: { gemini: [{ tools: [['add_tasks', { tasks: 'Look' }], ['run_task', { task: 1, instructions: 'Look' }], ['run_command', { command: 'x' }]] }, { text: 'Seen.' + met }], claude: [{ text: 'It counts.' }] } },
  { name: 'separate copies', git: true, stream: stream({ agents: [choice('claude', 'opus'), choice('chatgpt')], parallel: 2, check: 'if (Test-Path bad.txt) { exit 1 }' }), do: [{ send: 'Start' }],
    replies: { gemini: [{ tools: [['add_tasks', { tasks: 'Cart\nPrice\nBad\nSame' }]] }, { tools: [['run_task', { task: 1, instructions: 'Go', agent: 'claude' }], ['run_task', { task: 2, instructions: 'Go' }]] }, { tools: [['run_task', { task: 3, instructions: 'Go' }]] }, { tools: [['run_task', { task: 3, instructions: 'Without bad.txt' }]] }, { tools: [['run_task', { task: 4, instructions: 'Look only' }]] }, { text: 'All in.' + met }],
      claude: [{ tools: [edit('src/cart.ts', 'items.length', 'items.size')] }, { text: 'Cart done.' }, { tools: [['propose_file_edit', { path: 'bad.txt', new_content: 'bad', explanation: 'x' }]] }, { text: 'Made it.' }, { text: 'Nothing to change.' }, { text: 'Looked.' }],
      chatgpt: [{ tools: [edit('src/price.ts', '3', '4')] }, { text: 'Price done.' }] } },
  { name: 'a branch of its own', git: true, stream: stream({ branch: { mode: 'local', name: 'workstream/cart' } }), do: [{ send: 'Start' }], replies: { gemini: [{ text: 'Hello.' }] } },
  { name: 'a branch without a repository', stream: stream({ branch: { mode: 'local', name: 'workstream/cart' } }), do: [{ send: 'Start' }], replies: {} },
  { name: 'agents that are not connected', enabled: ['gemini'], stream: stream(), do: [{ send: 'Start' }], replies: {} },
];

const clean = (text: string, root: string) => text.split(root).join('<root>').split(root.replaceAll('\\', '/')).join('<root>')
  .replace(/[^\s"'`]*[\\/]copies[\\/][\w-]+[\\/](\d+)-[0-9a-f]{8}/g, '<copy $1>').replace(/^=+\n(?=--- )/gm, '').replace(/^@@ .* @@$/gm, hunk => hunk.replace(/,1(?= )/g, ''));
const cleanAll = (value: unknown, root: string): unknown => typeof value === 'string' ? clean(value, root) : Array.isArray(value) ? value.map(v => cleanAll(v, root))
  : value && typeof value === 'object' ? Object.fromEntries(Object.entries(value).map(([k, v]) => [k, cleanAll(v, root)])) : value;
const pick = (value: object, keys: string[]) => Object.fromEntries(keys.filter(k => (value as Record<string, unknown>)[k] !== undefined).map(k => [k, (value as Record<string, unknown>)[k]]));

function saved(room: Room) {
  const consult = (c: object) => pick(c, ['fromProvider', 'toProvider', 'question', 'answer', 'reason', 'costUsd', 'tokens']);
  const team = (t?: { entries: object[]; synthesis?: object }) => t && { ...pick(t, ['request', 'triggerReason', 'leadProvider', 'deadEndsIncluded']), entries: t.entries.map(e => ({ ...pick(e, ['providerId', 'model', 'content', 'status', 'error', 'tokens']), changes: ((e as { diffProposalIds?: string[] }).diffProposalIds ?? []).length })),
    synthesis: t.synthesis && pick(t.synthesis, ['providerId', 'model', 'content']) };
  return {
    ...pick(room, ['name', 'mode', 'leadProvider', 'judgeProvider']),
    messages: room.messages.map(m => ({ ...pick(m, ['role', 'providerId', 'model', 'mode', 'agentRole', 'content', 'attachedFiles', 'tokens', 'costUsd', 'stepLimit', 'rereading', 'circling', 'isFallback', 'isAutoEscalation', 'plans']),
      steps: (m.steps ?? []).map(s => pick(s, ['providerId', 'kind', 'target', 'state', 'detail', 'command', 'output', 'locations'])), notes: (m.notes ?? []).map(n => n.text), consultations: (m.consultations ?? []).map(consult),
      changes: (m.diffProposalIds ?? []).map(id => room.diffProposals.findIndex(p => p.id === id)), council: team(m.council), warRoom: team(m.warRoom), compacted: m.compactionMarker?.compactedCount, by: m.workstream && pick(m.workstream, ['by', 'label']) })),
    changes: room.diffProposals.map(p => ({ ...pick(p, ['filePath', 'newPath', 'proposedBy', 'explanation', 'originalContent', 'newContent', 'unifiedDiff', 'status', 'reviewNote']), review: p.review && pick(p.review, ['reviewerProvider', 'verdict', 'comments']), checked: p.verification?.status })),
    memory: pick(room.memory, ['goal', 'invariants', 'decisions', 'deadEnds', 'filesChanged', 'blockers', 'rollingBrief', 'notes']),
    compactedBefore: room.messages.findIndex(m => m.id === room.compactedBeforeMessageId),
    side: (room.workstream?.side ?? room.side ?? []).map(m => pick(m, ['role', 'content', 'passed'])),
    stream: room.workstream && { ...pick(room.workstream, ['goal', 'orchestrator', 'agents', 'parallel', 'check', 'branch', 'autonomy']), tasks: room.workstream.tasks.map(t => ({ ...pick(t, ['number', 'title', 'details', 'status', 'agent', 'result', 'costUsd']), gate: t.gate && pick(t.gate, ['check', 'outcome', 'detail']), partway: t.stoppedAt !== undefined })) },
  };
}

const git = (dir: string, ...args: string[]) => execFileSync('git', args, { cwd: dir, stdio: 'pipe' }).toString();

async function play(scenario: Scenario) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'parity-'));
  const root = path.join(dir, 'project');
  for (const [name, text] of Object.entries(scenario.files ?? files)) {
    fs.mkdirSync(path.dirname(path.join(root, name)), { recursive: true });
    fs.writeFileSync(path.join(root, name), text);
  }
  if (scenario.git) {
    for (const args of [['init', '-q', '-b', 'main'], ['config', 'user.email', 'test@example.com'], ['config', 'user.name', 'Test'], ['config', 'core.autocrlf', 'false'], ['add', '-A'], ['commit', '-q', '-m', 'Start']]) git(root, ...args);
  }
  const store = new SecretAndDataStore(path.join(dir, 'data'));
  const settings = store.getSettings();
  for (const cfg of Object.values(settings.providers)) cfg.enabled = (scenario.enabled ?? ['claude', 'chatgpt', 'gemini']).includes(cfg.id);
  store.saveSettings({ ...settings, maxLeadSecondsBeforeCollaborate: 0, ...scenario.settings });
  const folder = scenario.folder === false ? null : root;
  let room = scenario.stream ? store.createWorkstream({ name: 'Shop', workspacePath: root, ...scenario.stream, agent: (scenario.stream.agents as never[])[0] } as never) : store.createRoom('Shop', folder, !!scenario.readOnly);
  const { memory, ...extra } = scenario.room ?? {};
  room = store.saveRoom({ ...room, ...(scenario.stream && { readOnlyWorkspace: !!scenario.readOnly }), ...extra, memory: { ...room.memory, ...memory as object }, ...(scenario.stream?.since && { workstream: { ...room.workstream!, since: scenario.stream.since as number } }) });

  const asked: Record<string, unknown[]> = {};
  const counts: Record<string, number> = {};
  const approve = [...scenario.approve ?? []];
  let ids = 0;
  let quiet: (() => void)[] = [];
  const engine: OrchestratorEngine = new OrchestratorEngine(store, {
    complete: async (provider, req, cfg) => {
      const who = req.systemPrompt.includes('in a side chat') && scenario.replies.side ? 'side' : provider;
      const n = counts[who] = (counts[who] ?? 0) + 1;
      (asked[who] ??= []).push({ model: cfg!.model, effort: cfg!.reasoningEffort, system: clean(req.systemPrompt, root), readOnly: !!req.readOnly, folder: req.cwd ? clean(req.cwd, root) : null,
        messages: req.messages.map((m: ChatTurnMessage) => ({ role: m.role, content: clean(m.content, root), calls: (m.toolCalls ?? []).map(c => c.name), tool: m.toolName ?? null })), tools: (req.tools ?? []).map(t => t.name), closed: (req.closedTools ?? []).map(t => t.name) });
      const reply = scenario.replies[who]?.[n - 1];
      if (!reply) throw new Error('No reply ' + n + ' for ' + who + ' in ' + scenario.name);
      if (reply.note) engine.addNote(room.id, { id: 'note' + ++ids, text: reply.note });
      if (reply.patch) store.patchRoom(room.id, { workstream: reply.patch });
      if (reply.stop) { engine.abortRoom(room.id); throw new Error('Stopped'); }
      if (reply.error) throw new ProviderError(reply.error, { retryable: reply.retryable, isRateLimit: reply.rateLimit });
      return { text: reply.text ?? '', inputTokens: 10, outputTokens: 5, rawModel: '', truncated: reply.truncated,
        toolCalls: (reply.tools ?? []).map(([name, args, error]) => ({ id: 'c' + ++ids, name, arguments: args, ...(error && { error }) })) };
    },
    detectClis: async () => ({}) as never, testConnection: async () => ({}) as never, listOllamaModels: async () => [], listProviderModels: async () => [],
  }, new WorkspaceService(), new TerminalService(), event => {
    if (event.type === 'command_requested') setImmediate(() => engine.answerCommand(event.request.id, approve.shift() ?? true));
    if (event.type === 'run_complete') quiet.splice(0).forEach(done => done());
  });
  const problems: string[] = [];
  const now = () => store.getRoom(room.id)!;
  for (const step of scenario.do) {
    const latest = now().messages.filter(m => m.role === 'assistant').at(-1)?.id ?? '';
    const change = (n: number) => now().diffProposals[n].id;
    try {
      if (step.send !== undefined) await engine.sendUserMessage(room.id, step.send, { modeOverride: step.mode as never, attachedFiles: step.files });
      else if (step.side) {
        await engine.askSide(room.id, step.side);
        if (engine.isRunning(room.id)) await new Promise<void>(resolve => quiet.push(resolve));
      } else if (step.warRoom !== undefined) await engine.escalateToWarRoom(room.id, undefined, step.warRoom);
      else if (step.opinion) await engine.getSecondOpinion(room.id, latest, step.opinion);
      else if (step.handOff) await engine.handOffTask(room.id, step.handOff);
      else if (step.combine) await engine.synthesizeCouncilMessage(room.id, latest, step.combine);
      else if (step.retry) await engine.retryCouncilEntry(room.id, latest, step.retry);
      else if (step.compact) await engine.compactRoomContext(room.id);
      else {
        // The same as the handlers in registerIpc.ts.
        const files = new WorkspaceService();
        const id = change((step.apply ?? step.reject ?? step.revert)!);
        const before = now(), proposal = before.diffProposals.find(p => p.id === id)!;
        const put = (next: typeof proposal, memory: object) => store.saveRoom({ ...before, diffProposals: before.diffProposals.map(p => p.id === id ? next : p), memory: { ...before.memory, ...memory } });
        const file = proposal.newPath ?? proposal.filePath;
        if (step.apply !== undefined) put(files.applyProposal(root, proposal), { filesChanged: [...before.memory.filesChanged.filter(f => !proposal.newPath || f !== proposal.filePath), file] });
        else if (step.reject !== undefined) put({ ...proposal, status: 'rejected' }, { deadEnds: [...before.memory.deadEnds, 'Rejected diff on ' + (proposal.newPath ? proposal.filePath + ' → ' + proposal.newPath : proposal.filePath) + ': ' + proposal.explanation] });
        else put(files.revertProposal(root, proposal), { filesChanged: before.memory.filesChanged.filter(f => f !== file) });
      }
    } catch (error) { problems.push((error as Error).message); }
  }
  const tree = (folder: string, at = ''): string[] => fs.readdirSync(folder, { withFileTypes: true }).filter(e => e.name !== '.git').sort((a, b) => a.name < b.name ? -1 : 1).flatMap(e => e.isDirectory() ? tree(path.join(folder, e.name), at + e.name + '/') : [at + e.name + '\n' + fs.readFileSync(path.join(folder, e.name), 'utf8')]);
  const result = { asked, problems, room: cleanAll(saved(now()), root), files: tree(root),
    history: scenario.git ? git(root, 'log', '--format=%s', '--all').trim().split('\n').sort() : [], branch: scenario.git ? git(root, 'symbolic-ref', '--short', 'HEAD').trim() : '' };
  fs.rmSync(dir, { recursive: true, force: true, maxRetries: 5 });
  return { scenario: { ...scenario, files: scenario.files ?? files }, result };
}

const played = [];
for (const scenario of scenarios) played.push(await play(scenario));
fs.writeFileSync('rust/engine/tests/parity.json', JSON.stringify(played, null, 1) + '\n');
console.log('Played ' + played.length + ' rooms with the current engine.');
