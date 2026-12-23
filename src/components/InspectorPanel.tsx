import React, { useState } from 'react';
import {
  X,
  Brain,
  Check,
  Coins,
  FileDiff,
  ListTodo,
  MessageCircleQuestion,
  Play,
  Plus,
  RotateCcw,
  Save,
  Send,
  Square,
  Terminal,
  Trash2,
} from 'lucide-react';
import {
  AppSettings,
  CostSummary,
  MemoryState,
  ProviderId,
  Room,
  WorkstreamTask,
} from '../../shared/types';
import { PROVIDER_IDS, PROVIDER_META } from '../../shared/pricing';
import { changeLabel, changeSize, proposalFolderIssue, readableDiff } from '../../shared/changes';
import { Tooltip } from './Tooltip';
import { SideChat } from './SideChat';
import { TasksPanel, TaskView } from './TasksPanel';
import { AgentMark } from './Brand';

export type InspectorTab = 'tasks' | 'side' | 'memory' | 'changes' | 'terminal' | 'costs';

interface InspectorPanelProps {
  tab: InspectorTab;
  setTab: (tab: InspectorTab)=>void;
  onClose: ()=>void;
  room: Room;
  settings: AppSettings;
  costs: CostSummary;
  terminalLog: string;
  terminalRunning: boolean;
  onUpdateMemory: (memory: MemoryState) => void;
  onExportMemory: () => void;
  onApplyDiff: (proposalId: string) => void;
  onRejectDiff: (proposalId: string) => void;
  onRefreshDiff: (proposalId: string) => void;
  onRevertDiff: (proposalId: string) => void;
  busy: boolean;
  onVerifyDiff: (proposalId: string) => void;
  onRunTerminal: (command: string) => void;
  onKillTerminal: () => void;
  onClearTerminal: () => void;
  onSendTerminalToRoom: (log: string) => void;
  onUpdateTestCommand: (cmd: string) => void;
  onResetCosts: () => void;
  onSaveSettings: (next: AppSettings) => void;
  // Only used in workstreams.
  working: boolean;
  asking: boolean;
  onShowTask: (task: WorkstreamTask) => void;
  onRetryTask: (task: WorkstreamTask) => void;
  onAsk: (question: string) => void;
  onStopAsk: () => void;
  // The side chat's unsent question, kept while the panel is closed.
  sideDraft: string;
  onSideDraft: (text: string) => void;
  team: AppSettings;
}

export const InspectorPanel: React.FC<InspectorPanelProps> = ({
  tab, setTab, onClose,
  room,
  settings,
  costs,
  terminalLog,
  terminalRunning,
  onUpdateMemory,
  onExportMemory,
  onApplyDiff,
  onRejectDiff,
  onRefreshDiff,
  onRevertDiff, busy, onVerifyDiff,
  onRunTerminal,
  onKillTerminal,
  onClearTerminal,
  onSendTerminalToRoom,
  onUpdateTestCommand,
  onResetCosts,
  onSaveSettings,
  working, asking, onShowTask, onRetryTask, onAsk, onStopAsk, sideDraft, onSideDraft, team,
}) => {
  const [taskView, setTaskView] = useState<TaskView>('list');
  const pendingCount = room.diffProposals.filter((p) => p.status === 'pending').length;

  return (
    <aside className={'inspector' + (room.workstream ? ' stream' : '')}>
      <div className="inspector-bar">
        {(
          [
            ...(room.workstream ? [{
              id: 'tasks',
              label: 'Tasks',
              icon: ListTodo,
              tipTitle: 'Tasks',
              tipDesc: 'What the orchestrator planned, what is being worked on and what is done.',
            }] as const : []),
            {
              id: 'side',
              label: 'Side chat',
              icon: MessageCircleQuestion,
              tipTitle: 'Side chat',
              tipDesc: room.workstream ? 'Ask the orchestrator about the work, or tell it what to change, without stopping it.'
                : 'Ask about this conversation without adding to it. Type /btw in the message box for the same thing.',
            },
            {
              id: 'memory',
              label: 'Memory',
              icon: Brain,
              tipTitle: 'Shared Memory Board',
              tipDesc:
                'The team shares your goal, pinned rules, failed attempts, decisions and summary.',
            },
            {
              id: 'changes',
              label: 'Changes',
              icon: FileDiff,
              badge: pendingCount,
              tipTitle: 'Code Changes & 1-Click Rollback',
              tipDesc:
                'Approve or reject pending file diffs proposed by models, or revert any applied edit back to its exact previous state.',
            },
            {
              id: 'terminal',
              label: 'Terminal',
              icon: Terminal,
              tipTitle: 'Integrated Build & Test Runner',
              tipDesc:
                'Run commands in your workspace folder. Repeated failures automatically summon teammates when Escalate is ON.',
            },
            {
              id: 'costs',
              label: 'Costs',
              icon: Coins,
              tipTitle: 'Spend Tracker & Fallback Order',
              tipDesc:
                'View token/USD usage per model, set estimated spend limits, and set automatic fallback priority on rate limits.',
            },
          ] as const
        ).map((t) => {
          const Icon = t.icon;
          const active = tab === t.id;
          return (
            <Tooltip
              key={t.id}
              title={t.tipTitle}
              description={t.tipDesc}
            >
              <button className="inspector-tab" aria-pressed={active} onClick={() => setTab(t.id)}>
                <Icon/><span>{t.label}</span>
                {'badge' in t && t.badge > 0 && <b>{t.badge}</b>}
              </button>
            </Tooltip>
          );
        })}
        <div className="inspector-title"><button className="icon-button" title="Close inspector" aria-label="Close inspector" onClick={onClose}><X/></button></div>
      </div>

      {tab === 'side' && <SideChat room={room} team={team} draft={sideDraft} asking={asking} onDraft={onSideDraft} onAsk={onAsk} onStop={onStopAsk}/>}
      <div className="inspector-body" hidden={tab === 'side'}>
        {tab === 'tasks' && room.workstream && <TasksPanel room={room} running={working} view={taskView} onView={setTaskView} onShow={onShowTask} onRetry={onRetryTask}/>}
        {tab === 'memory' && (
          <MemoryTab
            room={room}
            onUpdateMemory={onUpdateMemory}
            onExportMemory={onExportMemory}
          />
        )}
        {tab === 'changes' && (
          <ChangesTab
            room={room}
            onApplyDiff={onApplyDiff}
            onRejectDiff={onRejectDiff}
            onRevertDiff={onRevertDiff} busy={busy} onVerifyDiff={onVerifyDiff}
            onRefreshDiff={onRefreshDiff}
          />
        )}
        {tab === 'terminal' && (
          <TerminalTab
            blocked={!room.workspacePath || room.readOnlyWorkspace}
            command={room.testCommand}
            terminalLog={terminalLog}
            isRunning={terminalRunning}
            autoEscalate={settings.autoEscalateTerminal}
            autoRunAfterBuild={settings.autoRunTestAfterBuild}
            onToggleAutoRun={() =>
              onSaveSettings({
                ...settings,
                autoRunTestAfterBuild: !settings.autoRunTestAfterBuild,
              })
            }
            onChangeCommand={onUpdateTestCommand}
            onRun={onRunTerminal}
            onKill={onKillTerminal}
            onClear={onClearTerminal}
            onSendToRoom={() => onSendTerminalToRoom(terminalLog)}
          />
        )}
        {tab === 'costs' && (
          <CostsTab
            costs={costs}
            settings={settings}
            onResetCosts={onResetCosts}
            onSaveSettings={onSaveSettings}
          />
        )}
      </div>
    </aside>
  );
};

function BufferedText({value, onSave, rows, placeholder}: {value:string; onSave:(v:string)=>void; rows:number; placeholder?:string}) {
  const [draft, setDraft] = useState<string|null>(null);
  const latest = React.useRef(onSave);
  latest.current = onSave;
  const dirty = React.useRef<string|null>(null);
  const flush = React.useCallback(()=>{
    if (dirty.current !== null) {
      latest.current(dirty.current);
      dirty.current = null;
    }
  },[]);
  React.useEffect(()=>{
    const timer = window.setTimeout(flush, 350);
    return ()=>window.clearTimeout(timer);
  },[draft,flush]);
  React.useEffect(()=>{
    window.addEventListener('beforeunload', flush);
    return ()=>{flush(); window.removeEventListener('beforeunload',flush);};
  },[flush]);
  return <textarea rows={rows}
    value={draft ?? value} placeholder={placeholder}
    onChange={e=>{dirty.current=e.target.value;setDraft(e.target.value);}}
    onBlur={()=>{flush();setDraft(null);}}/>;
}

const MemoryTab: React.FC<{
  room: Room;
  onUpdateMemory: (memory: MemoryState) => void;
  onExportMemory: () => void;
}> = ({ room, onUpdateMemory, onExportMemory }) => {
  const mem = room.memory;
  return (
    <div className="panel-sections">
      <header>
        <p>Every agent here reads this.</p>
        {room.workspacePath && !room.readOnlyWorkspace && <Tooltip title="Export TASK_STATE.md"
          description="Saves this memory board to .ai-agent-room/TASK_STATE.md inside your project folder.">
          <button onClick={onExportMemory} className="btn small"><Save/>Save .md</button>
        </Tooltip>}
      </header>
      <section>
        <h3>Current goal</h3>
        <BufferedText rows={2} value={mem.goal} placeholder="What is the room solving right now?"
          onSave={goal=>onUpdateMemory({...mem,goal,updatedAt:Date.now()})}/>
      </section>
      {/* Rolling compacted brief */}
      {mem.rollingBrief && <section>
        <h3>Conversation summary
          <button onClick={() => onUpdateMemory({ ...mem, rollingBrief: '', updatedAt: Date.now() })}>Clear</button></h3>
        <BufferedText rows={4} value={mem.rollingBrief}
          onSave={rollingBrief=>onUpdateMemory({...mem,rollingBrief,updatedAt:Date.now()})}/>
      </section>}
      <MemoryList title="Pinned rules" hint="Kept across sprints" items={mem.invariants} button="Pin" placeholder="Add a rule"
        onChange={invariants=>onUpdateMemory({...mem,invariants,updatedAt:Date.now()})}/>
      <MemoryList title="Key decisions" items={mem.decisions} placeholder="Add a decision"
        onChange={decisions=>onUpdateMemory({...mem,decisions,updatedAt:Date.now()})}/>
      <MemoryList title="Failed attempts" hint="Rejected or didn’t work" items={mem.deadEnds} tone="failed" placeholder="Add what you tried"
        onChange={deadEnds=>onUpdateMemory({...mem,deadEnds,updatedAt:Date.now()})}/>
      <MemoryList title="Blockers" items={mem.blockers} tone="blocked" placeholder="Add a blocker"
        onChange={blockers=>onUpdateMemory({...mem,blockers,updatedAt:Date.now()})}/>
      <section>
        <h3>Files changed</h3>
        {mem.filesChanged.length === 0 ? <p>No files modified yet.</p>
          : <ul>{mem.filesChanged.map(f => <li key={f}><code>{f}</code></li>)}</ul>}
      </section>
    </div>
  );
};

// A list you can add to and remove from. Each one keeps its own unsaved text.
function MemoryList({ title, hint, items, placeholder, button = 'Add', tone, onChange }: {
  title: string; hint?: string; items: string[]; placeholder: string; button?: string; tone?: 'failed' | 'blocked'; onChange: (items: string[]) => void;
}) {
  const [draft, setDraft] = useState('');
  return <section className={tone}>
    <h3>{title}{hint && <small>{hint}</small>}</h3>
    {!!items.length && <ul>{items.map((item, i) => <li key={i}><span>{item}</span>
      <button aria-label={'Remove ' + item} title="Remove" onClick={() => onChange(items.filter((_, index) => index !== i))}><X size={13}/></button></li>)}</ul>}
    <form onSubmit={e => { e.preventDefault(); if (!draft.trim()) return; onChange([...items, draft.trim()]); setDraft(''); }}>
      <Plus size={15}/><input value={draft} onChange={e => setDraft(e.target.value)} placeholder={placeholder} aria-label={title}/>
      {!!draft.trim() && <button className="btn small">{button}</button>}
    </form>
  </section>;
}

export function ChangeSize({ added, removed }: { added: number; removed: number }) {
  return <span className="change-size" aria-label={added + ' lines added, ' + removed + ' removed'}>{added > 0 && <b>+{added}</b>}{removed > 0 && <em>−{removed}</em>}</span>;
}

const ChangesTab: React.FC<{
  room: Room;
  onApplyDiff: (proposalId: string) => void;
  onRejectDiff: (proposalId: string) => void;
  onRefreshDiff: (proposalId: string) => void;
  onRevertDiff: (proposalId: string) => void;
  busy: boolean;
  onVerifyDiff: (proposalId: string) => void;
}> = ({ room, onApplyDiff, onRejectDiff, onRevertDiff, onRefreshDiff, busy, onVerifyDiff }) => {
  if (room.diffProposals.length === 0) {
    return (
      <p className="panel-empty">
        No file edits yet.
        {room.readOnlyWorkspace
          ? ' The project is read only.'
          : ' Open a project and ask an agent to change a file.'}
      </p>
    );
  }

  return (
    <ul className="change-list">
      {room.diffProposals.map(p => {
        const folderIssue = proposalFolderIssue(room.workspacePath, p);
        return <li key={p.id}>
          <header>
            <code title={changeLabel(p)}>{changeLabel(p)}</code>
            <ChangeSize {...changeSize(p)}/>
            <span className={'change-status ' + p.status}>{p.status}</span>
          </header>
          <p>{PROVIDER_META[p.proposedBy].shortLabel}: {p.explanation}</p>
          {(p.status === 'applied' || p.reviewNote) && <p>{p.status === 'applied' ? 'Verification · '+(p.verification?.status || 'untested') : p.reviewNote}</p>}
          {p.status === 'applied' && p.verification?.reason && <p className="asks">{p.verification.reason}</p>}
          {p.status === 'applied' && p.verification?.command && <p>Last check · {p.verification.command} · {new Date(p.verification.timestamp).toLocaleString()}</p>}
          {folderIssue && <p className="asks">{folderIssue}</p>}
          <details><summary>View diff</summary><Diff text={readableDiff(p)}/></details>
          {(p.status === 'pending' || p.status === 'applied') && <footer>
            {p.status === 'pending' && <>
              <button className="btn primary small" onClick={() => onApplyDiff(p.id)} disabled={room.readOnlyWorkspace || !!folderIssue}>
                <Check/>{p.newContent === null ? 'Delete file' : 'Apply'}</button>
              <button className="btn small" onClick={() => onRejectDiff(p.id)}>Reject</button>
              <button className="btn quiet small" disabled={!!folderIssue} onClick={()=>onRefreshDiff(p.id)}>Refresh diff</button>
            </>}
            {p.status === 'applied' && <>
              <button className="btn small" disabled={busy || room.readOnlyWorkspace || !!folderIssue || !room.testCommand.trim()}
                onClick={() => onVerifyDiff(p.id)} title="Run the saved test command in this workspace">
                Verify · {room.testCommand || 'Set a command in Terminal'}</button>
              <button className="btn quiet small" onClick={() => onRevertDiff(p.id)} disabled={room.readOnlyWorkspace || !!folderIssue}>
                <RotateCcw/>Revert Change</button>
            </>}
          </footer>}
        </li>;
      })}
    </ul>
  );
};

// A diff with a coloured edge on each added and removed line.
export function Diff({ text }: { text: string }) {
  return <pre className="diff">{text.split('\n').map((line, i) => <span key={i} className={
    line.startsWith('+') && !line.startsWith('+++') ? 'added' : line.startsWith('-') && !line.startsWith('---') ? 'removed'
      : line.startsWith('@@') ? 'hunk' : undefined}>{line}</span>)}</pre>;
}

const TerminalTab: React.FC<{
  blocked: boolean;
  command: string;
  terminalLog: string;
  isRunning: boolean;
  autoEscalate: boolean;
  autoRunAfterBuild: boolean;
  onToggleAutoRun: () => void;
  onChangeCommand: (cmd: string) => void;
  onRun: (value: string) => void;
  onKill: () => void;
  onClear: () => void;
  onSendToRoom: () => void;
}> = ({
  blocked,
  command,
  terminalLog,
  isRunning,
  autoEscalate,
  autoRunAfterBuild,
  onToggleAutoRun,
  onChangeCommand,
  onRun,
  onKill,
  onClear,
  onSendToRoom,
}) => {
  const [draft, setDraft] = useState(command);
  const dirty = React.useRef(false);
  const latest = React.useRef(onChangeCommand);
  latest.current = onChangeCommand;
  React.useEffect(() => { if (!dirty.current) setDraft(command); }, [command]);
  const flush = React.useCallback(() => {
    if (dirty.current) {
      dirty.current = false;
      latest.current(draft);
    }
  }, [draft]);
  React.useEffect(() => {
    window.addEventListener('beforeunload', flush);
    return () => window.removeEventListener('beforeunload', flush);
  }, [flush]);
  return (
    <div className="terminal-panel">
      <label htmlFor="test-command">Build or test command</label>
      {blocked && <p className="asks">Open a project that agents can change to run commands.</p>}
      <div className="terminal-run">
        <input
          id="test-command"
          value={draft}
          onChange={e => { dirty.current = true; setDraft(e.target.value); }}
          onBlur={flush}
          onKeyDown={e => { if (e.key === 'Enter' && !blocked && !isRunning && draft.trim()) { flush(); onRun(draft); } }}
          placeholder="cargo test / npm test"
        />
        {isRunning ? <button className="btn" onClick={onKill}><Square fill="currentColor"/>Stop</button>
          : <button className="btn primary" onClick={() => onRun(draft)} disabled={blocked || !draft.trim()}><Play/>Run</button>}
      </div>
      <label className="switch-row">
        <span>Verify applied Pipeline changes before final review</span>
        <input type="checkbox" className="switch" disabled={blocked} checked={autoRunAfterBuild} onChange={onToggleAutoRun}/>
      </label>
      <p>{autoEscalate ? 'Repeated failures bring in the War Room. Change this in Settings.' : 'Repeated failures do not bring in the War Room. Change this in Settings.'}</p>
      <pre>{terminalLog || 'Run a build or test command to see its output here.'}</pre>
      <footer>
        <Tooltip title="Clear Terminal Log" description="Clears the displayed command output for this room." placement="top">
          <button className="btn quiet small" onClick={onClear}><Trash2/>Clear</button>
        </Tooltip>
        <Tooltip title="Send Output to AI Team"
          description="Pastes the latest terminal output directly into the chat so your models diagnose errors and propose a fix." placement="top">
          <button className="btn small" onClick={onSendToRoom} disabled={!terminalLog.trim()}><Send/>Send output to room</button>
        </Tooltip>
      </footer>
    </div>
  );
};

const CostsTab: React.FC<{
  costs: CostSummary;
  settings: AppSettings;
  onResetCosts: () => void;
  onSaveSettings: (next: AppSettings) => void;
}> = ({ costs, settings, onResetCosts, onSaveSettings }) => {
  const updateBudget = (field: 'sessionBudgetUsd' | 'taskBudgetUsd', val: string) => {
    const num = Math.max(0, Number(val) || 0);
    onSaveSettings({ ...settings, [field]: num });
  };

  const updatePriority = (id: ProviderId, val: number) => {
    onSaveSettings({
      ...settings,
      providers: {
        ...settings.providers,
        [id]: { ...settings.providers[id], fallbackPriority: val },
      },
    });
  };

  return (
    <div className="panel-sections costs-panel">
      <section className="cost-total">
        <div><p>Estimated spend since reset</p><strong>${costs.totalCostUsd.toFixed(4)}</strong></div>
        <button className="btn small" onClick={onResetCosts}>Reset Counter</button>
      </section>
      <section>
        <div className="caps">
        <label><span>Session cap ($)</span>
          <input type="number" step="0.5" min="0" value={settings.sessionBudgetUsd} onChange={(e) => updateBudget('sessionBudgetUsd', e.target.value)}/></label>
        <label><span>Cap for each task ($)</span>
          <input type="number" step="0.25" min="0" value={settings.taskBudgetUsd} onChange={(e) => updateBudget('taskBudgetUsd', e.target.value)}/></label>
        </div>
        <p>Set 0 for no cap. Requests reserve an estimate before they start. Actual charges may differ. Models without a listed price count at a high rate, so a cap may stop a run early. CLI usage is excluded.</p>
      </section>
      <section>
        <h3>Usage and fallback order</h3>
        <ul>{PROVIDER_IDS.map((id) => {
          const u = costs.byProvider[id];
          const cfg = settings.providers[id];
          return <li key={id}><AgentMark id={id} size={16}/>
            <div><b>{PROVIDER_META[id].shortLabel}</b> <small>{cfg.mode.toUpperCase()}</small>
              <p>{u.requests} requests, {(u.inputTokens + u.outputTokens).toLocaleString()} tokens, ${u.costUsd.toFixed(4)}</p></div>
            <label>Order<input type="number" min="1" max="9" value={cfg.fallbackPriority} aria-label={PROVIDER_META[id].shortLabel + ' fallback order'} title="Fallback order"
              onChange={(e) => updatePriority(id, Number(e.target.value) || 1)}/></label></li>;
        })}</ul>
      </section>
    </div>
  );
};
