import { KeyboardEvent, ReactNode, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Archive, ArrowUp, ArrowUpRight, AtSign, BookmarkPlus, Bug, ChevronDown, CircleHelp, CodeXml, Coins, Crown, Brain,
  FileCode2, FileDiff, FileText, Flame, Folder, FolderOpen, FolderSearch, GitBranch, ListPlus, ListTodo, Loader2, LockKeyhole, MessageCircleQuestion, MessageSquareShare, Minimize2, Paperclip,
  Pencil, Play, Plus, ScanSearch, Settings2, ShieldOff, SlidersHorizontal, Slash, Sparkles, Square, TerminalSquare, Users, Workflow, X } from 'lucide-react';
import { Attachment, maxFiles } from '../../shared/attachments';
import { AppSettings, ContextHealth, Playbook, ProviderId, ReasoningEffort, Room, RoomPatch } from '../../shared/types';
import { BUILTIN_PLAYBOOKS, effectiveEffort, effortLevels, PROVIDER_META, REASONING_EFFORTS } from '../../shared/pricing';
import { orderedTeam, pipelineTeam, resolveLead } from '../../shared/team';
import { effortName, modelName, streamAgents } from '../../shared/workstream';
import { displaySize } from '../attachments';
import { matchCommands, matchFiles, pastPrompts, tokenAt } from '../composer';
import type { InspectorTab } from './InspectorPanel';
import { TeamArtwork, AgentMark } from './Brand';
import { Menu, MenuItem, openMenu } from './Menu';
import { AutonomyMenu } from './WorkstreamDialog';

export type Draft = { text: string; files: Attachment[] };
// waiting: passed to the working agent, which reads it at its next step.
export type Queued = Draft & { id: string; waiting?: boolean };

const modes = [
  { id: 'lead', title: 'Lead', icon: Crown, desc: 'One agent leads and can consult teammates' },
  { id: 'council', title: 'Council', icon: Users, desc: 'Every agent answers, then a judge combines them' },
  { id: 'pipeline', title: 'Pipeline', icon: GitBranch, desc: 'Plan, build and review in sequence' }
] as const;
const starters = [
  { title: 'Find a bug', desc: 'Trace a problem to its cause', icon: Bug, tone: 'peach', mode: 'lead', prompt: 'Diagnose this bug, explain its root cause and propose a minimal fix.\n\nWhat I observed: ' },
  { title: 'Review code', desc: 'Compare agent feedback', icon: ScanSearch, tone: 'blue', mode: 'council', prompt: 'Review the following code for correctness, performance and missing tests. Prioritize the most important findings.\n\n' },
  { title: 'Build a feature', desc: 'Plan, implement and verify', icon: CodeXml, tone: 'violet', mode: 'pipeline', prompt: 'Design, implement and review the following feature. Include verification steps.\n\n' },
] as const;
const stages = ['Plan', 'Build', 'Review'];

export interface RoomActions {
  newRoom: () => void; fresh: () => void; checkpoint: () => void; compact: () => void; warRoom: () => void;
  // Opens the setup for a new workstream, or the settings of this one.
  newWorkstream: () => void; workstream: () => void;
  toggleLock: () => void; openFolder: () => void; panel: (tab: InspectorTab) => void; help: () => void; settings: () => void;
  // Opens the side chat, and asks the question there when there is one.
  side: (question?: string) => void;
  // Starts the message with the playbook's instructions, followed by the given text.
  playbook: (book: Playbook, text: string) => void;
}

interface Props {
  room: Room; team: AppSettings; health: ContextHealth; draft: Draft; empty: boolean; busy: boolean; status: string; pending: boolean;
  queue: Queued[]; paused: boolean; actions: RoomActions;
  onDraft: (draft: Draft) => void; onPatch: (patch: RoomPatch) => void; onSend: () => void; onStop: () => void;
  onQueue: (queue: Queued[]) => void; onResume: () => void;
  // Passes a waiting message to the agent now, without stopping its work.
  onSendNow?: (item: Queued) => void;
  onPreview: (file: Attachment) => void; onPaste: React.ClipboardEventHandler<HTMLTextAreaElement>;
  onFiles: () => void; onAttach: (path: string) => void; onEffort: (id: ProviderId, effort: ReasoningEffort) => void;
  // Whether Gemini's CLI is Antigravity, which has effort levels that Gemini CLI lacks.
  geminiAgy?: boolean;
}

interface Command { id: string; title: string; icon: ReactNode; blocked: string; run: (text: string) => void }
interface Option { key: string; label: string; detail: string; icon: ReactNode; blocked?: string; choose: () => void }

function ContextRing({ percent }: { percent: number }) {
  return <svg width="18" height="18" viewBox="0 0 20 20" aria-hidden="true">
    <circle cx="10" cy="10" r="8" fill="none" stroke="#454b4f" strokeWidth="2.5"/>
    <circle cx="10" cy="10" r="8" fill="none" stroke={percent >= 80 ? '#f4ba73' : 'var(--accent)'} strokeWidth="2.5"
      pathLength="100" strokeDasharray={percent + ' 100'} transform="rotate(-90 10 10)"/>
  </svg>;
}

export function Composer({ room, team, health, draft, empty, busy, status, pending, queue, paused, actions, onDraft, onPatch, onSend, onStop,
  onQueue, onResume, onSendNow, onPreview, onPaste, onFiles, onAttach, onEffort, geminiAgy = true }: Props) {
  const input = useRef<HTMLTextAreaElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const moveCaret = useRef<number>();
  const [caret, setCaret] = useState(0);
  const [closed, setClosed] = useState(true);
  const [index, setIndex] = useState(0);
  const [found, setFound] = useState<{ query: string; paths: string[] } | null>(null);
  const [recalled, setRecalled] = useState(-1);

  const agents = orderedTeam(team);
  const stream = room.workstream;
  const council = !stream && room.mode === 'council', lead = !stream && room.mode === 'lead', pipeline = !stream && room.mode === 'pipeline';
  const mode = modes.find(m => m.id === room.mode)!;
  const selected = resolveLead(team, council ? room.judgeProvider : room.leadProvider);
  const mention = lead && agents.find(p => new RegExp('^\\s*@' + p.id + '\\b', 'i').test(draft.text));
  const routing = mention ? mention.id : selected;
  const chain = pipeline && agents.length ? pipelineTeam(team) : agents;
  const names = chain.map(a => PROVIDER_META[a.id].shortLabel);
  const doers = stream ? streamAgents(stream) : [];
  const route = stream ? modelName(stream.orchestrator) + ' plans and checks · ' + (doers.length > 1
    ? doers.map(a => PROVIDER_META[a.providerId].shortLabel).join(', ') + ' do the tasks' + ((stream.parallel ?? 1) > 1 ? ', ' + stream.parallel + ' at once' : '')
    : modelName(stream.agent) + ' does the tasks')
    : lead ? PROVIDER_META[routing].shortLabel + ' leads · Can consult teammates'
    : council ? 'Council · ' + names.join(', ') : names.join(' → ');
  // Show the levels the lead's model can use, and the level it really runs at.
  const levels = effortLevels(routing, team.providers[routing], geminiAgy);
  const effort = REASONING_EFFORTS.find(e => e.id === effectiveEffort(routing, team.providers[routing], geminiAgy));
  const percent = Math.min(100, Math.round(health.ratio * 100));
  const root = room.workspacePath;
  const tooMany = draft.files.length > maxFiles;
  const canSend = !!(draft.text.trim() || draft.files.length) && !pending && !tooMany;
  const history = pastPrompts(room.messages);
  const later = busy ? 'Available when the agents finish' : '';

  const focus = () => input.current?.focus();
  function placeCaret() {
    if (moveCaret.current === undefined) return;
    input.current!.setSelectionRange(moveCaret.current, moveCaret.current);
    setCaret(moveCaret.current);
    moveCaret.current = undefined;
  }
  function write(text: string, position = text.length) {
    moveCaret.current = position;
    // Choosing a name that is already typed in full only moves the cursor.
    if (text === draft.text) placeCaret(); else onDraft({ ...draft, text });
  }
  useLayoutEffect(placeCaret, [draft.text]);

  function startPlaybook(book: Playbook, text: string) {
    actions.playbook(book, text);
    // Type after the instructions, not where the command was.
    moveCaret.current = undefined;
  }

  const commands: Command[] = [
    ...(stream ? [{ id: 'goal', title: 'Change the goal, models or autonomy', icon: <SlidersHorizontal/>, blocked: '', run: actions.workstream }]
    : [...modes.map(m => ({ id: m.id, title: m.desc, icon: <m.icon/>, blocked: later, run: () => onPatch({ mode: m.id }) })),
    { id: 'agent', title: 'Choose the ' + (council ? 'judge' : 'lead agent') + ' and effort', icon: <SlidersHorizontal/>, blocked: later, run: () => openMenu('agent-menu') },
    { id: 'warroom', title: 'Ask every agent to solve this together', icon: <Flame/>,
      blocked: later || (agents.length < 2 ? 'Connect a second agent first' : room.messages.length ? '' : 'Send a message first'), run: actions.warRoom },
    { id: 'fresh', title: 'Continue in a new room with this room’s memory', icon: <Sparkles/>, blocked: '', run: actions.fresh }]),
    { id: 'attach', title: 'Attach files or images', icon: <Paperclip/>, blocked: '', run: onFiles },
    { id: 'folder', title: 'Open a project folder', icon: <FolderOpen/>, blocked: later, run: actions.openFolder },
    { id: 'compact', title: 'Summarize older messages to free up context', icon: <Minimize2/>,
      blocked: later || (health.activeMessageCount <= 4 ? 'Needs more than 4 messages' : ''), run: actions.compact },
    { id: 'readonly', title: room.readOnlyWorkspace ? 'Allow file changes again' : 'Lock project files and stop active work', icon: <LockKeyhole/>, blocked: '', run: actions.toggleLock },
    { id: 'checkpoint', title: 'Save a copy of this room', icon: <BookmarkPlus/>, blocked: later, run: actions.checkpoint },
    { id: 'new', title: 'Create a room', icon: <Plus/>, blocked: '', run: actions.newRoom },
    { id: 'workstream', title: 'Give agents a goal and let an orchestrator run it', icon: <Workflow/>, blocked: '', run: actions.newWorkstream },
    ...(stream ? [{ id: 'tasks', title: 'Open the task list', icon: <ListTodo/>, blocked: '', run: () => actions.panel('tasks') }] : []),
    { id: 'btw', title: 'Ask on the side: /btw then your question', icon: <MessageCircleQuestion/>, blocked: '',
      run: (text: string) => write('/btw ' + text.replace(/^\s+/, ''), 5) },
    { id: 'side', title: stream ? 'Ask about the work without interrupting it' : 'Open the side chat', icon: <MessageCircleQuestion/>, blocked: '', run: () => actions.side() },
    { id: 'changes', title: 'Review proposed changes', icon: <FileDiff/>, blocked: '', run: () => actions.panel('changes') },
    { id: 'terminal', title: 'Open the terminal', icon: <TerminalSquare/>, blocked: '', run: () => actions.panel('terminal') },
    { id: 'memory', title: 'Open room memory', icon: <Brain/>, blocked: '', run: () => actions.panel('memory') },
    { id: 'costs', title: 'Check spending and caps', icon: <Coins/>, blocked: '', run: () => actions.panel('costs') },
    { id: 'settings', title: 'Connect and configure agents', icon: <Settings2/>, blocked: '', run: actions.settings },
    { id: 'help', title: 'Open the quick guide', icon: <CircleHelp/>, blocked: '', run: actions.help },
    ...(stream ? [] : BUILTIN_PLAYBOOKS).map(book => ({ id: book.id, title: 'Playbook: ' + book.name, icon: <Sparkles/>, blocked: later,
      run: (text: string) => startPlaybook(book, text) })),
    ...(busy ? [{ id: 'stop', title: 'Stop the agents', icon: <Square/>, blocked: '', run: onStop }] : []),
  ];

  const token = closed ? undefined : tokenAt(draft.text, caret);
  const query = token?.query ?? '';
  const searching = token?.kind === 'mention' && !!root && found?.query !== query;
  useEffect(() => {
    if (token?.kind !== 'mention' || !root) return;
    let current = true;
    const show = (paths: string[]) => { if (current) setFound({ query, paths }); };
    const timer = window.setTimeout(() => void window.agentRoom.workspace.find(root, query).then(show, () => show([])), 80);
    return () => { current = false; window.clearTimeout(timer); };
  }, [token?.kind, query, root]);
  useEffect(() => setFound(null), [root]);

  // Takes the typed /command or @mention out and puts the replacement in its place.
  function swap(replacement: string) {
    const { start, end } = token!;
    const after = draft.text.slice(end);
    const tail = replacement.endsWith(' ') || !replacement ? after.replace(/^ /, '') : after;
    const text = draft.text.slice(0, start) + replacement + tail;
    write(text, start + replacement.length);
    return text;
  }
  let options: Option[] = [];
  if (token?.kind === 'command') options = matchCommands(commands, query).map(({ id, title, icon, blocked, run }) =>
    ({ key: id, label: '/' + id, detail: title, icon, blocked, choose: () => run(swap('')) }));
  if (token?.kind === 'mention') {
    const starting = lead && !draft.text.slice(0, token.start).trim();
    options = [
      ...(starting ? agents.filter(a => a.id.startsWith(query.toLowerCase())) : []).map(a => ({ key: a.id, label: '@' + a.id,
        detail: PROVIDER_META[a.id].shortLabel + ' leads this message', icon: <AgentMark id={a.id} size={17}/>, choose: () => { swap('@' + a.id + ' '); } })),
      // Earlier results only help while the same name is being typed further.
      ...matchFiles(root && found && query.startsWith(found.query) ? found.paths : [], query).map(path => {
        const folder = path.endsWith('/');
        const parts = path.replace(/\/$/, '').split('/');
        return { key: 'file:' + path, label: parts.at(-1)!, detail: parts.slice(0, -1).join('/') || (folder ? 'Folder' : 'Project root'),
          icon: folder ? <Folder/> : <FileCode2/>, choose: () => { swap(path + ' '); if (!folder) onAttach(path); } };
      }),
    ];
  }
  const open = options.length > 0;
  const active = Math.min(index, options.length - 1);
  useEffect(() => setIndex(0), [token?.kind, query]);
  useLayoutEffect(() => {
    const element = list.current!;
    if (open === element.matches(':popover-open')) return;
    if (open) element.showPopover(); else element.hidePopover();
  }, [open]);
  useEffect(() => { list.current!.querySelector('[aria-selected=true]')?.scrollIntoView({ block: 'nearest' }); }, [active, open]);

  function choose(option: Option) {
    if (option.blocked) return;
    focus();
    option.choose();
  }
  function submit() {
    if (!agents.length) return actions.settings();
    // A question for the side chat never waits behind the main work.
    const aside = /^\/btw(?:\s+([\s\S]*))?$/.exec(draft.text.trim());
    if (aside) {
      const question = aside[1]?.trim();
      if (question) onDraft({ ...draft, text: '' });
      return actions.side(question);
    }
    if (!canSend) return;
    setRecalled(-1);
    onSend();
  }
  // Puts a waiting message back in the box so it can be changed.
  function edit(item: Queued) {
    onQueue(queue.filter(q => q.id !== item.id));
    moveCaret.current = undefined;
    onDraft({ text: [item.text, draft.text].filter(t => t.trim()).join('\n\n'), files: [...item.files, ...draft.files] });
    focus();
  }
  function recall(step: 1 | -1) {
    const target = input.current!;
    const browsing = recalled >= 0 && history[recalled] === draft.text;
    const blank = !draft.text && !draft.files.length;
    if (target.selectionStart !== target.selectionEnd || !(browsing || (blank && step === 1))) return false;
    // Move through the lines of a longer message before leaving it.
    const at = target.selectionStart;
    if (step === 1 ? draft.text.slice(0, at).includes('\n') : draft.text.slice(at).includes('\n')) return false;
    if (blank && queue.length) { edit(queue.at(-1)!); return true; }
    const next = (browsing ? recalled : -1) + step;
    if (next >= history.length) return browsing;
    setRecalled(next);
    write(history[next] ?? '');
    return true;
  }
  function onKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    // Enter also confirms a word in Chinese, Japanese and Korean input.
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    const { key } = event;
    const plain = !event.shiftKey && !event.ctrlKey && !event.metaKey && !event.altKey;
    const handled = () => { event.preventDefault(); event.stopPropagation(); };
    if (open && plain) {
      if (key === 'ArrowDown' || key === 'ArrowUp') {
        handled();
        return setIndex((active + (key === 'ArrowDown' ? 1 : options.length - 1)) % options.length);
      }
      if (key === 'Enter' || key === 'Tab') { handled(); return choose(options[active]); }
    }
    if (key === 'Escape' && (open || searching)) { handled(); return setClosed(true); }
    if (key === 'Escape' && busy) { handled(); return onStop(); }
    if (key === 'Enter' && !event.shiftKey && !event.altKey) {
      handled();
      // Wait for the file list, so a half-typed file name isn't sent as a message.
      if (!event.repeat && !(searching && plain)) submit();
      return;
    }
    if (plain && (key === 'ArrowUp' || key === 'ArrowDown') && recall(key === 'ArrowUp' ? 1 : -1)) handled();
  }

  const pick = (change: () => void) => () => { change(); focus(); };
  const hint = draft.files.length ? 'Ask about the attached files…' : busy ? 'Add a message to send when the agents finish…'
    : empty ? 'Describe a task. Type / for commands' + (root ? ' or @ for files' : '') : council ? 'Ask the Council a follow-up…' : 'Send a follow-up…';

  return <div className={empty ? 'welcome' : 'dock'}>
    <div className="compose-wrap">
      {empty && <div className="welcome-copy">
        <TeamArtwork/>
        <h1>What are we working on?</h1>
        <p>Bring your AI agents together to plan, build, and review code.</p>
      </div>}
      {!!queue.length && <section className="queue" aria-label="Waiting messages">
        <header role="status"><span>{paused ? 'Paused' : 'Up next'}</span>
          <small>{paused ? 'These messages won’t send until you resume.' : 'Sends when the agents finish.'}</small>
          {paused && <button type="button" onClick={onResume}><Play size={13}/>Resume</button>}
        </header>
        <ol>{queue.map(item => <li key={item.id}>
          <span title={item.text}>{item.text || 'Attached files'}</span>
          {!!item.files.length && <small><Paperclip size={12}/>{item.files.length}</small>}
          {item.waiting ? <small className="queue-next" role="status">Agent reads this at its next step</small> : <>
            {busy && !paused && onSendNow && <button type="button" aria-label="Send to the agent now" disabled={!!item.files.length}
              title={item.files.length ? 'Messages with files send when the agents finish' : 'Send now. The agent reads it at its next step, without stopping its work.'}
              onClick={() => onSendNow(item)}><MessageSquareShare size={13}/></button>}
            <button type="button" title="Edit message" aria-label="Edit waiting message" onClick={() => edit(item)}><Pencil size={13}/></button>
            <button type="button" title="Remove message" aria-label="Remove waiting message" onClick={() => onQueue(queue.filter(q => q.id !== item.id))}><X size={14}/></button>
          </>}
        </li>)}</ol>
      </section>}
      <div className="prompt-box" onMouseDown={event => {
        // Clicking anywhere in the box starts typing.
        if (event.target === event.currentTarget) { event.preventDefault(); focus(); }
      }}>
        {(!!draft.files.length || pending) && <div className="attachments" aria-label="Attached files" aria-live="polite">
          {draft.files.map(file => <div className="attachment" key={file.name} title={file.name}>
            <button type="button" className="attachment-open" onClick={() => onPreview(file)}
              aria-label={'Preview attachment ' + file.name} title={'Preview ' + file.name}>
              {file.kind === 'image' ? <img draggable={false} alt="" src={'data:' + file.mime + ';base64,' + file.data}/> :
                /\.(pdf|docx|txt|md)$/i.test(file.name) ? <FileText size={19}/> : <FileCode2 size={19}/>}
              <span><span>{file.name.split(/[\\/]/).at(-1)}</span>
                <small>{displaySize(file.size)}{file.kind === 'text' && file.truncated && <em> · Excerpt</em>}</small>
              </span>
            </button>
            <button type="button" className="attachment-remove" onClick={() => onDraft({ ...draft, files: draft.files.filter(f => f !== file) })}
              aria-label={'Remove ' + file.name} title={'Remove ' + file.name}><X size={14}/></button>
          </div>)}
          {pending && <span role="status"><Loader2 size={14} className="animate-spin"/>Reading files…</span>}
        </div>}
        {tooMany && <p role="alert" className="attachment-limit">Attach up to {maxFiles} files per message. Remove {draft.files.length - maxFiles} to send.</p>}
        <textarea ref={input} autoFocus aria-label="Message" value={draft.text} rows={1} placeholder={hint}
          aria-autocomplete="list" aria-controls="suggestions" aria-activedescendant={open ? 'suggestion-' + active : undefined}
          onPaste={onPaste} onKeyDown={onKeyDown}
          onChange={event => { setClosed(false); setCaret(event.target.selectionStart); onDraft({ ...draft, text: event.target.value }); }}
          onSelect={event => setCaret(event.currentTarget.selectionStart)} onClick={() => setClosed(false)} onBlur={() => setClosed(true)}/>
        <div className="prompt-tools">
          <Menu id="add-menu" className="icon-button add-button" label="Add to message" title="Add files, mentions and commands" trigger={<Plus/>}>
            <MenuItem icon={<Paperclip/>} label="Add files or photos" disabled={pending} onSelect={onFiles}/>
            <MenuItem icon={<AtSign/>} label="Mention a project file" aside="@" disabled={!root} title={root ? undefined : 'Open a project first'}
              onSelect={pick(() => { setClosed(false); write(draft.text && !/\s$/.test(draft.text) ? draft.text + ' @' : draft.text + '@'); })}/>
            <MenuItem icon={<Slash/>} label="Commands" aside="/" disabled={!!draft.text.trim()} title={draft.text.trim() ? 'Commands work in an empty message' : undefined}
              onSelect={pick(() => { setClosed(false); write('/'); })}/>
            <MenuItem icon={<FolderOpen/>} label={root ? 'Change project folder' : 'Open project folder'} disabled={busy} onSelect={actions.openFolder}/>
            <hr/>
            <MenuItem icon={<LockKeyhole/>} label="Read only" detail="Block file changes and stop active work" toggle checked={room.readOnlyWorkspace} onSelect={pick(actions.toggleLock)}/>
            {!stream && <><hr/>
            <strong>Playbooks</strong></>}
            {!stream && BUILTIN_PLAYBOOKS.map(book => <MenuItem key={book.id} icon={<Sparkles/>} label={book.name} title={book.description} disabled={busy}
              onSelect={pick(() => startPlaybook(book, draft.text))}/>)}
          </Menu>
          {stream ? <AutonomyMenu id="autonomy-menu" value={stream.autonomy} onChange={autonomy => { onPatch({ workstream: { autonomy } }); focus(); }}/>
          : <Menu id="mode-menu" className="chip mode-button" label={'Mode: ' + mode.title} disabled={busy} title={busy ? later : mode.desc}
            trigger={<><mode.icon/><span>{mode.title}</span><ChevronDown className="arrow"/></>}>
            <strong>How the agents work together</strong>
            {modes.map(m => <MenuItem key={m.id} icon={<m.icon/>} label={m.title} detail={m.desc} checked={room.mode === m.id}
              onSelect={pick(() => onPatch({ mode: m.id }))}/>)}
          </Menu>}
          <div className="spacer"/>
          {stream && <button type="button" className="chip stream-button" title="Change the goal, models or autonomy" onClick={actions.workstream}>
            <AgentMark id={stream.orchestrator.providerId} size={16}/><span>Orchestrator · {modelName(stream.orchestrator)}</span>
            {effortName(stream.orchestrator, team, geminiAgy) && <small>{effortName(stream.orchestrator, team, geminiAgy)}</small>}</button>}
          {!stream && !!agents.length && <Menu id="agent-menu" align="right" className="chip agent-button" disabled={busy}
            label={pipeline ? 'Pipeline agents' : (council ? 'Judge: ' : 'Lead: ') + PROVIDER_META[routing].shortLabel}
            title={busy ? later : pipeline ? route : council ? 'Choose the judge and effort' : 'Choose the lead and effort'}
            trigger={<>{pipeline ? <GitBranch/> : <AgentMark id={routing} size={16}/>}
              <span>{pipeline ? names.join(' → ') : (council ? 'Judge · ' : '') + PROVIDER_META[routing].shortLabel}</span>
              {!pipeline && effort && effort.id !== 'default' && <small>{effort.shortLabel}</small>}<ChevronDown className="arrow"/></>}>
            {pipeline ? <>
              <strong>Pipeline</strong>
              {chain.map((agent, i) => <div className="menu-row" key={stages[i]}><AgentMark id={agent.id} size={17}/><span>{PROVIDER_META[agent.id].shortLabel}</span><em>{stages[i]}</em></div>)}
              <hr/><MenuItem icon={<Settings2/>} label="Change roles in Settings" onSelect={actions.settings}/>
            </> : <>
              <strong>{council ? 'Council judge' : 'Lead agent'}</strong>
              {agents.map(p => <MenuItem key={p.id} icon={<AgentMark id={p.id} size={17}/>} label={PROVIDER_META[p.id].shortLabel} checked={routing === p.id}
                detail={p.model && p.model !== 'default' ? p.model : 'Default model'} onSelect={pick(() => {
                  if (mention) onDraft({ ...draft, text: draft.text.replace(/^\s*@\w+[:,\s]*/, '') });
                  onPatch(council ? { judgeProvider: p.id } : { leadProvider: p.id });
                })}/>)}
              <hr/><strong>{PROVIDER_META[routing].shortLabel} effort</strong>
              {levels.length > 1 ? <div className="efforts">{REASONING_EFFORTS.filter(level => levels.includes(level.id)).map(level =>
                <MenuItem key={level.id} label={level.shortLabel} title={level.label}
                  checked={effort?.id === level.id} onSelect={pick(() => onEffort(routing, level.id))}/>)}</div>
                : <p>{PROVIDER_META[routing].shortLabel} has no effort setting here.</p>}
            </>}
          </Menu>}
          {health.activeMessageCount > 0 && <Menu id="context-menu" align="right" className="icon-button context-button" label={percent + '% of context used'}
            title={percent + '% of context used'} trigger={<ContextRing percent={percent}/>}>
            <strong>Context</strong>
            <p>{health.usedTokens.toLocaleString()} of {health.budgetTokens.toLocaleString()} tokens used ({percent}%).</p>
            <MenuItem icon={<Minimize2/>} label="Compact history" detail="Summarize older messages" disabled={busy || health.activeMessageCount <= 4} onSelect={pick(actions.compact)}/>
            <MenuItem icon={<Archive/>} label="Fresh sprint" detail="New room with this memory" onSelect={actions.fresh}/>
          </Menu>}
          {busy ? <>
            {canSend && <button className="send queue-send" title="Send when the agents finish · Enter" aria-label="Queue message" onClick={submit}><ListPlus size={19}/></button>}
            <button className="send stop" title="Stop · Esc" aria-label="Stop run" onClick={onStop}><Square size={14} fill="currentColor"/></button>
          </> : agents.length ? <button className="send" disabled={!canSend} title="Send · Enter" aria-label="Send" onClick={submit}><ArrowUp size={20} strokeWidth={2.4}/></button>
          : <button className="send connect" onClick={actions.settings}><Settings2 size={16}/>Connect agents</button>}
        </div>
        <div id="suggestions" ref={list} className="menu suggestions" role="listbox" aria-label={token?.kind === 'mention' ? 'Agents and files' : 'Commands'}
          onMouseDown={event => event.preventDefault()} {...{ popover: 'manual' }}>
          {options.map((option, i) => <div key={option.key} id={'suggestion-' + i} role="option" className="menu-item" aria-selected={i === active}
            aria-disabled={!!option.blocked} onMouseMove={() => setIndex(i)} onClick={() => choose(option)}>
            {option.icon}<b>{option.label}</b><small>{option.blocked || option.detail}</small>
          </div>)}
        </div>
      </div>
      <div className="route-line">
        {busy ? <span className="working activity" role="status"><Loader2 size={13} className="animate-spin"/>{status}</span> :
          agents.length ? <span title={route}>{route}</span> : <button onClick={actions.settings}>Connect a CLI or API account to start</button>}
        {root && <span className="project-scope" title="Agents can search and read files throughout the open project. Attach files to highlight them.">
          <FolderSearch size={14}/>Project-wide access
        </span>}
        {!stream && room.autoCommands && <button type="button" className="project-scope auto-commands"
          title="Agents in this room run every command without asking. Choose to ask before each command again."
          onClick={() => onPatch({ autoCommands: false })}><ShieldOff size={14}/>Commands run without asking · Ask again</button>}
        <small>{busy ? <><kbd>Esc</kbd> to stop</> : <><kbd>Enter</kbd> to send · <kbd>Shift</kbd> + <kbd>Enter</kbd> for a new line</>}</small>
      </div>
      {empty && <div className="starters">
        {starters.map(({ title, desc, icon: Icon, tone, mode, prompt }) => <button key={title} onClick={() => {
          onPatch({ mode }); onDraft({ ...draft, text: prompt + draft.text }); focus();
        }}><i className={tone}><Icon size={18}/></i><ArrowUpRight size={16}/><b>{title}</b><span>{desc}</span></button>)}
      </div>}
      {empty && <button className="stream-offer" onClick={actions.newWorkstream}><Workflow size={16}/><span><b>Have a bigger job?</b> Give an orchestrator the goal and let it plan and check the work.</span><ArrowUpRight size={15}/></button>}
    </div>
  </div>;
}
