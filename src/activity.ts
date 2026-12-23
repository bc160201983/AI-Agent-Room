import type { ProviderId, Room, RoomMessage, WorkStep, Workstream } from '../shared/types';
import { awaitingApproval } from '../shared/workSteps';
import { liveWork, verbs, type LiveRun } from '../shared/liveWork';

export type { LiveRun } from '../shared/liveWork';
export { nextProgress, verbs } from '../shared/liveWork';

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

export { mergeStep } from '../shared/workSteps';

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
  return liveWork(room, run, asking.map(providerId => ({ providerId, requestedAt: run?.start ?? 0 }))).map(({ agent, text }) => ({ agent, text }));
}
