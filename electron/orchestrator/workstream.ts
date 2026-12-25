import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import type { AgentChoice, AppSettings, DiffProposal, GitInfo, ProviderId, Room, RoomMessage, SideMessage, TaskGate, WorkStep, Workstream, WorkstreamTask } from '../../shared/types';
import { PROVIDER_IDS, PROVIDER_META } from '../../shared/pricing';
import { changeLabel } from '../../shared/changes';
import { modelName, separateCopies, streamAgents, streamParallel, taskName, templateInfo, withChoice } from '../../shared/workstream';
import type { ChatTurnMessage, ParsedToolCall, ToolDefinition } from '../providers/types';
import type { SecretAndDataStore } from '../services/secretStore';
import type { WorkspaceService } from '../services/workspaceService';
import type { GitService } from '../services/gitService';
import { buildCleanHistory, compactConversation, contentSize, contextLimit, formatMemoryForPrompt, shortenedNote } from './contextManager';
import { Patience } from './patience';
import type { ProviderRouter } from './providerRouter';
import type { EventEmitter } from './runManager';
import { COLLAB_TOOLS } from './tools';
import { commandLabel, type WorkLog } from './workLog';
import { fileTools, inspectWorkspace, inspectionTools } from './workspaceTools';

// A run goes on until the goal is met. It only stops on its own after this many steps in a row without an agent
// finishing its turn, which means that the orchestrator is going in circles. It is told halfway.
export const RUN = { stepsWithoutWork: 80 };
// From this many turns on one task in a run, the orchestrator is told to try another way.
const MANY_TURNS = 4;
// How often an orchestrator that stops without a reason is sent back to work before an agent gets a task again.
const PUSHES = 3;
const MAX_TASKS = 60;
const SIDE_HISTORY = 40;

const planTools: ToolDefinition[] = [
  {
    name: 'add_tasks',
    description: 'Add tasks to the list the user sees. Give them in the order they should be done.',
    parameters: { type: 'object', properties: {
      tasks: { type: 'string', description: 'One task per line, written as: short title | what to do and how to tell it is done' },
    }, required: ['tasks'] },
  },
  {
    name: 'run_task',
    description: 'Give one task to an agent and wait for its report. The agent sees only the goal, the task and your instructions, so include the files, details and limits it needs.',
    parameters: { type: 'object', properties: {
      task: { type: 'number', description: 'The task number, for example 2 for TASK-2' },
      instructions: { type: 'string', description: 'Exactly what to do. When repeating a task, say what was wrong and what to correct.' },
    }, required: ['task', 'instructions'] },
  },
  {
    name: 'update_task',
    description: 'Change the state of a task, for example when a check failed or it is no longer needed.',
    parameters: { type: 'object', properties: {
      task: { type: 'number', description: 'The task number' },
      status: { type: 'string', description: 'The new state', enum: ['todo', 'done', 'blocked', 'removed'] },
      note: { type: 'string', description: 'Short reason, shown to the user' },
    }, required: ['task', 'status'] },
  },
];

// Changes the team, but only for an agent the user named. The engine checks that, not the orchestrator.
const teamTool = (connected: ProviderId[]): ToolDefinition => ({
  name: 'use_agent',
  description: 'Only when the user asks for it by name: let another agent take tasks, or hand your job as orchestrator to another agent from the next step.',
  parameters: { type: 'object', properties: {
    agent: { type: 'string', enum: connected, description: 'The agent the user asked for' },
    for: { type: 'string', enum: ['tasks', 'orchestrator'], description: 'tasks: it becomes the main agent and takes tasks, beside the others. orchestrator: it plans and checks instead of you' },
  }, required: ['agent', 'for'] },
});

// Names the user might use for each agent.
const spoken: Record<ProviderId, RegExp> = {
  claude: /\b(claude|opus|sonnet|haiku|fable)\b/i,
  chatgpt: /\b(chatgpt|chat gpt|gpt|codex|openai)\b/i,
  gemini: /\b(gemini|agy|antigravity)\b/i,
  ollama: /\bollama\b/i,
  openrouter: /\bopen ?router\b/i,
};

// What an agent says when it thinks it may not change the project.
const couldNot = /read[- ]only|plan mode|approval mode|researcher role|(?:cannot|can['’]t|unable to|not (?:allowed|permitted) to) (?:write|edit|modify|change|create|run|execute)/i;

// The side chat's direct line to the orchestrator running the work.
const passTool: ToolDefinition = {
  name: 'pass_to_orchestrator',
  description: 'Pass the user’s latest message, word for word, to the orchestrator running the work. Use it when the user asks for a change to the work: an instruction, a change to the plan, tasks or agents, or to stop. Not for questions.',
  parameters: { type: 'object', properties: {} },
};

const choiceName = (choice: AgentChoice) => PROVIDER_META[choice.providerId].shortLabel + ' (' + modelName(choice) + ')';
const sameChoice = (a: AgentChoice, b: AgentChoice) => a.providerId === b.providerId && a.model === b.model && a.reasoningEffort === b.reasoningEffort;

// The orchestrator ends a run with one of these lines. Without one, the app checks before it lets the run end.
type Ending = 'goal met' | 'needs user' | 'user asked';
const endLine = (why: Ending) => '<<<RUN_ENDS: ' + why + '>>>';
export function splitEnding(text: string): { words: string; why?: Ending } {
  const found = [...text.matchAll(/<<<RUN_ENDS:\s*(goal met|needs user|user asked)\b[^>\n]*>>>/gi)].at(-1);
  return { words: text.replace(/[ \t]*`*<<<RUN_ENDS:[^>\n]*>>>`*/gi, '').trim(), why: found?.[1].toLowerCase() as Ending | undefined };
}
const mustEnd = ' If the run has to end now, reply with only the line that says why. Your last reply stays as you wrote it. ' +
  endLine('needs user') + ' when only the user can decide what comes next or give access. ' +
  endLine('user asked') + ' when the user asked you to stop, or only asked a question.';

// How often the orchestrator was sent back to work, whether it was asked to check the goal, and whether the user wrote to it.
interface SentBack { pushes: number; goal: boolean; wrote: boolean }

// One task for an agent, with the agents that may answer for it. reassigned: the user picked other agents since.
export interface AgentTask {
  id: string;
  label: string;
  brief: string;
  team: ProviderId[];
  reassigned: () => boolean;
}

interface AgentRun {
  message?: RoomMessage;
  error?: string;
}

// How one run of a workstream works, worked out when it starts.
interface Plan {
  folder: string | null;
  agents: AgentChoice[];
  parallel: number;
  // Each task works in its own copy and goes in by a merge into this branch.
  copies: boolean;
  target?: string;
  check: string;
  push: boolean;
}

export interface CheckResult { passed: boolean; output: string; exitCode: number | null }

// What the engine does for a workstream, so both use the same rules for messages, edits and commands.
export interface Desk {
  append(roomId: string, message: RoomMessage): Room;
  update(room: Room, message: RoomMessage): Room;
  track(roomId: string, message: RoomMessage, signal: AbortSignal, task?: string): WorkLog;
  images(room: Room): ReturnType<SecretAndDataStore['attachments']['imagesFor']>;
  command(room: Room, provider: ProviderId, command: string, state: { declined: Set<string>; pausedMs: number },
    log: WorkLog, signal: AbortSignal): Promise<{ report: string }>;
  // folder: the task's own copy of the project, when it has one.
  runAgent(room: Room, provider: ProviderId, settings: AppSettings, task: AgentTask,
    signal: AbortSignal, folder?: string): Promise<RoomMessage | undefined>;
  // Runs the check the user chose for the workstream. It was written by the user, so it runs without asking.
  runCheck(roomId: string, command: string, cwd: string, signal: AbortSignal): Promise<CheckResult>;
  // While a run lasts, the user's messages reach the orchestrator too. takeNotes returns the ones sent since its last turn.
  hear(roomId: string, on: boolean): void;
  // Keeps the room's saved chat short during a long run. Call the result between steps, and with true at the end.
  tidy(roomId: string, signal: AbortSignal): (ending?: boolean) => void;
  takeNotes(roomId: string): { id: string; text: string }[];
}

export function parseTasks(text: string) {
  return text.split(/\r?\n/).map(line => line.replace(/^\s*(?:[-*•]\s+|\d+[.)]\s+|TASK-\d+\s*[:.)-]\s*)?/i, '').trim()).filter(Boolean)
    .map(line => {
      const [title, ...details] = line.split('|');
      return { title: title.trim().replace(/^\*\*(.*)\*\*$/, '$1').slice(0, 160), details: details.join('|').trim().slice(0, 2000) };
    }).filter(task => task.title);
}

// A task an agent was working on when the run was stopped. Workstreams from before stoppedAt
// existed show it as a task that started and never reported.
// A task keeps the same copy name, so its next run finds the work of the last one.
const copyName = (task: WorkstreamTask) => task.number + '-' + task.id.replace(/\W/g, '').slice(0, 8);
// Whether a copy or a branch belongs to one of these tasks. A second copy of a task has a few letters after the name.
const belongs = (name: string, tasks: string[]) => tasks.some(task => name === task || name.startsWith(task + '-'));
// Whether a folder has something in it. An empty one may be left where another program is still in it.
const inUse = (dir: string) => { try { return fs.readdirSync(dir).length > 0; } catch { return false; } };
interface TaskCopy {
  dir: string; branch: string; work: string;
  // The project refused work that had passed, such as over a change the user has there. It stays on its branch.
  refused?: boolean;
}
const realFolder = (folder: string) => { try { return folder && fs.realpathSync(folder); } catch { return ''; } };
const keptNote = 'The task is not finished. This is kept, and goes in when the task is done.';
const isKept = (p: DiffProposal) => p.status === 'withdrawn' && p.reviewNote === keptNote;

export const stoppedPartway = (t: WorkstreamTask) =>
  t.status === 'todo' && (t.stoppedAt !== undefined || (t.startedAt !== undefined && !t.result && !t.finishedAt));

// The task's latest attempt.
function lastAttempt(room: Room, taskId: string) {
  return [...room.messages].reverse().find(m => m.workstream?.by === 'agent' && m.workstream.taskId === taskId);
}

// A long report keeps its start and its latest part, where the work stopped.
const excerpt = (text: string, size: number) => text.length > size ? text.slice(0, size / 4) + '\n…\n' + text.slice(-size * 3 / 4) : text;

// Messages the user sent while the work ran reach the orchestrator before its next turn.
function tell(messages: ChatTurnMessage[], notes: { text: string }[]) {
  say(messages, (notes.length > 1 ? 'While the work ran, the user sent these messages.' : 'While the work ran, the user sent this message.') +
    ' Agents at work read it too. Take it into account from here on. If the user asks to stop or pause, give out no more tasks:' +
    ' set any task that is not really finished back to todo with update_task, then reply without a tool, saying what was done and what is left, and end with ' + endLine('user asked') + '.\n\n' +
    notes.map(n => n.text.trim()).join('\n\n'));
}

// Tells the orchestrator something between its steps.
function say(messages: ChatTurnMessage[], text: string) {
  const last = messages.at(-1);
  if (last?.role === 'user') messages[messages.length - 1] = { ...last, content: last.content + '\n\n' + text };
  else messages.push({ role: 'user', content: text, note: true });
}

// What an orchestrator turn without a written reply did, so its history is not a row of empty turns.
function toolsUsed(steps: WorkStep[]) {
  const named = steps.filter(s => s.kind === 'handoff' || s.kind === 'plan')
    .map(s => (s.kind === 'handoff' ? 'run_task ' : '') + s.target + (s.detail ? ' (' + s.detail + ')' : ''));
  const tools = { read: 'read_file', search: 'search_in_files', list: 'list_files', command: 'run_command' } as const;
  const counted = (Object.keys(tools) as (keyof typeof tools)[]).map(kind => [tools[kind], steps.filter(s => s.kind === kind).length] as const)
    .filter(([, n]) => n).map(([tool, n]) => tool + ' ×' + n);
  return [...named, ...counted].join('; ');
}

function listTasks(tasks: WorkstreamTask[]) {
  return tasks.length ? tasks.map(t => taskName(t) + ' [' + t.status + ']' + (t.agent && t.status === 'doing' ? ' (' + PROVIDER_META[t.agent].shortLabel + ')' : '') +
    ' ' + t.title + (t.details ? ' | ' + t.details.slice(0, 300) : '') +
    (t.result ? '\n   Result: ' + t.result.replace(/\s+/g, ' ').slice(0, 300) : '') +
    (stoppedPartway(t) ? '\n   Stopped partway: the run was stopped while ' + (t.agent ? PROVIDER_META[t.agent].shortLabel : 'an agent') + ' worked on it.' : '')).join('\n') : '(no tasks yet)';
}

const tail = (text: string, size: number) => text.length > size ? '…' + text.slice(-size) : text;

export class WorkstreamRunner {
  private sideRuns = new Map<string, AbortController>();
  // Git work on one repository happens one step at a time, so two tasks never merge at once.
  private gitTurns = new Map<string, Promise<unknown>>();
  // Tasks being worked on in each room, also those a stopped run is still putting away.
  private working = new Map<string, Set<Promise<unknown>>>();

  constructor(private store: SecretAndDataStore, private router: ProviderRouter, private workspace: WorkspaceService,
    private emit: EventEmitter, private desk: Desk, private git: GitService) {}

  private room(id: string) {
    const room = this.store.getRoom(id);
    if (!room?.workstream) throw new Error('This workstream no longer exists.');
    return room as Room & { workstream: Workstream };
  }

  private save(roomId: string, change: (stream: Workstream) => void) {
    const room = this.room(roomId);
    const workstream = structuredClone(room.workstream);
    change(workstream);
    this.store.saveRoom({ ...room, workstream });
    this.emit({ type: 'workstream_updated', roomId, workstream });
    return workstream;
  }

  private setTask(roomId: string, taskId: string, fields: Partial<WorkstreamTask>) {
    this.save(roomId, stream => {
      const task = stream.tasks.find(t => t.id === taskId);
      if (task) Object.assign(task, fields);
    });
  }

  // The orchestrator's history shows which room tools it used and which task each report is for,
  // so after a stop it can see where the work was.
  private forOrchestrator(room: Room & { workstream: Workstream }): Room {
    const tasks = new Map(room.workstream.tasks.map(t => [t.id, t]));
    const latest = new Map<string, string>();
    for (const m of room.messages) if (m.workstream?.by === 'agent' && m.workstream.taskId) latest.set(m.workstream.taskId, m.id);
    return { ...room, messages: room.messages.map(m => {
      if (m.workstream?.by === 'orchestrator' && !m.content.trim() && m.steps?.length) {
        return { ...m, content: '(No written reply. Room tools used: ' + toolsUsed(m.steps) + '.)' };
      }
      if (m.workstream?.by !== 'agent') return m;
      const task = m.workstream.taskId ? tasks.get(m.workstream.taskId) : undefined;
      const stopped = m.steps?.some(s => s.state === 'stopped') || (!!task && stoppedPartway(task) && latest.get(task.id) === m.id);
      return { ...m, content: 'Report on ' + (m.workstream.label ?? (task ? taskName(task) : 'a task')) +
        (stopped ? ' (stopped before the task finished)' : m.rereading ? ' (stopped early: it kept rereading what it had already read)'
          : m.stepLimit ? ' (it used all its steps before finishing)' : '') + ':\n' + (m.content.trim() || '(no report yet)') };
    }) };
  }

  private serial<T>(key: string, work: () => Promise<T>): Promise<T> {
    const next = (this.gitTurns.get(key) ?? Promise.resolve()).catch(() => undefined).then(work);
    this.gitTurns.set(key, next);
    return next;
  }

  // Nothing is being worked on once a run ends, whether it finished, failed or was stopped.
  release(roomId: string) {
    if (this.store.getRoom(roomId)?.workstream?.tasks.some(t => t.status === 'doing')) {
      const now = Date.now();
      this.save(roomId, stream => stream.tasks.forEach(t => { if (t.status === 'doing') Object.assign(t, { status: 'todo', stoppedAt: now }); }));
    }
  }

  private available(settings: AppSettings, choice: AgentChoice, part: string) {
    if (!settings.providers[choice.providerId].enabled) {
      throw new Error('The ' + part + ' uses ' + PROVIDER_META[choice.providerId].shortLabel + ', which is not connected. Connect it in Settings, or choose another model beside the message box.');
    }
    return withChoice(settings, choice);
  }

  private instructions(room: Room & { workstream: Workstream }, plan: Plan) {
    const { template, goal, autonomy, tasks } = room.workstream;
    const stopped = tasks.filter(stoppedPartway);
    const writable = !!room.workspacePath && !room.readOnlyWorkspace;
    const commands = autonomy === 'low' ? 'The user approves every command.'
      : autonomy === 'medium' ? 'Tests and builds run straight away. The user approves other commands.'
      : autonomy === 'full' ? 'Every command runs straight away, so take care with commands that delete or publish.'
      : 'Most commands run straight away. The user approves ones that delete, publish or reach outside the project.';
    const names = plan.agents.map(choiceName);
    const team = plan.agents.length > 1
      ? 'The agents are ' + names.join(', ') + '. Choose the one that suits each task with run_task’s agent field. Without it, the first free agent takes the task.'
      : 'The agent is ' + names[0] + '.';
    const together = plan.parallel > 1
      ? 'Up to ' + plan.parallel + ' agents can work at the same time, each in its own copy of the project. To start tasks together, call run_task for each of them in the same reply. Only run tasks together when they change different files. Otherwise their work clashes, and one of them has to be done again.'
      : 'Agents work one at a time.';
    const landing = plan.copies
      ? 'Each task works in its own copy on a Git branch. When it finishes, the latest work is brought into the copy' +
        (plan.check ? ', then the check `' + plan.check + '` runs there' : '') + '. Only work that passes goes into ' + plan.target + (plan.push ? ' and GitHub' : '') +
        '. The task report says whether it went in. If it did not, run the task again and say what to correct.'
      : plan.check ? 'After each task, the check `' + plan.check + '` runs in the folder. The task report shows the result. Work that fails is already in the folder, so have it fixed.'
      : 'File changes are written straight away and the user can revert each one.';
    return [
      'You are the ORCHESTRATOR of a workstream in AI Agent Room. You plan the work, give tasks to agents and check the results. ' + team + ' You cannot edit files yourself.',
      'Work through the room tools: add_tasks, run_task, update_task and the file tools. They work in every reply, also after the user stopped a run or restarted the app. Agents get work only through run_task.',
      '=== GOAL ===', goal,
      ...(room.workstream.since ? ['This workstream started from a room. The conversation before the goal comes from that room: use it as background, and plan only for the goal.'] : []),
      '=== HOW TO APPROACH IT ===', templateInfo(template).approach,
      '=== TASKS SO FAR ===', listTasks(tasks),
      ...(stopped.length ? ['=== WHERE THE LAST RUN STOPPED ===',
        'The last run was stopped while ' + stopped.map(taskName).join(', ') + (stopped.length > 1 ? ' were' : ' was') + ' in progress. Continue where it left off: give ' +
        (stopped.length > 1 ? 'them' : 'it') + ' again with run_task before anything else. The agent gets its earlier report, so say only what is left and anything to correct.'] : []),
      '=== SHARED MEMORY ===', formatMemoryForPrompt(room.memory),
      '=== WORKSPACE ===', (room.workspacePath ?? 'No folder attached.') + (room.readOnlyWorkspace ? ' [READ-ONLY: nothing can be changed]' : ''),
      landing + ' ' + together + ' ' + commands,
      '=== RULES ===',
      '1. Look at the project first. Then plan with add_tasks. Each task must be small enough to finish and check on its own.',
      '2. Give out tasks with run_task, in an order that keeps the project working.',
      '3. Check each result yourself before moving on: read the changed files, and run the tests or build when there are any. If it is not right, run the task again and say what to correct. If it fails twice, change the plan.',
      '4. Keep the task list true. Add tasks you discover and mark ones that cannot be done as blocked, with the reason.',
      '5. Keep going until the goal is met. An empty task list is not the goal: when the goal is not met yet, add the tasks it still needs and go on. Never ask whether to continue, and decide small matters yourself.' +
        ' Only stop early for a decision or access that only the user can give. First do every task that can go ahead without it, then ask one clear question.',
      '6. To finish, reply without using a tool. Say what was done, how it was checked and what is not done. Never claim something works if it was not checked. End that reply with a line that says why the run ends: ' +
        endLine('goal met') + ' when you checked every part of the goal, ' + endLine('needs user') + ' or ' + endLine('user asked') + '. The user does not see that line.',
      '7. If the user only asks a question, answer it. Do not add tasks for it.',
      ...(writable ? ['8. Agents change files and run commands through the room tools. Their CLIs run in plan or read-only mode on purpose, so an agent that says it cannot write files or run commands, or that its role does not allow changes, is mistaken.' +
        ' Give the task again and tell it to use the room tools, or give it to another agent. Never ask the user to change modes or settings for this.'] : []),
      (writable ? '9' : '8') + '. Only the agents named above can take tasks. If the user asks for another agent or orchestrator by name, call use_agent. Do not change the team on your own: if an agent keeps failing, use another one on the team or ask the user.',
    ].join('\n');
  }

  // attempt: the task's last attempt, so the agent carries on from it instead of starting over.
  private brief(room: Room & { workstream: Workstream }, task: WorkstreamTask, instructions: string, attempt?: RoomMessage) {
    const earlier = room.workstream.tasks.filter(t => t.id !== task.id && t.result && t.status === 'done').slice(-6);
    const why = stoppedPartway(task) ? ': the run was stopped while it worked'
      : attempt?.rereading ? ': it kept rereading what it had already read, so it was stopped. Read only what you still need, then make the change'
      : attempt?.stepLimit ? ': it used all its steps'
      : task.status === 'blocked' && task.result ? ': ' + task.result.replace(/\s+/g, ' ').slice(0, 300) : task.gate?.check === 'failed' ? ': its check failed' + (task.gate.outcome === 'out' ? ', so its changes were not kept' : '') : '';
    const cut = attempt?.steps?.filter(s => s.state === 'stopped' || s.state === 'running').map(s => '- ' + (s.kind === 'command' ? 'running' : s.kind) + ' ' + (s.command ?? s.target).slice(0, 300)) ?? [];
    // An agent whose CLI ran in plan mode may have said it could not change anything. Given that report, the next one says the same.
    const wrong = !!attempt && !!room.workspacePath && !room.readOnlyWorkspace && couldNot.test(attempt.content + '\n' + (task.result ?? ''));
    return [
      'You are working on one task in a larger piece of work.',
      'Overall goal:\n' + room.workstream.goal,
      'Your task (' + taskName(task) + '): ' + task.title + (task.details ? '\n' + task.details : ''),
      'Instructions:\n' + instructions,
      attempt ? (task.status === 'done' ? 'An earlier attempt at this task ended with the report below' : 'An earlier attempt at this task did not finish' + why) +
        '. Continue from where it left off: check what it already made, and do not redo steps it finished.' +
        (cut.length ? '\nIt was in the middle of:\n' + cut.join('\n') : '') + (task.status === 'done' ? '\nIts report:\n' : '\nIts report so far:\n') + (excerpt(attempt.content.trim(), 8000) || '(no report yet)') : '',
      wrong ? 'That attempt said it could not change files or run commands. It was wrong: the project is writable through the room tools, and run_command runs commands. Do the task.' : '',
      earlier.length ? 'Finished before this:\n' + earlier.map(t => '- ' + t.title + ': ' + t.result!.replace(/\s+/g, ' ').slice(0, 300)).join('\n') : '',
      room.memory.filesChanged.length ? 'Files changed so far: ' + room.memory.filesChanged.slice(-30).join(', ') : '',
    ].filter(Boolean).join('\n\n');
  }

  // Works out which agents take part, how many at once, and where the work goes. Makes the branch if one was chosen.
  // The orchestrator's message is made only once there is a step to show on it.
  private async prepare(roomId: string, settings: AppSettings, steps: () => WorkLog, provider: ProviderId, signal: AbortSignal): Promise<Plan> {
    const start = this.room(roomId);
    const stream = start.workstream;
    const allowed = streamAgents(stream);
    const agents = allowed.filter(a => settings.providers[a.providerId].enabled);
    if (!agents.length) this.available(settings, allowed[0], 'agent');
    const folder = start.workspacePath;
    const writable = !!folder && !start.readOnlyWorkspace;
    let git: GitInfo = writable ? await this.git.info(folder!) : { repo: false };
    signal.throwIfAborted();
    const branch = stream.branch;
    if (branch && branch.mode !== 'current') {
      if (!git.repo) throw new Error('This folder is not a Git repository, so the workstream can’t make a branch. Choose Current branch in the workstream settings, or make it a repository first.');
      if (!git.commits) throw new Error('This repository has no commits yet. Commit once, then start the workstream again.');
      const name = branch.name!;
      if (branch.mode === 'github' && !git.origin) throw new Error('This repository has no origin to push to. Add your GitHub repository as origin, or choose a local branch.');
      if (!branch.created) {
        const made = steps().start(provider, 'command', 'git switch -c ' + name);
        try { await this.git.startBranch(folder!, name); }
        catch (e) { made('Could not make the branch', 'failed'); throw e; }
        made('Made the branch from ' + (git.branch ?? 'the current commit'));
        this.save(roomId, s => { s.branch = { ...s.branch!, created: true, base: git.branch }; });
      } else if (git.branch !== name) {
        const moved = steps().start(provider, 'command', 'git switch ' + name);
        try { await this.git.switchTo(folder!, name); }
        catch (e) { moved('Could not go back to the branch', 'failed'); throw e; }
        moved('Back on the workstream’s branch');
      }
      if (branch.mode === 'github' && !this.room(roomId).workstream.branch?.pushed) {
        const sent = steps().start(provider, 'command', 'git push -u origin ' + name);
        try { await this.git.push(folder!, name, signal); }
        catch (e) { sent('Could not push to GitHub', 'failed'); throw e; }
        sent('The branch is on GitHub');
        this.save(roomId, s => { s.branch = { ...s.branch!, pushed: true }; });
      }
      git = await this.git.info(folder!);
    }
    const usable = git.repo && !!git.commits && !!git.branch;
    const copies = separateCopies(stream, usable);
    if (!usable && writable && streamParallel(stream) > 1) {
      steps().start(provider, 'plan', 'Agents at once')('One at a time. Working together needs a Git repository on a branch, with a commit', 'done');
    }
    if (copies) {
      await this.clearCopies(roomId, folder!);
      if (git.dirty) steps().start(provider, 'command', 'git status')('Changes not committed yet stay in the folder. Each task starts from the last commit', 'done');
    }
    return { folder, agents, parallel: copies ? streamParallel(stream) : 1, copies, target: copies ? git.branch : undefined,
      check: writable ? stream.check?.trim() ?? '' : '', push: copies && branch?.mode === 'github' };
  }

  // Copies left behind when the app closed during a task. What the agents had made stays on their branches,
  // until the task it belongs to is done or gone.
  private async clearCopies(roomId: string, folder: string) {
    // Tasks of a run that was just stopped may still be saving their work under the same names.
    await Promise.allSettled(this.working.get(roomId) ?? []);
    const dir = this.store.copiesDir(roomId);
    const open = this.room(roomId).workstream.tasks.filter(t => t.status !== 'done').map(copyName);
    for (const name of fs.existsSync(dir) ? fs.readdirSync(dir) : []) {
      const copy = path.join(dir, name), branch = this.copyBranch(roomId, name);
      await this.serial<unknown>(folder, () => belongs(name, open) ? this.git.keepCopy(folder, copy, branch, 'Unfinished work') : this.git.removeCopy(folder, copy, branch));
    }
    for (const name of await this.git.branchesUnder(folder, this.copyBranch(roomId, ''))) {
      if (!belongs(name, open)) await this.serial(folder, () => this.git.deleteBranch(folder, this.copyBranch(roomId, name)));
    }
  }

  // Where a task works. It goes on from the latest work that was kept. An earlier copy that a program still holds open is
  // in the way, so then it starts from the latest commit.
  private async newCopy(roomId: string, task: WorkstreamTask, folder: string): Promise<TaskCopy> {
    const copies = this.store.copiesDir(roomId), own = copyName(task);
    const kept = (await this.git.branchesUnder(folder, this.copyBranch(roomId, ''))).filter(name => belongs(name, [own]));
    const name = [...kept, own].find(name => !inUse(path.join(copies, name))) ?? own + '-' + crypto.randomBytes(3).toString('hex');
    return { dir: path.join(copies, name), work: '', branch: this.copyBranch(roomId, name) };
  }

  // The changes in the messages of a task.
  private madeBy(room: Room, taskId: string) {
    const ids = new Set(room.messages.filter(m => m.workstream?.by === 'agent' && m.workstream.taskId === taskId).flatMap(m => m.diffProposalIds ?? []));
    return room.diffProposals.filter(p => ids.has(p.id));
  }

  private copyBranch(roomId: string, name: string) {
    return 'agent-room/' + roomId.slice(0, 8) + '/' + name;
  }

  async run(roomId: string, attached: string, settings: AppSettings, signal: AbortSignal): Promise<Room> {
    this.desk.hear(roomId, true);
    const ended = new AbortController();
    const tidy = this.desk.tidy(roomId, AbortSignal.any([signal, ended.signal]));
    try { return await this.work(roomId, attached, settings, signal, tidy); }
    finally {
      tidy(true);
      ended.abort();
      this.desk.hear(roomId, false);
    }
  }

  private async work(roomId: string, attached: string, settings: AppSettings, signal: AbortSignal, tidy: () => void): Promise<Room> {
    this.release(roomId);
    const start = this.room(roomId);
    let { orchestrator } = start.workstream;
    let lead = this.available(settings, orchestrator, 'orchestrator');
    // The user's words in this run. Only agents named there can join the team through use_agent.
    let said = start.messages.filter(m => m.role === 'user').at(-1)?.content ?? '';

    const messages = buildCleanHistory(this.forOrchestrator(start), settings.contextBudgetTokens, attached);
    // Where the history ends. A conversation that grows too long keeps it and shortens what came after.
    let head = messages.length;
    const seen = new Set<string>();
    const state = { declined: new Set<string>(), pausedMs: 0 };
    let open: { message: RoomMessage; log: WorkLog; since: number } | undefined;
    // What the app did about an orchestrator that stopped too early. It starts again once an agent gets a task.
    let sent: SentBack = { pushes: 0, goal: false, wrote: false };
    let lastWords = '';
    // Whether this run has given out a task yet. Until it has, tasks stopped partway are still waiting.
    let gaveTask = false;
    // Turns each task had in this run, and steps in a row without an agent finishing one.
    const turns = new Map<string, number>();
    let idle = 0;
    let warned = false;

    const current = () => {
      if (open) return open;
      const cfg = lead.providers[orchestrator.providerId];
      const message: RoomMessage = { id: crypto.randomUUID(), role: 'assistant', providerId: cfg.id, model: cfg.model, mode: cfg.mode,
        content: '', timestamp: Date.now(), workstream: { by: 'orchestrator' }, tokens: { input: 0, output: 0 }, costUsd: 0 };
      this.desk.append(roomId, message);
      return open = { message, log: this.desk.track(roomId, message, signal), since: Date.now() };
    };
    const publish = () => {
      if (!open) return;
      open.message.durationMs = Date.now() - open.since;
      this.desk.update(this.room(roomId), open.message);
      this.emit({ type: 'message_updated', roomId, message: open.message });
    };

    let plan: Plan;
    try { plan = await this.prepare(roomId, settings, () => current().log, orchestrator.providerId, signal); }
    catch (e) {
      // The reason follows as an error message.
      if (open && !signal.aborted) { open.message.content = 'The workstream could not start.'; publish(); }
      throw e;
    }
    // Instructions stay the same unless the user changes the workstream's settings. Changes to the tasks arrive as tool results.
    let system = this.instructions(this.room(roomId), plan);
    const canRun = !!start.workspacePath && !start.readOnlyWorkspace;
    const connected = PROVIDER_IDS.filter(id => settings.providers[id].enabled);
    const toolsFor = (plan: Plan) => {
      const ids = plan.agents.map(a => a.providerId);
      const taskTool: ToolDefinition = ids.length > 1 ? { ...planTools[1], parameters: { ...planTools[1].parameters,
        properties: { ...planTools[1].parameters.properties, agent: { type: 'string', enum: ids, description: 'Which agent does it. Leave it out to let the first free agent take it.' } } } } : planTools[1];
      return [planTools[0], taskTool, planTools[2], teamTool(connected), ...(start.workspacePath ? inspectionTools : []), ...COLLAB_TOOLS.filter(t => canRun && t.name === 'run_command')];
    };
    let tools = toolsFor(plan);
    const busy = new Map<ProviderId, number>();
    // Settings saved during the run apply from the next step. A task already at work finishes with its agent.
    const settled = (s: Workstream) => JSON.stringify([s.orchestrator, streamAgents(s), s.goal, s.check ?? '', s.parallel ?? 1]);
    let known = settled(start.workstream);
    const refresh = (told: boolean) => {
      const room = this.room(roomId);
      const now = room.workstream;
      if (settled(now) === known) return;
      known = settled(now);
      const before = orchestrator;
      if (!sameChoice(now.orchestrator, orchestrator)) {
        lead = this.available(settings, now.orchestrator, 'orchestrator');
        orchestrator = now.orchestrator;
        // The new orchestrator writes in a message of its own.
        if (open?.message.content || open?.message.steps?.length) { publish(); open = undefined; }
      }
      const allowed = streamAgents(now);
      const agents = allowed.filter(a => settings.providers[a.providerId].enabled);
      if (!agents.length) this.available(settings, allowed[0], 'agent');
      plan = { ...plan, agents, parallel: plan.copies ? streamParallel(now) : 1, check: plan.folder && !room.readOnlyWorkspace ? now.check?.trim() ?? '' : '' };
      system = this.instructions(room, plan);
      tools = toolsFor(plan);
      if (told) say(messages, 'The user changed the workstream’s settings while it ran. Your instructions now show the current goal, agents and check.' +
        (before.providerId !== orchestrator.providerId ? ' You are the orchestrator now, taking over from ' + PROVIDER_META[before.providerId].shortLabel + ': carry on from where it left off.' : '') +
        ' Orchestrator: ' + modelName(orchestrator) + '. Agents that can take tasks: ' + plan.agents.map(modelName).join(', ') + '.');
    };

    const patience = new Patience(signal, () => settled(this.room(roomId).workstream) !== known);

    for (;;) {
      signal.throwIfAborted();
      refresh(true);
      tidy();
      // A conversation that has grown too long is shortened, so the work carries on instead of stopping.
      if (contentSize(messages) > contextLimit(orchestrator.providerId)) {
        const shortened = compactConversation(messages, head, contextLimit(orchestrator.providerId),
          'The tasks now:\n' + listTasks(this.room(roomId).workstream.tasks));
        head = shortened.head;
        if (shortened.steps) {
          // What it read is no longer in the conversation, so reading it again is not a repeat.
          seen.clear();
          current().log.start(orchestrator.providerId, 'memory', 'Conversation history')(shortenedNote(shortened.steps));
        }
      }
      const circling = idle + 1 >= RUN.stepsWithoutWork;
      const last = circling || contentSize(messages) > contextLimit(orchestrator.providerId);
      if (idle < RUN.stepsWithoutWork / 2) warned = false;
      else if (!warned && (warned = true)) say(messages, 'No agent has finished a turn in the last ' + idle + ' steps. Give the next task to an agent with run_task now.' +
        ' If agents keep failing, use another agent on the team or change the task.');
      const { message, log } = current();
      const heard = this.desk.takeNotes(roomId);
      if (heard.length) {
        // A message that an agent already shows isn't shown twice.
        const shown = new Set(this.room(roomId).messages.flatMap(m => m.notes?.map(n => n.id) ?? []));
        const fresh = heard.filter(n => !shown.has(n.id));
        if (fresh.length) message.notes = [...(message.notes ?? []), ...fresh.map(n => ({ ...n, at: Date.now() }))];
        tell(messages, heard);
        said += '\n' + heard.map(n => n.text).join('\n');
        sent.wrote = true;
        publish();
        this.emit({ type: 'note_read', roomId, messageId: message.id, noteIds: heard.map(n => n.id) });
      }
      const total = this.room(roomId).workstream.tasks;
      this.emit({ type: 'status', roomId, text: 'Orchestrator · ' + (total.length
        ? total.filter(t => t.status === 'done').length + ' of ' + total.length + ' tasks done' : 'planning') });
      const request = () => this.router.call(roomId, orchestrator.providerId, lead, cfg => ({
        systemPrompt: system + (last ? '\nThe run stops here' + (circling ? ', because no agent has finished a turn in the last ' + RUN.stepsWithoutWork + ' steps' : '') +
          ', so tools are closed. Say what is done and what is left. The user can ask you to continue.' : ''),
        messages, images: this.desk.images(this.room(roomId)), tools: last ? undefined : tools, closedTools: tools,
        cwd: start.workspacePath || undefined, readOnly: true, signal,
        onWork: (kind, target) => log.start(cfg.id, kind, target),
      }), { messageId: message.id, phase: 'answer', only: [orchestrator.providerId, ...plan.agents.map(a => a.providerId)] });
      let result: Awaited<ReturnType<typeof request>>;
      try { result = await request(); }
      catch (error) {
        // A plan limit or an outage doesn't end the run. It waits and asks again, with the settings as they are then.
        if (await patience.after(error, orchestrator.providerId, () => log) === 'no') throw error;
        continue;
      }
      patience.answered();
      signal.throwIfAborted();
      idle++;

      const { response } = result;
      Object.assign(message, { providerId: result.providerId, model: result.model, mode: result.mode });
      if (result.fallbackFrom && !message.isFallback) message.isFallback = result.fallbackFrom;
      message.tokens = { input: message.tokens!.input + response.inputTokens, output: message.tokens!.output + response.outputTokens };
      message.costUsd = Number(((message.costUsd || 0) + result.costUsd).toFixed(6));
      const { words, why } = splitEnding(response.text);
      // Asked whether it is really done, a model often repeats itself.
      if (words && words !== lastWords) message.content = [message.content, words].filter(Boolean).join('\n\n');
      const calls = last ? [] : response.toolCalls;
      lastWords = calls.length ? '' : words || lastWords;

      if (!calls.length) {
        const push = last || why === 'user asked' ? '' : this.unfinished(roomId, words, why, sent, gaveTask);
        if (push) {
          publish();
          messages.push({ role: 'assistant', content: response.text || '(no reply)', replay: response.replay }, { role: 'user', content: push });
          continue;
        }
        if (last) message.stepLimit = RUN.stepsWithoutWork;
        if (circling) message.circling = true;
        if (!message.content) message.content = 'The orchestrator stopped without a reply. Ask it to continue.';
        publish();
        return this.room(roomId);
      }

      messages.push({ role: 'assistant', content: response.text, toolCalls: calls, replay: response.replay });
      publish();
      // Answers keep the order of the calls. Tasks given in one reply work at the same time, up to the limit.
      const answers: Promise<string>[] = [];
      const pictures = new Map<ParsedToolCall, Pick<ChatTurnMessage, 'image'>>();
      const working = new Set<Promise<string>>();
      const started = new Set<string>();
      let handedOff = false;
      for (const call of calls) {
        signal.throwIfAborted();
        if (call.error) { answers.push(Promise.resolve(call.error)); continue; }
        const { log } = current();
        const room = this.room(roomId);
        if (call.name === 'run_task') {
          const task = this.findTask(room.workstream, call.arguments.task);
          if (!task) { answers.push(Promise.resolve('There is no such task. Current tasks:\n' + listTasks(room.workstream.tasks))); continue; }
          if (started.has(task.id) || task.status === 'doing') { answers.push(Promise.resolve(taskName(task) + ' is already being worked on.')); continue; }
          while (working.size >= plan.parallel) await Promise.race(working).catch(() => undefined);
          signal.throwIfAborted();
          const choice = this.pickAgent(plan, busy, call.arguments.agent);
          started.add(task.id);
          gaveTask = true;
          turns.set(task.id, (turns.get(task.id) ?? 0) + 1);
          log.start(result.providerId, 'handoff', taskName(task) + ' · ' + task.title)('Given to ' + PROVIDER_META[choice.providerId].shortLabel);
          publish();
          handedOff = true;
          busy.set(choice.providerId, (busy.get(choice.providerId) ?? 0) + 1);
          const job: Promise<string> = this.runTask(roomId, task, String(call.arguments.instructions || ''), choice, plan, settings, signal)
            .finally(() => { working.delete(job); busy.set(choice.providerId, (busy.get(choice.providerId) ?? 1) - 1); });
          working.add(job);
          answers.push(job);
          continue;
        }
        if (fileTools.has(call.name)) {
          const key = call.name + JSON.stringify(call.arguments);
          const shown: Pick<ChatTurnMessage, 'image'> = {};
          answers.push(Promise.resolve(await inspectWorkspace(this.workspace, room, result.providerId, call, log, signal, seen.has(key), [], shown)));
          pictures.set(call, shown);
          seen.add(key);
        } else if (call.name === 'run_command') {
          answers.push(Promise.resolve((await this.desk.command(room, result.providerId, String(call.arguments.command || ''), state, log, signal)).report));
          // The command may have changed what a file or search shows.
          seen.clear();
        } else if (call.name === 'add_tasks') answers.push(Promise.resolve(this.addTasks(roomId, String(call.arguments.tasks || ''), result.providerId, log)));
        else if (call.name === 'update_task') answers.push(Promise.resolve(this.updateTask(roomId, call.arguments, result.providerId, log)));
        else if (call.name === 'use_agent') {
          answers.push(Promise.resolve(this.useAgent(roomId, call.arguments, said, settings, result.providerId, log)));
          // The tool's answer already tells the orchestrator.
          refresh(false);
        }
        else answers.push(Promise.resolve('Unknown tool: ' + call.name));
      }
      // The orchestrator's next words follow the agents' reports.
      if (handedOff) { publish(); open = undefined; }
      const reports = await Promise.allSettled(answers);
      signal.throwIfAborted();
      const failed = reports.find((s): s is PromiseRejectedResult => s.status === 'rejected');
      if (failed) throw failed.reason;
      reports.forEach((s, i) => messages.push({ role: 'tool', toolCallId: calls[i].id, toolName: calls[i].name, content: (s as PromiseFulfilledResult<string>).value, ...pictures.get(calls[i]) }));
      if (handedOff) {
        seen.clear();
        sent = { pushes: 0, goal: false, wrote: false };
        const given = this.room(roomId).workstream.tasks.filter(t => started.has(t.id));
        // An agent that could not run at all leaves its task blocked.
        if (given.some(t => t.status !== 'blocked')) idle = 0;
        const slow = given.filter(t => t.status !== 'done' && turns.get(t.id)! >= MANY_TURNS);
        if (slow.length) say(messages, slow.map(t => taskName(t) + ' has had ' + turns.get(t.id) + ' turns in this run').join(', ') +
          ' and is not done. If it moves forward, carry on. If the same thing keeps going wrong, don’t repeat it: change the approach, split the task, give it to another agent,' +
          ' or mark it blocked with the reason and go on with the other tasks.');
      }
      publish();
    }
  }

  // What to tell an orchestrator that stops before the goal is met, or nothing when the run may end.
  private unfinished(roomId: string, words: string, why: Ending | undefined, sent: SentBack, gaveTask: boolean) {
    const { tasks } = this.room(roomId).workstream;
    if (sent.wrote) {
      // It may be stopping because the user told it to, so it isn't told to carry on.
      if (why || sent.pushes++) return '';
      return 'Did you stop because of the user’s message? If the user asked you to stop or pause, reply with only ' + endLine('user asked') +
        ' and nothing else changes. If not, the run goes on until the goal is met, so continue with run_task.';
    }
    const left = tasks.filter(t => t.status === 'todo');
    const names = (list: WorkstreamTask[]) => list.map(taskName).join(', ');
    // A question or a reason is taken seriously the second time. Models often just announce the next task instead of starting it.
    const asks = why === 'needs user' || (!why && /\?\s*$/.test(words));
    if (left.length) {
      if (sent.pushes >= (why || asks ? 1 : PUSHES)) return '';
      sent.pushes++;
      const stopped = gaveTask ? [] : left.filter(stoppedPartway);
      return (stopped.length ? names(stopped) + ' stopped partway when the last run was stopped. The room tools work in this reply, so give ' +
        (stopped.length > 1 ? 'them' : 'it') + ' again with run_task: the agent continues from its earlier report. ' : '') +
        'These tasks are still to do: ' + names(left) + '. The run goes on until the goal is met, so continue with run_task now. You don’t need permission to continue.' +
        ' If they are not needed, set them to removed. If one has to wait for the user, do the others first.' + mustEnd;
    }
    if (sent.goal || !gaveTask) return '';
    const blocked = tasks.filter(t => t.status === 'blocked');
    if (blocked.length && !asks) {
      sent.goal = true;
      return 'These tasks are blocked: ' + names(blocked) + '. The run goes on until the goal is met, so try another way: other instructions, another agent on the team, or smaller tasks.' +
        ' If they are not needed, set them to removed.' + mustEnd;
    }
    if (why) return '';
    sent.goal = true;
    return 'Every task on the list is finished, but the run only ends when the goal is met. Compare each part of the goal with what was really checked.' +
      ' If something is missing or was not checked, add the tasks for it with add_tasks and go on with run_task. If the goal is met, reply with only ' + endLine('goal met') + '.' + mustEnd;
  }

  // Adds an agent the user asked for to the team, or makes it the orchestrator from the next step.
  private useAgent(roomId: string, args: Record<string, unknown>, said: string, settings: AppSettings, provider: ProviderId, log: WorkLog) {
    const id = String(args.agent ?? '').toLowerCase() as ProviderId;
    const lead = args.for === 'orchestrator';
    if (!PROVIDER_IDS.includes(id) || !settings.providers[id].enabled) {
      return 'That agent is not connected. Connected agents: ' + PROVIDER_IDS.filter(p => settings.providers[p].enabled).map(p => PROVIDER_META[p].shortLabel).join(', ') + '.';
    }
    const name = PROVIDER_META[id].shortLabel;
    if (!spoken[id].test(said)) {
      return 'The user has not asked for ' + name + ', so the team stays as it is. Only the user changes it. If an agent keeps failing, give the task to another agent on the team, or ask the user.';
    }
    const stream = this.room(roomId).workstream;
    const team = streamAgents(stream);
    const cfg = settings.providers[id];
    // Keep the model the user chose for this agent, if it already had one here.
    const pick = team.find(a => a.providerId === id) ?? (stream.orchestrator.providerId === id ? stream.orchestrator
      : { providerId: id, model: cfg.model, reasoningEffort: cfg.reasoningEffort });
    if (lead ? stream.orchestrator.providerId === id : team[0].providerId === id) {
      return name + ' already ' + (lead ? 'is the orchestrator.' : 'is the main agent. Give it tasks with run_task.');
    }
    const others = team.filter(a => a.providerId !== id);
    log.start(provider, 'plan', lead ? 'Orchestrator' : 'Agents')(lead ? name + ' is the orchestrator from the next step' : name + ' takes tasks', 'done');
    this.save(roomId, s => {
      if (lead) s.orchestrator = pick;
      else {
        s.agents = [pick, ...others];
        s.agent = pick;
      }
    });
    return lead
      ? 'The user asked for ' + modelName(pick) + ' as the orchestrator. From the next step, it plans and checks this workstream and carries on from here.'
      : modelName(pick) + ' is now the main agent and can take tasks' + (others.length ? ', beside ' + others.map(a => PROVIDER_META[a.providerId].shortLabel).join(', ') : '') +
        '. Give it the next task with run_task, with the agent field set to ' + id + '.';
  }

  // The agent the orchestrator asked for, or the first free one.
  private pickAgent(plan: Plan, busy: Map<ProviderId, number>, wanted: unknown) {
    const asked = plan.agents.find(a => a.providerId === String(wanted ?? '').toLowerCase());
    if (asked) return asked;
    return plan.agents.find(a => !busy.get(a.providerId)) ?? [...plan.agents].sort((a, b) => (busy.get(a.providerId) ?? 0) - (busy.get(b.providerId) ?? 0))[0];
  }

  private findTask(stream: Workstream, value: unknown) {
    const number = Number(String(value ?? '').replace(/^\s*TASK-/i, ''));
    return stream.tasks.find(t => t.number === number);
  }

  private addTasks(roomId: string, text: string, provider: ProviderId, log: WorkLog) {
    const wanted = parseTasks(text);
    const finish = log.start(provider, 'plan', wanted.length === 1 ? wanted[0].title : wanted.length + ' tasks');
    if (!wanted.length) {
      finish('Nothing to add', 'failed');
      return 'No tasks were found. Write one task per line as: short title | what to do and how to tell it is done.';
    }
    const added: WorkstreamTask[] = [];
    const stream = this.save(roomId, s => {
      let number = Math.max(0, ...s.tasks.map(t => t.number));
      for (const task of wanted.slice(0, Math.max(0, MAX_TASKS - s.tasks.length))) {
        added.push({ id: crypto.randomUUID(), number: ++number, ...task, status: 'todo', costUsd: 0, createdAt: Date.now() });
      }
      s.tasks.push(...added);
    });
    finish(added.length ? 'Added to the list' : 'The list is full', added.length ? 'done' : 'failed');
    return (added.length < wanted.length ? 'Only ' + added.length + ' of ' + wanted.length + ' tasks fit. The limit is ' + MAX_TASKS + '. To make room, set finished tasks that no longer matter to removed.\n' : '') + 'Current tasks:\n' + listTasks(stream.tasks);
  }

  private updateTask(roomId: string, args: Record<string, unknown>, provider: ProviderId, log: WorkLog) {
    const task = this.findTask(this.room(roomId).workstream, args.task);
    const status = String(args.status || '');
    const finish = log.start(provider, 'plan', task ? taskName(task) + ' · ' + task.title : 'Task');
    if (!task || !['todo', 'done', 'blocked', 'removed'].includes(status)) {
      finish('Could not update', 'failed');
      return (task ? 'Use todo, done, blocked or removed as the status.' : 'There is no such task.') + ' Current tasks:\n' + listTasks(this.room(roomId).workstream.tasks);
    }
    if (task.status === 'doing') {
      finish('Still being worked on', 'failed');
      return taskName(task) + ' is still being worked on. Wait for its report.';
    }
    // Branches of finished tasks are cleared away, so this one can't be finished before its work is in.
    if (status === 'done' && this.madeBy(this.room(roomId), task.id).some(isKept)) {
      finish('Its work is not in yet', 'failed');
      return taskName(task) + ' was not set to done, because its work is kept on its own branch and is not in the project yet. Give it out again with run_task to bring it in. If the work is not wanted, set the task to removed.';
    }
    const note = typeof args.note === 'string' ? args.note.trim().slice(0, 1000) : '';
    const stream = this.save(roomId, s => {
      if (status === 'removed') s.tasks = s.tasks.filter(t => t.id !== task.id);
      else Object.assign(s.tasks.find(t => t.id === task.id)!, { status, ...(note && { result: note }),
        finishedAt: status === 'todo' ? undefined : Date.now() });
    });
    finish({ todo: 'To do again', done: 'Done', blocked: 'Blocked', removed: 'Removed' }[status as 'todo']);
    return 'Updated. Current tasks:\n' + listTasks(stream.tasks);
  }

  private runTask(roomId: string, task: WorkstreamTask, instructions: string, choice: AgentChoice, plan: Plan, settings: AppSettings, signal: AbortSignal) {
    const work = this.doTask(roomId, task, instructions, choice, plan, settings, signal);
    const all = this.working.get(roomId) ?? new Set();
    this.working.set(roomId, all.add(work));
    const done = () => { all.delete(work); if (!all.size) this.working.delete(roomId); };
    work.then(done, done);
    return work;
  }

  private async doTask(roomId: string, task: WorkstreamTask, instructions: string, choice: AgentChoice, plan: Plan,
    settings: AppSettings, signal: AbortSignal): Promise<string> {
    const attempt = lastAttempt(this.room(roomId), task.id);
    const brief = this.brief(this.room(roomId), task, instructions, attempt);
    this.setTask(roomId, task.id, { status: 'doing', agent: choice.providerId, gate: undefined, stoppedAt: undefined,
      startedAt: task.startedAt ?? Date.now(), finishedAt: undefined });
    const room = this.room(roomId);
    const folder = plan.folder!;
    const copy = plan.copies ? await this.newCopy(roomId, task, folder) : undefined;
    let run: AgentRun | undefined;
    let gate: TaskGate | undefined;
    let landed = false;
    try {
      try {
        if (copy) copy.work = await this.serial(folder, () => this.git.addCopy(folder, copy.dir, copy.branch));
        signal.throwIfAborted();
        // Another agent on the team may stand in, with the model chosen for it here.
        const others = plan.agents.filter(a => a.providerId !== choice.providerId);
        const chosen = this.available(others.reduce(withChoice, settings), choice, 'agent');
        const team = JSON.stringify(streamAgents(room.workstream));
        run = { message: await this.desk.runAgent(room, choice.providerId, chosen, { id: task.id, label: taskName(task) + ' · ' + task.title, brief,
          team: [choice.providerId, ...others.map(a => a.providerId)],
          reassigned: () => JSON.stringify(streamAgents(this.room(roomId).workstream)) !== team }, signal, copy?.work) };
      } catch (error) {
        signal.throwIfAborted();
        run = { error: error instanceof Error ? error.message : String(error) };
        // Show the reason where the agent was working.
        const message = [...this.room(roomId).messages].reverse().find(m => m.workstream?.by === 'agent' && m.workstream.taskId === task.id);
        if (message) {
          run.message = { ...message, content: [message.content, '**The agent could not finish.** ' + run.error].filter(Boolean).join('\n\n') };
          this.desk.update(room, run.message);
          this.emit({ type: 'message_updated', roomId, message: run.message });
        }
      }
      signal.throwIfAborted();
      if (!run.error && !run.message?.stepLimit && run.message && (copy || plan.check)) {
        gate = await this.land(roomId, task, run.message, choice.providerId, plan, copy, signal);
        landed = true;
      }
    } finally {
      // Work that was stopped, failed, ran out of steps or was refused by the project is kept for the task's next run.
      if (copy) await this.serial(folder, async () => {
        if (landed && !copy.refused) return this.git.removeCopy(folder, copy.dir, copy.branch);
        const root = realFolder(copy.work);
        if (await this.git.keepCopy(folder, copy.dir, copy.branch, taskName(task) + ': unfinished') && root) this.holdChanges(roomId, task, root, keptNote);
      }).catch(() => undefined);
    }
    signal.throwIfAborted();
    const { message, error } = run!;
    const after = this.room(roomId);
    const costUsd = Number(((after.workstream.tasks.find(t => t.id === task.id)?.costUsd ?? 0) + (message?.costUsd ?? 0)).toFixed(6));
    const finished = !error && !message?.stepLimit;
    const passed = finished && gate?.check !== 'failed' && gate?.outcome !== 'out';
    this.setTask(roomId, task.id, { status: passed ? 'done' : error || copy?.refused ? 'blocked' : 'todo', costUsd, gate,
      result: error ?? (gate && !passed ? gate.detail : message?.content.slice(0, 4000)), finishedAt: passed || error ? Date.now() : undefined });
    if (error) return taskName(task) + ' failed: ' + error + '\nTry again, change the task, or tell the user what is needed.';

    const changes = after.diffProposals.filter(p => message?.diffProposalIds?.includes(p.id));
    const commands = message?.steps?.filter(s => s.kind === 'command') ?? [];
    return [
      !finished && message?.rereading ? taskName(task) + ' is not finished. The agent kept asking for what it had already read, so it was stopped.' +
        ' Run it again with clearer instructions, give it to another agent on the team, or split it into smaller tasks.'
      : !finished ? taskName(task) + ' is not finished. The agent used all its steps. Run it again to continue from here, or split it into smaller tasks.'
        : !passed ? taskName(task) + ' is not done. ' + gate!.detail
        : taskName(task) + ' is marked done. Check it now. If it is not right, run it again with corrections.',
      'Done by: ' + PROVIDER_META[message?.providerId ?? choice.providerId].shortLabel,
      gate && passed ? 'Check and merge: ' + gate.detail : '',
      'The agent’s report:\n' + (message?.content.slice(0, 6000) || '(empty)'),
      'Changes:\n' + (changes.map(p => '- ' + changeLabel(p) + ' (' + p.status + ')').join('\n') || '(none)'),
      commands.length ? 'Commands:\n' + commands.map(s => '- ' + (s.command ?? s.target) + ' (' + s.detail + ')').join('\n') : '',
    ].filter(Boolean).join('\n\n');
  }

  // Checks a finished task's work and, when it has its own copy, merges it if it passes.
  private async land(roomId: string, task: WorkstreamTask, message: RoomMessage, provider: ProviderId, plan: Plan,
    copy: TaskCopy | undefined, signal: AbortSignal): Promise<TaskGate> {
    const log = this.desk.track(roomId, message, signal, task.id);
    const done = (gate: Omit<TaskGate, 'at'>) => {
      this.desk.update(this.room(roomId), message);
      this.emit({ type: 'message_updated', roomId, message });
      return { ...gate, at: Date.now() };
    };
    const check = async (cwd: string) => {
      const ran = log.start(provider, 'command', commandLabel(plan.check));
      const result = await this.desk.runCheck(roomId, plan.check, cwd, signal);
      ran((result.passed ? 'Passed' : 'Failed') + ' · exit ' + result.exitCode, result.passed ? 'done' : 'failed',
        { command: plan.check.slice(0, 2000), output: tail(result.output, 1500) });
      return result;
    };
    if (!copy) {
      // Without separate copies, the work is already in the folder. The check says whether it holds up.
      const result = await check(plan.folder!);
      return done(result.passed ? { check: 'passed', outcome: 'in', detail: 'The check `' + plan.check + '` passed in the folder.' }
        : { check: 'failed', outcome: 'in', detail: 'The check `' + plan.check + '` failed. The changes are already in the folder, so they need fixing.\nOutput:\n' + tail(result.output, 2500) });
    }
    const title = taskName(task) + ': ' + task.title.slice(0, 120);
    const saved = log.start(provider, 'command', 'git commit');
    const root = realFolder(copy.work)!;
    if (!await this.git.commitAll(plan.folder!, copy.dir, title, 'refs/heads/' + plan.target)) {
      saved('No files changed');
      return done({ check: 'none', outcome: 'empty', detail: 'The agent changed no files, so there was nothing to merge.' });
    }
    saved('Saved the task’s work on its branch');
    signal.throwIfAborted();
    // One task at a time brings in the latest work, runs the check and merges, so what goes in is what was checked.
    return this.serial(plan.folder!, async () => {
      signal.throwIfAborted();
      const caught = log.start(provider, 'command', 'git merge ' + plan.target);
      const latest = await this.git.merge(copy.dir, plan.target!, undefined, 'Bring in ' + plan.target);
      if (!latest.merged) {
        caught('Clashes with work that went in first', 'failed');
        this.holdChanges(roomId, task, root, 'It clashed with work that went in first, so it was not merged.');
        return done({ check: 'none', outcome: 'out', detail: 'Its work was not merged. ' + latest.reason + ' Run it again from the latest work.' });
      }
      caught('Up to date with ' + plan.target);
      let checked: TaskGate['check'] = 'none';
      if (plan.check) {
        const result = await check(copy.work);
        signal.throwIfAborted();
        if (!result.passed) {
          this.holdChanges(roomId, task, root, 'It failed its check, so it was not merged.');
          return done({ check: 'failed', outcome: 'out', detail: 'The check `' + plan.check + '` failed, so its work was not merged.\nOutput:\n' + tail(result.output, 2500) });
        }
        checked = 'passed';
      }
      const merging = log.start(provider, 'command', 'git merge ' + taskName(task));
      const merged = await this.git.merge(plan.folder!, copy.branch, plan.target, 'Merge ' + title);
      if (!merged.merged) {
        merging('Not merged', 'failed');
        // It is finished work, and the reason is in the project's own folder. The next run brings it in from its branch.
        copy.refused = true;
        return done({ check: checked, outcome: 'out', detail: 'Its work was not merged. ' + merged.reason
          + '\nThe work is finished and kept on its branch. Run the task again once the folder is ready.' });
      }
      merging('Merged into ' + plan.target);
      this.moveChanges(roomId, task, root, plan.folder!);
      let pushed = '';
      if (plan.push) {
        const sent = log.start(provider, 'command', 'git push');
        try { await this.git.push(plan.folder!, plan.target!, signal); sent('On GitHub'); }
        catch (e) { sent('Could not push', 'failed'); pushed = ' Pushing to GitHub failed: ' + (e instanceof Error ? e.message : String(e)); }
      }
      return done({ check: checked, outcome: 'in', detail: (checked === 'passed' ? 'The check `' + plan.check + '` passed. ' : '') + 'Merged into ' + plan.target + '.' + pushed });
    });
  }

  // Changes made in a copy are in the project once merged, so they can be reverted there. The copy is about to go.
  private moveChanges(roomId: string, task: WorkstreamTask, copyRoot: string, folder: string) {
    const root = fs.realpathSync(folder);
    this.changeProposals(roomId, task, copyRoot, p => {
      const { reviewNote: _note, ...rest } = p;
      // Work kept from a run that was stopped has gone in too.
      return { ...(isKept(p) ? { ...rest, status: 'applied' as const } : p), workspaceRoot: root, sourceFolder: folder };
    });
  }

  // Changes made in a copy that did not go in aren't in the project. Say so in Changes.
  private holdChanges(roomId: string, task: WorkstreamTask, copyRoot: string, note: string) {
    this.changeProposals(roomId, task, copyRoot, p => p.status === 'applied' || isKept(p)
      ? { ...p, status: 'withdrawn', reviewNote: note } : p);
  }

  // Changes the task made in its copy, in this run or in one that was stopped.
  private changeProposals(roomId: string, task: WorkstreamTask, copyRoot: string, change: (p: DiffProposal) => DiffProposal) {
    const room = this.room(roomId);
    const made = new Set(this.madeBy(room, task.id));
    const changed: DiffProposal[] = [];
    const diffProposals = room.diffProposals.map(p => {
      const next = made.has(p) && p.workspaceRoot === copyRoot ? change(p) : p;
      if (next !== p) changed.push(next);
      return next;
    });
    if (!changed.length) return;
    this.store.saveRoom({ ...room, diffProposals });
    for (const proposal of changed) this.emit({ type: 'diff_updated', roomId, proposal });
  }

  stopSide(roomId: string) {
    const run = this.sideRuns.get(roomId);
    run?.abort();
    return Boolean(run);
  }

  // Answer a question about the work beside it, never inside it. Instructions go on to the orchestrator through pass.
  async ask(roomId: string, question: string, settings: AppSettings, pass?: (text: string) => SideMessage['passed'] | 'busy'): Promise<Room> {
    const text = question.trim();
    if (!text) throw new Error('Write a question first.');
    if (this.sideRuns.has(roomId)) throw new Error('Wait for the current answer first.');
    const { orchestrator } = this.room(roomId).workstream;
    const chosen = this.available(settings, orchestrator, 'orchestrator');
    const owner = new AbortController();
    const { signal } = owner;
    this.sideRuns.set(roomId, owner);
    const add = (role: SideMessage['role'], content: string) => {
      const id = crypto.randomUUID();
      this.save(roomId, stream => {
        stream.side = [...stream.side, { id, role, content, timestamp: Date.now() }].slice(-SIDE_HISTORY);
      });
      return id;
    };
    let passed: SideMessage['passed'];
    try {
      const earlier = this.room(roomId).workstream.side.slice(-12).map(m => ({ role: m.role, content: m.content.slice(0, 4000) }));
      const asked = add('user', text);
      const passOn = () => {
        if (passed) return 'It is already passed on.';
        const result = pass!(text);
        if (result === 'busy') return 'The orchestrator can’t take messages at this moment. Tell the user to send it again in a moment.';
        passed = result;
        this.save(roomId, stream => { const message = stream.side.find(m => m.id === asked); if (message) message.passed = result; });
        return result === 'read' ? 'Passed on. The orchestrator reads it before its next step and acts on it.'
          : 'The work was not running, so the message started it. The orchestrator is acting on it now.';
      };
      const room = this.room(roomId);
      const { tasks, goal } = room.workstream;
      const latest = room.messages.filter(m => m.content && m.role !== 'system').slice(-8)
        .map(m => (m.role === 'user' ? 'User' : m.workstream?.by === 'agent' ? m.workstream.label : 'Orchestrator') + ': ' + m.content.slice(0, 1200)).join('\n\n');
      const changes = room.diffProposals.slice(0, 30).map(p => '- ' + changeLabel(p) + ' (' + p.status + ')').join('\n');
      const work = this.router.inspect(room, orchestrator.providerId, chosen, signal, () => ({
        systemPrompt: [
          'You are the orchestrator of a workstream in AI Agent Room. The user writes to you in a side chat, beside the work in the main chat.',
          ...(pass ? ['Answer questions here, from the notes below and the project files. When the user asks for a change to the work itself, such as an instruction,' +
            ' a change to the plan, tasks or agents, or to stop, call pass_to_orchestrator. Their message then reaches the orchestrator running the work, which acts on it.' +
            ' Then say in one short line what happens next. You cannot change files or tasks here yourself.']
            : ['Answer from the notes below and the project files. You cannot change files, tasks or instructions here. If the user wants the work itself to change, tell them to write it in the main chat.']),
          'Be brief and plain.',
          '=== GOAL ===', goal, '=== TASKS ===', listTasks(tasks), '=== FILE CHANGES ===', changes || '(none yet)',
          '=== LATEST FROM THE MAIN CHAT ===', latest || '(nothing yet)',
        ].join('\n'),
        messages: [...earlier, { role: 'user', content: text }],
      }), { quiet: true }, undefined, pass && { tools: [passTool], run: passOn });
      // Settle right away on Stop, even if the provider is slow to notice.
      const result = await Promise.race([work, new Promise<never>((_, reject) => {
        signal.addEventListener('abort', () => reject(signal.reason), { once: true });
      })]);
      add('assistant', result.response.text.trim());
    } catch (error) {
      if (!signal.aborted) throw error;
      if (this.store.getRoom(roomId)?.workstream) add('assistant', 'Stopped before an answer arrived.');
    } finally {
      if (this.sideRuns.get(roomId) === owner) this.sideRuns.delete(roomId);
    }
    return this.store.getRoom(roomId)!;
  }
}
