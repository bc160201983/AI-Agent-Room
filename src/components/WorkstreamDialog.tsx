import { FormEvent, useEffect, useRef, useState } from 'react';
import { ArrowLeft, Blocks, ChevronDown, FolderOpen, Layers, Loader2, Play, Shield, ShieldCheck, ShieldHalf, ShieldOff,
  SlidersHorizontal, Telescope, X, Zap } from 'lucide-react';
import type { AgentChoice, AppSettings, Autonomy, GitInfo, ProviderId, ReasoningEffort, Room, WorkstreamBranch, WorkstreamSetup, WorkstreamTemplate } from '../../shared/types';
import { effectiveEffort, effortLevels, PROVIDER_META, REASONING_EFFORTS } from '../../shared/pricing';
import { pickerModels } from '../../shared/agents';
import { autonomyLevels } from '../../shared/autonomy';
import { orderedTeam, resolveLead } from '../../shared/team';
import { MAX_PARALLEL, modelName, setupProblem, streamAgents, suggestedBranch, templateInfo, workstreamTemplates } from '../../shared/workstream';
import { AgentMark } from './Brand';
import { errorText } from '../composer';
import { Menu, MenuItem } from './Menu';

export const templateIcons = { general: Layers, quality: ShieldCheck, project: Blocks, research: Telescope, custom: SlidersHorizontal };
const autonomyIcons = { low: Shield, medium: ShieldHalf, high: Zap, full: ShieldOff };

export function AutonomyMenu({ id, value, className = 'chip', onChange }: {
  id: string; value: Autonomy; className?: string; onChange: (value: Autonomy) => void;
}) {
  const level = autonomyLevels.find(l => l.id === value)!;
  const Icon = autonomyIcons[value];
  return <Menu id={id} className={className + ' autonomy-button'} label={level.title} title={level.desc}
    trigger={<><Icon/><span>{level.title}</span><ChevronDown className="arrow"/></>}>
    <strong>What agents can do without asking</strong>
    {autonomyLevels.map(l => {
      const LevelIcon = autonomyIcons[l.id];
      return <MenuItem key={l.id} icon={<LevelIcon/>} label={l.title} detail={l.desc} checked={l.id === value} onSelect={() => onChange(l.id)}/>;
    })}
    <hr/><p>Tests and builds run your project’s own code. The app judges a command by its text, so it can miss a harmful one.</p>
  </Menu>;
}

function ModelField({ label, hint, value, team, agy, onChange }: {
  label: string; hint: string; value: AgentChoice; team: AppSettings; agy: boolean; onChange: (value: AgentChoice) => void;
}) {
  const agents = orderedTeam(team);
  // The effort levels this agent's model can use, and the level the saved choice runs at.
  const effortCfg = { mode: team.providers[value.providerId].mode, model: value.model, reasoningEffort: value.reasoningEffort };
  const levels = effortLevels(value.providerId, effortCfg, agy);
  const connected = agents.some(a => a.id === value.providerId);
  return <fieldset className="field">
    <legend>{label}</legend>
    <div className="field-row">
      <select aria-label={label + ' model'} value={value.providerId + '/' + value.model} onChange={event => {
        // Model names can contain slashes. Agent names never do.
        const [id, ...model] = event.target.value.split('/');
        onChange({ ...value, providerId: id as ProviderId, model: model.join('/') });
      }}>
        {!connected && <option value={value.providerId + '/' + value.model}>{PROVIDER_META[value.providerId].shortLabel} (not connected)</option>}
        {agents.map(agent => {
          const models = [agent.model, ...pickerModels(team, agent.id), ...(agent.id === value.providerId ? [value.model] : [])].filter(Boolean);
          return <optgroup key={agent.id} label={PROVIDER_META[agent.id].shortLabel + ' · ' + agent.mode.toUpperCase()}>
            {[...new Set(models)].map(model => <option key={model} value={agent.id + '/' + model}>
              {PROVIDER_META[agent.id].shortLabel} · {model === 'default' ? 'Default model' : model}</option>)}
          </optgroup>;
        })}
      </select>
      <select aria-label={label + ' effort'} value={effectiveEffort(value.providerId, effortCfg, agy)} disabled={levels.length < 2}
        title={levels.length < 2 ? PROVIDER_META[value.providerId].shortLabel + ' has no effort setting here.' : undefined}
        onChange={event => onChange({ ...value, reasoningEffort: event.target.value as ReasoningEffort })}>
        {REASONING_EFFORTS.filter(e => levels.includes(e.id)).map(e => <option key={e.id} value={e.id}>{e.id === 'default' ? 'Auto effort' : e.label.replace(/ \(.*/, '') + ' effort'}</option>)}
      </select>
    </div>
    <small>{hint}</small>
  </fieldset>;
}

interface Props {
  team: AppSettings;
  folder: string | null;
  // The workstream being changed. A new one is set up when this is left out.
  room?: Room;
  // A room being turned into a workstream. Its conversation stays.
  from?: Room;
  busy?: boolean;
  onPickFolder: () => Promise<string | null>;
  onSubmit: (setup: WorkstreamSetup) => Promise<void>;
  onClose: () => void;
  // Whether Gemini's CLI is Antigravity, which has effort levels that Gemini CLI lacks.
  geminiAgy?: boolean;
}

export function WorkstreamDialog({ team: teamSettings, folder, room, from, busy, onPickFolder, onSubmit, onClose, geminiAgy = true }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const goalInput = useRef<HTMLTextAreaElement>(null);
  const current = room?.workstream;
  const [choosing, setChoosing] = useState(!current);
  const [template, setTemplate] = useState<WorkstreamTemplate>(current?.template ?? 'general');
  const [name, setName] = useState(from?.name ?? '');
  const [goal, setGoal] = useState(current?.goal ?? from?.memory.goal ?? '');
  const [root, setRoot] = useState(folder);
  const [orchestrator, setOrchestrator] = useState<AgentChoice>(() => {
    if (current) return current.orchestrator;
    // A room's lead keeps leading.
    const { id, model, reasoningEffort } = teamSettings.providers[resolveLead(teamSettings, from?.leadProvider ?? teamSettings.defaultLead)];
    return { providerId: id, model, reasoningEffort };
  });
  const [agent, setAgent] = useState<AgentChoice>(current?.agent ?? orchestrator);
  const [same, setSame] = useState(JSON.stringify(agent) === JSON.stringify(orchestrator));
  // A room that runs commands without asking keeps doing so.
  const [autonomy, setAutonomy] = useState<Autonomy>(current?.autonomy ?? (from?.autoCommands ? 'full' : 'low'));
  // Other agents that may take tasks, with the main agent always among them.
  const [helpers, setHelpers] = useState<AgentChoice[]>(() => current ? streamAgents(current).slice(1) : []);
  const [parallel, setParallel] = useState(current?.parallel ?? 1);
  const [check, setCheck] = useState(current?.check ?? '');
  const [branchMode, setBranchMode] = useState<WorkstreamBranch['mode']>(current?.branch?.mode ?? 'current');
  const [branchName, setBranchName] = useState(current?.branch?.name ?? '');
  const [git, setGit] = useState<GitInfo | null>(null);
  const [error, setError] = useState('');
  const [saving, setSaving] = useState(false);
  const info = templateInfo(template);

  useEffect(() => {
    const node = dialog.current!;
    node.showModal();
    return () => node.close();
  }, []);
  useEffect(() => { if (!choosing) goalInput.current!.focus(); }, [choosing]);
  const folderPath = current ? room?.workspacePath ?? null : root;
  useEffect(() => {
    let alive = true;
    setGit(null);
    if (folderPath) window.agentRoom.git.info(folderPath).then(info => { if (alive) setGit(info); }, () => { if (alive) setGit({ repo: false }); });
    return () => { alive = false; };
  }, [folderPath]);
  const primary = same ? orchestrator : agent;
  const team = [primary, ...helpers.filter(h => h.providerId !== primary.providerId)];
  const committed = !!git?.repo && !!git.commits;
  // Working at once needs a copy of the project for each agent, which needs a Git branch to merge into.
  const together = committed && (branchMode !== 'current' || !!git?.branch);
  const branchHint = !folderPath ? 'Choose the folder first.'
    : !git ? 'Looking at the folder…'
    : !git.repo ? 'This folder isn’t a Git repository, so the work goes straight into it. Branches, and agents working at once, need Git.'
    : !git.commits ? 'This repository has no commits yet. Commit once to use branches, or agents working at once.'
    : branchMode === 'current' ? 'The work goes onto ' + (git.branch ?? 'the current commit') + ' directly.'
    : branchMode === 'local' ? 'Makes the branch from ' + (git.branch ?? 'the current commit') + ' and works there. ' + (git.branch ?? 'Your branch') + ' stays as it is until you merge it.'
    : 'Makes the branch, pushes it to GitHub (' + git.origin + ') and pushes each task’s work there once it goes in.';

  function next() {
    // Keep a goal the user wrote. Only swap a suggestion they left as it was.
    if (!goal.trim() || workstreamTemplates.some(t => t.goal === goal)) setGoal(info.goal);
    setChoosing(false);
  }
  async function submit(event: FormEvent) {
    event.preventDefault();
    if (choosing) return next();
    setError('');
    if (!goal.trim()) { goalInput.current!.focus(); return setError('Describe the goal first.'); }
    if (!root) return setError('Choose the folder to work in first.');
    const branch: WorkstreamBranch | undefined = current ? undefined : branchMode === 'current' ? { mode: 'current' } : { mode: branchMode, name: branchName.trim() };
    const problem = setupProblem({ agents: team, parallel, check, branch });
    if (problem) return setError(problem);
    setSaving(true);
    try { await onSubmit({ template, name, goal: goal.trim(), workspacePath: root, orchestrator, agent: primary, agents: team,
      parallel: together ? parallel : 1, check: check.trim(), autonomy, ...(branch && { branch }) }); }
    catch (reason) { setError(errorText(reason)); setSaving(false); }
  }
  async function pick() {
    try { setRoot(await onPickFolder() ?? root); } catch (reason) { setError(errorText(reason)); }
  }

  return <dialog ref={dialog} className={'stream-dialog' + (choosing ? ' choosing' : '')} aria-labelledby="stream-title" onCancel={event => { event.preventDefault(); onClose(); }}>
    <form onSubmit={submit}>
      <header>
        <h2 id="stream-title">{current ? 'Workstream settings' : from ? 'Turn into workstream' : 'New workstream'}</h2>
        <button type="button" className="icon-button" aria-label="Close" onClick={onClose}><X/></button>
      </header>
      {choosing ? <>
        <p className="stream-intro">Give a goal to an orchestrator. It plans the tasks, hands them to the agents you allow and checks each result.
          {from && ' This room’s conversation stays, and the orchestrator reads it as background.'}</p>
        <div className="templates" role="radiogroup" aria-label="Kind of work">
          {workstreamTemplates.map(t => {
            const TemplateIcon = templateIcons[t.id];
            return <label key={t.id} className="template">
              <input type="radio" name="template" checked={template === t.id} onChange={() => setTemplate(t.id)}/>
              <TemplateIcon size={18}/><span><b>{t.title}</b><small>{t.desc}</small></span>
            </label>;
          })}
        </div>
      </> : <div className="stream-fields">
        <div className="stream-column">
        {!current && <label className="field stream-name"><span>Name</span>
          <input aria-label="Workstream name" value={name} maxLength={80} placeholder="Optional" onChange={e => setName(e.target.value)}/></label>}
        <label className="field"><span>Goal</span>
          <textarea ref={goalInput} rows={4} value={goal} onChange={e => { setGoal(e.target.value); setError(''); }}
            placeholder="What should be finished, and how will you know it works?"/>
        </label>
        {!current && <div className="field"><span>Where it runs</span>
          <button type="button" className="folder-field" onClick={() => void pick()}>
            <FolderOpen size={16}/><span title={root ?? undefined}>{root ?? 'Choose a folder on this computer'}</span><em>{root ? 'Change' : 'Choose'}</em></button>
          <small>Changes are written straight to this folder. You can revert each one from Changes.</small>
        </div>}
        <label className="field"><span>Check before work goes in</span>
          <input aria-label="Check command" value={check} maxLength={500} placeholder="For example npm test (optional)" onChange={e => setCheck(e.target.value)}/>
          <small>{committed ? 'Runs in each task’s copy, after the latest work is brought in. The work goes in only if it passes.'
            : 'Runs in the folder after each task. Without Git, work that fails is already in the folder.'} It runs without asking, like a command you type.</small>
        </label>
        {!current && <fieldset className="field branch-picks">
          <legend>Where the work goes</legend>
          {([['current', 'Current branch' + (git?.branch ? ' (' + git.branch + ')' : '')], ['local', 'New local branch'], ['github', 'New branch on GitHub']] as const).map(([id, label]) =>
            <label key={id} className="radio-field"><input type="radio" name="branch" checked={branchMode === id}
              disabled={id !== 'current' && (!committed || (id === 'github' && !git?.origin))}
              title={id === 'github' && committed && !git?.origin ? 'This repository has no origin on GitHub.' : undefined}
              onChange={() => { setBranchMode(id); if (id !== 'current' && !branchName) setBranchName(suggestedBranch(name || goal.split('\n')[0])); }}/>{label}</label>)}
          {branchMode !== 'current' && <input aria-label="Branch name" value={branchName} maxLength={100} onChange={e => { setBranchName(e.target.value); setError(''); }}/>}
          <small>{branchHint}</small>
        </fieldset>}
        <div className="field"><span>Autonomy</span>
          <AutonomyMenu id="stream-autonomy" className="select-button" value={autonomy} onChange={setAutonomy}/>
          <small>{autonomyLevels.find(l => l.id === autonomy)!.desc}</small></div>
        </div>
        <div className="stream-column">
        <ModelField label="Orchestrator" hint="Plans the work and checks the results." value={orchestrator} team={teamSettings} agy={geminiAgy} onChange={setOrchestrator}/>
        <label className="check-field"><input type="checkbox" checked={same} onChange={e => { setSame(e.target.checked); if (!e.target.checked) setAgent(orchestrator); }}/>
          Use the same model for the agent</label>
        {!same && <ModelField label="Agent" hint="Does the tasks." value={agent} team={teamSettings} agy={geminiAgy} onChange={setAgent}/>}
        <fieldset className="field">
          <legend>Agents that can take tasks</legend>
          <div className="agent-picks">
            {orderedTeam(teamSettings).map(cfg => {
              const main = cfg.id === primary.providerId;
              const chosen = team.find(c => c.providerId === cfg.id);
              return <label key={cfg.id} className="agent-pick">
                <input type="checkbox" className="switch" checked={!!chosen} disabled={main} aria-label={'Allow ' + PROVIDER_META[cfg.id].shortLabel}
                  onChange={e => setHelpers(e.target.checked ? [...helpers, { providerId: cfg.id, model: cfg.model, reasoningEffort: cfg.reasoningEffort }]
                    : helpers.filter(h => h.providerId !== cfg.id))}/>
                <AgentMark id={cfg.id} size={17}/><span>{PROVIDER_META[cfg.id].shortLabel}</span>
                <small>{main ? 'Main agent, ' + modelName(primary) : modelName(chosen ?? { providerId: cfg.id, model: cfg.model })}</small>
              </label>;
            })}
          </div>
          <small>The orchestrator picks an agent for each task. The others use the model set for them in Settings.</small>
        </fieldset>
        <label className="field"><span>Agents at once</span>
          <select aria-label="Agents at once" value={together ? parallel : 1} disabled={!together} onChange={e => setParallel(Number(e.target.value))}>
            {Array.from({ length: MAX_PARALLEL }, (_, i) => i + 1).map(n => <option key={n} value={n}>{n === 1 ? 'One at a time' : n + ' at once'}</option>)}
          </select>
          <small>{together ? 'Each one works in its own copy of the project, on its own Git branch. One agent can also take several tasks at once.'
            : 'Agents work one at a time here. Working at once needs a Git repository with a commit, on a branch.'}</small>
        </label>
        </div>
      </div>}
      {error && <p className="stream-error" role="alert">{error}</p>}
      <footer>
        {!choosing && !current && <button type="button" className="btn quiet" onClick={() => { setError(''); setChoosing(true); }}><ArrowLeft size={15}/>Back</button>}
        {busy && !choosing && <p>Changes apply from the next step. A task already underway finishes with its agent.</p>}
        <div className="spacer"/>
        {current && <button type="button" className="btn" onClick={onClose}>Cancel</button>}
        <button className="btn primary" disabled={saving}>{saving ? <Loader2 size={15} className="animate-spin"/> : !choosing && !current && <Play size={14}/>}
          {choosing ? 'Continue' : current ? 'Save changes' : from ? 'Turn into workstream' : 'Start workstream'}</button>
      </footer>
    </form>
  </dialog>;
}
