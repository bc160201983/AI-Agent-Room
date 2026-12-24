import type { ProviderId } from '../../shared/types';
import { PROVIDER_META } from '../../shared/pricing';
import { ProviderError } from '../providers/types';
import type { FinishStep, WorkLog } from './workLog';

const SECOND = 1000;
const MINUTE = 60 * SECOND;

// How long to wait before asking an agent again. Plan limits and outages end on their own, so the last wait repeats
// until the agent answers. Any other error that may pass gets one try for each wait.
export const WAITS = {
  limit: [5 * MINUTE, 10 * MINUTE, 15 * MINUTE],
  outage: [15 * SECOND, 30 * SECOND, MINUTE, 2 * MINUTE, 5 * MINUTE, 10 * MINUTE],
  other: [15 * SECOND, MINUTE, 5 * MINUTE],
  // How often to look whether the user changed the agents meanwhile.
  look: 2 * SECOND,
};

const clock = (at: number) => new Date(at).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });

// Keeps a workstream alive when an agent can't answer for a while, instead of ending the run.
export class Patience {
  private waits = 0;
  private others = 0;
  private step?: FinishStep;

  // changed: the user picked other agents, so there is no point in waiting for this one.
  constructor(private signal: AbortSignal, private changed: () => boolean) {}

  // Waits, then says whether to ask again. 'changed' ends the wait early. 'no' means that waiting won't help.
  async after(error: unknown, agent: ProviderId, log: () => WorkLog): Promise<'again' | 'changed' | 'no'> {
    this.signal.throwIfAborted();
    const wait = this.next(error);
    if (wait === undefined) {
      this.close('Still not answering', 'failed');
      return 'no';
    }
    const { isRateLimit, message } = error as ProviderError;
    const until = Date.now() + wait;
    this.step ??= log().start(agent, 'consult', PROVIDER_META[agent].shortLabel + (isRateLimit ? ' again when its limit resets' : ' again'));
    this.step.progress?.('Next try at ' + clock(until) + ' · ' + message.replace(/\s+/g, ' ').slice(0, 150));
    while (Date.now() < until) {
      await this.pause(Math.min(WAITS.look, until - Date.now()));
      if (this.changed()) {
        this.close('The agents changed', 'stopped');
        return 'changed';
      }
    }
    return 'again';
  }

  // The agent answered, so the next problem starts from the shortest wait.
  answered() {
    this.waits = this.others = 0;
    this.close('Answering again', 'done');
  }

  private next(error: unknown) {
    if (!(error instanceof ProviderError) || !error.retryable) return undefined;
    if (!error.isRateLimit && !error.isOutage) return WAITS.other[this.others++];
    const waits = error.isRateLimit ? WAITS.limit : WAITS.outage;
    return waits[Math.min(this.waits++, waits.length - 1)];
  }

  private close(detail: string, state: 'done' | 'failed' | 'stopped') {
    this.step?.(detail, state);
    this.step = undefined;
  }

  private pause(ms: number) {
    return new Promise<void>((resolve, reject) => {
      const done = () => { this.signal.removeEventListener('abort', stop); resolve(); };
      const timer = setTimeout(done, ms);
      const stop = () => { clearTimeout(timer); reject(this.signal.reason); };
      this.signal.addEventListener('abort', stop, { once: true });
    });
  }
}
