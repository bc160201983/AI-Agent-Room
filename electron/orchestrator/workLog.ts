import { randomUUID } from 'node:crypto';
import type { ProviderId, RoomMessage, WorkKind, WorkStep } from '../../shared/types';
import { mergeStep } from '../../shared/workSteps';
import { makePlan, mergePlan, type PlanUpdate } from '../../shared/plans';
import type { EventEmitter } from './runManager';

type Outcome = Exclude<WorkStep['state'], 'running'>;
type Evidence = Pick<WorkStep, 'proposalId' | 'locations' | 'command' | 'output'>;
export type FinishStep = ((detail?: string, state?: Outcome, evidence?: Evidence) => void) & {
  progress?: (detail: string) => void;
};

// Attach a small, bounded record to the owning message. Only the changed row is streamed.
// Message saves persist the record along with the answer. No tool output or file bodies go here,
// except a workstream's commands, which may run without asking and so must stay visible.
export class WorkLog {
  constructor(
    private roomId: string,
    private message: RoomMessage,
    private signal: AbortSignal,
    private emit: EventEmitter,
  ) {}

  private publish(step: WorkStep) {
    this.message.steps = mergeStep(this.message.steps, step);
    this.emit({type: 'work_step', roomId: this.roomId, messageId: this.message.id, step});
  }

  start(providerId: ProviderId, kind: WorkKind, target: string): FinishStep {
    this.signal.throwIfAborted();
    const step: WorkStep = {
      id: randomUUID(), providerId, kind, target: target.replace(/\s+/g, ' ').slice(0, 240),
      state: 'running', startedAt: Date.now(),
    };
    this.publish(step);
    let closed = false;
    const stop = () => finish('Stopped', 'stopped');
    const finish: FinishStep = (detail, state = 'done', evidence = {}) => {
      if (closed) return;
      closed = true;
      this.signal.removeEventListener('abort', stop);
      this.publish({ ...step, ...evidence, detail: detail?.slice(0, 200), state, finishedAt: Date.now() });
    };
    finish.progress = detail => {
      if (!closed && !this.signal.aborted) this.publish({...step, detail: detail.slice(0,200)});
    };
    this.signal.addEventListener('abort', stop, { once: true });
    return finish;
  }

  // The agent's own plan, as its CLI last reported it. Saved with the message like the steps.
  plan(providerId: ProviderId, update: PlanUpdate) {
    if (this.signal.aborted) return;
    const plan = makePlan(providerId, update);
    this.message.plans = mergePlan(this.message.plans, plan);
    this.emit({type: 'plan_updated', roomId: this.roomId, messageId: this.message.id, plan});
  }
}

export function commandLabel(command: string) {
  const [executable, subcommand, script] = command.trim().split(/\s+/);
  const name = executable?.split(/[\\/]/).at(-1)?.replace(/[^\w.-]/g, '') || 'Command';
  // Keep arguments out of saved history. Show common build/test tasks by name.
  if (/^(npm|yarn|pnpm|bun|cargo|go|dotnet|npx)$/i.test(name) && /^(test|run|lint|build|check|typecheck|vitest|jest|tsc)$/.test(subcommand)) {
    return [name, subcommand, subcommand === 'run' && /^[\w:-]+$/.test(script || '') ? script : ''].join(' ').trim();
  }
  return name.slice(0, 64);
}
