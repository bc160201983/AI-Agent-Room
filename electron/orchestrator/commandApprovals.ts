import { randomUUID } from 'node:crypto';
import type { CommandRequest } from '../../shared/types';
import type { EventEmitter } from './runManager';

// Holds each agent command until the user answers. There is no timeout and no "always allow".
export class CommandApprovals {
  private waiting = new Map<string, { request: CommandRequest; answer: (approved: boolean) => void }>();

  constructor(private emit: EventEmitter) {}

  // Lets a reloaded window show requests it missed.
  list() { return [...this.waiting.values()].map(item => item.request); }

  ask(details: Omit<CommandRequest, 'id' | 'requestedAt'>, signal: AbortSignal): Promise<boolean> {
    signal.throwIfAborted();
    const request: CommandRequest = { ...details, id: randomUUID(), requestedAt: Date.now() };
    return new Promise((resolve, reject) => {
      const close = () => {
        this.waiting.delete(request.id);
        signal.removeEventListener('abort', cancel);
        this.emit({ type: 'command_resolved', roomId: request.roomId, requestId: request.id });
      };
      const cancel = () => { close(); reject(signal.reason); };
      signal.addEventListener('abort', cancel, { once: true });
      this.waiting.set(request.id, { request, answer: approved => { close(); resolve(approved); } });
      this.emit({ type: 'command_requested', roomId: request.roomId, request });
    });
  }

  // Each request can be answered once. Anything other than an explicit true declines it.
  answer(requestId: string, approved: boolean) {
    const item = this.waiting.get(requestId);
    item?.answer(approved === true);
    return Boolean(item);
  }
}
