import type { ProviderId, Room, RoomMessage, StreamEvent, WorkStep, Workstream } from '../shared/types';
import { awaitingApproval } from '../shared/workSteps';

export interface LiveRun {
  id: string;
  start: number;
  status: string;
  agent: ProviderId;
  text: string;
  messageId?: string;
  phase?: 'answer' | 'judge';
  phaseStartedAt?: number;
  streams: Partial<Record<ProviderId, string>>;
  // The latest text of each reply, for workstream agents writing at the same time.
  texts?: Record<string, string>;
}

// The replies being written now. In a workstream, every agent with a task in progress is working, not only the latest.
export function workingReplies(run: LiveRun | undefined, messages: RoomMessage[], stream?: Workstream) {
  const ids = new Set<string>(run?.messageId ? [run.messageId] : []);
  if (!run || !stream) return ids;
  for (const task of stream.tasks) {
    if (task.status !== 'doing') continue;
    // Only the newest reply for a task is the one being written.
    const reply = [...messages].reverse().find(m => m.workstream?.by === 'agent' && m.workstream.taskId === task.id);
    if (reply) ids.add(reply.id);
  }
  return ids;
}

export function liveFor(run: LiveRun | undefined, message: RoomMessage, working: Set<string>): LiveRun | undefined {
  if (!run || !working.has(message.id)) return undefined;
  if (run.messageId === message.id) return run;
  return { ...run, messageId: message.id, agent: message.providerId ?? run.agent, text: run.texts?.[message.id] ?? '', streams: {} };
}

export function nextProgress(run: LiveRun, event: Extract<StreamEvent, {type: 'progress' | 'status'}>): LiveRun {
  if (event.type === 'status') return { ...run, status: event.text, text: '' };
  const samePhase = event.messageId === run.messageId && event.phase === run.phase;
  const streams = samePhase ? run.streams : {};
  return {
    ...run, messageId: event.messageId, phase: event.phase,
    phaseStartedAt: (samePhase && run.phaseStartedAt !== undefined) ? run.phaseStartedAt : event.at ?? run.start,
    agent: event.providerId, text: event.text, streams: { ...streams, [event.providerId]: event.text },
    texts: event.messageId ? { ...run.texts, [event.messageId]: event.text } : run.texts,
  };
}

export { mergeStep } from '../shared/workSteps';

export const verbs: Record<WorkStep['kind'], [string,string]> = {
  search: ['Searching for', 'Searched for'],
  read: ['Reading', 'Read'],
  list: ['Listing', 'Listed'],
  edit: ['Preparing edit', 'Proposed edit'],
  review: ['Reviewing', 'Reviewed'],
  command: ['Running', 'Ran'],
  consult: ['Asking', 'Asked'],
  handoff: ['Handing off to', 'Handed off to'],
  memory: ['Updating', 'Updated'],
  plan: ['Planning', 'Planned'],
};

// A command that is waiting for an answer, or was declined, has not run.
export function stepVerb(step: WorkStep, state: WorkStep['state']) {
  if (step.kind === 'command' && state === 'skipped') return 'Did not run';
  if (step.kind === 'command' && state === 'running' && step.detail === awaitingApproval) return 'Wants to run';
  // The orchestrator starts and updates tasks by name.
  if (/^TASK-\d/.test(step.target)) return step.kind === 'handoff' ? 'Started' : 'Updated';
  return verbs[step.kind][state === 'done' ? 1 : 0];
}

// Show characters that could hide or reorder part of a command, such as text-direction marks.
export function visibleCommand(command: string) {
  return command.replace(/\r\n/g, '\n').replace(/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}\p{Zs}]/gu, char => /[\n\t ]/.test(char) ? char
    : '\\u{' + char.codePointAt(0)!.toString(16).toUpperCase() + '}');
}

// Say how long a command is when some of it may be outside the visible area.
export function commandSize(command: string) {
  const lines = command.split(/\r\n|\r|\n/).length;
  if (lines <= 6 && command.length <= 400) return '';
  return lines + (lines === 1 ? ' line' : ' lines') + ', ' + command.length.toLocaleString('en-US') + ' characters';
}

export function duration(ms: number) {
  if (ms < 1000) return '<1s';
  if (ms < 60000) return Math.floor(ms / 1000) + 's';
  return Math.floor(ms / 60000) + 'm ' + Math.floor(ms % 60000 / 1000) + 's';
}

export interface RoomWork { agent: ProviderId; text: string }

// What each agent in a running room is doing, for the sidebar. asking: agents waiting for the user to approve a command.
export function roomWork(room: Room, run: LiveRun | undefined, asking: ProviderId[] = []): RoomWork[] {
  if (!run) return [];
  const lines = new Map<ProviderId, string>();
  for (const agent of asking) lines.set(agent, awaitingApproval);
  // Only a reply from this run says what is happening now.
  const message = room.messages.find(m => m.id === run.messageId)
    ?? [...room.messages].reverse().find(m => m.role === 'assistant' && m.timestamp >= run.start);
  const steps = (message?.steps ?? []).filter(step => step.state === 'running').sort((a, b) => b.startedAt - a.startedAt);
  for (const step of steps) if (!lines.has(step.providerId)) lines.set(step.providerId, verbs[step.kind][0] + ' ' + step.target);
  // In Council and War Room every agent answers at once.
  for (const entry of (message?.council ?? message?.warRoom)?.entries ?? []) {
    if (entry.status === 'pending' && !lines.has(entry.providerId)) lines.set(entry.providerId, run.streams[entry.providerId] ? 'Writing an answer' : 'Thinking');
  }
  if (!lines.size) lines.set(run.agent, run.phase === 'judge' ? 'Combining the answers'
    : run.status.startsWith('Compacting') ? 'Compacting history' : run.text ? 'Writing an answer' : 'Thinking');
  return [...lines].map(([agent, text]) => ({ agent, text }));
}
