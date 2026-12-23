import { useState } from 'react';
import { ListTodo, MessageCircleQuestion, Pause, Play } from 'lucide-react';
import type { Room } from '../../shared/types';
import { openTasks, taskState } from '../../shared/workstream';
import type { InspectorTab } from './InspectorPanel';
import { templateIcons } from './WorkstreamDialog';

interface Props {
  room: Room;
  busy: boolean;
  tab: InspectorTab | null;
  onPanel: (tab: InspectorTab | null) => void;
}

export function WorkstreamBar({ room, busy, tab, onPanel }: Props) {
  const [full, setFull] = useState(false);
  const { goal, template, tasks } = room.workstream!;
  const Icon = templateIcons[template] ?? templateIcons.general;
  const done = tasks.filter(t => t.status === 'done').length;
  const blocked = tasks.filter(t => t.status === 'blocked').length;
  const progress = tasks.length ? done + ' of ' + tasks.length + ' done' + (blocked ? ' · ' + blocked + ' blocked' : '') : busy ? 'Planning…' : 'No tasks yet';
  const toggle = (panel: InspectorTab) => onPanel(tab === panel ? null : panel);
  return <section className={'goal-bar' + (full ? ' full' : '')} aria-label="Workstream goal">
    <Icon size={17}/>
    <button className="goal-text" aria-expanded={full} title={full ? 'Show less' : 'Show the full goal'} onClick={() => setFull(!full)}>
      <b>Goal</b><span>{goal}</span></button>
    <button className={'goal-tasks' + (tab === 'tasks' ? ' lit' : '')} aria-pressed={tab === 'tasks'} title="Tasks" onClick={() => toggle('tasks')}>
      <ListTodo size={15}/>{progress}
      {tasks.length > 0 && <i aria-hidden="true">{tasks.map(t => <em key={t.id} className={taskState(t, busy)}/>)}</i>}
    </button>
    <button className={'goal-side' + (tab === 'side' ? ' lit' : '')} aria-pressed={tab === 'side'} title="Ask or tell the orchestrator, without stopping the work" onClick={() => toggle('side')}>
      <MessageCircleQuestion size={16}/><span>Side chat</span></button>
  </section>;
}

// Above the message box while a workstream with tasks left is not running.
export function StoppedLine({ room, onContinue }: { room: Room; onContinue: () => void }) {
  const { tasks } = room.workstream!;
  if (!openTasks(room).length) return null;
  return <section className="stopped-line" aria-label="Workstream stopped">
    <span className="mark-tile"><Pause size={14}/></span>
    <p><b>Stopped</b>{tasks.filter(t => t.status === 'done').length} of {tasks.length} tasks done. Continue picks up where it left off.</p>
    <button className="btn primary goal-continue" onClick={onContinue}><Play/>Continue</button>
  </section>;
}
