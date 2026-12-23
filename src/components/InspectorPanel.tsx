import React, { useState } from 'react';
import {
  X,
  Ban,
  Brain,
  Check,
  Coins,
  FileDiff,
  ListTodo,
  MessageCircleQuestion,
  Pin,
  Play,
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
    <aside className={(room.workstream ? 'stream ' : '') + "inspector w-[360px] shrink-0 bg-[#0c121e] border-l border-slate-800/80 flex flex-col h-full"}>
      <div className="inspector-title">Inspector<button className="icon-button" title="Close inspector" onClick={onClose}><X/></button></div>
      {/* Tab Bar */}
      <div className="h-14 px-2 border-b border-slate-800/80 flex items-center gap-1">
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
              tipDesc: room.workstream ? 'Ask the orchestrator about the work without interrupting it.'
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
              wrapperClassName="flex-1 flex"
            >
              <button
                onClick={() => setTab(t.id)}
                className={`w-full flex flex-col items-center justify-center gap-1 py-1 px-1 rounded-lg text-xs font-medium transition-colors ${
                  active
                    ? 'bg-slate-800 text-white'
                    : 'text-slate-400 hover:text-slate-200 hover:bg-slate-800/40'
                }`}
              >
                <Icon className="w-3.5 h-3.5" />
                <span>{t.label}</span>
                {'badge' in t && t.badge > 0 && (
                  <span className="px-1.5 rounded-full bg-blue-500/25 text-blue-300 text-[10px]">
                    {t.badge}
                  </span>
                )}
              </button>
            </Tooltip>
          );
        })}
      </div>

      {tab === 'side' && <SideChat room={room} team={team} draft={sideDraft} asking={asking} onDraft={onSideDraft} onAsk={onAsk} onStop={onStopAsk}/>}
      <div className="flex-1 overflow-y-auto p-3" hidden={tab === 'side'}>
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
  return <textarea className="w-full rounded-lg bg-[#080c14] border border-slate-800 p-2 text-slate-200" rows={rows}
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
  const [newInvariant, setNewInvariant] = useState('');
  const [newDeadEnd, setNewDeadEnd] = useState('');
  const [newDecision, setNewDecision] = useState('');
  const [newBlocker, setNewBlocker] = useState('');

  return (
    <div className="space-y-4 text-xs">
      <div className="flex items-center justify-between">
        <span className="text-slate-400">Shared memory</span>
        {room.workspacePath && !room.readOnlyWorkspace && (
          <Tooltip
            title="Export TASK_STATE.md"
            description="Saves this memory board to .ai-agent-room/TASK_STATE.md inside your project folder."
          >
            <button
              onClick={onExportMemory}
              className="inline-flex items-center gap-1 px-2 py-1 rounded bg-slate-800 hover:bg-slate-700 text-slate-200"
            >
              <Save className="w-3 h-3" />
              <span>Save .md</span>
            </button>
          </Tooltip>
        )}
      </div>

      {/* Pinned Architectural Invariants */}
      <div className="rounded-xl border border-blue-500/25 bg-blue-500/5 p-2.5 space-y-2">
        <div className="flex items-center gap-1.5 text-blue-300 font-semibold">
          <Pin className="w-3.5 h-3.5" />
          <span>Pinned rules · Kept across sprints</span>
        </div>
        <div className="space-y-1">
          {mem.invariants.map((inv, i) => (
            <div
              key={i}
              className="flex items-center justify-between gap-2 px-2 py-1.5 rounded bg-[#080c14] border border-blue-500/20 text-blue-100"
            >
              <span>{inv}</span>
              <button
                onClick={() =>
                  onUpdateMemory({
                    ...mem,
                    invariants: mem.invariants.filter((_, idx) => idx !== i),
                    updatedAt: Date.now(),
                  })
                }
                className="text-slate-500 hover:text-red-400"
              >
                ×
              </button>
            </div>
          ))}
        </div>
        <div className="flex gap-1">
          <input
            value={newInvariant}
            onChange={(e) => setNewInvariant(e.target.value)}
            placeholder="e.g. Keep the public API unchanged"
            className="flex-1 rounded bg-[#080c14] border border-slate-800 px-2 py-1 text-slate-200"
          />
          <button
            onClick={() => {
              if (!newInvariant.trim()) return;
              onUpdateMemory({
                ...mem,
                invariants: [...mem.invariants, newInvariant.trim()],
                updatedAt: Date.now(),
              });
              setNewInvariant('');
            }}
            className="px-2 py-1 rounded bg-blue-600/30 hover:bg-blue-600/40 text-blue-200"
          >
            Pin
          </button>
        </div>
      </div>

      {/* Dead-Ends Already Tried */}
      <div className="rounded-xl border border-red-500/25 bg-red-500/5 p-2.5 space-y-2">
        <div className="flex items-center gap-1.5 text-red-300 font-semibold">
          <Ban className="w-3.5 h-3.5" />
          <span>Failed attempts</span>
        </div>
        <div className="space-y-1">
          {mem.deadEnds.length === 0 ? (
            <div className="text-[11px] text-slate-500">
              Rejected changes and unsuccessful fixes appear here.
            </div>
          ) : (
            mem.deadEnds.map((de, i) => (
              <div
                key={i}
                className="flex items-center justify-between gap-2 px-2 py-1.5 rounded bg-[#080c14] border border-red-500/20 text-red-200/90"
              >
                <span className="line-through decoration-red-400/50">{de}</span>
                <button
                  onClick={() =>
                    onUpdateMemory({
                      ...mem,
                      deadEnds: mem.deadEnds.filter((_, idx) => idx !== i),
                      updatedAt: Date.now(),
                    })
                  }
                  className="text-red-300 hover:text-white"
                >
                  ×
                </button>
              </div>
            ))
          )}
        </div>
        <div className="flex gap-1">
          <input
            value={newDeadEnd}
            onChange={(e) => setNewDeadEnd(e.target.value)}
            placeholder="What have you tried?"
            className="flex-1 rounded bg-[#080c14] border border-slate-800 px-2 py-1 text-slate-200"
          />
          <button
            onClick={() => {
              if (!newDeadEnd.trim()) return;
              onUpdateMemory({
                ...mem,
                deadEnds: [...mem.deadEnds, newDeadEnd.trim()],
                updatedAt: Date.now(),
              });
              setNewDeadEnd('');
            }}
            className="px-2 py-1 rounded bg-slate-800 hover:bg-slate-700 text-slate-200"
          >
            Add
          </button>
        </div>
      </div>

      {/* Goal */}
      <div>
        <label className="block text-slate-400 mb-1 font-medium">Current Goal</label>
        <BufferedText rows={2} value={mem.goal} placeholder="What is the room solving right now?"
          onSave={goal=>onUpdateMemory({...mem,goal,updatedAt:Date.now()})}/>
      </div>

      {/* Rolling Compacted Brief */}
      {mem.rollingBrief && (
        <div>
          <div className="flex items-center justify-between mb-1">
            <label className="text-slate-400 font-medium">Conversation summary</label>
            <button
              onClick={() => onUpdateMemory({ ...mem, rollingBrief: '', updatedAt: Date.now() })}
              className="text-[10px] text-slate-500 hover:text-red-300"
            >
              Clear Brief
            </button>
          </div>
          <BufferedText rows={4} value={mem.rollingBrief}
            onSave={rollingBrief=>onUpdateMemory({...mem,rollingBrief,updatedAt:Date.now()})}/>
        </div>
      )}

      {/* Decisions */}
      <div>
        <label className="block text-slate-400 mb-1 font-medium">Key Decisions</label>
        <div className="space-y-1 mb-1.5">
          {mem.decisions.map((d, i) => (
            <div
              key={i}
              className="flex items-center justify-between gap-2 px-2 py-1.5 rounded bg-[#080c14] border border-slate-800"
            >
              <span className="text-slate-200">{d}</span>
              <button
                onClick={() =>
                  onUpdateMemory({
                    ...mem,
                    decisions: mem.decisions.filter((_, idx) => idx !== i),
                    updatedAt: Date.now(),
                  })
                }
                className="text-slate-500 hover:text-red-400"
              >
                ×
              </button>
            </div>
          ))}
        </div>
        <div className="flex gap-1">
          <input
            value={newDecision}
            onChange={(e) => setNewDecision(e.target.value)}
            placeholder="Add decision..."
            className="flex-1 rounded bg-[#080c14] border border-slate-800 px-2 py-1 text-slate-200"
          />
          <button
            onClick={() => {
              if (!newDecision.trim()) return;
              onUpdateMemory({
                ...mem,
                decisions: [...mem.decisions, newDecision.trim()],
                updatedAt: Date.now(),
              });
              setNewDecision('');
            }}
            className="px-2 py-1 rounded bg-slate-800 hover:bg-slate-700 text-slate-200"
          >
            Add
          </button>
        </div>
      </div>

      {/* Blockers */}
      <div>
        <label className="block text-slate-400 mb-1 font-medium">Blockers</label>
        <div className="space-y-1 mb-1.5">
          {mem.blockers.map((b, i) => (
            <div
              key={i}
              className="flex items-center justify-between gap-2 px-2 py-1.5 rounded bg-amber-500/10 border border-amber-500/30 text-amber-200"
            >
              <span>{b}</span>
              <button
                onClick={() =>
                  onUpdateMemory({
                    ...mem,
                    blockers: mem.blockers.filter((_, idx) => idx !== i),
                    updatedAt: Date.now(),
                  })
                }
                className="text-amber-300 hover:text-white"
              >
                ×
              </button>
            </div>
          ))}
        </div>
        <div className="flex gap-1">
          <input
            value={newBlocker}
            onChange={(e) => setNewBlocker(e.target.value)}
            placeholder="Add blocker..."
            className="flex-1 rounded bg-[#080c14] border border-slate-800 px-2 py-1 text-slate-200"
          />
          <button
            onClick={() => {
              if (!newBlocker.trim()) return;
              onUpdateMemory({
                ...mem,
                blockers: [...mem.blockers, newBlocker.trim()],
                updatedAt: Date.now(),
              });
              setNewBlocker('');
            }}
            className="px-2 py-1 rounded bg-slate-800 hover:bg-slate-700 text-slate-200"
          >
            Add
          </button>
        </div>
      </div>

      {/* Files Changed */}
      <div>
        <label className="block text-slate-400 mb-1 font-medium">Files Changed</label>
        {mem.filesChanged.length === 0 ? (
          <div className="text-slate-500">No files modified yet.</div>
        ) : (
          <div className="space-y-1">
            {mem.filesChanged.map((f) => (
              <div key={f} className="px-2 py-1 rounded bg-[#080c14] font-mono text-slate-300">
                {f}
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
};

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
      <div className="text-xs text-slate-500 text-center py-8">
        No file edit proposals yet.
        {room.readOnlyWorkspace
          ? ' Workspace is currently locked Read-Only.'
          : ' Attach a workspace and ask a model to edit or build a file.'}
      </div>
    );
  }

  return (
    <div className="space-y-2.5 text-xs">
      {room.diffProposals.map(p => {
        const folderIssue = proposalFolderIssue(room.workspacePath, p);
        return <div key={p.id} className="rounded-lg border border-slate-800 bg-[#080c14] p-2.5 space-y-2">
          <div className="flex items-center justify-between gap-2">
            <span className="font-mono text-slate-200 truncate" title={changeLabel(p)}>{changeLabel(p)}</span>
            <ChangeSize {...changeSize(p)}/>
            <span className="text-[10px] uppercase px-1.5 py-0.5 rounded bg-slate-800 text-slate-300">
              {p.status}
            </span>
          </div>
          <div className="text-slate-400">
            By {PROVIDER_META[p.proposedBy].shortLabel}: {p.explanation}
          </div>
          <div>{p.status === 'applied' ? 'Verification · '+(p.verification?.status || 'untested') : p.reviewNote}</div>
          {p.status === 'applied' && p.verification?.reason && <p className="text-amber-200">{p.verification.reason}</p>}
          {p.status === 'applied' && p.verification?.command && <p className="text-slate-400">Last check · {p.verification.command} · {new Date(p.verification.timestamp).toLocaleString()}</p>}
          {folderIssue && <p className="text-amber-200 break-words">{folderIssue}</p>}
          <details><summary className="cursor-pointer">View diff</summary><pre className="overflow-auto max-h-48">{readableDiff(p)}</pre></details>
          <div className="flex flex-wrap items-center gap-1.5">
            {p.status === 'pending' && (
              <>
                <button
                  onClick={() => onApplyDiff(p.id)}
                  disabled={room.readOnlyWorkspace || !!folderIssue}
                  className="inline-flex items-center gap-1 px-2 py-1 rounded bg-emerald-600 hover:bg-emerald-500 disabled:opacity-40 text-white"
                >
                  <Check className="w-3 h-3" />
                  <span>{p.newContent === null ? 'Delete file' : 'Apply'}</span>
                </button>
                <button
                  onClick={() => onRejectDiff(p.id)}
                  className="px-2 py-1 rounded bg-slate-800 hover:bg-slate-700 text-slate-300"
                >
                  Reject
                </button>
                <button disabled={!!folderIssue} onClick={()=>onRefreshDiff(p.id)}>Refresh diff</button>
              </>
            )}
            {p.status === 'applied' && (<>
              <button disabled={busy || room.readOnlyWorkspace || !!folderIssue || !room.testCommand.trim()}
                className="px-2 py-1 rounded bg-emerald-600/20 text-emerald-200 text-left break-all"
                onClick={() => onVerifyDiff(p.id)} title="Run the saved test command in this workspace">
                Verify · {room.testCommand || 'Set a command in Terminal'}
              </button>
              <button
                onClick={() => onRevertDiff(p.id)}
                disabled={room.readOnlyWorkspace || !!folderIssue}
                className="inline-flex items-center gap-1 px-2 py-1 rounded bg-amber-600/20 hover:bg-amber-600/30 border border-amber-500/40 disabled:opacity-40 text-amber-200"
              >
                <RotateCcw className="w-3 h-3" />
                <span>Revert Change</span>
              </button>
            </>
            )}
          </div>
        </div>;
      })}
    </div>
  );
};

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
    <div className="flex flex-col h-full space-y-2.5 text-xs">
      <div className="space-y-1.5">
        <label htmlFor="test-command" className="block text-slate-400 font-medium">Build or test command</label>
        {blocked && <p className="text-amber-300">Attach a writable folder to run commands.</p>}
        <div className="flex gap-1.5">
          <input
            id="test-command"
            value={draft}
            onChange={e => { dirty.current = true; setDraft(e.target.value); }}
            onBlur={flush}
            onKeyDown={e => { if (e.key === 'Enter' && !blocked && !isRunning && draft.trim()) { flush(); onRun(draft); } }}
            placeholder="cargo test / npm test"
            className="flex-1 rounded-lg bg-[#080c14] border border-slate-800 px-2.5 py-1.5 font-mono text-slate-200 focus:outline-none focus:border-blue-500"
          />
         {isRunning ? (
            <button
              onClick={onKill}
              className="px-2.5 py-1.5 rounded-lg bg-red-600 hover:bg-red-500 text-white inline-flex items-center gap-1"
            >
              <Square className="w-3 h-3 fill-current" />
              <span>Stop</span>
            </button>
          ) : (
            <button
              onClick={() => onRun(draft)}
              disabled={blocked || !draft.trim()}
              className="px-2.5 py-1.5 rounded-lg bg-emerald-600 hover:bg-emerald-500 disabled:bg-slate-800 text-white inline-flex items-center gap-1"
            >
              <Play className="w-3 h-3" />
              <span>Run</span>
            </button>
          )}
        </div>
        <label className="flex items-center gap-2 text-[11px] text-slate-300 cursor-pointer pt-0.5">
          <input
            type="checkbox"
            disabled={blocked}
            checked={autoRunAfterBuild}
            onChange={onToggleAutoRun}
            className="accent-emerald-500"
          />
          <span>Verify applied Pipeline changes before final review</span>
        </label>
        <div className="text-[11px] text-slate-500">
          {autoEscalate
            ? 'Auto-Escalate ON: repeated failures automatically trigger War Room diagnosis.'
            : 'Auto-Escalate OFF'}
        </div>
      </div>

      <pre className="flex-1 min-h-[260px] rounded-lg border border-slate-800 bg-[#06090f] p-2.5 overflow-auto font-mono text-[11px] leading-5 text-slate-300 whitespace-pre-wrap">
        {terminalLog || 'Run a build or test command to stream stdout/stderr here.'}
      </pre>

      <div className="flex items-center justify-between gap-2">
        <Tooltip
          title="Clear Terminal Log"
          description="Clears the displayed command output for this room."
          placement="top"
        >
          <button
            onClick={onClear}
            className="inline-flex items-center gap-1 px-2 py-1 rounded bg-slate-800 hover:bg-slate-700 text-slate-300"
          >
            <Trash2 className="w-3 h-3" />
            <span>Clear</span>
          </button>
        </Tooltip>
        <Tooltip
          title="Send Output to AI Team"
          description="Pastes the latest terminal output directly into the chat so your models diagnose errors and propose a fix."
          placement="top"
        >
          <button
            onClick={onSendToRoom}
            disabled={!terminalLog.trim()}
            className="inline-flex items-center gap-1 px-2.5 py-1 rounded bg-blue-600/25 hover:bg-blue-600/35 border border-blue-500/30 text-blue-200 disabled:opacity-40"
          >
            <Send className="w-3 h-3" />
            <span>Send Output to Room</span>
          </button>
        </Tooltip>
      </div>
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
    <div className="space-y-4 text-xs">
      <div className="rounded-lg border border-slate-800 bg-[#080c14] p-3 flex items-center justify-between">
        <div>
          <div className="text-slate-400">Estimated spend since reset</div>
          <div className="text-lg font-mono font-semibold text-white tabular-nums">
            ${costs.totalCostUsd.toFixed(4)}
          </div>
        </div>
        <button
          onClick={onResetCosts}
          className="px-2.5 py-1.5 rounded bg-slate-800 hover:bg-slate-700 text-slate-200"
        >
          Reset Counter
        </button>
      </div>

      <div className="grid grid-cols-2 gap-2">
        <div>
          <label className="block text-slate-400 mb-1">Session cap ($)</label>
          <input
            type="number"
            step="0.5"
            min="0"
            value={settings.sessionBudgetUsd}
            onChange={(e) => updateBudget('sessionBudgetUsd', e.target.value)}
            className="w-full rounded bg-[#080c14] border border-slate-800 px-2 py-1.5 font-mono text-slate-200"
          />
        </div>
        <div>
          <label className="block text-slate-400 mb-1">Per-Task Cap ($)</label>
          <input
            type="number"
            step="0.25"
            min="0"
            value={settings.taskBudgetUsd}
            onChange={(e) => updateBudget('taskBudgetUsd', e.target.value)}
            className="w-full rounded bg-[#080c14] border border-slate-800 px-2 py-1.5 font-mono text-slate-200"
          />
        </div>
      </div>

      <div>
        <p className="text-slate-400 mb-4">Set 0 for no cap. Requests reserve an estimate before they start. Actual charges may differ. Models without a listed price count at a high rate, so a cap may stop a run early. CLI usage is excluded.</p>
        <div className="text-slate-400 font-medium mb-1.5">Usage &amp; fallback order</div>
        <div className="space-y-1.5">
          {PROVIDER_IDS.map((id) => {
            const u = costs.byProvider[id];
            const cfg = settings.providers[id];
            return (
              <div
                key={id}
                className="p-2 rounded-lg border border-slate-800 bg-[#080c14] flex items-center justify-between gap-2"
              >
                <div>
                  <div className="font-medium text-slate-200">
                    {PROVIDER_META[id].shortLabel}{' '}
                    <span className="text-[10px] text-slate-500 uppercase">({cfg.mode})</span>
                  </div>
                  <div className="text-[11px] text-slate-500 font-mono tabular-nums">
                    {u.requests} req · {(u.inputTokens + u.outputTokens).toLocaleString()} tok · $
                    {u.costUsd.toFixed(4)}
                  </div>
                </div>
                <div className="flex items-center gap-1">
                  <span className="text-[10px] text-slate-500">Order</span>
                  <input
                    type="number"
                    min="1"
                    max="9"
                    value={cfg.fallbackPriority}
                    onChange={(e) => updatePriority(id, Number(e.target.value) || 1)}
                    className="w-11 rounded bg-slate-900 border border-slate-700 px-1.5 py-0.5 text-center font-mono text-slate-200"
                  />
                </div>
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
};
