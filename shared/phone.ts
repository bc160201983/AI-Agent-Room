import type { CommandRequest, PlanStatus, ProviderId, Room, StreamEvent, WorkKind, WorkstreamTask } from './types';
import type { LiveRun } from './liveWork';

// The phone app, and the app on the user's other PCs, talk to this PC over Tailscale. These are the shapes they send and get back.

export interface PairedPhone {
  id: string;
  name: string;
  pairedAt: number;
  lastSeen?: number;
  // Another PC running AI Agent Room, rather than the phone app.
  kind?: 'phone' | 'pc';
}

export interface PhoneStatus {
  enabled: boolean;
  // off: not allowed. waiting: allowed, but no Tailscale address on this PC yet. listening: phones can connect.
  state: 'off' | 'waiting' | 'listening' | 'error';
  address?: string;
  port: number;
  error?: string;
  // Shown on the PC while a phone pairs. Never sent to a phone.
  code?: { value: string; expiresAt: number; triesLeft: number };
  phones: PairedPhone[];
}

// What an agent is doing, and when that step started by the PC's clock.
export interface PhoneWork { agent: ProviderId; text: string; since: number }

export interface PhoneRoomSummary {
  id: string;
  name: string;
  workstream: boolean;
  busy: boolean;
  work: PhoneWork[];
  // Commands waiting for approval in this room.
  asking: number;
  tasks?: { done: number; total: number };
  preview: string;
  updatedAt: number;
  // The PC's clock when it answered, so the phone can count up from since without trusting its own clock.
  clock: number;
}

export interface PhoneStep {
  agent: ProviderId;
  kind: WorkKind;
  target: string;
  state: 'running' | 'done' | 'failed' | 'stopped' | 'skipped';
}

export interface PhoneMessage {
  id: string;
  role: 'user' | 'assistant' | 'system';
  agent?: ProviderId;
  // A workstream agent's task, as "TASK-3 Title".
  task?: string;
  content: string;
  shortened?: boolean;
  timestamp: number;
  steps: PhoneStep[];
  notes?: string[];
}

export interface PhoneTask {
  number: number;
  title: string;
  status: WorkstreamTask['status'];
  agent?: ProviderId;
  result?: string;
  stoppedPartway?: boolean;
}

// An agent's plan for the work in progress, as its CLI last reported it.
export interface PhonePlan {
  agent: ProviderId;
  steps: { text: string; status: PlanStatus; active?: string }[];
  // Steps left out because the plan was long.
  more?: number;
  // The agent reports only which steps are done.
  doneOnly?: boolean;
}

export interface PhoneRoom extends PhoneRoomSummary {
  status?: string;
  // When the agents started this run.
  started?: number;
  // The plans of the replies being written, while agents work.
  plans: PhonePlan[];
  // What each agent is writing now, the last part only.
  live: Partial<Record<ProviderId, string>>;
  goal?: string;
  taskList?: PhoneTask[];
  messages: PhoneMessage[];
  // How many older messages are not sent to the phone.
  earlier: number;
  commands: CommandRequest[];
  canContinue: boolean;
}

// What a phone receives on its event stream. A phone refetches the room for most of them.
// A whole room, for another PC's window to show the way it shows its own rooms.
export interface FullRoom {
  room: Room;
  run?: LiveRun;
  commands: CommandRequest[];
  busy: boolean;
  // How many older messages were left out.
  earlier: number;
  // This PC's clock when it answered.
  clock: number;
}

export type PhoneEvent =
  | { type: 'room'; roomId: string; reason: string }
  | { type: 'run'; roomId: string; state: 'started' | 'finished' | 'stopped' | 'failed'; error?: string }
  | { type: 'live'; roomId: string; agent: ProviderId; text: string }
  | { type: 'command'; request: CommandRequest }
  | { type: 'command_done'; roomId: string; requestId: string }
  | { type: 'removed' }
  // Sent only to other PCs, which show the reply as it is written.
  | { type: 'stream'; roomId: string; event: Extract<StreamEvent, { type: 'progress' | 'status' }> };
