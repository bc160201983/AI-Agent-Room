import { BookmarkPlus, Archive, ChevronRight, CircleHelp, FolderOpen, LockKeyhole, Menu, PanelRight, PanelLeft, UnlockKeyhole, X, Sparkles, Flame, Minimize2, SlidersHorizontal, Bell, CircleAlert, CircleCheck, CircleX, CircleArrowUp, GitFork, Code2, FolderSearch, Search, Workflow } from 'lucide-react';
import { useState } from 'react';
import { AppNotification, ContextHealth, CostSummary, Room } from '../../shared/types';
import { InspectorTab } from './InspectorPanel';

interface Props {
  room: Room; health: ContextHealth; costs: CostSummary; running: boolean; showSidebar: boolean;
  tab: InspectorTab | null; canCollaborate: boolean; onPanel: (tab: InspectorTab|null) => void;
  toggleLeft: () => void; onToggleLock: () => void; onPick: () => void;
  onHelp: () => void; onCompact: () => void; onFresh: () => void; onRescue: () => void;
  onArchive: () => void; onCheckpoint: () => void; onWorkstream: () => void;
  // Opens the setup that turns this room into a workstream.
  onToWorkstream: () => void;
  alerts: AppNotification[]; onAlertsSeen: () => void; onAlert: (item: AppNotification) => void; onClearAlerts: () => void;
  // The reply a fork would copy the room up to.
  forkAt?: string; onFork: (messageId: string) => void; onFind: () => void;
  editor?: string; onEditor: () => void; onReveal: () => void;
}

const icons = { approval: CircleAlert, finished: CircleCheck, failed: CircleX, update: CircleArrowUp };

function ago(time: number) {
  const minutes = Math.round((Date.now() - time) / 60000);
  if (minutes < 1) return 'Just now';
  if (minutes < 60) return minutes + ' min ago';
  const hours = Math.round(minutes / 60);
  return hours < 24 ? hours + ' h ago' : new Date(time).toLocaleDateString();
}

// Newest first. Opening the list marks everything read.
function Alerts({ items, onSeen, onOpen, onClear }: { items: AppNotification[]; onSeen: () => void; onOpen: (item: AppNotification) => void; onClear: () => void }) {
  const [open, setOpen] = useState(false);
  const unread = items.filter(item => !item.read).length;
  return <div className="relative" onBlur={e=>{if(!e.currentTarget.contains(e.relatedTarget)) setOpen(false);}}
    onKeyDown={e=>{if(e.key==='Escape') setOpen(false);}}>
    <button className="icon-button alerts-button" aria-label={'Notifications' + (unread ? ', ' + unread + ' new' : '')} title="Notifications"
      aria-expanded={open} onClick={()=>{ if(!open && unread) onSeen(); setOpen(!open); }}>
      <Bell size={17}/>{unread > 0 && <b>{unread > 99 ? '99+' : unread}</b>}
    </button>
    {open && <div className="popup alerts" role="dialog" aria-label="Notifications">
      <strong>Notifications{items.length > 0 && <button onClick={onClear}>Clear all</button>}</strong>
      {items.length ? <div className="alerts-list">{items.slice(0, 60).map(item => {
        const Icon = icons[item.kind];
        return <button key={item.id} className={item.kind + (item.read ? '' : ' unread')} onClick={()=>{ setOpen(false); onOpen(item); }}>
          <Icon/><span><b>{item.title}</b>{item.body && <small>{item.body}</small>}<time>{ago(item.createdAt)}</time></span>
        </button>;
      })}</div> : <p>Approvals, finished work, errors and CLI updates show up here while you are in another room or app.</p>}
    </div>}
  </div>;
}

export function TopBar({room,health,costs,running,showSidebar,tab,canCollaborate,onPanel,toggleLeft,onToggleLock,onPick,
  onHelp,onCompact,onFresh,onRescue,onArchive,onCheckpoint,onWorkstream,onToWorkstream,alerts,onAlertsSeen,onAlert,onClearAlerts,forkAt,onFork,onFind,editor,onEditor,onReveal}: Props) {
  const [open,setOpen] = useState(false);
  const pct = Math.min(100, Math.round(health.ratio * 100));
  const pending = room.diffProposals.filter(p=>p.status==='pending').length;
  const folder = room.workspacePath?.split(/[\\/]/).filter(Boolean).at(-1);
  return <header className="room-header">
    <button className="icon-button" onClick={toggleLeft} aria-label="Toggle sidebar" title="Toggle sidebar">{showSidebar?<PanelLeft/>:<Menu/>}</button>
    <span className="bar-divider"/>
    <strong title={room.name}>{room.name}</strong>
    <ChevronRight className="crumb" size={14}/>
    <button className="header-folder" onClick={onPick} title={room.workspacePath || 'Open folder'} disabled={running}>
      <FolderOpen size={16}/><span>{folder || 'Open folder'}</span>
    </button>
    <div className="spacer"/>
    {health.activeMessageCount > 0 && <button className="header-cost" onClick={()=>onPanel('memory')}
      title={health.usedTokens.toLocaleString()+' of '+health.budgetTokens.toLocaleString()+' context tokens used'}>
      <svg width="16" height="16" viewBox="0 0 20 20" aria-hidden="true">
        <circle cx="10" cy="10" r="8" fill="none" stroke="#404549" strokeWidth="2.5"/>
        <circle cx="10" cy="10" r="8" fill="none" stroke={pct>=80?'#f4ba73':'var(--accent)'} strokeWidth="2.5"
          pathLength="100" strokeDasharray={pct+' 100'} transform="rotate(-90 10 10)"/>
      </svg>{pct}% context
    </button>}
    <button className="header-cost" onClick={()=>onPanel('costs')} title="Estimated session spend">
      ${costs.totalCostUsd.toFixed(2)}
    </button>
    <button className={'lock '+(room.readOnlyWorkspace?'locked':'')} onClick={onToggleLock}
      title={room.readOnlyWorkspace?'Allow reviewed changes':'Lock files and stop active jobs'} aria-pressed={room.readOnlyWorkspace}>
      {room.readOnlyWorkspace?<LockKeyhole size={14}/>:<UnlockKeyhole size={14}/>}
      <span>{room.readOnlyWorkspace?'Read only':'Writable'}</span>
    </button>
    <Alerts items={alerts} onSeen={onAlertsSeen} onOpen={onAlert} onClear={onClearAlerts}/>
    <span className="bar-divider"/>
    <button className={'inspector-toggle '+(tab?'lit':'')} aria-label="Toggle inspector" title={(room.workstream?'Tasks, side chat, m':'M')+'emory, changes, terminal and costs'}
      onClick={()=>onPanel(tab?null:pending?'changes':room.workstream?'tasks':'memory')}>
      <PanelRight size={17}/><span>Inspector</span>{!!pending && <b>{pending}</b>}
    </button>
    <div className="relative" onBlur={e=>{if(!e.currentTarget.contains(e.relatedTarget)) setOpen(false);}}
      onKeyDown={e=>{if(e.key==='Escape') setOpen(false);}}>
      <button aria-label="Room actions" onClick={()=>setOpen(!open)} title="Room actions" className="icon-button">{open?<X/>:<span className="ellipsis">•••</span>}</button>
      {open && <div className="popup actions" onClick={()=>setOpen(false)}>
        <strong>Room actions</strong>
        {!room.workstream && <button disabled={running || !canCollaborate || !room.messages.length} onClick={onRescue}><Flame/>War Room</button>}
        {room.workstream && <button onClick={onWorkstream}><SlidersHorizontal/>Workstream settings</button>}
        <button disabled={running || health.activeMessageCount<=4} onClick={onCompact}><Minimize2/>Compact history <small>{pct}% used</small></button>
        {!room.workstream && <button onClick={onFresh}><Sparkles/>Fresh sprint</button>}
        {!room.workstream && <button disabled={running || !forkAt} onClick={()=>forkAt && onFork(forkAt)} title="Copy this room up to its latest reply and continue in another direction"><GitFork/>Fork room</button>}
        {!room.workstream && <button disabled={running} onClick={onToWorkstream} title="Keep this conversation and let an orchestrator plan and hand out the rest"><Workflow/>Turn into workstream</button>}
        <button disabled={running} onClick={onCheckpoint}><BookmarkPlus/>Save checkpoint</button>
        <button onClick={onArchive}><Archive/>Archive {room.workstream?'workstream':'room'}</button>
        <button disabled={!room.messages.length} onClick={onFind}><Search/>Find in chat <small>Ctrl F</small></button>
        {editor && <button disabled={!room.workspacePath} onClick={onEditor}><Code2/>Open in {editor}</button>}
        <button disabled={!room.workspacePath} onClick={onReveal}><FolderSearch/>Show project folder</button>
        <button onClick={onHelp}><CircleHelp/>Quick guide</button>
      </div>}
    </div>
  </header>;
}
