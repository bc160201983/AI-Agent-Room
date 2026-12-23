import { useState } from 'react';
import { ListTodo, MessageCircleQuestion, Play } from 'lucide-react';
import type { Room } from '../../shared/types';
import { openTasks, taskState } from '../../shared/workstream';
import type { InspectorTab } from './InspectorPanel';
import { templateIcons } from './WorkstreamDialog';

interface Props {
  room: Room;
  busy: boolean;
  tab: InspectorTab | null;
  onPanel: (tab: InspectorTab | null) => void;
  onContinue: () => void;
}

export function WorkstreamBar({ room, busy, tab, onPanel, onContinue }: Props) {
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
    <button className={'goal-side' + (tab === 'side' ? ' lit' : '')} aria-pressed={tab === 'side'} title="Ask about the work without interrupting it" onClick={() => toggle('side')}>
      <MessageCircleQuestion size={16}/><span>Side chat</span></button>
    {!busy && openTasks(room).length > 0 && <button className="goal-continue" onClick={onContinue}><Play size={13}/>Continue</button>}
  </section>;
}
