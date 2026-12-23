import { useCallback, useEffect, useRef, useState } from 'react';
import { ArrowUp, ChevronRight, Loader2, Menu, Monitor, PanelLeft, Play, Square } from 'lucide-react';
import type { AppSettings } from '../../shared/types';
import type { FullRoom } from '../../shared/phone';
import type { LinkedPc } from '../../shared/pcs';
import { liveWork, nextProgress, type LiveRun } from '../../shared/liveWork';
import { duration } from '../activity';
import { RoomTimeline } from './RoomTimeline';
import { CommandApproval } from './CommandApproval';

const api = window.agentRoom;
const clean = (err: unknown) => err instanceof Error ? err.message.replace(/^Error invoking remote method '[^']+': (Error: )?/, '') : String(err);
const nothing = () => undefined;

interface Props {
  pc: LinkedPc;
  roomId: string;
  team: AppSettings;
  showSidebar: boolean;
  toggleLeft: () => void;
}

// A room on another PC, shown with the same view as rooms here. That PC does the work; this one passes on
// messages, approvals, Stop and Continue, and hears about every change as it happens.
export function RemoteRoom({ pc, roomId, team, showSidebar, toggleLeft }: Props) {
  const [data, setData] = useState<FullRoom | null>(null);
  const [run, setRun] = useState<LiveRun | undefined>();
  const [skew, setSkew] = useState(0);
  const [problem, setProblem] = useState('');
  const [text, setText] = useState('');
  const [sending, setSending] = useState(false);
  const [now, setNow] = useState(Date.now);
  const asked = useRef(0);
  const online = pc.state === 'online';

  const load = useCallback(() => {
    const ask = ++asked.current;
    void api.pcs.room(pc.id, roomId).then(next => {
      if (ask !== asked.current) return;
      setData(next);
      setRun(next.run);
      setSkew(next.clock - Date.now());
      setProblem('');
    }, err => { if (ask === asked.current) setProblem(clean(err)); });
  }, [pc.id, roomId]);

  useEffect(() => { setData(null); setText(''); load(); }, [load]);
  // Catch up when the other PC comes back.
  useEffect(() => { if (online) load(); }, [online, load]);
  useEffect(() => {
    let wait: ReturnType<typeof setTimeout> | undefined;
    const off = api.pcs.onEvent(event => {
      if (event.type === 'pcs' || event.pcId !== pc.id || event.roomId !== roomId) return;
      if (event.type === 'stream') {
        setRun(prev => prev && nextProgress(prev, event.event, Date.now() + skew));
        return;
      }
      clearTimeout(wait);
      wait = setTimeout(load, 150);
    });
    return () => { off(); clearTimeout(wait); };
  }, [pc.id, roomId, load, skew]);
  const busy = !!data?.busy;
  useEffect(() => {
    if (!busy) return;
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [busy]);

  const act = (work: Promise<unknown>) => void work.then(load, err => setProblem(clean(err)));
  const send = () => {
    const message = text.trim();
    if (!message || sending) return;
    setSending(true);
    // While agents work there, the message goes to them at their next step, as Send now does here.
    void api.pcs.send(pc.id, roomId, message, busy).then(() => { setText(''); setProblem(''); load(); }, err => setProblem(clean(err)))
      .finally(() => setSending(false));
  };
  const carryOn = () => act(api.pcs.carryOn(pc.id, roomId));
  const room = data?.room;
  const command = data?.commands[0];
  const tasks = room?.workstream?.tasks ?? [];
  const elapsed = run ? duration(Math.max(0, now + skew - run.start)) : '';

  return <>
    <header className="room-header">
      <button className="icon-button" onClick={toggleLeft} aria-label="Toggle sidebar" title="Toggle sidebar">{showSidebar ? <PanelLeft/> : <Menu/>}</button>
      <span className="bar-divider"/>
      <strong title={room?.name}>{room?.name ?? pc.rooms.find(r => r.id === roomId)?.name ?? 'Room'}</strong>
      <ChevronRight className="crumb" size={14}/>
      <span className="header-folder remote-pc" title={pc.name + ' · ' + pc.address}><Monitor size={16}/><span>{pc.name}</span></span>
      {!!tasks.length && <span className="remote-tasks">{tasks.filter(t => t.status === 'done').length} of {tasks.length} tasks done</span>}
      <div className="spacer"/>
      <span className={'remote-state ' + pc.state} role="status">{online ? 'Connected' : pc.state === 'connecting' ? 'Connecting…' : 'Not connected'}</span>
    </header>
    {(!online || problem) && <div className="notice" role="alert">
      <span>{!online ? (pc.error ?? 'Can\'t reach ' + pc.name + '.') + (pc.state === 'offline' ? ' Trying again. What you see here may be out of date.' : '') : problem}</span>
    </div>}
    {data && data.earlier > 0 && <div className="notice remote-earlier" role="note"><span>{data.earlier} earlier messages are only on {pc.name}.</span></div>}
    {room ? <RoomTimeline key={'remote-' + pc.id + '-' + roomId} room={room} settings={team} isRunning={busy} run={run}
      live={liveWork(room, run, data!.commands)} remote={pc.name} clockSkew={skew}
      onSecondOpinion={nothing} onHandOff={nothing} onTriggerWarRoom={nothing} onSynthesizeCouncil={nothing} onRetryCouncilEntry={nothing}
      onApplyDiff={nothing} onRejectDiff={nothing} onRefreshDiff={nothing} onRevertDiff={nothing} onApplyAll={nothing} onContinue={carryOn}/>
      : <div className="thread remote-loading">{!problem && online && <span role="status"><Loader2 size={16} className="animate-spin"/>Opening the room on {pc.name}…</span>}</div>}
    {command && online && <CommandApproval key={command.id} request={command} stream={!!room?.workstream}
      onAnswer={approved => act(api.pcs.answer(pc.id, command.id, approved))}/>}
    {room && <div className="dock">
      <div className="prompt-box">
        <textarea aria-label="Message" value={text} rows={1} disabled={!online}
          placeholder={busy ? 'Tell the agents at work. They read it at their next step.' : 'Message ' + room.name + ' on ' + pc.name}
          onChange={e => setText(e.target.value)}
          onKeyDown={e => {
            if (e.key === 'Enter' && !e.shiftKey && !e.altKey) { e.preventDefault(); send(); }
            if (e.key === 'Escape' && busy) { e.preventDefault(); act(api.pcs.stop(pc.id, roomId)); }
          }}/>
        <div className="prompt-tools">
          <div className="spacer"/>
          {!busy && !!room.workstream && tasks.some(t => t.status !== 'done') &&
            <button className="send queue-send" title={'Continue on ' + pc.name} aria-label="Continue" disabled={!online} onClick={carryOn}><Play size={16}/></button>}
          {busy && <button className="send stop" title="Stop · Esc" aria-label="Stop run" disabled={!online} onClick={() => act(api.pcs.stop(pc.id, roomId))}><Square size={14} fill="currentColor"/></button>}
          <button className="send" disabled={!online || !text.trim() || sending} title={busy ? 'Send now · Enter' : 'Send · Enter'} aria-label={busy ? 'Send now' : 'Send'} onClick={send}>
            {sending ? <Loader2 size={18} className="animate-spin"/> : <ArrowUp size={20} strokeWidth={2.4}/>}</button>
        </div>
      </div>
      <div className="route-line">
        {busy ? <span className="working activity" role="status"><Loader2 size={13} className="animate-spin"/>{run?.status ?? 'Working'}{elapsed && ' · ' + elapsed}</span>
          : <span>Runs on {pc.name}</span>}
        <small>{busy ? <><kbd>Esc</kbd> to stop</> : <><kbd>Enter</kbd> to send · <kbd>Shift</kbd> + <kbd>Enter</kbd> for a new line</>}</small>
      </div>
    </div>}
  </>;
}
