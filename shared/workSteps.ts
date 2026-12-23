import type { WorkStep } from './types';

// Keep start order and let active work survive a burst of other agents' actions.
// Use completion time for eviction so a long search keeps its result on screen.
export function mergeStep(steps: WorkStep[] = [], step: WorkStep): WorkStep[] {
  const index = steps.findIndex(row => row.id === step.id);
  if (index >= 0) return steps.map((row,i) => i === index ? step : row);
  const rows = [...steps, step];
  if (rows.length > 100) {
    let oldest = 0, time = Infinity;
    rows.forEach((row,i) => {
      const end = row.finishedAt ?? row.startedAt;
      if (row.state !== 'running' && end < time) { oldest = i; time = end; }
    });
    rows.splice(oldest,1);
  }
  return rows;
}

export function visibleSteps(steps: WorkStep[], live: boolean, count = 4) {
  const active = live ? steps.filter(step => step.state === 'running') : [];
  const remaining = count - active.length;
  if (remaining <= 0) return active;
  const recent = steps.filter(step => !live || step.state !== 'running')
    .sort((a,b) => (a.finishedAt ?? a.startedAt) - (b.finishedAt ?? b.startedAt));
  return [...active, ...recent.slice(-remaining)];
}

export const awaitingApproval = 'Waiting for your approval';
