import type { PhoneRoomSummary } from './phone';
import type { StreamEvent } from './types';

// The user's other PCs running AI Agent Room. This PC shows their rooms and steers them; nothing is copied between them.

export type PcState = 'connecting' | 'online' | 'offline' | 'unpaired';

export interface LinkedPc {
  id: string;
  name: string;
  // Its Tailscale address and port, as in 100.101.102.103:47821.
  address: string;
  addedAt: number;
  state: PcState;
  // Why it is offline or no longer paired.
  error?: string;
  rooms: PhoneRoomSummary[];
  // How far its clock is ahead of this PC's, so timers from it count up correctly here.
  skew: number;
  // When this PC last heard from it.
  seenAt?: number;
}

export type PcEvent =
  | { type: 'pcs'; pcs: LinkedPc[] }
  // Something changed in one of its rooms.
  | { type: 'room'; pcId: string; roomId: string }
  // A reply being written there, or its status.
  | { type: 'stream'; pcId: string; roomId: string; event: Extract<StreamEvent, { type: 'progress' | 'status' }> };
