import type { ProviderId } from '../../shared/types';

// Agent runs and CLI updates take turns. An update waits for runs of that CLI to end,
// and a run that starts during an update waits for the update.
const active = new Map<ProviderId, number>();
const holds = new Map<ProviderId, Promise<void>>();
const idle = new Map<ProviderId, Array<() => void>>();

export const runningClis = (id: ProviderId) => active.get(id) ?? 0;
export const updatingCli = (id: ProviderId) => holds.has(id);

function settle(promise: Promise<void>, signal?: AbortSignal) {
  if (!signal) return promise;
  return new Promise<void>((resolve, reject) => {
    if (signal.aborted) return reject(signal.reason);
    const abort = () => reject(signal.reason);
    signal.addEventListener('abort', abort, { once: true });
    void promise.then(() => {
      signal.removeEventListener('abort', abort);
      resolve();
    });
  });
}

export async function useCli<T>(id: ProviderId, work: () => Promise<T>, signal?: AbortSignal, onWait?: () => void): Promise<T> {
  let hold = holds.get(id);
  if (hold) onWait?.();
  while (hold) {
    await settle(hold, signal);
    hold = holds.get(id);
  }
  active.set(id, runningClis(id) + 1);
  try {
    return await work();
  } finally {
    const left = runningClis(id) - 1;
    if (left > 0) active.set(id, left);
    else {
      active.delete(id);
      idle.get(id)?.splice(0).forEach(done => done());
    }
  }
}

// Keeps new runs of this CLI from starting until the returned function is called.
export function holdCli(id: ProviderId) {
  if (holds.has(id)) throw new Error('This CLI is already being updated.');
  let release!: () => void;
  holds.set(id, new Promise<void>(resolve => { release = resolve; }));
  return () => {
    holds.delete(id);
    release();
  };
}

export function whenIdle(id: ProviderId, signal?: AbortSignal) {
  if (!runningClis(id)) return Promise.resolve();
  return settle(new Promise<void>(resolve => {
    idle.set(id, [...(idle.get(id) ?? []), resolve]);
  }), signal);
}
