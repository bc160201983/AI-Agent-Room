import { randomUUID } from 'node:crypto';
import { StreamEvent, ProviderId } from '../../shared/types';

export type EventEmitter = (event: StreamEvent) => void;

export class RunManager {
  private owners = new Map<string, AbortController>();
  constructor(private emit: EventEmitter) {}

  active(roomId: string) { return this.owners.has(roomId); }

  stop(roomId: string) {
    const controller = this.owners.get(roomId);
    if (!controller) return false;
    this.owners.delete(roomId);
    controller.abort();
    this.emit({ type: 'status', roomId, text: 'Stopped' });
    this.emit({ type: 'run_complete', roomId, stopped: true });
    return true;
  }

  stopAll() {
    for (const id of this.owners.keys()) this.stop(id);
  }

  async run<T>(roomId: string, leadProvider: ProviderId, work: (signal: AbortSignal) => Promise<T>) {
    this.stop(roomId);
    const owner = new AbortController();
    this.owners.set(roomId, owner);
    // Settle the IPC request even when a provider is slow to acknowledge abort.
    let onStop!: () => void;
    const stopped = new Promise<undefined>(resolve => {
      onStop = () => resolve(undefined);
      owner.signal.addEventListener('abort', onStop, { once: true });
    });
    this.emit({ type: 'run_start', roomId, runId: randomUUID(), startedAt: Date.now(), leadProvider });
    try {
      const result = await Promise.race([work(owner.signal), stopped]);
      return owner.signal.aborted ? undefined : result;
    } catch (err) {
      // Stop already completed this run. Providers may reject or finish late.
      // A provider's own AbortError is still a failure if the room wasn't stopped.
      if (owner.signal.aborted) return undefined;
      this.emit({ type: 'run_error', roomId, error: err instanceof Error ? err.message : String(err) });
      throw err;
    } finally {
      owner.signal.removeEventListener('abort', onStop);
      if (this.owners.get(roomId) === owner) {
        this.owners.delete(roomId);
        this.emit({ type: 'run_complete', roomId });
        this.emit({ type: 'status', roomId, text: 'Idle' });
      }
    }
  }
}

// A longer silence means the model is no longer writing.
export const WRITING_PAUSE_MS = 15_000;

// Stops an attempt after timeoutMs, not counting time spent writing the reply. Call writing() for each
// piece of output, and writing(false) when the model turns to something else.
export async function runWithTimeBox<T>(
  parentSignal: AbortSignal,
  timeoutMs: number,
  fn: (attemptSignal: AbortSignal, writing: (active?: boolean) => void) => Promise<T>
): Promise<{ timedOut: boolean; value?: T; writingMs: number }> {
  if (timeoutMs <= 0) {
    return { timedOut: false, value: await fn(parentSignal, () => {}), writingMs: 0 };
  }

  const attemptCtrl = new AbortController();
  const started = Date.now();
  let timedOut = false;
  let writingMs = 0;
  let lastOutput = 0;
  let ended = false;

  const writing = (active = true) => {
    const now = Date.now();
    if (active && lastOutput && now - lastOutput < WRITING_PAUSE_MS) writingMs += now - lastOutput;
    const turned = !active && lastOutput > 0;
    lastOutput = active ? now : 0;
    // The time may be up already, and only the writing kept the attempt going.
    if (turned && !timedOut && !ended) {
      clearTimeout(timer);
      check();
    }
  };

  const onParentAbort = () => attemptCtrl.abort();
  if (parentSignal.aborted) {
    attemptCtrl.abort();
  } else {
    parentSignal.addEventListener('abort', onParentAbort, { once: true });
  }

  let timer: ReturnType<typeof setTimeout>;
  const check = () => {
    const now = Date.now();
    const left = Math.max(started + timeoutMs + writingMs - now, lastOutput ? lastOutput + WRITING_PAUSE_MS - now : 0);
    if (left > 0) {
      timer = setTimeout(check, left);
    } else {
      timedOut = true;
      attemptCtrl.abort();
    }
  };
  check();

  try {
    const value = await fn(attemptCtrl.signal, writing);
    parentSignal.throwIfAborted();
    return timedOut ? { timedOut, writingMs } : { timedOut: false, value, writingMs };
  } catch (err) {
    if (timedOut && !parentSignal.aborted) {
      return { timedOut: true, writingMs };
    }
    throw err;
  } finally {
    ended = true;
    clearTimeout(timer!);
    parentSignal.removeEventListener('abort', onParentAbort);
  }
}
