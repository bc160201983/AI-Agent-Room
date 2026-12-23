import { useState } from 'react';
import { ArrowRightLeft, Check, ChevronDown, ChevronRight, CircleAlert, FilePenLine, FileText,
  FolderOpen, ListTodo, MessagesSquare, NotebookText, Search, ShieldCheck, Terminal } from 'lucide-react';
import type { DiffProposal, WorkStep } from '../../shared/types';
import { PROVIDER_META } from '../../shared/pricing';
import { duration, stepVerb, visibleCommand } from '../activity';
import { visibleSteps } from '../../shared/workSteps';
import { changeKind } from '../../shared/changes';
import { awaitingApproval } from '../../shared/workSteps';
import { AgentMark, Ring } from './Brand';

export const workIcons = {
  read: FileText, search: Search, list: FolderOpen, edit: FilePenLine, command: Terminal,
  review: ShieldCheck, consult: MessagesSquare, handoff: ArrowRightLeft, memory: NotebookText, plan: ListTodo,
};

interface Props {
  steps?: WorkStep[];
  proposals: DiffProposal[];
  live: boolean;
  // Names the agent on every row. A reply by one agent already says who it is.
  named?: boolean;
}

export function WorkHistory({steps = [], proposals, live, named}: Props) {
  const [expanded, setExpanded] = useState(true);
  const [all, setAll] = useState(false);
  if (!steps.length) return null;
  const recent = visibleSteps(steps,live);
  const visible = all ? steps : recent;
  const hidden = steps.length - recent.length;
  const searches = steps.filter(s => s.kind === 'search' && s.state === 'done').length;
  const reads = new Set(steps.filter(s => s.kind === 'read' && s.state === 'done').map(s => s.target)).size;
  const edits = steps.filter(s => s.kind === 'edit' && s.proposalId).length;
  const commands = steps.filter(s => s.kind === 'command' && s.state !== 'skipped').length;
  const summary = [
    searches && (searches === 1 ? '1 search' : searches + ' searches'),
    reads && (reads === 1 ? '1 file read' : reads + ' files read'),
    edits && (edits === 1 ? '1 edit' : edits + ' edits'),
    commands && (commands === 1 ? '1 command' : commands + ' commands'),
  ].filter(Boolean).join(', ');
  const solo = !named && new Set(steps.map(s => s.providerId)).size === 1;
  return <section className={'work-history' + (solo ? ' solo' : '')} aria-label="Agent activity">
    <button className="work-toggle" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
      {expanded ? <ChevronDown size={14}/> : <ChevronRight size={14}/>}<b>Activity</b><span className={'work-count' + (steps.length === 1 ? ' one' : '')}>{steps.length}</span>
      <span className="work-summary">{summary}</span>
    </button>
    {expanded && <div className="work-events" role="log" aria-live="polite">
      {hidden > 0 && <button className="earlier" onClick={() => setAll(!all)}>
        {all ? 'Show recent activity' : 'Show ' + hidden + (hidden === 1 ? ' earlier action' : ' earlier actions')}
      </button>}
      {visible.map(step => <WorkRow key={step.id} step={step} live={live}
        proposal={step.proposalId ? proposals.find(p => p.id === step.proposalId) : undefined}/>)}
    </div>}
  </section>;
}

function WorkRow({step, live, proposal}: {step: WorkStep; live: boolean; proposal?: DiffProposal}) {
  const [show, setShow] = useState(false);
  const Icon = workIcons[step.kind];
  const state = !live && step.state === 'running' ? 'stopped' : step.state;
  const pending = state === 'running';
  const hasLocations = !!step.locations?.length;
  const expandable = hasLocations || !!step.output;
  const agent = PROVIDER_META[step.providerId].shortLabel;
  const detail = proposal ? ({pending:'Pending approval', applied:'Applied', rejected:'Rejected', reverted:'Reverted', withdrawn:'Withdrawn'})[proposal.status]
    : state === 'stopped' ? 'Stopped' : step.detail;
  const elapsed = step.finishedAt && step.finishedAt - step.startedAt >= 1000
    ? duration(step.finishedAt - step.startedAt) : '';
  const result = [detail, elapsed].filter(Boolean).join(' · ');
  const title = step.command ? visibleCommand(step.command) : step.target;
  const target = <><Icon size={14}/><span>{proposal && state === 'done' ? 'Proposed ' + { create: 'new file', edit: 'edit', delete: 'delete', rename: 'rename' }[changeKind(proposal)] : stepVerb(step, state)}</span>
    <code title={title}>{title}</code></>;
  return <div className={'work-event state-' + state + (pending && step.detail === awaitingApproval ? ' asks' : '')}>
    <div className="work-row">
      <span className="work-actor" title={agent}><AgentMark id={step.providerId} size={14}/><span>{agent}</span></span>
      {expandable ? <button className="work-target" onClick={() => setShow(!show)} aria-expanded={show}>
        {target}{show ? <ChevronDown size={12}/> : <ChevronRight size={12}/>}</button>
        : proposal ? <button className="work-target" title="Jump to change" onClick={() => {
          const el = document.getElementById('change-' + proposal.id);
          el?.scrollIntoView({block:'center'}); el?.focus({preventScroll:true});
        }}>{target}</button> : <div className="work-target">{target}</div>}
      <span className={'work-result ' + (proposal?.status || '')} title={result}>{result}
        {pending ? <Ring size={12}/> : state === 'done' ? <Check size={13}/> : <CircleAlert size={13}/>}
      </span>
    </div>
    {show && !!step.output && <pre className="work-output" tabIndex={0} aria-label="Command output"><b>$ {visibleCommand(step.command ?? step.target)}</b>{'\n' + step.output}</pre>}
    {show && hasLocations && <div className="work-locations">{step.locations?.map(({filePath,line}, i) =>
      <code key={i}>{filePath}<b>:{line}</b></code>)}</div>}
  </div>;
}
