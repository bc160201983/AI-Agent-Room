import type { AgentPlan, PlanStatus, PlanStep, ProviderId } from './types';

export const MAX_PLAN_STEPS = 50;
const MAX_STEP_TEXT = 300;
const statuses = new Set<PlanStatus>(['pending', 'in_progress', 'completed', 'cancelled', 'blocked']);

export type PlanUpdate = Pick<AgentPlan, 'source' | 'steps'> & { doneOnly?: boolean };

export function isPlanStatus(value: unknown): value is PlanStatus {
  return typeof value === 'string' && statuses.has(value as PlanStatus);
}

function clean(text: unknown) {
  return typeof text === 'string' ? text.replace(/\s+/g, ' ').trim().slice(0, MAX_STEP_TEXT) : '';
}

// Keep a bounded copy of what the agent reported. A step without text says nothing, so it is dropped.
export function makePlan(providerId: ProviderId, update: PlanUpdate, now = Date.now()): AgentPlan {
  const steps: PlanStep[] = [];
  for (const step of update.steps) {
    const text = clean(step.text);
    if (!text || !isPlanStatus(step.status)) continue;
    const activeText = clean(step.activeText);
    steps.push({
      ...(step.id && { id: String(step.id).slice(0, 80) }),
      text, status: step.status,
      ...(activeText && activeText !== text && { activeText }),
    });
  }
  const more = steps.length - MAX_PLAN_STEPS;
  return {
    providerId, source: update.source, steps: steps.slice(0, MAX_PLAN_STEPS), updatedAt: now,
    ...(update.doneOnly && { doneOnly: true }),
    ...(more > 0 && { more }),
  };
}

// One plan per agent: each update replaces that agent's previous plan in place.
export function mergePlan(plans: AgentPlan[] = [], plan: AgentPlan): AgentPlan[] {
  const index = plans.findIndex(row => row.providerId === plan.providerId);
  return index >= 0 ? plans.map((row, i) => i === index ? plan : row) : [...plans, plan];
}

// A saved room can arrive behind the live updates. Keep the newer copy of each agent's plan.
export function newerPlans(saved: AgentPlan[] | undefined, live: AgentPlan[] | undefined) {
  let plans = saved;
  for (const plan of live || []) {
    const stored = plans?.find(row => row.providerId === plan.providerId);
    if (!stored || stored.updatedAt < plan.updatedAt) plans = mergePlan(plans, plan);
  }
  return plans;
}

export function planProgress(plan: AgentPlan) {
  const done = plan.steps.filter(step => step.status === 'completed').length;
  const dropped = plan.steps.filter(step => step.status === 'cancelled').length;
  const current = plan.steps.find(step => step.status === 'in_progress');
  return { done, total: plan.steps.length - dropped, current };
}
