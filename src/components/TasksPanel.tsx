import { useState } from 'react';
import { ListFilter, MessageSquareText, RotateCcw, Search, X } from 'lucide-react';
import type { Room, WorkstreamTask } from '../../shared/types';
import { modelName, taskName, taskState, workstreamStats } from '../../shared/workstream';
import { duration } from '../activity';
import { MarkdownView } from './MarkdownView';
import { AgentMark } from './Brand';
import { PROVIDER_META } from '../../shared/pricing';
import { Menu, MenuItem } from './Menu';

export type TaskView = 'list' | 'board' | 'insights';
type State = WorkstreamTask['status'];

const states: { id: State; title: string }[] = [
  { id: 'doing', title: 'In progress' }, { id: 'blocked', title: 'Blocked' }, { id: 'todo', title: 'To do' }, { id: 'done', title: 'Done' },
];
const boardOrder: State[] = ['todo', 'doing', 'blocked', 'done'];
const views = [
  { id: 'list', title: 'List' }, { id: 'board', title: 'Board' }, { id: 'insights', title: 'Insights' },
] as const;

// An empty circle to do, half full in progress, three quarters and amber when blocked, a check when done.
function StateIcon({ state }: { state: State }) {
  return <svg width="16" height="16" viewBox="0 0 16 16" fill="none" className={'task-state ' + state} aria-hidden>
    <circle cx="8" cy="8" r="6.6" stroke="currentColor" strokeWidth="1.5"/>
    {state === 'doing' && <path d="M8 3.6a4.4 4.4 0 0 1 0 8.8Z" fill="currentColor"/>}
    {state === 'blocked' && <path d="M8 3.6A4.4 4.4 0 1 1 3.6 8H8Z" fill="currentColor"/>}
    {state === 'done' && <path d="m5.2 8.2 2 2 3.6-4" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round"/>}
  </svg>;
}

// The goal, and how many of its tasks are done.
function Goal({ goal, done, total }: { goal: string; done: number; total: number }) {
  const [full, setFull] = useState(false);
  return <div className="task-goal">
    <span className="task-progress" role="img" aria-label={done + ' of ' + total + ' tasks done'}>
      <svg width="42" height="42" viewBox="0 0 42 42" fill="none" aria-hidden>
        <circle cx="21" cy="21" r="19" stroke="#2a2a2f" strokeWidth="2.5"/>
        {done > 0 && <circle cx="21" cy="21" r="19" stroke="#f2f2f4" strokeWidth="2.5" strokeLinecap="round" pathLength="100"
          strokeDasharray={done / total * 100 + ' 100'} transform="rotate(-90 21 21)"/>}
      </svg>{done}/{total}</span>
    <button aria-expanded={full} title={full ? 'Show less' : 'Show the full goal'} onClick={() => setFull(!full)}><small>Goal</small><span>{goal}</span></button>
  </div>;
}

const shortDate = (time: number) => new Date(time).toLocaleDateString(undefined, { month: 'short', day: 'numeric' });
const money = (value: number) => '$' + (value >= 1 ? value.toFixed(2) : value.toFixed(3));

interface Props {
  room: Room;
  running: boolean;
  view: TaskView;
  onView: (view: TaskView) => void;
  onShow: (task: WorkstreamTask) => void;
  onRetry: (task: WorkstreamTask) => void;
}

export function TasksPanel({ room, running, view, onView, onShow, onRetry }: Props) {
  const [query, setQuery] = useState('');
  const [filter, setFilter] = useState<State | 'all'>('all');
  const [open, setOpen] = useState('');
  const { tasks } = room.workstream!;
  const wanted = query.trim().toLowerCase();
  const shown = tasks.filter(t => (filter === 'all' || taskState(t, running) === filter)
    && [taskName(t), t.title, t.details].some(text => text.toLowerCase().includes(wanted)));
  const inState = (state: State) => shown.filter(t => taskState(t, running) === state);
  // Only tasks the agent has worked on have something to show in the chat.
  const started = new Set(room.messages.map(m => m.workstream?.by === 'agent' ? m.workstream.taskId : ''));

  // Whether the task's work passed its check and went in.
  const gateText = (task: WorkstreamTask) => !task.gate ? ''
    : task.gate.outcome === 'empty' ? 'No files changed'
    : task.gate.outcome === 'out' ? (task.gate.check === 'failed' ? 'Check failed · not merged' : 'Not merged')
    : task.gate.check === 'failed' ? 'Check failed' : task.gate.check === 'passed' ? 'Check passed · in' : 'Merged';
  const detail = (task: WorkstreamTask) => <div className="task-detail">
    {(task.agent || task.gate) && <p className="task-gate">
      {task.agent && <span><AgentMark id={task.agent} size={13}/>{PROVIDER_META[task.agent].shortLabel}</span>}
      {task.gate && <em className={task.gate.outcome === 'out' || task.gate.check === 'failed' ? 'failed' : ''} title={task.gate.detail}>{gateText(task)}</em>}
    </p>}
    {task.details && <p>{task.details}</p>}
    {task.result && <><b>{task.status === 'blocked' ? 'Why it stopped' : 'Result'}</b><MarkdownView text={task.result}/></>}
    {!task.details && !task.result && <p>No details yet.</p>}
    <footer>
      {task.costUsd > 0 && <small>{money(task.costUsd)}</small>}
      {task.startedAt && task.finishedAt && <small>{duration(task.finishedAt - task.startedAt)}</small>}
      <small>{shortDate(task.finishedAt ?? task.startedAt ?? task.createdAt)}</small>
      {started.has(task.id) && <button onClick={() => onShow(task)}><MessageSquareText size={13}/>Show in chat</button>}
      {!running && (task.status === 'blocked' || task.status === 'done') && <button onClick={() => onRetry(task)}><RotateCcw size={13}/>Run again</button>}
    </footer>
  </div>;

  return <section className="tasks-panel" aria-label="Tasks">
    <Goal goal={room.workstream!.goal} done={tasks.filter(t => t.status === 'done').length} total={tasks.length}/>
    <div className="task-bar">
    <div className="task-views" role="group" aria-label="View">
      {views.map(v => <button key={v.id} aria-pressed={view === v.id} onClick={() => onView(v.id)}>{v.title}</button>)}
    </div>
    {view !== 'insights' && <div className="task-tools">
      <label className={query ? 'open' : undefined} title="Search tasks"><Search size={15}/><input value={query} placeholder="Search tasks" aria-label="Search tasks" onChange={e => setQuery(e.target.value)}/>
        {query && <button aria-label="Clear search" onClick={() => setQuery('')}><X size={13}/></button>}</label>
      <Menu id="task-filter" align="right" className={'task-filter' + (filter === 'all' ? '' : ' lit')} label="Filter tasks"
        trigger={<><ListFilter size={15}/>{filter !== 'all' && states.find(s => s.id === filter)!.title}</>}>
        <MenuItem label="All tasks" checked={filter === 'all'} onSelect={() => setFilter('all')}/>
        {states.map(s => <MenuItem key={s.id} icon={<StateIcon state={s.id}/>} label={s.title} checked={filter === s.id} onSelect={() => setFilter(s.id)}/>)}
      </Menu>
    </div>}
    </div>
    {view === 'insights' ? <Insights room={room} running={running}/>
      : !tasks.length ? <p className="panel-empty">{running ? 'The orchestrator is looking at the project. Tasks appear here once it has a plan.' : 'No tasks yet. Send a message to start the work.'}</p>
      : !shown.length ? <p className="panel-empty">No tasks match. <button onClick={() => { setQuery(''); setFilter('all'); }}>Show all tasks</button></p>
      : view === 'list' ? <div className="task-list">
        {states.map(({ id, title }) => inState(id).length > 0 && <section key={id} aria-label={title}>
          <h3>{title}<span>{inState(id).length}</span></h3>
          {inState(id).map(task => <div key={task.id} className="task-item">
            <button className="task-row" aria-expanded={open === task.id} onClick={() => setOpen(open === task.id ? '' : task.id)}>
              <StateIcon state={id}/><span title={task.title}>{task.title}</span>
              <code>{taskName(task)}</code>{task.agent && <AgentMark id={task.agent} size={14}/>}</button>
            {open === task.id && detail(task)}
          </div>)}
        </section>)}
      </div>
      : <div className="task-board">
        {boardOrder.map(id => (id !== 'blocked' || inState(id).length > 0) && <section key={id} className={id} aria-label={states.find(s => s.id === id)!.title}>
          <h3><StateIcon state={id}/>{states.find(s => s.id === id)!.title}<span>{inState(id).length}</span></h3>
          {inState(id).map(task => <div key={task.id} className="task-card">
            <button aria-expanded={open === task.id} onClick={() => setOpen(open === task.id ? '' : task.id)}><span><code>{taskName(task)}</code>{task.agent && <AgentMark id={task.agent} size={14}/>}</span>{task.title}</button>
            {open === task.id && detail(task)}
          </div>)}
        </section>)}
      </div>}
  </section>;
}

function Insights({ room, running }: { room: Room; running: boolean }) {
  const stats = workstreamStats(room, running);
  const { total } = stats;
  const most = Math.max(...stats.byTask.map(t => t.costUsd), 0);
  return <div className="insights">
    <dl className="insight-tiles">
      <div><dt>Tasks done</dt><dd>{stats.counts.done}<small> of {total}</small></dd></div>
      <div><dt>Estimated cost</dt><dd>{money(stats.costUsd)}</dd></div>
      <div><dt>Time working</dt><dd>{duration(stats.workMs)}</dd></div>
      <div><dt>Files changed</dt><dd>{stats.files}</dd></div>
    </dl>
    {total > 0 && <section><h3>Progress</h3>
      <div className="insight-bar" aria-hidden="true">{(['done', 'doing', 'blocked', 'todo'] as const).map(id => stats.counts[id] > 0 &&
        <i key={id} className={id} style={{ flexGrow: stats.counts[id] }} title={states.find(s => s.id === id)!.title + ': ' + stats.counts[id]}/>)}</div>
      <ul className="insight-key">{(['done', 'doing', 'blocked', 'todo'] as const).map(id => <li key={id}><i className={id}/>{states.find(s => s.id === id)!.title}<b>{stats.counts[id]}</b></li>)}</ul>
    </section>}
    {most > 0 && <section><h3>Estimated cost by task</h3>
      <ul className="insight-costs">{stats.byTask.map(task => <li key={task.id} title={taskName(task) + ' · ' + task.title + ' · ' + money(task.costUsd)}>
        <span>{task.title}</span><b>{money(task.costUsd)}</b>
        <i style={{ width: Math.max(1, task.costUsd / most * 100) + '%' }}/></li>)}</ul>
    </section>}
    <section><h3>By role</h3>
      <table><thead><tr><th>Role</th><th>Time</th><th>Cost</th></tr></thead>
        <tbody>{stats.byRole.map(role => <tr key={role.title}><th scope="row">{role.title}<small>{modelName(role.choice)}</small></th>
          <td>{duration(role.workMs)}</td><td>{money(role.costUsd)}</td></tr>)}</tbody></table>
    </section>
    <p className="insight-note">Costs are estimates and leave out the side chat. Time includes waiting for your approval.</p>
  </div>;
}
