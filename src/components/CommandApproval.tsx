import { useEffect, useState } from 'react';
import { Play } from 'lucide-react';
import type { CommandRequest } from '../../shared/types';
import { PROVIDER_META } from '../../shared/pricing';
import { commandSize, visibleCommand } from '../activity';
import { AgentMark } from './Brand';

interface Props {
  request: CommandRequest;
  onAnswer: (approved: boolean) => void;
  // Runs this command and every later one in the room without asking.
  onAlways?: () => void;
  // Where that choice is kept, for the button's tooltip.
  stream?: boolean;
}

export function CommandApproval({request, onAnswer, onAlways, stream}: Props) {
  // A double-click meant for the previous request must not approve this one.
  const [ready, setReady] = useState(false);
  const [answered, setAnswered] = useState(false);
  useEffect(() => {
    const timer = window.setTimeout(() => setReady(true), 600);
    return () => window.clearTimeout(timer);
  }, []);
  function answer(approved: boolean) {
    setAnswered(true);
    onAnswer(approved);
  }
  const size = commandSize(request.command);
  return <section className="command-approval" role="group" aria-labelledby={'ask-' + request.id}>
    <header id={'ask-' + request.id} role="status">
      <span className="mark-tile"><AgentMark id={request.providerId} size={16}/></span><p><b>{PROVIDER_META[request.providerId].shortLabel}</b> wants to run a command</p>
    </header>
    <pre tabIndex={0} aria-label="Command">{visibleCommand(request.command)}</pre>
    {size && <p className="command-size">{size}. Scroll to read all of it.</p>}
    <footer>
      <small title={request.cwd}>Runs in {request.cwd}</small>
      <button className="decline" disabled={answered} onClick={() => answer(false)}>Decline</button>
      {onAlways && <button className="decline always" disabled={!ready || answered}
        title={'Runs this command and every later one without asking, including ones that delete or publish. ' +
          (stream ? 'Sets this workstream to Full access. Change it beside the message box.' : 'Turn it off below the message box.')}
        onClick={() => { setAnswered(true); onAlways(); }}>Run all without asking</button>}
      <button className="approve" disabled={!ready || answered} onClick={() => answer(true)}><Play size={13}/>Run command</button>
    </footer>
  </section>;
}
