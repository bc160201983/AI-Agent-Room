import { useState } from 'react';
import { ChevronDown, ChevronRight, Circle, CircleAlert, CircleCheck, CircleDot, CircleSlash, ListTodo, Loader2 } from 'lucide-react';
import type { AgentPlan, PlanStep, ProviderId } from '../../shared/types';
import { PROVIDER_META } from '../../shared/pricing';
import { planProgress } from '../../shared/plans';
import { AgentMark } from './Brand';

interface Props {
  plans?: AgentPlan[];
  live: boolean;
  // The agent the message belongs to. Other agents' plans are named.
  agent?: ProviderId;
}

// Each agent's plan as its CLI last reported it. Statuses change in place while the agent works.
export function PlanCards({plans = [], live, agent}: Props) {
  const shown = plans.filter(plan => plan.steps.length);
  if (!shown.length) return null;
  const named = shown.length > 1 || shown.some(plan => plan.providerId !== agent);
  return <>{shown.map(plan => <PlanCard key={plan.providerId} plan={plan} live={live} named={named}/>)}</>;
}

function PlanCard({plan, live, named}: {plan: AgentPlan; live: boolean; named: boolean}) {
  const [expanded, setExpanded] = useState(true);
  const {done, total, current} = planProgress(plan);
  const name = PROVIDER_META[plan.providerId].shortLabel;
  const summary = live && current ? current.activeText || current.text
    : total > 0 && done === total ? 'All steps done' : done + ' of ' + total + ' done';
  return <section className="work-history plan-card" aria-label={name + ' plan'}>
    <button className="work-toggle" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
      <ListTodo size={15}/><b>Plan</b><span className="work-count" title={done + ' of ' + total + ' steps done'}>{done}/{total}</span>
      {named && <span className="plan-agent"><AgentMark id={plan.providerId} size={14}/>{name}</span>}
      <span className="work-summary" title={summary}>{summary}</span>
      {expanded ? <ChevronDown size={15}/> : <ChevronRight size={15}/>}
    </button>
    {expanded && <ol className="plan-steps" aria-live="polite"
      title={plan.doneOnly ? name + ' reports only which steps are done.' : undefined}>
      {plan.steps.map((step, i) => <PlanRow key={step.id ?? i} step={step} live={live} doneOnly={!!plan.doneOnly}/>)}
      {!!plan.more && <li className="plan-more">{plan.more} more {plan.more === 1 ? 'step' : 'steps'} not shown</li>}
    </ol>}
  </section>;
}

function PlanRow({step, live, doneOnly}: {step: PlanStep; live: boolean; doneOnly: boolean}) {
  const working = step.status === 'in_progress' && live;
  const Icon = working ? Loader2 : { pending: Circle, in_progress: CircleDot, completed: CircleCheck,
    cancelled: CircleSlash, blocked: CircleAlert }[step.status];
  // Say what the agent last reported. A step it never finished stays unfinished after the run.
  const label = step.status === 'in_progress' ? live ? 'In progress' : 'Not finished'
    : step.status === 'pending' ? doneOnly ? 'Not done' : 'To do'
    : { completed: 'Done', cancelled: 'Cancelled', blocked: 'Blocked' }[step.status];
  const flagged = step.status !== 'pending' && step.status !== 'completed';
  return <li className={'plan-step status-' + step.status + (working ? ' working' : '')}>
    <Icon size={14} className={working ? 'animate-spin' : undefined} aria-hidden/>
    <span className="plan-text">{step.text}</span>
    {flagged ? <small>{label}</small> : <span className="sr-only">{label}</span>}
  </li>;
}
