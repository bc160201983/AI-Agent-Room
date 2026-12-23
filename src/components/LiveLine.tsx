import { useEffect, useState } from 'react';
import { ChevronRight } from 'lucide-react';
import { PROVIDER_META } from '../../shared/pricing';
import type { LiveWork } from '../../shared/liveWork';
import { awaitingApproval } from '../../shared/workSteps';
import { duration } from '../activity';
import { AgentMark, Ring } from './Brand';

// Under the latest message while agents work: what is happening now and for how long. The arrow lists every agent.
// skew is how far the clock of the PC running the agents is ahead of this one's.
export function LiveLine({ lines, start, status, skew = 0 }: { lines: LiveWork[]; start: number; status: string; skew?: number }) {
  const [now, setNow] = useState(Date.now);
  const [open, setOpen] = useState(false);
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, []);
  const head = lines[0];
  if (!head) return null;
  const since = (time: number) => duration(Math.max(0, now + skew - time));
  const others = lines.length - 1;
  // One agent's request to run a command already shows under this line, so the line gives way to it.
  return <div className={'live-line' + (!others && head.text === awaitingApproval ? ' asking' : '')}>
    <button className="live-head" aria-expanded={open} aria-label={(open ? 'Hide' : 'Show') + ' what each agent is doing'} onClick={() => setOpen(!open)}>
      <span className="mark-tile"><AgentMark id={head.agent} size={16}/></span>
      <b>{PROVIDER_META[head.agent].shortLabel}</b>
      <span className="live-text" role="status">{head.text}</span>
      {others > 0 && <span className="live-more">+{others} agent{others === 1 ? '' : 's'}</span>}
      <Ring/><span className="live-time">{since(head.since)}</span>
      <ChevronRight size={14} className={'live-chevron' + (open ? ' open' : '')}/>
    </button>
    {open && <ul className="live-details" aria-label="What each agent is doing">
      {lines.map(line => {
        const name = PROVIDER_META[line.agent].shortLabel;
        return <li key={line.agent}><AgentMark id={line.agent} size={13}/><b>{name}</b><span title={line.text}>{line.text}</span><small>{since(line.since)}</small></li>;
      })}
      {/* The run's status, unless an agent's line already says it. */}
      <li className="live-total"><span>{lines.some(line => line.text === status) ? '' : status}</span><small>Working for {since(start)}</small></li>
    </ul>}
  </div>;
}
