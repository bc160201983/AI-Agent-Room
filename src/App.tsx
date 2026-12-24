import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { ArchiveRestore, Paperclip, Loader2, X, AlertCircle, Archive, BookmarkPlus, Brain, CircleAlert, CircleArrowUp, CircleHelp, Code2, Coins, FileDiff, FolderOpen,
  FolderSearch, GitFork, Import, Keyboard, ListTodo, LockKeyhole, MessageCircleQuestion, MessageSquare, PanelLeft, PanelRight, Plus, Quote, RefreshCw, Search, Settings2,
  Square, TerminalSquare, Trash2, UnlockKeyhole, Workflow } from 'lucide-react';
import { AppNotification, AppSettings, CliStatus, CommandRequest, FileTreeNode, MemoryState, Playbook, ProviderId, Room, RoomPatch, SecretStatus, WorkstreamSetup, WorkstreamTask } from '../shared/types';
import { createDefaultSettings, createEmptyCostSummary, PROVIDER_IDS, PROVIDER_META, usesAgy } from '../shared/pricing';
import { orderedTeam } from '../shared/team';
import { taskName } from '../shared/workstream';
import { analyzeContextHealth } from '../electron/orchestrator/contextManager';
import { Sidebar } from './components/Sidebar';
import { TopBar } from './components/TopBar';
import { RoomTimeline } from './components/RoomTimeline';
import { RemoteRoom } from './components/RemoteRoom';
import type { LinkedPc } from '../shared/pcs';
import { ProjectPreview } from './components/MarkdownView';
import type { LineRange } from './references';
import { useAttachments } from './useAttachments';
import { useOpenWindow } from './useOpenWindow';
import { prepareFile } from './attachments';
import { Attachment, maxFiles, maxFileBytes } from '../shared/attachments';
import { Composer, Draft, Queued, RoomActions } from './components/Composer';
import { damagedSummary, errorText, recoverySummary } from './composer';
import { CommandApproval } from './components/CommandApproval';
import { InspectorPanel, InspectorTab } from './components/InspectorPanel';
import { SettingsModal } from './components/SettingsModal';
import { FilePreviewModal } from './components/FilePreviewModal';
import { HelpModal } from './components/HelpModal';
import { WorkstreamDialog } from './components/WorkstreamDialog';
import { StoppedLine, WorkstreamBar } from './components/WorkstreamBar';
import { LiveRun, nextProgress, mergeStep, duration } from './activity';
import { liveWork } from '../shared/liveWork';
import { mergePlan, newerPlans } from '../shared/plans';
import { AgentMark, Logo } from './components/Brand';
import { SettingsSection } from './components/SettingsModal';
import { CommandPalette, PaletteItem, SHORTCUTS } from './components/CommandPalette';
import { CliUpdate, updateReady } from '../shared/agentCli';

const api = window.agentRoom;
type Job = { runId: string; log: string };
const reviewFiles = 'Review the attached files.';
type Archived = Pick<Room,'id'|'name'|'updatedAt'>[];

const quoted = (text:string) => text.trim().split(/\r?\n/).map(line=>'> '+line).join('\n');
// Text selected in the conversation, if any.
function chatSelection() {
  const selection = document.getSelection();
  if(!selection || selection.isCollapsed || !selection.rangeCount) return undefined;
  const range = selection.getRangeAt(0);
  const node = range.commonAncestorContainer;
  const element = node instanceof Element ? node : node.parentElement;
  if(!element?.closest('.timeline') || element.closest('.find-bar')) return undefined;
  const text = selection.toString().trim();
  return text ? {text, rect:range.getBoundingClientRect()} : undefined;
}
function focusEnd(selector:string) {
  requestAnimationFrame(()=>{
    const box = document.querySelector<HTMLTextAreaElement>(selector);
    if(!box) return;
    box.focus();
    box.setSelectionRange(box.value.length, box.value.length);
  });
}

function App() {
  const [rooms,setRooms] = useState<Room[]>([]);
  const [selected,setSelected] = useState('');
  // The user's other PCs, and the room of one of them that is open instead of a room here.
  const [pcs,setPcs] = useState<LinkedPc[]>([]);
  const [remote,setRemote] = useState<{pc:string;room:string}|null>(null);
  // Opening a room here closes the other PC's room.
  const select = useCallback((next:string)=>{setRemote(null);setSelected(next);},[]);
  const [error,setError] = useState('');
  const [settings,setSettings] = useState(createDefaultSettings);
  const [costs,setCosts] = useState(createEmptyCostSummary);
  const [secrets,setSecrets] = useState({} as Record<ProviderId,SecretStatus>);
  const [clis,setClis] = useState({} as Record<ProviderId,CliStatus>);
  const [drafts,setDrafts] = useState<Record<string,Draft>>({});
  // Messages written while the agents were busy. A paused room keeps them until you resume.
  const [queues,setQueues] = useState<Record<string,Queued[]>>({});
  const [paused,setPaused] = useState<Record<string,boolean>>({});
  // Waiting messages are saved, so they survive closing the app. Nothing is saved until they load.
  const queuesLoaded = useRef(false);
  const [sending,setSending] = useState<Record<string,boolean>>({});
  const [jobs,setJobs] = useState<Record<string,Job>>({});
  const [activity,setActivity] = useState<Record<string,LiveRun>>({});
  const [commands,setCommands] = useState<CommandRequest[]>([]);
  const [now,setNow] = useState(Date.now);
  const [left,setLeft] = useState(true);
  const [showFiles,setShowFiles] = useState(true);
  const [tree,setTree] = useState<FileTreeNode[]>([]);
  const [refresh,refreshTree] = useState(0);
  const [openPanel,setPanel] = useState<InspectorTab|null>(null);
  const [asking,setAsking] = useState<Record<string,boolean>>({});
  const [modal,setModal] = useState<'settings'|'help'|'archive'|'new-stream'|'stream'|'to-stream'|'palette'|'shortcuts'|null>(null);
  const shell = useRef<HTMLDivElement>(null);
  // The workstream windows keep the keyboard themselves.
  useOpenWindow(shell,modal?.includes('stream') ? null : modal);
  const [section,setSection] = useState<SettingsSection>('providers');
  // The agent Manage agents opens on, when it was opened for one.
  const [focusAgent,setFocusAgent] = useState<ProviderId>();
  const [alerts,setAlerts] = useState<AppNotification[]>([]);
  const [updates,setUpdates] = useState<CliUpdate[]>([]);
  const [editors,setEditors] = useState<{id:string;name:string}[]>([]);
  const [sideDrafts,setSideDrafts] = useState<Record<string,string>>({});
  // Changes each time Find is asked for, so the box takes focus again.
  const [finding,setFinding] = useState<number>();
  const [picked,setPicked] = useState<{text:string;x:number;y:number;below:boolean}|null>(null);
  const [forkNoted,setForkNoted] = useState<Record<string,boolean>>({});
  const [archiveQuery,setArchiveQuery] = useState('');
  const [purging,setPurging] = useState<string|null>(null);
  const shortcut = useRef<(e:KeyboardEvent)=>void>();
  const [archived,setArchived] = useState<Archived>([]);
  const [archiveIssue,setArchiveIssue] = useState('');
  const [notice,setNotice] = useState<{text:string; restore:boolean}|null>(null);
  const [preview,setPreview] = useState<{file:Attachment; attached:boolean; lines?:LineRange}|null>(null);
  const previewVersion = useRef(0);
  const [toast,setToast] = useState('');
  const timeout = useRef<number>();
  const notify = useCallback((v:unknown)=>{
    if(v instanceof Error && v.name==='AbortError')return;
    setToast(errorText(v));
    window.clearTimeout(timeout.current);
    timeout.current = window.setTimeout(()=>setToast(''),5200);
  },[]);
  const room = rooms.find(r=>r.id===selected) || rooms[0];
  const id = room?.id;
  const root = room?.workspacePath;
  // Tasks only exist in workstreams.
  const panel = !room?.workstream && openPanel === 'tasks' ? null : openPanel;
  function closePreview(){
    previewVersion.current++;
    setPreview(null);
  }
  useEffect(closePreview,[id,root]);
  const previewProjectFile = useCallback(async (path:string, lines?:LineRange)=>{
    if (!root) return notify('Open the project containing this file to preview it.');
    const version = ++previewVersion.current;
    try {
      const file = await prepareFile(await api.workspace.attach(id,path), lines ? maxFileBytes : 180 * 1024);
      if (previewVersion.current === version) setPreview({file, attached:false,lines:file.kind === 'text' ? lines : undefined});
    } catch (error) {
      if (previewVersion.current === version) notify(error instanceof Error && error.message.includes('escapes workspace')
        ? 'This file is outside the open project.' : error);
    }
  },[id,root,notify]);
  const files = useAttachments(id, root, !!modal || !!preview, setDrafts, notify);
  const run = activity[id];
  const busy = !!run || !!sending[id];
  const job = jobs[id] ?? { runId:'', log:'' };
  const team = useMemo(()=>{
    const effective = structuredClone(settings);
    for(const agent of PROVIDER_IDS){
      const p = effective.providers[agent];
      p.enabled &&= p.mode === 'cli' ? Boolean(clis[agent]?.available) : agent === 'ollama' || Boolean(secrets[agent]?.hasApiKey);
    }
    return effective;
  },[settings,clis,secrets]);
  const health = useMemo(()=>room && analyzeContextHealth(room, settings.contextBudgetTokens),[room,settings.contextBudgetTokens]);

  // A second message to a working room would cancel its run, so a room counts as busy until its request returns.
  function deliver(target:string, message:Draft, mode:Room['mode'], giveBack:()=>void) {
    setSending(prev=>({...prev,[target]:true}));
    void api.orchestrator.send(target,message.text.trim(),{modeOverride:mode,attachments:message.files})
      .then(replace).catch(err=>{
        giveBack();
        setPaused(prev=>({...prev,[target]:true}));
        notify(err);
      }).finally(()=>setSending(prev=>({...prev,[target]:false})));
  }

  function replace(updated: Room) {
    setRooms(prev => prev.map(r=>{
      if(r.id!==updated.id || (updated.revision??0)<(r.revision??0)) return r;
      // While agents work, the screen can be a few steps ahead of the saved room.
      const live = new Map(r.messages.map(m=>[m.id,m]));
      return {...updated,messages:updated.messages.map(m=>{
        const shown = live.get(m.id);
        const steps = shown?.steps;
        const next = (steps?.length ?? 0) > (m.steps?.length ?? 0) ? {...m,steps} : m;
        const plans = newerPlans(m.plans, shown?.plans);
        return plans === m.plans ? next : {...next,plans};
      })};
    }));
  }

  async function load(){
    try {
      const [rooms,settings,secrets,costs] = await Promise.all([api.rooms.list(),api.settings.get(),api.secrets.status(),api.costs.get()]);
      setRooms(rooms);setSettings(settings);setSecrets(secrets);setCosts(costs);setError('');
      const damaged = await api.rooms.damaged();
      if(damaged) setNotice({text:damagedSummary(damaged),restore:true});
      if(!queuesLoaded.current) void api.queues.get().then(saved=>{
        // Their run ended when the app closed, so they wait until you resume.
        setPaused(prev=>({...prev,...Object.fromEntries(Object.keys(saved).map(room=>[room,true]))}));
        setQueues(prev=>({...saved,...prev}));
        queuesLoaded.current = true;
      }).catch(notify);
      void api.providers.detectClis().then(setClis).catch(notify);
      void api.orchestrator.commandRequests().then(setCommands).catch(notify);
      void api.notifications.list().then(setAlerts).catch(()=>undefined);
      void api.agentClis.list().then(setUpdates).catch(()=>undefined);
      void api.editors.list().then(setEditors).catch(()=>undefined);
    } catch(e) { setError(errorText(e)); }
  }
  async function recover(){
    try {
      const result = await api.rooms.recover();
      if(room){
        const list = await api.rooms.list();
        // Keep what is on screen for rooms that were fine. Their agents may still be working.
        setRooms(prev=>list.map(r=>prev.find(p=>p.id===r.id) ?? r));
      } else await load();
      setNotice({text:recoverySummary(result),restore:result.failed>0});
    } catch(e) { if(room) notify(e); else setError(errorText(e)); }
  }
  async function openArchive(){
    setArchiveQuery('');setPurging(null);
    try {
      setArchived(await api.rooms.archived());
      const damaged = await api.rooms.damaged(true);
      setArchiveIssue(damaged ? damagedSummary(damaged) : '');
    } catch { setArchived([]);setArchiveIssue('The archive could not be read.'); }
    setModal('archive');
  }

  useEffect(()=>{void load();},[]);
  useEffect(()=>{
    if(!queuesLoaded.current)return;
    const saved = Object.fromEntries(Object.entries(queues).map(([room,items])=>[room,items.map(({id,text,files})=>({id,text,files}))]));
    void api.queues.save(saved).catch(notify);
  },[queues]);
  useEffect(()=>{
    let alive = true;
    setTree([]);
    if(root) void api.workspace.tree(root).then(files=>{ if(alive)setTree(files); }).catch(notify);
    return ()=>{alive=false;};
  },[id,root,refresh]);
  useEffect(()=>{
    if(!run)return;
    const timer=window.setInterval(()=>setNow(Date.now()),1000);
    return ()=>window.clearInterval(timer);
  },[run?.id]);

  useEffect(()=>{
    void api.pcs.list().then(setPcs).catch(()=>undefined);
    return api.pcs.onEvent(event=>{if(event.type==='pcs')setPcs(event.pcs);});
  },[]);
  const remotePc = remote ? pcs.find(pc=>pc.id===remote.pc) : undefined;

  useEffect(()=>api.onEvent(event=>{
    if(event.type==='room_updated')return replace(event.room);
    if(event.type==='cost_updated')return setCosts(event.costs);
    if(event.type==='cli_updates')return setUpdates(event.updates);
    // Settings → General follows the app's own updates.
    if(event.type==='app_update')return;
    if(event.type==='notifications')return setAlerts(event.items);
    if(event.type==='open_room'){select(event.roomId);setModal(null);return;}
    const key = event.roomId;
    if(event.type==='run_start'){
      setNow(Date.now());
      setActivity(prev=>({...prev,[key]:{id:event.runId,start:event.startedAt,status:'Starting…',text:'',agent:event.leadProvider,streams:{}}}));
      return;
    }
    if(event.type==='command_requested')
      return setCommands(prev=>[...prev.filter(c=>c.id!==event.request.id),event.request]);
    if(event.type==='command_resolved')return setCommands(prev=>prev.filter(c=>c.id!==event.requestId));
    if(event.type==='run_error'){
      setPaused(prev=>({...prev,[key]:true}));
      return notify(event.error);
    }
    if(event.type==='note_read')
      return setQueues(prev=>({...prev,[key]:(prev[key] ?? []).filter(q=>!event.noteIds.includes(q.id))}));
    if(event.type==='run_complete'){
      if(event.stopped) setPaused(prev=>({...prev,[key]:true}));
      // A message the agent didn't get to read sends as the next message instead.
      setQueues(prev=>prev[key]?.some(q=>q.waiting) ? {...prev,[key]:prev[key].map(({waiting:_waiting,...q})=>q)} : prev);
      setActivity(prev=>{const next={...prev};delete next[key];return next;});
      return;
    }
    if(event.type==='progress'||event.type==='status'){
      setActivity(prev=>{
        const a=prev[key];
        if(!a)return prev;
        return {...prev,[key]:nextProgress(a,event)};
      });
      return;
    }
    if(event.type==='terminal_chunk' || event.type==='terminal_done'){
      setJobs(prev=>{
        const current=prev[key]??{runId:'',log:''};
        if(event.type==='terminal_chunk')return {...prev,[key]:{...current,log:(current.log+event.text).slice(-30000)}};
        const result=event.result;
        return {...prev,[key]:{ runId:current.runId===result.runId?'':current.runId,
          log:current.log+'\n['+(result.killed?'Stopped':'Exit '+result.exitCode)+' · '+result.durationMs+' ms]\n'}};
      });
      return;
    }
    if(event.type==='fallback_triggered')return notify('Switched to '+PROVIDER_META[event.to].shortLabel);
    if(event.type==='escalation_triggered')return notify(event.reason);
    if((event.type==='diff_proposed' || event.type==='diff_updated') && event.proposal.status==='applied')refreshTree(v=>v+1);
    setRooms(prev=>prev.map(r=>{
      if(r.id!==key)return r;
      switch(event.type){
        case 'work_step': return {...r, messages:r.messages.map(m => m.id === event.messageId
          ? {...m, steps: mergeStep(m.steps, event.step)} : m)};
        case 'plan_updated': return {...r, messages:r.messages.map(m => m.id === event.messageId
          ? {...m, plans: mergePlan(m.plans, event.plan)} : m)};
        case 'message_added': return r.messages.some(m=>m.id===event.message.id)?r:{...r,messages:[...r.messages,event.message]};
        case 'message_updated': return {...r,messages:r.messages.map(m=>m.id===event.message.id?event.message:m)};
        case 'memory_updated': return {...r,memory:event.memory};
        case 'workstream_updated': return {...r,workstream:event.workstream};
        case 'diff_proposed':
        case 'diff_updated': return {...r,diffProposals:[event.proposal,...r.diffProposals.filter(p=>p.id!==event.proposal.id)]};
        default:return r;
      }
    }));
  }),[notify]);

  function pick(r:Room) {
    setRooms(prev=>[r,...prev.filter(a=>a.id!==r.id)]);
    select(r.id);setModal(null);setPreview(null);
  }

  const create = () => api.rooms.create('Room '+(rooms.length+1),root,room?.readOnlyWorkspace).then(pick).catch(notify);
  useEffect(()=>{
    const keys=(e:KeyboardEvent)=>{
      if(e.key==='Escape'){
        const target=e.target as Element;
        // Escape closes an open menu first, not the window behind it.
        if(target.closest('[popover]')) return;
        const free=target===document.body || (target.closest('.prompt-box') && !target.closest('[popover]'));
        // In another PC's room, Escape stops the work there, not here.
        if(busy && free && !modal && !preview && !remotePc) void api.orchestrator.abort(id).catch(notify);
        setModal(null);closePreview();
      }
      if(!modal && !preview && (e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase()==='n'){e.preventDefault();void create();}
      shortcut.current?.(e);
    };
    window.addEventListener('keydown',keys);
    return ()=>window.removeEventListener('keydown',keys);
  },[rooms,modal,preview,id,busy,remotePc]);

  // Alerts are kept only for rooms you are not looking at.
  useEffect(()=>{ if(id) void api.notifications.visible(id).catch(()=>undefined); },[id]);
  useEffect(()=>{setFinding(undefined);setPicked(null);},[id]);
  // Quote or ask about text selected in the conversation.
  useEffect(()=>{
    const show = () => window.setTimeout(()=>{
      const found = chatSelection();
      if(!found) return setPicked(null);
      const below = found.rect.top < 80;
      setPicked({text:found.text,x:Math.min(Math.max(found.rect.left+found.rect.width/2,130),window.innerWidth-130),y:below?found.rect.bottom:found.rect.top,below});
    });
    const hide = () => { if(document.getSelection()?.isCollapsed) setPicked(null); };
    const away = (event:Event) => { if(!(event.target instanceof Element) || !event.target.closest('.selection-actions')) setPicked(null); };
    document.addEventListener('mouseup',show);
    document.addEventListener('keyup',show);
    document.addEventListener('selectionchange',hide);
    document.addEventListener('scroll',away,true);
    return ()=>{
      document.removeEventListener('mouseup',show);
      document.removeEventListener('keyup',show);
      document.removeEventListener('selectionchange',hide);
      document.removeEventListener('scroll',away,true);
    };
  },[]);

  // Sends the next waiting message once a room is free.
  const ready = orderedTeam(team).length > 0;
  useEffect(()=>{
    if(!ready)return;
    for(const {id:target,mode} of rooms){
      const next = queues[target]?.[0];
      if(!next || activity[target] || sending[target] || paused[target]) continue;
      setQueues(prev=>({...prev,[target]:prev[target].filter(q=>q.id!==next.id)}));
      deliver(target,{text:next.text.trim() || reviewFiles,files:next.files},mode,()=>setQueues(prev=>({...prev,[target]:[next,...(prev[target] ?? [])]})));
    }
  },[rooms,queues,activity,sending,paused,ready]);

  if(!room) return <div className="startup"><Logo/><h1>AI Agent Room</h1>
    {error ? <><p>{error}</p><button onClick={load}>Retry</button>
      <button onClick={()=>void recover()}>Restore backup</button></>
    : <Loader2 className="animate-spin"/>}
  </div>;

  const draft = drafts[id] || {text:'', files:[]};
  function changeDraft(next:Draft) {setDrafts(prev=>({...prev,[id]:next}));}
  const execute = (task: Promise<Room>)=>task.then(replace).catch(notify);
  function patch(fields:RoomPatch){
    return api.rooms.update(id,fields).then(replace).catch(notify);
  }
  function memory(next:MemoryState){
    const delta=Object.fromEntries(Object.entries(next).filter(([key,v])=>
      key!=='updatedAt' && room.memory[key as keyof MemoryState]!==v));
    if(Object.keys(delta).length) void patch({memory:delta});
  }
  function enqueue(message:Draft){
    // A new queue starts running even if an earlier one was paused.
    if(!queues[id]?.length) setPaused(prev=>({...prev,[id]:false}));
    setQueues(prev=>({...prev,[id]:[...(prev[id] ?? []),{...message,id:crypto.randomUUID()}]}));
  }
  // Passes a waiting message to the working agent. It reads it at its next step.
  function sendNow(item:Queued){
    void api.orchestrator.note(id,{id:item.id,text:item.text}).then(taken=>{
      if(taken) setQueues(prev=>({...prev,[id]:(prev[id] ?? []).map(q=>q.id===item.id ? {...q,waiting:true} : q)}));
      else notify('The agents can’t read messages at this stage of their work. This one sends when they finish.');
    }).catch(notify);
  }
  function send(customText?:string){
    const custom = customText !== undefined;
    const text = customText ?? (draft.text.trim() || (draft.files.length ? reviewFiles : ''));
    if(!text.trim() || (!custom && files.pending)) return;
    if(!custom && draft.files.length > maxFiles) return notify('Remove files to send up to ' + maxFiles + ' at a time.');
    if(!orderedTeam(team).length){setModal('settings');return;}
    if(!custom)changeDraft({ text:'',files:[] });
    const message = {text,files:custom?[]:draft.files};
    if(busy) return enqueue(message);
    deliver(id,message,room.mode,()=>{
      if(!custom)setDrafts(prev=>prev[id]?.text || prev[id]?.files.length ? prev : {...prev,[id]:draft});
    });
  }
  async function chooseFolder(){
    try{
      const folder=await api.workspace.pickFolder();
      if(!folder || root===folder)return;
      const updated=await api.rooms.update(id,{workspacePath:folder});
      replace(updated);files.resetAttachments();setLeft(true);setShowFiles(true);
      setPreview(null);
    }catch(error){notify(error);}
  }
  async function terminal(command:string){
    if(job.runId || !root || room.readOnlyWorkspace || !command.trim()) return;
    const runId=crypto.randomUUID();
    setJobs(prev=>({...prev,[id]:{runId,log:job.log+'\n$ '+command+'\n'}}));
    try{ await api.terminal.run(id,command,runId); }
    catch(e){notify(e);}
    finally {setJobs(prev=>prev[id]?.runId===runId?{...prev,[id]:{...prev[id],runId:''}}:prev);}
  }
  function diff(action:'applyDiff'|'rejectDiff'|'revertDiff'|'refreshDiff',proposalId:string) {
    void api.workspace[action](id,proposalId).then(updated=>{
      replace(updated);refreshTree(v=>v+1);
      notify({applyDiff:'Change applied',rejectDiff:'Change rejected',revertDiff:'Change reverted',refreshDiff:'Diff refreshed. Review the new comparison.'}[action]);
    }).catch(notify);
  }
  const apply=(p:string)=>diff('applyDiff',p);
  const reject=(p:string)=>diff('rejectDiff',p);
  const renew=(p:string)=>diff('refreshDiff',p);
  const attach=files.attach;
  const openSettings=()=>{setSection('providers');setModal('settings');};
  const openClis=(agent?:ProviderId)=>{setFocusAgent(agent);setSection('clis');setModal('settings');};
  const help=()=>setModal('help');
  const fresh=()=>api.rooms.freshSprint(id).then(pick).catch(notify);
  const compact=()=>execute(api.orchestrator.compact(id).then(x=>x.room));
  const rescue=(messageId?:string)=>execute(api.orchestrator.warRoom(id,messageId));
  async function save(next:AppSettings) {
    setSettings(await api.settings.save(next));
    setCosts(await api.costs.get());
  }
  function checkpoint(){
    void api.rooms.checkpoint(id).then(()=>notify('Checkpoint saved. Find it in the archive beside Rooms.')).catch(notify);
  }
  function archive(){
    void api.rooms.delete(id).then(list=>{
      setQueues(prev=>({...prev,[id]:[]}));
      setRooms(list);select(list[0].id);notify((room.workstream?'Workstream':'Room')+' archived. Restore it from the archive beside Rooms.');
    }).catch(notify);
  }
  async function applyAll(proposalIds:string[]) {
    let count = 0;
    try {
      for(const proposalId of proposalIds){ replace(await api.workspace.applyDiff(id,proposalId));count++; }
      notify('Applied '+count+' changes');
    } catch(e) { notify((count?'Applied '+count+' of '+proposalIds.length+' changes, then stopped. ':'')+errorText(e)); }
    refreshTree(v=>v+1);
  }
  // Nothing useful can be set up before an agent is connected.
  const newWorkstream=()=>setModal(orderedTeam(team).length ? 'new-stream' : 'settings');
  async function startWorkstream(setup:WorkstreamSetup) {
    const created = await api.rooms.createWorkstream(setup);
    pick(created);
    if(window.innerWidth > 1240) setPanel('tasks');
    const goal = {text:setup.goal,files:[]};
    deliver(created.id,goal,created.mode,()=>setDrafts(prev=>({...prev,[created.id]:goal})));
  }
  const turnIntoWorkstream=()=>setModal(orderedTeam(team).length ? 'to-stream' : 'settings');
  // The room keeps its conversation, and the goal starts the work.
  async function toWorkstream(setup:WorkstreamSetup) {
    const changed = await api.rooms.toWorkstream(id,setup);
    replace(changed);
    setModal(null);
    if(window.innerWidth > 1240) setPanel('tasks');
    const goal = {text:setup.goal,files:[]};
    deliver(changed.id,goal,changed.mode,()=>setDrafts(prev=>({...prev,[changed.id]:goal})));
  }
  const carryOn=()=>send(room.workstream ? 'Continue with the remaining tasks.' : 'Continue from where you stopped.');
  function showTask(task:WorkstreamTask) {
    const message = [...room.messages].reverse().find(m=>m.workstream?.by==='agent' && m.workstream.taskId===task.id);
    document.getElementById('message-'+message?.id)?.scrollIntoView({block:'start'});
  }
  function ask(question:string) {
    setAsking(prev=>({...prev,[id]:true}));
    // The answer arrives as an event, so a run in the main chat keeps its own view.
    void api.orchestrator.askSide(id,question).catch(notify).finally(()=>setAsking(prev=>({...prev,[id]:false})));
  }
  const empty = !room.workstream && !room.messages.length && !run;
  const command = commands.find(c=>c.roomId===id);
  function playbook(book:Playbook, text:string){
    void patch({mode:book.mode});
    changeDraft({...draft,text:book.promptTemplate+text});
  }
  const toggleLock=()=>void patch({readOnlyWorkspace:!room.readOnlyWorkspace});
  function side(question?:string) {
    setPanel('side');
    if(question) ask(question);
    else focusEnd('.side-box textarea');
  }
  function quote(text:string) {
    const block = quoted(text)+'\n\n';
    changeDraft({...draft,text:draft.text.trim() ? draft.text.replace(/\s+$/,'')+'\n\n'+block : block});
    document.getSelection()?.removeAllRanges();
    setPicked(null);
    focusEnd('.prompt-box textarea');
  }
  function askAbout(text:string) {
    setSideDrafts(prev=>({...prev,[id]:quoted(text)+'\n\n'+(prev[id]?.trim() ? prev[id] : '')}));
    document.getSelection()?.removeAllRanges();
    setPicked(null);
    setPanel('side');
    focusEnd('.side-box textarea');
  }
  const forkAt = [...room.messages].reverse().find(m=>m.role==='assistant' && m.content.trim())?.id;
  function fork(messageId:string) {
    void api.rooms.fork(id,messageId).then(created=>{pick(created);notify('Forked into '+created.name+'. The original room is unchanged.');}).catch(notify);
  }
  const editor = (editors.find(e=>e.id===settings.editor) ?? editors[0])?.name;
  const openEditor=()=>void api.editors.open(id).then(name=>notify(name ? 'Opening in '+name : 'Opened the project folder')).catch(notify);
  const reveal=()=>void api.editors.reveal(id).catch(notify);
  const find=()=>{ if(room.messages.length) setFinding(Date.now()); };
  function openAlert(item:AppNotification) {
    // The app's own update notice has no agent. It opens Settings → General, where Update is.
    if(item.kind==='update' && !item.providerId){setSection('general');setModal('settings');return;}
    if(item.kind==='update') return openClis(item.providerId);
    if(!item.roomId) return;
    if(rooms.some(r=>r.id===item.roomId)) {select(item.roomId);setModal(null);}
    else notify('That room is no longer open. Look for it in the archive beside Rooms.');
  }
  const order = [...rooms.filter(r=>!r.workstream),...rooms.filter(r=>r.workstream)];
  const waitingRooms = new Set(commands.map(c=>c.roomId));
  const newer = updates.filter(updateReady);
  const folderName = (path?:string|null) => path?.split(/[\\/]/).filter(Boolean).at(-1);
  const palette:PaletteItem[] = [
    ...order.filter(r=>waitingRooms.has(r.id)).map(r=>({id:'need:'+r.id,group:'Needs you' as const,title:r.name,detail:'Waiting for your approval',icon:<CircleAlert/>,run:()=>select(r.id)})),
    ...order.filter(r=>!waitingRooms.has(r.id) && r.diffProposals.some(p=>p.status==='pending')).map(r=>{
      const count = r.diffProposals.filter(p=>p.status==='pending').length;
      return {id:'changes:'+r.id,group:'Needs you' as const,title:r.name,detail:count+(count===1?' change':' changes')+' to review',icon:<FileDiff/>,run:()=>{select(r.id);setPanel('changes');}};
    }),
    ...order.map((r,index)=>({id:'room:'+r.id,group:'Rooms' as const,title:r.name,
      detail:[r.id===id ? 'Open now' : r.workstream ? 'Workstream' : 'Room', activity[r.id] && 'Working', folderName(r.workspacePath)].filter(Boolean).join(' · '),
      icon:r.workstream?<Workflow/>:<MessageSquare/>,keys:index<9?'Ctrl '+(index+1):undefined,run:()=>select(r.id)})),
    {id:'new',group:'Actions',title:'New room',icon:<Plus/>,keys:'Ctrl N',run:()=>void create()},
    {id:'new-stream',group:'Actions',title:'New workstream',icon:<Workflow/>,keys:'Ctrl Shift N',run:newWorkstream},
    {id:'find',group:'Actions',title:'Find in chat',icon:<Search/>,keys:'Ctrl F',blocked:room.messages.length?'':'Nothing to find yet',run:find},
    {id:'side',group:'Actions',title:'Open the side chat',detail:'Ask without interrupting. Or type /btw in the message box.',icon:<MessageCircleQuestion/>,run:()=>side()},
    ...(room.workstream ? [{id:'tasks',group:'Actions' as const,title:'Open tasks',icon:<ListTodo/>,run:()=>setPanel('tasks')}] : []),
    {id:'changes',group:'Actions',title:'Review changes',icon:<FileDiff/>,run:()=>setPanel('changes')},
    {id:'terminal',group:'Actions',title:'Open the terminal',icon:<TerminalSquare/>,run:()=>setPanel('terminal')},
    {id:'memory',group:'Actions',title:'Open room memory',icon:<Brain/>,run:()=>setPanel('memory')},
    {id:'costs',group:'Actions',title:'Check costs',icon:<Coins/>,run:()=>setPanel('costs')},
    ...(room.workstream ? [] : [{id:'fork',group:'Actions' as const,title:'Fork room',detail:'Copy this room up to its latest reply',icon:<GitFork/>,
      blocked:busy ? 'Wait for the agents to finish' : forkAt ? '' : 'Needs a reply first',run:()=>forkAt && fork(forkAt)},
      {id:'to-stream',group:'Actions' as const,title:'Turn into workstream',detail:'Keep this conversation and let an orchestrator plan the rest',icon:<Workflow/>,
      blocked:busy ? 'Wait for the agents to finish' : '',run:turnIntoWorkstream}]),
    ...(editor ? [{id:'editor',group:'Actions' as const,title:'Open in '+editor,icon:<Code2/>,blocked:root?'':'Open a project folder first',run:openEditor}] : []),
    {id:'reveal',group:'Actions',title:'Show project folder',icon:<FolderSearch/>,blocked:root?'':'Open a project folder first',run:reveal},
    {id:'folder',group:'Actions',title:'Open project folder…',icon:<FolderOpen/>,blocked:busy?'Wait for the agents to finish':'',run:()=>void chooseFolder()},
    {id:'lock',group:'Actions',title:room.readOnlyWorkspace?'Allow file changes':'Lock project files',icon:room.readOnlyWorkspace?<UnlockKeyhole/>:<LockKeyhole/>,run:toggleLock},
    {id:'checkpoint',group:'Actions',title:'Save checkpoint',icon:<BookmarkPlus/>,blocked:busy?'Wait for the agents to finish':'',run:checkpoint},
    {id:'archive',group:'Actions',title:'Archive '+(room.workstream?'workstream':'room'),icon:<Archive/>,run:archive},
    {id:'archived',group:'Actions',title:'Archived rooms',icon:<ArchiveRestore/>,run:()=>void openArchive()},
    {id:'settings',group:'Actions',title:'Settings',icon:<Settings2/>,keys:'Ctrl ,',run:openSettings},
    {id:'clis',group:'Actions',title:'Agent CLIs',detail:newer.length ? newer.map(u=>u.name+' '+u.latest).join(', ')+' available' : 'Versions and updates',icon:<CircleArrowUp/>,run:()=>openClis(newer[0]?.providerId)},
    {id:'check',group:'Actions',title:'Check for agent CLI updates',icon:<RefreshCw/>,run:()=>{openClis();void api.agentClis.check().then(setUpdates).catch(notify);}},
    {id:'sidebar',group:'Actions',title:(left?'Hide':'Show')+' the sidebar',icon:<PanelLeft/>,keys:'Ctrl B',run:()=>setLeft(!left)},
    {id:'inspector',group:'Actions',title:(panel?'Hide':'Show')+' the inspector',icon:<PanelRight/>,keys:'Ctrl J',run:()=>setPanel(panel?null:room.workstream?'tasks':'memory')},
    {id:'shortcuts',group:'Actions',title:'Keyboard shortcuts',icon:<Keyboard/>,keys:'Ctrl /',run:()=>setModal('shortcuts')},
    {id:'help',group:'Actions',title:'Quick guide',icon:<CircleHelp/>,run:help},
    ...(busy ? [{id:'stop',group:'Actions' as const,title:'Stop the agents',icon:<Square/>,keys:'Esc',run:()=>void api.orchestrator.abort(id).catch(notify)}] : []),
  ];
  // Shortcuts that need the open room. Escape and Ctrl N are handled earlier.
  shortcut.current = (e:KeyboardEvent)=>{
    if(!(e.ctrlKey || e.metaKey) || e.altKey || preview) return;
    const key = e.key.toLowerCase();
    const take = (work:()=>void)=>{e.preventDefault();work();};
    if(key==='k' || (e.shiftKey && key==='p')) return take(()=>setModal(modal==='palette'?null:modal?modal:'palette'));
    if(modal && modal!=='shortcuts') return;
    if(key==='/' || e.code==='Slash') return take(()=>setModal(modal==='shortcuts'?null:'shortcuts'));
    if(modal) return;
    if(e.shiftKey && key==='n') return take(newWorkstream);
    if(e.shiftKey) return;
    if(key===',') return take(openSettings);
    if(key==='b') return take(()=>setLeft(!left));
    if(key==='j') return take(()=>setPanel(panel?null:room.workstream?'tasks':'memory'));
    if(key==='f') return take(find);
    if(key==='l'){ const found = chatSelection(); if(found) take(()=>quote(found.text)); return; }
    if(e.key==='PageUp' || e.key==='PageDown'){
      const at = order.findIndex(r=>r.id===id);
      return take(()=>select(order[(at+(e.key==='PageDown'?1:order.length-1))%order.length].id));
    }
    if(/^[1-9]$/.test(e.key) && order[Number(e.key)-1]) return take(()=>select(order[Number(e.key)-1].id));
  };
  const actions:RoomActions = {newRoom:()=>void create(),fresh,checkpoint,compact,warRoom:()=>rescue(),toggleLock,
    newWorkstream,workstream:()=>setModal('stream'),
    openFolder:()=>void chooseFolder(),panel:setPanel,help,settings:openSettings,playbook,side};
  const contextNote = !settings.autoCompactContext ? 'Automatic summaries are off in Settings.'
    : room.workstream ? 'When it fills up, older messages are summarized automatically. Agents keep working.'
    : 'When it fills up, older messages are summarized before your next message.';
  const composer = <Composer key={'composer-'+id} room={room} draft={draft} team={team} health={health} contextNote={contextNote} empty={empty} busy={busy} onPatch={patch}
    queue={queues[id] ?? []} paused={!!paused[id]} onQueue={next=>setQueues(prev=>({...prev,[id]:next}))}
    onResume={()=>setPaused(prev=>({...prev,[id]:false}))} onSendNow={sendNow}
    onDraft={changeDraft} onSend={()=>send()} actions={actions} onAttach={attach}
    onFiles={files.browse} onPreview={file=>{previewVersion.current++;setPreview({file,attached:true});}} pending={files.pending} onPaste={files.paste}
    geminiAgy={usesAgy(clis.gemini)} onEffort={(p,effort)=>void save({...settings,providers:{...settings.providers,[p]:{...settings.providers[p],reasoningEffort:effort}}}).catch(notify)}
    onStop={()=>void api.orchestrator.abort(id).catch(notify)} status={run ? run.status + ' · ' + duration(Math.max(0, now-run.start)) : 'Starting…'}/>;
  return <div className="shell" ref={shell} {...files.dropHandlers}>
    {left && <Sidebar key={id+root+refresh} rooms={rooms} room={room} settings={settings} team={team}
      busy={Object.fromEntries(Object.keys(activity).map(id=>[id,true]))}
      waiting={new Set(commands.map(c=>c.roomId))} live={activity}
      asking={commands.reduce<Record<string,ProviderId[]>>((all,c)=>({...all,[c.roomId]:[...(all[c.roomId]??[]),c.providerId]}),{})}
      files={tree} showFiles={showFiles} onFiles={()=>setShowFiles(!showFiles)} onRefresh={()=>refreshTree(v=>v+1)}
      onRoom={select} onNew={create} onNewStream={newWorkstream} onPick={chooseFolder} onRename={name=>patch({name})}
      onArchived={()=>void openArchive()}
      onPreview={previewProjectFile}
      onAttach={attach} onPlaybook={book=>playbook(book,draft.text)}
      onSettings={openSettings} onHelp={help} onError={notify} updates={updates} onUpdates={openClis}
      pcs={pcs} remote={remotePc ? remote : null} onRemote={(pc,roomId)=>setRemote({pc,room:roomId})} onHide={()=>setLeft(false)}/>}
    <main className="stage">
      {remotePc ? <RemoteRoom key={remotePc.id+'/'+remote!.room} pc={remotePc} roomId={remote!.room} team={team}
        showSidebar={left} toggleLeft={()=>setLeft(!left)}/> : <>
      <TopBar key={"top-"+id} room={room} health={health} contextNote={contextNote} costs={costs} running={!!run} showSidebar={left}
        tab={panel} onPanel={setPanel} toggleLeft={()=>setLeft(!left)} canCollaborate={orderedTeam(team).length>1}
        onToggleLock={toggleLock}
        onPick={chooseFolder} onHelp={help} onCompact={compact} onFresh={fresh} onRescue={()=>rescue()} onArchive={archive} onCheckpoint={checkpoint} onWorkstream={()=>setModal('stream')} onToWorkstream={turnIntoWorkstream}
        alerts={alerts} onAlertsSeen={()=>void api.notifications.read().then(setAlerts).catch(notify)} onAlert={openAlert}
        onClearAlerts={()=>void api.notifications.clear().then(setAlerts).catch(notify)}
        forkAt={forkAt} onFork={fork} onFind={find} editor={editor} onEditor={openEditor} onReveal={reveal}/>
      {room.workstream && <WorkstreamBar key={'goal-'+id} room={room} busy={busy} tab={panel} onPanel={setPanel}/>}
      {room.forkedFrom && room.messages.length===room.forkedFrom.messageCount && !forkNoted[id] && <div className="notice" role="status"><GitFork size={17}/>
        <span>Forked from {room.forkedFrom.name}. {root ? 'Both rooms work in the same project folder, so applied changes show up in both.' : 'The original room is unchanged.'}</span>
        <button className="icon-button" aria-label="Dismiss" title="Dismiss" onClick={()=>setForkNoted(prev=>({...prev,[id]:true}))}><X/></button>
      </div>}
      {room.importedFrom && room.messages.length===room.importedFrom.messageCount && !forkNoted[id] && <div className="notice" role="status"><Import size={17}/>
        <span>Imported from {room.importedFrom.source==='claude'?'Claude Code':'Codex'}.{room.importedFrom.skipped>0 && ' Tool calls, tool output and agent instructions were left out.'}
          {root ? ' Project files are locked. Allow changes when you want agents to edit them.' : room.importedFrom.folder ? ' Its project folder was not found, so no project is open.' : ''}</span>
        <button className="icon-button" aria-label="Dismiss" title="Dismiss" onClick={()=>setForkNoted(prev=>({...prev,[id]:true}))}><X/></button>
      </div>}
      {notice && <div className="notice" role="status"><AlertCircle size={17}/><span>{notice.text}</span>
        {notice.restore && <button onClick={()=>void recover()}>Restore backup</button>}
        <button className="icon-button" aria-label="Dismiss" title="Dismiss" onClick={()=>setNotice(null)}><X/></button>
      </div>}
      {!empty && <ProjectPreview.Provider value={previewProjectFile}>
        <RoomTimeline key={"timeline-"+id} room={room} settings={team} isRunning={!!run} run={run}
        live={liveWork(room, run, commands.filter(c=>c.roomId===id))}
        onSecondOpinion={(m,p)=>execute(api.orchestrator.secondOpinion(id,m,p))}
        onHandOff={p=>execute(api.orchestrator.handOff(id,p))} onTriggerWarRoom={rescue}
        onSynthesizeCouncil={m=>execute(api.orchestrator.synthesizeCouncil(id,m))}
        onRetryCouncilEntry={(m,p)=>execute(api.orchestrator.retryCouncilEntry(id,m,p))}
        onApplyDiff={apply} onRejectDiff={reject} onRefreshDiff={renew} onRevertDiff={p=>diff('revertDiff',p)}
        onApplyAll={ids=>void applyAll(ids)} onContinue={carryOn} onFork={fork} finding={finding} onCloseFind={()=>setFinding(undefined)}/>
      </ProjectPreview.Provider>}
      {run && !run.messageId && run.text && <div className="live-preview">
        <AgentMark id={run.agent}/><b>{PROVIDER_META[run.agent].shortLabel}</b><pre>{run.text.slice(-1000)}</pre>
      </div>}
      {command && <CommandApproval key={command.id} request={command} stream={!!room.workstream}
        onAnswer={approved=>void api.orchestrator.answerCommand(command.id,approved).catch(notify)}
        onAlways={()=>void (async()=>{
          // Save the choice first, so commands asked for from now on run straight away.
          replace(await api.rooms.update(id,room.workstream ? {workstream:{autonomy:'full'}} : {autoCommands:true}));
          for(const waiting of commands.filter(c=>c.roomId===id)) await api.orchestrator.answerCommand(waiting.id,true);
        })().catch(notify)}/>}
      {room.workstream && !busy && <StoppedLine room={room} onContinue={carryOn}/>}
      {composer}
      {files.dragging && <div className="file-drop" role="status">
        <div><Paperclip size={28}/><strong>Drop files to attach</strong>
          <span>Add them to your message in {room.name}</span></div>
      </div>}
      </>}
    </main>

    {panel && !remotePc && <ProjectPreview.Provider value={previewProjectFile}><InspectorPanel key={id} tab={panel} setTab={setPanel} onClose={()=>setPanel(null)}
      room={room} settings={settings} costs={costs} terminalLog={job.log} terminalRunning={!!job.runId}
      onUpdateMemory={memory} busy={!!run || !!job.runId}
      onVerifyDiff={proposalId=>execute(api.workspace.verifyDiff(id,proposalId))}
      onExportMemory={()=>{if(root)void api.workspace.exportMemory(id,root,room.memory).then(path=>{notify('Saved '+path);refreshTree(v=>v+1);}).catch(notify);}}
      onApplyDiff={apply} onRejectDiff={reject} onRevertDiff={p=>diff('revertDiff',p)} onRefreshDiff={renew}
      onRunTerminal={terminal} onKillTerminal={()=>void api.terminal.kill(job.runId).catch(notify)}
      onClearTerminal={()=>setJobs(prev=>({...prev,[id]:{...job,log:''}}))}
      onSendTerminalToRoom={log=>send('Diagnose the errors in this output and suggest a fix.\n\n'+log.slice(-4000))}
      onUpdateTestCommand={testCommand=>void patch({testCommand})}
      onResetCosts={()=>void api.costs.reset().then(setCosts).catch(notify)}
      onSaveSettings={next=>void save(next).catch(notify)}
      working={busy} asking={!!asking[id]} onShowTask={showTask} onRetryTask={task=>send('Run '+taskName(task)+' again and check the result.')}
      onAsk={ask} onStopAsk={()=>void api.orchestrator.stopSide(id).catch(notify)} team={team}
      sideDraft={sideDrafts[id] ?? ''} onSideDraft={text=>setSideDrafts(prev=>({...prev,[id]:text}))}/></ProjectPreview.Provider>}
    {modal==='to-stream' && !room.workstream && <WorkstreamDialog team={team} geminiAgy={usesAgy(clis.gemini)} folder={root ?? null} from={room}
      onPickFolder={api.workspace.pickFolder} onSubmit={toWorkstream} onClose={()=>setModal(null)}/>}
    {modal==='new-stream' && <WorkstreamDialog team={team} geminiAgy={usesAgy(clis.gemini)} folder={root} onPickFolder={api.workspace.pickFolder} onSubmit={startWorkstream} onClose={()=>setModal(null)}/>}
    {modal==='stream' && room.workstream && <WorkstreamDialog team={team} geminiAgy={usesAgy(clis.gemini)} folder={root} room={room} busy={busy} onPickFolder={api.workspace.pickFolder}
      onSubmit={async ({goal,orchestrator,agent,agents,parallel,check,autonomy})=>{replace(await api.rooms.update(id,{workstream:{goal,orchestrator,agent,agents,parallel,check,autonomy}}));setModal(null);}} onClose={()=>setModal(null)}/>}
    {modal==='settings' && <SettingsModal isOpen settings={settings} cliStatus={clis} secretStatus={secrets}
      onSaveSettings={async next=>{await save(next);void api.providers.detectClis().then(setClis).catch(notify);void api.editors.list().then(setEditors).catch(()=>undefined);}}
      onSaveApiKey={async (id,key)=>setSecrets(await api.secrets.setKey(id,key))}
      onRefreshClis={async()=>setClis(await api.providers.detectClis())}
      onClose={()=>setModal(null)} onTestProvider={api.providers.test} onListProviderModels={api.providers.listModels}
      section={section} agent={focusAgent} updates={updates} onCheckUpdates={()=>api.agentClis.check().then(setUpdates)}
      onUpdateCli={cli=>api.agentClis.update(cli).finally(()=>void api.providers.detectClis().then(setClis).catch(notify))}
      onCancelCliUpdate={cli=>void api.agentClis.cancel(cli).catch(notify)}
      onImported={created=>{pick(created);notify('Imported '+created.messages.length+' messages into '+created.name+'.');}}/>}
    {preview && <FilePreviewModal file={preview.file} lines={preview.lines} onClose={closePreview}
      onAttach={preview.attached || preview.lines ? undefined : ()=>files.attachPrepared([preview.file])}/>} 
    <HelpModal isOpen={modal==='help'} onClose={()=>setModal(null)}/>
    {modal==='archive' && <div className="overlay"><section className="archive-dialog" role="dialog" aria-modal="true" tabIndex={-1} aria-label="Archived rooms">
      <header>Archive &amp; checkpoints<button aria-label="Close" onClick={()=>setModal(null)}><X size={18}/></button></header>
      {archiveIssue && <div className="archive-issue" role="alert"><span>{archiveIssue}</span>
        <button onClick={()=>void recover().then(openArchive)}>Restore backup</button></div>}
      <p>{archived.length ? 'Restoring opens the saved room. Your project files stay unchanged.' : 'Use Room actions to archive a room or save a checkpoint.'}</p>
      {archived.length > 4 && <label className="archive-search"><Search size={15}/>
        <input value={archiveQuery} onChange={e=>setArchiveQuery(e.target.value)} placeholder="Search the archive" aria-label="Search the archive"/></label>}
      {archived.filter(r=>r.name.toLowerCase().includes(archiveQuery.trim().toLowerCase())).map(r=>purging===r.id
        ? <div key={r.id} className="archive-confirm" role="alert"><span>Delete {r.name} permanently? It can’t be restored afterwards. Project files are not touched.</span>
          <button className="danger" onClick={()=>void api.rooms.purge(r.id).then(list=>{setArchived(list);setPurging(null);notify('Deleted '+r.name+' permanently.');}).catch(notify)}>Delete</button>
          <button onClick={()=>setPurging(null)}>Cancel</button></div>
        : <div key={r.id} className="archive-row"><button onClick={()=>void api.rooms.restore(r.id).then(pick).catch(notify)}>
          <ArchiveRestore size={17}/><span>{r.name}<time>{new Date(r.updatedAt).toLocaleString()}</time></span><small>Restore</small></button>
          <button className="icon-button" title="Delete permanently" aria-label={'Delete '+r.name+' permanently'} onClick={()=>setPurging(r.id)}><Trash2 size={16}/></button></div>)}
      {archived.length > 4 && archiveQuery.trim() && !archived.some(r=>r.name.toLowerCase().includes(archiveQuery.trim().toLowerCase())) && <p>No archived room matches.</p>}
    </section></div>}
    {modal==='palette' && <CommandPalette items={palette} root={root || undefined} onClose={()=>setModal(null)} onFile={path=>void previewProjectFile(path)}/>}
    {modal==='shortcuts' && <div className="overlay" onMouseDown={e=>{if(e.target===e.currentTarget)setModal(null);}}>
      <section className="archive-dialog" role="dialog" aria-modal="true" tabIndex={-1} aria-label="Keyboard shortcuts">
        <header>Keyboard shortcuts<button aria-label="Close" onClick={()=>setModal(null)}><X size={18}/></button></header>
        <dl className="shortcuts">{SHORTCUTS.map(([keys,text])=><div key={keys}><dt><kbd>{keys}</kbd></dt><dd>{text}</dd></div>)}</dl>
      </section></div>}
    {picked && !modal && <div className={'popup selection-actions'+(picked.below?' below':'')} style={{left:picked.x,top:picked.y}}>
      <button onMouseDown={e=>e.preventDefault()} onClick={()=>quote(picked.text)}><Quote/>Quote<small>Ctrl L</small></button>
      <button onMouseDown={e=>e.preventDefault()} onClick={()=>askAbout(picked.text)}><MessageCircleQuestion/>Ask in side chat</button>
    </div>}
    {toast && <button className="toast" onClick={()=>setToast('')} role="status"><AlertCircle size={17}/>{toast}<X size={15}/></button>}
  </div>;
}

export default App;
