import { KeyboardEvent, useEffect, useRef } from 'react';
import { ArrowUp, Loader2, MessageCircleQuestion, Square } from 'lucide-react';
import type { AppSettings, Room } from '../../shared/types';
import { PROVIDER_META } from '../../shared/pricing';
import { orderedTeam } from '../../shared/team';
import { modelName } from '../../shared/workstream';
import { AgentMark } from './Brand';
import { MarkdownView } from './MarkdownView';

const ideas = ['What has changed so far?', 'What is left to do?', 'Is anything stuck or risky?'];
const passedText = { read: 'Passed to the orchestrator', started: 'Sent to the orchestrator. It started the work' };
const roomIdeas = ['Summarize this conversation', 'What is left to do?', 'Is anything risky in these changes?'];

interface Props {
  room: Room;
  // Connected agents. An ordinary room asks its lead, or the first connected agent.
  team: AppSettings;
  draft: string;
  asking: boolean;
  onDraft: (text: string) => void;
  onAsk: (question: string) => void;
  onStop: () => void;
}

export function SideChat({ room, team, draft, asking, onDraft, onAsk, onStop }: Props) {
  const list = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const stream = room.workstream;
  const side = stream?.side ?? room.side ?? [];
  const lead = team.providers[room.leadProvider]?.enabled ? room.leadProvider : orderedTeam(team)[0]?.id;
  const agent = stream ? { providerId: stream.orchestrator.providerId, label: modelName(stream.orchestrator) }
    : lead && { providerId: lead, label: PROVIDER_META[lead].shortLabel };
  useEffect(() => { list.current!.scrollTop = list.current!.scrollHeight; }, [side.length, asking]);
  useEffect(() => input.current!.focus(), []);
  function ask(text: string) {
    if (asking || !text.trim()) return;
    onAsk(text.trim());
    onDraft('');
  }
  function onKeyDown(event: KeyboardEvent) {
    if (event.nativeEvent.isComposing || event.keyCode === 229 || event.key !== 'Enter' || event.shiftKey) return;
    event.preventDefault();
    if (!event.repeat) ask(draft);
  }
  return <section className="side-chat" aria-label="Side chat">
    <div className="side-messages" ref={list} role="log" aria-live="polite">
      {!side.length && !asking && <div className="side-empty"><MessageCircleQuestion size={24}/>
        <b>{stream ? 'Ask the orchestrator' : 'Ask on the side'}</b>
        <p>{stream ? 'Ask about this work, or tell the orchestrator what to change. Questions are answered here. Instructions go to the orchestrator, which acts on them at its next step.'
          : 'Ask about this conversation without adding to it. Nothing here changes files. You can also type /btw in the message box.'}</p>
        {(stream ? ideas : roomIdeas).map(text => <button key={text} onClick={() => ask(text)}>{text}</button>)}
      </div>}
      {side.map(message => message.role === 'user' ? <p key={message.id} className="side-question">{message.content}
        {message.passed && <small>{passedText[message.passed]}</small>}</p>
        : <div key={message.id} className="side-answer"><MarkdownView text={message.content}/></div>)}
      {asking && <p className="side-waiting" role="status"><Loader2 size={13} className="animate-spin"/>Looking…</p>}
    </div>
    <div className="side-box">
      <textarea ref={input} rows={1} aria-label="Side chat question" placeholder={stream ? 'Ask or tell the orchestrator…' : 'Ask about this conversation…'} value={draft} onChange={e => onDraft(e.target.value)} onKeyDown={onKeyDown}/>
      <div>{agent ? <><AgentMark id={agent.providerId} size={15}/><small title={agent.label}>{agent.label}</small></> : <small>Connect an agent first</small>}
        {asking ? <button className="send stop" title="Stop the answer" aria-label="Stop side chat answer" onClick={onStop}><Square size={12} fill="currentColor"/></button>
          : <button className="send" disabled={!draft.trim() || !agent} title="Ask · Enter" aria-label="Ask" onClick={() => ask(draft)}><ArrowUp size={17} strokeWidth={2.4}/></button>}
      </div>
    </div>
  </section>;
}
