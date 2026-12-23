import React, { useRef, useState } from 'react';
import { Archive, Check, CircleAlert, CircleArrowUp, CircleHelp, FileCode2, Folder, FolderOpen, FolderPlus, MessageSquare, PanelLeft, Pencil, Plus, RefreshCw, Search, Settings2, ChevronDown, ChevronRight, Loader2, X, Sparkles, Workflow } from 'lucide-react';
import { AppSettings, FileTreeNode, Playbook, ProviderId, Room, SearchResult } from '../../shared/types';
import { BUILTIN_PLAYBOOKS, PROVIDER_IDS, PROVIDER_META } from '../../shared/pricing';
import { Tooltip } from './Tooltip';
import { fileDragType } from '../../shared/attachments';
import { AgentMark, Logo, Ring } from './Brand';
import { CliUpdate, updateReady } from '../../shared/agentCli';
import { taskName } from '../../shared/workstream';
import { LiveRun, roomWork } from '../activity';
import type { LinkedPc } from '../../shared/pcs';
import type { PhoneRoomSummary } from '../../shared/phone';
import { awaitingApproval } from '../../shared/workSteps';

function dragFile(event: React.DragEvent, path: string) {
  event.dataTransfer.effectAllowed = 'copy';
  event.dataTransfer.setData(fileDragType, path);
}

interface Props {
  room:Room; rooms:Room[]; settings:AppSettings; team:AppSettings; busy: Record<string,boolean>; waiting: Set<string>;
  // Each running room's live state, and the agents in it waiting for a command to be approved.
  live?: Record<string,LiveRun>; asking?: Record<string,ProviderId[]>;
  files:FileTreeNode[]; showFiles:boolean; onFiles:()=>void; onPick:()=>void; onRefresh:()=>void;
  onRoom:(id:string)=>void; onNew:()=>void; onNewStream:()=>void; onArchived:()=>void; onRename:(name:string)=>void;
  onSettings:()=>void; onHelp:()=>void; onPreview:(path:string)=>void; onAttach:(path:string)=>void;
  onPlaybook:(book:Playbook)=>void; onError:(error:unknown)=>void;
  // Newer agent CLIs. A row with one opens the Agent CLIs settings.
  updates?:CliUpdate[]; onUpdates?:(id:ProviderId)=>void;
  // The user's other PCs and their rooms, and the one of their rooms that is open here.
  pcs?:LinkedPc[]; remote?:{pc:string;room:string}|null; onRemote?:(pc:string,room:string)=>void;
  onHide:()=>void;
}
export function Sidebar({room, rooms,settings,team,busy,waiting,live={},asking={},files,showFiles,onFiles,onPick,onRefresh,onRoom,onNew,onNewStream,onArchived,onRename,
  onSettings,onHelp,onPreview,onAttach,onPlaybook,onError,updates=[],onUpdates,pcs=[],remote=null,onRemote,onHide}:Props) {
  const [query,setQuery] = useState('');
  const [found,setFound] = useState<SearchResult|null>(null);
  const searchId = useRef(0);
  const [searching,setSearching] = useState(false);
  const [name,setName] = useState<string|null>(null);
  const [books,setBooks] = useState(false);
  const api = window.agentRoom.workspace;
  const workspace = room.workspacePath;
  const ids = PROVIDER_IDS.filter(id=>settings.providers[id].enabled);
  function rename() {
    if(name?.trim()) onRename(name.trim());
    setName(null);
  }
  function changeQuery(value:string) {
    searchId.current++;
    setQuery(value);
    setFound(null);
    setSearching(false);
  }
  async function search(previous?: SearchResult) {
    if(!workspace || !query.trim() || searching) return;
    const id = ++searchId.current;
    setSearching(true);
    try {
      const result = await api.search(workspace,query.trim(),undefined,previous?.nextCursor,previous?.nextOffset);
      if (id !== searchId.current) return;
      setFound(previous ? {...result,matches:[...previous.matches,...result.matches]} : result);
    } catch(err) { if(id === searchId.current) onError(err); }
    finally {if(id === searchId.current) setSearching(false);}
  }
  // What each agent in a running workstream is working on, under its row.
  const work = (r:Room) => {
    const stream = r.workstream;
    if(!busy[r.id]) return null;
    if(!stream) {
      const lines = roomWork(r, live[r.id], asking[r.id]);
      return lines.length ? <ul className="agent-work" aria-label={'Now working in '+r.name}>
        {lines.map(line=>{
          const name = PROVIDER_META[line.agent].shortLabel;
          return <li key={line.agent} className={line.text===awaitingApproval?'asks':undefined} title={name+' · '+line.text}><AgentMark id={line.agent} size={13}/><b>{name}</b><span>{line.text}</span></li>;
        })}
      </ul> : null;
    }
    const doing = stream.tasks.filter(t=>t.status==='doing');
    return <ul className="agent-work" aria-label={'Now working in '+r.name}>
      {doing.length ? doing.map(t=>{
        const id = t.agent ?? stream.agent.providerId;
        return <li key={t.id} title={PROVIDER_META[id].shortLabel+' · '+taskName(t)+' · '+t.title}>
          <AgentMark id={id} size={13}/><b>{PROVIDER_META[id].shortLabel}</b><span>{taskName(t)} · {t.title}</span></li>;
      }) : <li title="The orchestrator is planning or checking results"><AgentMark id={stream.orchestrator.providerId} size={13}/><b>Orchestrator</b><span>Planning and checking</span></li>}
    </ul>;
  };
  const row = (r:Room) => {
    const tasks = r.workstream?.tasks ?? [];
    const kind = r.workstream ? 'workstream' : 'room';
    return <React.Fragment key={r.id}><div className={'room-link '+(room.id===r.id&&!remote?'current':'')}>
      {r.id===room.id && name!==null ?
        <form onSubmit={e=>{e.preventDefault();rename();}}><input autoFocus aria-label={kind==='room'?'Room name':'Workstream name'} value={name} onKeyDown={e=>{if(e.key==='Escape')setName(null);}} onChange={e=>setName(e.target.value)}/><button><Check size={15}/></button></form>
      : <><button aria-current={r.id===room.id&&!remote} title={r.name + (waiting.has(r.id) ? ' · Waiting for your approval' : '')} onClick={()=>onRoom(r.id)}>
          {waiting.has(r.id)?<CircleAlert size={16} className="needs-answer" aria-label="Waiting for your approval"/>:busy[r.id]?<Ring size={14}/>:r.workstream?<Workflow size={16}/>:<MessageSquare size={16}/>}<span>{r.name}</span>
          {!!tasks.length && <small title={'Tasks done: '+tasks.filter(t=>t.status==='done').length+' of '+tasks.length}>{tasks.filter(t=>t.status==='done').length}/{tasks.length}</small>}
        </button>
        {r.id===room.id&&<button className="rename" title={'Rename '+kind} aria-label={'Rename '+kind} onClick={()=>setName(room.name)}><Pencil size={13}/></button>}</>}
    </div>{work(r)}</React.Fragment>;
  };
  const streams = rooms.filter(r=>r.workstream);
  // A room on another PC: the same row as a room here, and what each agent there is doing.
  const remoteRow = (pc:LinkedPc, r:PhoneRoomSummary) => {
    const current = remote?.pc===pc.id && remote.room===r.id;
    return <React.Fragment key={r.id}><div className={'room-link '+(current?'current':'')}>
      <button aria-current={current} title={r.name+' on '+pc.name+(r.asking?' · Waiting for your approval':'')} onClick={()=>onRemote?.(pc.id,r.id)}>
        {r.asking?<CircleAlert size={16} className="needs-answer" aria-label="Waiting for your approval"/>:r.busy?<Ring size={14}/>:r.workstream?<Workflow size={16}/>:<MessageSquare size={16}/>}<span>{r.name}</span>
        {r.tasks && r.tasks.total>0 && <small title={'Tasks done: '+r.tasks.done+' of '+r.tasks.total}>{r.tasks.done}/{r.tasks.total}</small>}
      </button>
    </div>
    {r.busy && r.work.length>0 && <ul className="agent-work" aria-label={'Now working in '+r.name+' on '+pc.name}>
      {r.work.map(line=>{
        const name = PROVIDER_META[line.agent]?.shortLabel ?? line.agent;
        return <li key={line.agent} className={line.text===awaitingApproval?'asks':undefined} title={name+' · '+line.text}><AgentMark id={line.agent} size={13}/><b>{name}</b><span>{line.text}</span></li>;
      })}
    </ul>}</React.Fragment>;
  };
  return <aside className="rail">
    <div className="brand"><Logo/>AI Agent Room
      <button className="icon-button" onClick={onHide} aria-label="Toggle sidebar" title="Hide the sidebar · Ctrl B"><PanelLeft/></button></div>
    <button className="new-room" onClick={onNew}><Plus size={16}/>New room<kbd>Ctrl N</kbd></button>
    <div className="rail-scroll">
      <div className="section-title">Rooms<button aria-label="Archived rooms" onClick={onArchived} title="Archive and checkpoints"><Archive size={15}/></button></div>
      <div className="rooms">
        {rooms.filter(r=>!r.workstream).map(row)}
      </div>
      <div className="section-title">Workstreams<button aria-label="New workstream" title="New workstream" onClick={onNewStream}><Plus size={17}/></button></div>
      {streams.length ? <div className="rooms streams">{streams.map(row)}</div>
        : <button className="rail-link" onClick={onNewStream} title="Give agents a goal and let an orchestrator plan and check the work"><Workflow size={16}/><span>Start a workstream</span></button>}
      {pcs.map(pc=><div key={pc.id} className="pc-group" aria-label={'Rooms on '+pc.name}>
          <div className="pc-name" title={pc.name+' · '+pc.address}><span>{pc.name}</span>
            <i className={pc.state==='online'?'ready':''}>{pc.state==='online'?'Online':pc.state==='connecting'?'Connecting':'Offline'}</i></div>
          {pc.state!=='online' ? <p className={'pc-note '+pc.state}>{pc.state==='connecting' ? 'Connecting…'
            : pc.state==='offline' ? 'Can\'t reach it. It may be off or asleep. Trying again.' : 'No longer paired. Remove it in Settings and pair again.'}</p>
            : pc.rooms.length ? <div className="rooms">{pc.rooms.map(r=>remoteRow(pc,r))}</div> : <p className="pc-note">No rooms yet.</p>}
        </div>)}
      <div className="section-title">Workspace{workspace && <button onClick={()=>{setFound(null);onRefresh();}} aria-label="Refresh project"><RefreshCw size={14}/></button>}</div>
      {workspace ? <>
        <button onClick={onFiles} className="rail-link" title={workspace}><FolderOpen size={16}/><span>{workspace.split(/[\\/]/).at(-1)}</span>{showFiles?<ChevronDown size={15}/>:<ChevronRight size={15}/>}</button>
        {showFiles && <div className="files">
          <form className="file-search" onSubmit={e=>{e.preventDefault();void search();}}><Search size={14}/><input placeholder="Search files" aria-label="Search files" value={query} onChange={e=>changeQuery(e.target.value)}/>
            {query && <button type="button" aria-label="Clear search" onClick={()=>changeQuery('')}><X size={14}/></button>}</form>
          {found ? <>
            <small>{found.matches.length} {found.matches.length === 1 ? 'match' : 'matches'}{found.truncated?' · Partial results':''}</small>
            {found.matches.map(hit=><div key={hit.filePath+'-'+hit.line} className="match">
              <button draggable onDragStart={event=>dragFile(event,hit.filePath)} onClick={()=>onPreview(hit.filePath)}>{hit.filePath} · {hit.line}</button>
              <button onClick={()=>onAttach(hit.filePath)} title="Attach file"><Plus size={14}/></button>
              <span>{hit.preview}</span>
            </div>)}
            {(found.nextCursor || found.nextOffset !== undefined) &&
              <button className="continue-search" disabled={searching} onClick={()=>void search(found)}>
                {searching ? 'Searching…' : 'Continue search'}
              </button>}
          </> : searching ? 'Searching…' : files.map(node=><TreeItem key={node.relativePath} node={node} depth={0}
            onLoadDir={async rel=>{try{return await api.listDir(workspace,rel);}catch(err){onError(err);return [];}}}
            onPreview={onPreview} onAttach={onAttach}/>)}
        </div>}
      </> : <button className="rail-link" onClick={onPick}><FolderPlus size={17}/>Open project</button>}
      <button className="rail-link" onClick={()=>setBooks(!books)}><Sparkles size={17}/><span>Playbooks</span>{books?<ChevronDown size={15}/>:<ChevronRight size={15}/>}</button>
      {books && BUILTIN_PLAYBOOKS.map(book=><button key={book.id} className="playbook" onClick={()=>onPlaybook(book)} title={book.description}>{book.name}</button>)}
    </div>
    <div className="rail-bottom">
      <div className="agent-tiles" role="group" aria-label="Agents">
      {ids.map((id:ProviderId)=>{
        const cfg = team.providers[id];
        const update = settings.providers[id].mode==='cli' ? updates.find(u=>u.providerId===id && updateReady(u)) : undefined;
        return <button className="agent-row" key={id} onClick={update && onUpdates ? ()=>onUpdates(id) : onSettings}
          title={PROVIDER_META[id].shortLabel+(update ? '. '+update.name+' '+update.latest+' is available. You have '+update.installed+'.' : cfg.enabled ? ', '+cfg.mode.toUpperCase()+' · '+cfg.model+' · '+cfg.role : '. Connect this agent in Settings')}>
          <AgentMark id={id} size={17}/><span className="sr-only">{PROVIDER_META[id].shortLabel} {cfg.enabled?cfg.mode.toUpperCase():'Set up'}</span>{update && <CircleArrowUp size={14} className="update-mark" aria-label="Update available"/>}<i className={cfg.enabled?'ready':''}/>
        </button>;
      })}
      {!ids.length && <button onClick={onSettings} className="agent-connect">Connect an agent</button>}
      </div>
      <div className="rail-foot"><button onClick={onSettings} title="Settings · Ctrl ," aria-label="Settings"><Settings2 size={18}/></button>
        <button onClick={onHelp} title="Quick guide" aria-label="Quick guide"><CircleHelp size={18}/></button></div>
    </div>
  </aside>;
}

const TreeItem: React.FC<{
  node: FileTreeNode;
  depth: number;
  onLoadDir: (relativeDir: string) => Promise<FileTreeNode[]>;
  onPreview: (relPath: string) => void;
  onAttach: (relPath: string) => void;
}> = ({ node, depth, onLoadDir, onPreview, onAttach }) => {
  const [expanded, setExpanded] = useState(false);
  const [children, setChildren] = useState<FileTreeNode[] | undefined>(node.children);
  const [loading, setLoading] = useState(false);

  const handleToggleDir = async () => {
    const next = !expanded;
    setExpanded(next);
    if (next && children === undefined) {
      setLoading(true);
      try {
        const loaded = await onLoadDir(node.relativePath);
        setChildren(loaded);
      } finally {
        setLoading(false);
      }
    }
  };

  if (node.type === 'directory') {
    return (
      <div>
        <div
          onClick={() => void handleToggleDir()}
          style={{ paddingLeft: `${depth * 10 + 4}px` }}
          className="flex items-center gap-1.5 py-1 pr-1 rounded hover:bg-slate-800/50 text-[13px] text-slate-300 cursor-pointer"
        >
          {loading ? (
            <Loader2 className="w-3 h-3 text-slate-400 animate-spin shrink-0" />
          ) : expanded ? (
            <ChevronDown className="w-3 h-3 text-slate-500 shrink-0" />
          ) : (
            <ChevronRight className="w-3 h-3 text-slate-500 shrink-0" />
          )}
          <Folder className="w-3.5 h-3.5 text-slate-500 shrink-0" />
          <span className="truncate">{node.name}</span>
        </div>
        {expanded &&
          children?.map((child) => (
            <TreeItem
              key={child.relativePath}
              node={child}
              depth={depth + 1}
              onLoadDir={onLoadDir}
              onPreview={onPreview}
              onAttach={onAttach}
            />
          ))}
      </div>
    );
  }

  return (
    <div
      style={{ paddingLeft: `${depth * 10 + 18}px` }}
      className="group flex items-center justify-between py-1 pr-1 rounded hover:bg-slate-800/50 text-[13px] text-slate-300"
    >
      <button
        draggable onDragStart={event=>dragFile(event,node.relativePath)}
        onClick={() => onPreview(node.relativePath)}
        className="flex items-center gap-1.5 truncate flex-1 text-left"
        title={`Preview ${node.relativePath}`}
      >
        <FileCode2 className="w-3.5 h-3.5 text-slate-500 shrink-0" />
        <span className="truncate">{node.name}</span>
      </button>
      <Tooltip
        title="Attach File to Prompt"
        description="Adds this file to your next message so the AI reads its contents directly."
        placement="top"
      >
        <button
          onClick={() => onAttach(node.relativePath)}
          className="opacity-0 group-hover:opacity-100 focus-visible:opacity-100 text-xs px-1.5 rounded text-slate-400 hover:text-slate-100"
        >
          + Add
        </button>
      </Tooltip>
    </div>
  );
};
