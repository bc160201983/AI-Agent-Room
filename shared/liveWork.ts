import type { AgentPlan, ProviderId, Room, RoomMessage, StreamEvent, WorkStep } from './types';
import { awaitingApproval } from './workSteps';

// What a running room is doing right now. The window and the phone app both show it, so it lives here.

export interface LiveRun {
  id: string;
  start: number;
  status: string;
  // When the status last changed.
  statusAt?: number;
  agent: ProviderId;
  text: string;
  messageId?: string;
  phase?: 'answer' | 'judge';
  phaseStartedAt?: number;
  streams: Partial<Record<ProviderId, string>>;
  // The latest text of each reply, for workstream agents writing at the same time.
  texts?: Record<string, string>;
}

export function nextProgress(run: LiveRun, event: Extract<StreamEvent, {type: 'progress' | 'status'}>, now = Date.now()): LiveRun {
  if (event.type === 'status') return { ...run, status: event.text, statusAt: now, text: '' };
  const samePhase = event.messageId === run.messageId && event.phase === run.phase;
  const streams = samePhase ? run.streams : {};
  return {
    ...run, messageId: event.messageId, phase: event.phase,
    phaseStartedAt: (samePhase && run.phaseStartedAt !== undefined) ? run.phaseStartedAt : event.at ?? run.start,
    agent: event.providerId, text: event.text, streams: { ...streams, [event.providerId]: event.text },
    texts: event.messageId ? { ...run.texts, [event.messageId]: event.text } : run.texts,
  };
}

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

// One agent's line: what it is doing and since when, by the clock of the computer running the agents.
export interface LiveWork { agent: ProviderId; text: string; since: number }

export interface Asking { providerId: ProviderId; requestedAt: number }

// The replies this run is writing. Only they say what is happening now. Workstream agents each write their own reply.
export function currentReplies(room: Room, run: LiveRun | undefined): RoomMessage[] {
  if (!run) return [];
  return room.messages.filter(m => m.id === run.messageId || (m.role === 'assistant' && m.timestamp >= run.start));
}

// The plans of the replies being written, newest per agent. Council and War Room keep their plans in each agent's column.
export function currentPlans(replies: RoomMessage[]): AgentPlan[] {
  const plans = new Map<ProviderId, AgentPlan>();
  for (const plan of replies.filter(m => !m.council && !m.warRoom).flatMap(m => m.plans ?? [])) {
    const kept = plans.get(plan.providerId);
    if (plan.steps.length && (!kept || kept.updatedAt < plan.updatedAt)) plans.set(plan.providerId, plan);
  }
  return [...plans.values()];
}

// What each agent in a running room is doing, the most urgent first: approvals, then the newest step.
export function liveWork(room: Room, run: LiveRun | undefined, asking: Asking[] = []): LiveWork[] {
  if (!run) return [];
  const lines = new Map<ProviderId, LiveWork>();
  const add = (agent: ProviderId, text: string, since: number) => { if (!lines.has(agent)) lines.set(agent, { agent, text, since }); };
  for (const request of asking) add(request.providerId, awaitingApproval, request.requestedAt);
  const current = currentReplies(room, run);
  const steps = current.flatMap(m => m.steps ?? []);
  for (const step of steps.filter(s => s.state === 'running').sort((a, b) => b.startedAt - a.startedAt)) {
    add(step.providerId, step.kind === 'command' && step.detail === awaitingApproval ? awaitingApproval : verbs[step.kind][0] + ' ' + step.target, step.startedAt);
  }
  // In Council and War Room every agent answers at once.
  for (const message of current) {
    for (const entry of (message.council ?? message.warRoom)?.entries ?? []) {
      if (entry.status === 'pending') add(entry.providerId, run.streams[entry.providerId] ? 'Writing an answer' : 'Thinking', run.phaseStartedAt ?? run.start);
    }
  }
  for (const task of room.workstream?.tasks ?? []) {
    if (task.status === 'doing' && task.agent) add(task.agent, 'Working on TASK-' + task.number, task.startedAt ?? run.start);
  }
  if (!lines.size) {
    // Thinking starts when its last step ended.
    const lastStep = Math.max(run.start, run.statusAt ?? 0, ...steps.map(s => s.finishedAt ?? s.startedAt));
    if (run.phase === 'judge') add(run.agent, 'Combining the answers', run.phaseStartedAt ?? run.start);
    else if (run.status.startsWith('Compacting')) add(run.agent, 'Compacting history', run.statusAt ?? run.start);
    else if (run.text) add(run.agent, 'Writing an answer', Math.max(run.phaseStartedAt ?? run.start, lastStep));
    else {
      // Between steps, the step of its plan it is on, as the agent names it.
      const step = currentPlans(current).find(plan => plan.providerId === run.agent)?.steps.find(s => s.status === 'in_progress');
      add(run.agent, step ? step.activeText || step.text : 'Thinking', lastStep);
    }
  }
  return [...lines.values()];
}
