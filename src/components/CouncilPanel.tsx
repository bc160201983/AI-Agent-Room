import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { AlertCircle, Check, CheckCircle2, ChevronDown, CircleStop, Columns3, Copy, Flame, Loader2, Maximize2,
  RefreshCw, RotateCw, Scale, Sparkles, Users } from 'lucide-react';
import type { AppSettings, CouncilEntry, DiffProposal, ProviderId, RoomMessage, WorkStep } from '../../shared/types';
import { PROVIDER_META } from '../../shared/pricing';
import { duration, LiveRun, verbs } from '../activity';
import { AgentMark } from './Brand';
import { MarkdownView } from './MarkdownView';
import { WorkHistory, workIcons } from './WorkHistory';
import { PlanCards } from './PlanCard';

interface Props {
  message: RoomMessage;
  settings: AppSettings;
  proposals: DiffProposal[];
  busy: boolean;
  run?: LiveRun;
  onNavigate: (panel: HTMLElement) => void;
  onRetry: (msg: string, provider: ProviderId) => void;
  onSynthesize: (msg: string) => void;
}

export function CopyAnswer({text, label}: {text: string; label: string}) {
  const [status, setStatus] = useState('');
  useEffect(() => {
    if (!status) return;
    const timer = window.setTimeout(() => setStatus(''), 1800);
    return () => window.clearTimeout(timer);
  }, [status]);
  return <button className="answer-action" title={status || label} aria-label={status || label}
    onClick={async () => {
      try { await navigator.clipboard.writeText(text); setStatus('Copied'); }
      catch { setStatus('Copy failed'); }
    }}>
    {status === 'Copied' ? <Check size={14}/> : <Copy size={14}/>}
    {status && <span role="status">{status}</span>}
  </button>;
}

export function CouncilPanel({message, settings, proposals, busy, run, onNavigate, onRetry, onSynthesize}: Props) {
  const [focused, setFocused] = useState<ProviderId | null>(null);
  const panel = useRef<HTMLElement>(null);
  const combined = useRef<HTMLElement>(null);
  const previous = useRef(focused);
  useLayoutEffect(() => {
    if (previous.current !== focused && panel.current) onNavigate(panel.current);
    previous.current = focused;
  }, [focused, onNavigate]);
  const group = (message.council || message.warRoom)!;
  const {entries, synthesis} = group;
  const ready = entries.filter(entry => entry.status === 'done').length;
  const judging = run?.phase === 'judge';
  const judge = judging ? run.agent : synthesis?.providerId;
  const comparing = judging && judge ? PROVIDER_META[judge].shortLabel +
    (ready === 1 ? ' is reviewing 1 response' : ' is comparing ' + ready + ' responses') : '';
  const key = message.council?.synthesis?.blindKey;
  const fallback = message.council?.synthesis?.fallbackFrom;
  const shown = focused ? entries.filter(entry => entry.providerId === focused) : entries;
  return <section ref={panel} className="council" aria-label={message.council ? 'Council responses' : 'War Room responses'}>
    <header className="council-heading">
      {message.warRoom ? <Flame size={19}/> : <Users size={19}/>}
      <h3>{message.warRoom ? 'War Room' : 'Council'}</h3>
      <span className="council-count" role="status">{ready} of {entries.length} ready</span>
      <div className="spacer"/>
      {entries.length > 1 && <div className="council-views" role="group" aria-label="Response view">
        <button aria-pressed={!focused} onClick={() => setFocused(null)}><Columns3 size={14}/>Compare</button>
        <button aria-pressed={!!focused} onClick={() => setFocused(focused || entries[0].providerId)}><Maximize2 size={13}/>Focus</button>
      </div>}
    </header>
    {judging && <button className="judge-progress" onClick={() => combined.current && onNavigate(combined.current)}>
      <Scale size={15}/>{comparing}<time>{elapsed(run.phaseStartedAt ?? run.start)}</time><ChevronDown size={15}/>
    </button>}
    {message.warRoom && <p className="war-reason">{message.warRoom.triggerReason}</p>}
    {focused && <div className="agent-tabs" role="group" aria-label="Choose response">
      {entries.map(e => <button key={e.providerId} aria-pressed={focused === e.providerId}
        onClick={() => setFocused(e.providerId)}>
        <AgentMark id={e.providerId} size={15}/>{PROVIDER_META[e.providerId].shortLabel}
      </button>)}
    </div>}
    <div className="agent-answers" data-count={shown.length}>
      {shown.map(entry => <AnswerCard key={entry.providerId} entry={entry}
        steps={message.steps}
        live={run?.phase === 'answer' ? run.streams[entry.providerId] : undefined}
        startedAt={run?.start}
        busy={busy} enabled={settings.providers[entry.providerId].enabled}
        onRetry={() => onRetry(message.id, entry.providerId)}
        onFocus={shown.length === 1 ? undefined : () => setFocused(entry.providerId)}/>)}
    </div>
    <PlanCards plans={message.plans} live={!!run}/>
    <WorkHistory steps={message.steps} proposals={proposals} live={!!run}/>
    {judge && (synthesis || judging) ? <section ref={combined} className="combined-answer">
      <header><Sparkles size={17}/><h4>{message.warRoom ? 'Team diagnosis' : 'Council answer'}</h4>
        <span className="judge-name"><AgentMark id={judge} size={14}/>{PROVIDER_META[judge].shortLabel}</span>
        <div className="spacer"/>
        {judging ? <Loader2 size={16} className="animate-spin"/> : <>
          {synthesis && <CopyAnswer label="Copy combined answer" text={synthesis.content}/>}
          <button className="answer-action" disabled={busy} aria-label="Combine again" title="Combine again"
            onClick={() => onSynthesize(message.id)}><RefreshCw size={14}/></button>
        </>}
      </header>
      {judging ? <>
        <div className="stream-text">{run.text ? <MarkdownView text={run.text}/> : comparing + '…'}</div>
        <WorkStatus step={latestWork(message.steps, judge, run.phaseStartedAt ?? run.start)}/>
      </>
        : synthesis && <MarkdownView text={synthesis.content}/>}
      {!judging && fallback && <p className="judge-note">Switched from {PROVIDER_META[fallback.from].shortLabel} · {fallback.reason}</p>}
      {!judging && !!key?.length && <details className="proposal-key">
        <summary><ChevronDown size={13}/>Anonymous proposal key</summary>
        <div>{key.map(item => <span key={item.label}><AgentMark id={item.providerId} size={14}/>
          {item.label} · {PROVIDER_META[item.providerId].shortLabel}</span>)}</div>
      </details>}
    </section> : ready > 0 && !busy && <button className="synthesize" onClick={() => onSynthesize(message.id)}>
      <Scale size={15}/>Synthesize with Judge</button>}
  </section>;
}

function elapsed(start: number) {
  return duration(Math.max(0, Date.now() - start));
}

// A quick read can start and finish between two paints. Keep the latest result
// visible while the agent prepares its answer, separate from any previous run.
function latestWork(steps: WorkStep[] | undefined, provider: ProviderId, start: number) {
  let last: WorkStep | undefined;
  for (const step of steps || []) {
    if (step.providerId !== provider || step.startedAt < start) continue;
    if (step.state === 'running' || !last || (last.state !== 'running' &&
      (step.finishedAt ?? step.startedAt) >= (last.finishedAt ?? last.startedAt))) last = step;
  }
  return last;
}

function WorkStatus({step}: {step?: WorkStep}) {
  if (!step) return null;
  const Icon = workIcons[step.kind];
  const active = step.state === 'running';
  const action = active || step.state === 'done' ? verbs[step.kind][active ? 0 : 1] : step.state + ' ·';
  const time = step.finishedAt ?? step.startedAt;
  const label = active ? elapsed(step.startedAt) : Date.now() - time < 1000 ? 'just now' : elapsed(time) + ' ago';
  return <div className={active ? 'agent-doing' : 'agent-last'}>
    <Icon size={14}/><span title={step.target}>{action} {step.target}</span>
    {step.detail && (active || (step.state === 'done' && step.detail !== 'Completed')) && <span>{step.detail}</span>}
    <time title={new Date(time).toLocaleTimeString()}>{label}</time>
  </div>;
}

interface AnswerProps {
  entry: CouncilEntry;
  steps?: WorkStep[];
  live?: string;
  startedAt?: number;
  enabled: boolean;
  busy: boolean;
  onFocus?: () => void;
  onRetry: () => void;
}

function AnswerCard({entry, steps, live, startedAt, enabled, busy, onFocus, onRetry}: AnswerProps) {
  const name = PROVIDER_META[entry.providerId].shortLabel;
  const done = entry.status === 'done';
  const error = entry.status === 'error';
  // Older stopped runs left unfinished entries marked pending in history.
  const stopped = entry.status === 'stopped' || (entry.status === 'pending' && !busy);
  const streaming = entry.status === 'pending' && busy;
  const retryHint = !enabled ? 'Enable ' + name + ' in Settings to retry.'
    : busy ? 'Retry will be available when the current run finishes.' : '';
  const blockedRead = entry.providerId === 'gemini' && entry.error?.includes('A file read was blocked.');
  const completedReads = blockedRead ? steps?.filter(s=>s.providerId === entry.providerId && s.kind === 'read' && s.state === 'done').length : 0;
  const recent = streaming && startedAt !== undefined ? latestWork(steps, entry.providerId, startedAt) : undefined;
  const current = recent?.state === 'running';
  const model = entry.model.replace(/\s*\(CLI\)$/i, '');
  const label = model && model !== 'default' ? model : entry.mode === 'cli' ? 'Local CLI' : 'API';
  const tokens = entry.tokens.input + entry.tokens.output;
  const feed = useRef<HTMLDivElement>(null);
  const [overflow, setOverflow] = useState(false);
  useEffect(() => {
    const el = feed.current;
    if (!el || !onFocus) return;
    function measure() {
      if (el) setOverflow(el.scrollHeight > el.clientHeight + 2);
    }
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    measure();
    if (streaming) el.scrollTop = el.scrollHeight;
    else el.scrollTop = 0;
    return () => observer.disconnect();
  }, [entry.content, live, streaming, !!onFocus, recent]);

  return <article className={'agent-answer ' + (error ? 'has-error' : stopped ? 'stopped' : streaming ? 'responding' : 'ready-answer')}
    data-agent={entry.providerId} aria-label={name + ' response'}>
    <header>
      <span className="answer-logo"><AgentMark id={entry.providerId} size={21}/></span>
      <div><b>{name}</b><small title={entry.model}>{label}</small></div>
      {streaming ? <Loader2 className="animate-spin" size={15}/> : done ?
        <CheckCircle2 className="answered" size={15}/> : stopped ? <CircleStop size={15}/> : <AlertCircle size={15}/>}
    </header>
    <div ref={feed} className={'answer-text' + (onFocus ? ' preview' : '')}>
      {done ? <MarkdownView text={entry.content}/> : error || stopped ?
        <><p>{stopped ? 'Stopped before a response arrived.' : entry.error || 'No answer received.'}</p>
          {!!completedReads && <p className="retry-hint">Activity shows {completedReads} completed {completedReads === 1 ? 'read' : 'reads'}. Retry Gemini to request a new answer.</p>}
          {retryHint && <p className="retry-hint">{retryHint}</p>}</> :
        <>{live && <div className={current ? 'agent-note' : 'stream-text'}><MarkdownView text={live}/></div>}
          {!live && !current && <p className="awaiting">{recent ? 'Waiting for an answer' : 'Waiting for response'}<i/></p>}
          <WorkStatus step={recent}/>
        </>}
    </div>
    {onFocus && overflow && <button className="read-full" onClick={onFocus}>Read full response</button>}
    <footer>
      {streaming ? <span className="answer-live"><i/>Live{startedAt ? ' · ' + elapsed(startedAt) : ''}</span> :
        error || stopped ? <button className="retry-agent" disabled={busy || !enabled} onClick={onRetry}
          title={retryHint || 'Retry ' + name}>
          <RotateCw size={13}/>Retry {name}</button> :
        <span title={tokens.toLocaleString() + ' tokens · $' + entry.costUsd.toFixed(4)}>
          {duration(entry.durationMs)}{tokens > 0 ? ' · ' + tokens.toLocaleString() + ' tokens' : ''}
        </span>}
      <div className="spacer"/>
      {done && <><CopyAnswer text={entry.content} label={'Copy ' + name + ' response'}/>
        <button className="answer-action" aria-label={'Retry ' + name} title={enabled ? 'Retry ' + name : 'Enable this agent to retry'}
          disabled={busy || !enabled} onClick={onRetry}><RotateCw size={14}/></button></>}
      {onFocus && <button className="answer-action" title={'Focus on ' + name} aria-label={'Focus on ' + name}
        onClick={onFocus}><Maximize2 size={13}/></button>}
    </footer>
  </article>;
}
