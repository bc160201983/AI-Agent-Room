import React, { useEffect, useRef, useState } from 'react';
import { Bot, CheckCircle2, Loader2, RefreshCw, SlidersHorizontal, UserCog, Users, X, XCircle } from 'lucide-react';
import {
  AgentRole,
  AppSettings,
  CliStatus,
  ConnectionMode,
  EscalationStrategy,
  ProviderConfig,
  ProviderId,
  ProviderTestResult,
  ReasoningEffort,
  Room,
  SecretStatus,
} from '../../shared/types';
import {
  AGENT_ROLES,
  priceNote,
  PROVIDER_IDS,
  PROVIDER_META,
  REASONING_EFFORTS,
  effectiveEffort,
  effortLevels,
  usesAgy,
} from '../../shared/pricing';
import { AgentMark } from './Brand';
import { Tooltip } from './Tooltip';
import { CliUpdate, updateReady } from '../../shared/agentCli';
import { AgentsManager } from './AgentsManager';
import { pickerModels } from '../../shared/agents';
import { GeneralSettings, generalParts } from './GeneralSettings';

export type SettingsSection = 'providers' | 'orchestration' | 'clis' | 'general';

const sections = [
  { id: 'providers', title: 'Agents', icon: Bot }, { id: 'orchestration', title: 'Collaboration', icon: Users },
  { id: 'clis', title: 'Manage agents', icon: UserCog }, { id: 'general', title: 'General', icon: SlidersHorizontal },
] as const;

// One setting: what it does on the left, its control on the right.
function Row({ title, text, children, htmlFor }: { title: string; text?: string; children: React.ReactNode; htmlFor?: string }) {
  return <label className="setting" htmlFor={htmlFor}><span><b>{title}</b>{text && <small>{text}</small>}</span>{children}</label>;
}

interface SettingsModalProps {
  isOpen: boolean;
  settings: AppSettings;
  secretStatus: Record<ProviderId, SecretStatus>;
  cliStatus: Record<ProviderId, CliStatus>;
  onClose: () => void;
  onSaveSettings: (next: AppSettings) => Promise<void>;
  onSaveApiKey: (providerId: ProviderId, key: string) => Promise<void>;
  onRefreshClis: () => Promise<void>;
  onTestProvider: (providerId: ProviderId, draft: ProviderConfig, key?: string) => Promise<ProviderTestResult>;
  onListProviderModels: (providerId: ProviderId, draft: ProviderConfig, key?: string) => Promise<string[]>;
  section?: SettingsSection;
  updates?: CliUpdate[];
  onCheckUpdates?: () => Promise<unknown>;
  onUpdateCli?: (providerId: ProviderId) => Promise<unknown>;
  onCancelCliUpdate?: (providerId: ProviderId) => void;
  onImported?: (room: Room) => void;
  // The agent Manage agents opens on.
  agent?: ProviderId;
}

export const SettingsModal: React.FC<SettingsModalProps> = ({
  isOpen,
  settings,
  secretStatus,
  cliStatus,
  onClose,
  onSaveSettings,
  onSaveApiKey,
  onRefreshClis,
  onTestProvider,
  onListProviderModels,
  section = 'providers',
  updates = [],
  onCheckUpdates = async () => undefined,
  onUpdateCli = async () => undefined,
  onCancelCliUpdate = () => undefined,
  onImported,
  agent,
}) => {
  const [draft, setDraft] = useState<AppSettings>(settings);
  const [keyInputs, setKeyInputs] = useState<Partial<Record<ProviderId, string>>>({});
  const [testResults, setTestResults] = useState<Partial<Record<ProviderId, ProviderTestResult>>>({});
  const [failure,setFailure] = useState('');
  const [testingId, setTestingId] = useState<ProviderId | null>(null);
  const [fetchedModels, setFetchedModels] = useState<Partial<Record<ProviderId, string[]>>>({});
  const [fetchingModelsId, setFetchingModelsId] = useState<ProviderId | null>(null);
  const [activeSection, setActiveSection] = useState<SettingsSection>(section);

  const body = useRef<HTMLDivElement>(null);
  const [part, setPart] = useState<string>(generalParts[0].id);
  const partNodes = () => [...body.current!.querySelectorAll<HTMLElement>('[data-part]')];
  // The part of General you are reading is lit in the list.
  const followPart = () => {
    const node = body.current!;
    const parts = partNodes();
    const top = node.getBoundingClientRect().top + 90;
    const end = node.scrollTop + node.clientHeight >= node.scrollHeight - 2;
    const current = parts.filter(p => p.getBoundingClientRect().top <= top).at(-1);
    if (!end && current) setPart(current.dataset.part!);
  };
  const openPart = (id: string) => {
    partNodes().find(node => node.dataset.part === id)?.scrollIntoView({ block: 'start' });
    setPart(id);
  };
  useEffect(() => { body.current?.scrollTo(0, 0); setPart(generalParts[0].id); }, [activeSection]);

  useEffect(() => {
    setDraft(settings);
  }, [settings, isOpen]);

  if (!isOpen) return null;

  const updateProvider = (id: ProviderId, patch: Partial<ProviderConfig>) => {
    setDraft((prev) => ({
      ...prev,
      providers: {
        ...prev.providers,
        [id]: { ...prev.providers[id], ...patch },
      },
    }));
  };

  const handleTest = async (id: ProviderId) => {
    setTestingId(id);
    try {
      const res = await onTestProvider(id,draft.providers[id],keyInputs[id]?.trim());
      setTestResults((prev) => ({ ...prev, [id]: res }));
    } catch(e) {setFailure(String(e));
    } finally {
      setTestingId(null);
    }
  };

  const handleSaveAndClose = async () => {
    for (const id of PROVIDER_IDS) {
      const pendingKey = keyInputs[id];
      if (pendingKey !== undefined) {
        await onSaveApiKey(id, pendingKey.trim());
      }
    }
    await onSaveSettings(draft);
    setKeyInputs({});
    onClose();
  };

  const handleFetchModels = async (id: ProviderId) => {
    setFetchingModelsId(id);
    try {
      const models = await onListProviderModels(id,draft.providers[id],keyInputs[id]?.trim());
      if (!models.length) setFailure('No models returned. Check this connection.');
      if (models.length > 0) {
        setFetchedModels((prev) => ({ ...prev, [id]: models }));
        // A program picks its own model with "default". Listing the others doesn't change that.
        const { model, mode } = draft.providers[id];
        if (!models.includes(model) && !(mode === 'cli' && model === 'default')) {
          updateProvider(id, { model: models[0] });
        }
      }
    } catch(e) {setFailure(String(e));} finally {
      setFetchingModelsId(null);
    }
  };

  return (
    <div className="fixed inset-0 z-50 settings-overlay">
      <div className="settings" role="dialog" aria-modal="true" tabIndex={-1} aria-label="Settings">
        <nav className="settings-nav" aria-label="Settings sections">
          {sections.map(({ id, title, icon: Icon }) => <button key={id} aria-current={activeSection === id ? 'page' : undefined} onClick={() => setActiveSection(id)}>
            <Icon/>{title}{id === 'clis' && updates.some(updateReady) && <i aria-label="Update available"/>}</button>)}
          {activeSection === 'general' && <div>
            {generalParts.map(({ id, title }) => <button key={id} aria-current={part === id ? 'true' : undefined} onClick={() => openPart(id)}>{title}</button>)}
          </div>}
        </nav>
        <div className="settings-main">
        <header>
          <h2>{sections.find(({ id }) => id === activeSection)!.title}</h2>
          <button onClick={onClose} title="Close settings" aria-label="Close settings" className="icon-button p-1.5 rounded-lg"><X/></button>
        </header>
        <div className="settings-body" ref={body} onScroll={activeSection === 'general' ? followPart : undefined}>
          {activeSection === 'providers' ? <>
            <div className="setting-intro">
              <p>Turn on the agents you want in your rooms and choose how each one connects.</p>
              <Tooltip
                title="Scan Local CLIs"
                description="Re-scans your computer for installed claude, codex, and gemini CLIs and refreshes their versions."
              >
                <button onClick={onRefreshClis} className="btn"><RefreshCw/>Detect Local CLIs</button>
              </Tooltip>
            </div>
            {PROVIDER_IDS.map((id) => {
              const meta = PROVIDER_META[id];
              const cfg = draft.providers[id];
              const secret = secretStatus[id];
              const cli = cliStatus[id];
              const testRes = testResults[id];
              const dynamicList = fetchedModels[id] || [];
              const modelChoices = Array.from(new Set([...pickerModels(draft, id), ...dynamicList]));
              const efforts = effortLevels(id, cfg, usesAgy(cli));
              const newer = meta.supportsCli && cfg.mode === 'cli' && updates.find(u => u.providerId === id && updateReady(u));

              return (
                <section key={id} className={'connection' + (cfg.enabled ? '' : ' off')} aria-label={meta.label}>
                  <header>
                    <AgentMark id={id} size={20}/>
                    <b title={meta.label}>{meta.label}</b>
                    {meta.supportsCli ? <small className={cli?.available ? 'ready' : undefined}>
                      {cli?.available ? `CLI detected · ${cli.version || meta.cliCommand}` : cli ? 'CLI unavailable' : 'Checking CLI…'}</small>
                      : <small>{id === 'ollama' ? 'Local models' : secret?.hasApiKey ? 'API key saved' : 'Needs an API key'}</small>}
                    {newer && <button className="link" onClick={() => setActiveSection('clis')}>Update {newer.latest} available</button>}
                    <span/>
                    {meta.supportsCli && <div className="segments">
                      {(['api', 'cli'] as ConnectionMode[]).map((mode) => (
                        <Tooltip
                          key={mode}
                          title={mode === 'api' ? 'Connect via API Key' : 'Connect via Local CLI'}
                          description={
                            mode === 'api'
                              ? 'Use your API key. Requests may incur provider charges.'
                              : 'Uses your local CLI account. Provider usage limits and billing may still apply.'
                          }
                        >
                          <button aria-pressed={cfg.mode === mode}
                            onClick={() => { if (mode!==cfg.mode) updateProvider(id, { mode, model: 'default', reasoningEffort: 'default' }); }}>
                            {mode === 'api' ? 'API Key' : 'Local CLI'}</button>
                        </Tooltip>
                      ))}
                    </div>}
                    <Tooltip
                      title="Test Connection"
                      description="Sends a tiny 'OK' ping using the selected mode, model, and effort to confirm this account works."
                    >
                      <button className="btn" onClick={() => handleTest(id)} disabled={testingId === id}>
                        {testingId === id && <Loader2 className="animate-spin"/>}Test</button>
                    </Tooltip>
                    <input type="checkbox" className="switch" checked={cfg.enabled} aria-label={'Use ' + meta.shortLabel}
                      onChange={(e) => updateProvider(id, { enabled: e.target.checked })}/>
                  </header>

                  {cfg.enabled && <div className="connection-fields">
                    <label><span>Role</span>
                      <select value={cfg.role} onChange={(e) => updateProvider(id, { role: e.target.value as AgentRole })}>
                        {AGENT_ROLES.map((r) => <option key={r.id} value={r.id}>{r.label}</option>)}
                      </select>
                    </label>
                    <div>
                      <span><label htmlFor={'model-' + id}>Model</label>
                        {(cfg.mode === 'api' || id === 'ollama' || id === 'gemini') && (
                          <button className="link" onClick={() => void handleFetchModels(id)} disabled={fetchingModelsId === id}>
                            {fetchingModelsId === id ? 'Loading...' : 'Fetch Live'}
                          </button>
                        )}
                      </span>
                      <input id={'model-' + id} list={'models-'+id} aria-label={meta.shortLabel+' model'} value={cfg.model}
                        onChange={e=>updateProvider(id,{model:e.target.value})} title="Pick a model or type any ID" placeholder="default or model ID"/>
                      <datalist id={'models-'+id}>
                        {modelChoices.map(m=><option key={m} value={m}/>)}
                      </datalist>
                      {cfg.mode === 'api' && id !== 'ollama' && <small>{priceNote(id, cfg.model)}</small>}
                    </div>
                    <label><span>Effort</span>
                      <select
                        value={effectiveEffort(id, cfg, usesAgy(cli))}
                        disabled={efforts.length < 2}
                        title={efforts.length < 2 ? meta.shortLabel + ' has no effort setting here.' : undefined}
                        onChange={(e) => updateProvider(id, { reasoningEffort: e.target.value as ReasoningEffort })}
                      >
                        {REASONING_EFFORTS.filter((ef) => efforts.includes(ef.id)).map((ef) => <option key={ef.id} value={ef.id}>{ef.label}</option>)}
                      </select>
                    </label>
                    {cfg.mode === 'api' && id !== 'ollama' ? (
                      <div>
                        <span><label htmlFor={'key-' + id}>API key {secret?.hasApiKey ? `(${secret.maskedKey})` : '(not set)'}</label>
                          {secret?.hasApiKey && keyInputs[id] !== '' && (
                            <button className="link" onClick={() => setKeyInputs(prev=>({...prev,[id]:''}))} title="Clear saved API key">Clear</button>
                          )}</span>
                        <input
                          id={'key-' + id}
                          type="password"
                          value={keyInputs[id] ?? ''}
                          onChange={(e) => setKeyInputs((prev) => ({ ...prev, [id]: e.target.value }))}
                          placeholder={secret?.hasApiKey ? 'Enter new key to replace...' : 'Paste API key...'}
                        />
                        {secret?.hasApiKey && keyInputs[id] === '' && <small>Clears on save</small>}
                      </div>
                    ) : cfg.mode === 'cli' ? (
                      <div>
                        <span><label htmlFor={'cli-' + id}>Command (optional)</label></span>
                        <input id={'cli-' + id} className="mono" value={cfg.cliPath || ''} onChange={(e) => updateProvider(id, { cliPath: e.target.value })}
                          title="Use another copy of this CLI" placeholder={cli?.path || meta.cliCommand || 'auto-detected'}/>
                        {!cli?.available && <small className="asks">Install: <code>{meta.cliInstallHint}</code></small>}
                      </div>
                    ) : (
                      <label><span>Ollama address</span>
                        <input className="mono" value={cfg.baseUrl || 'http://127.0.0.1:11434'} onChange={(e) => updateProvider(id, { baseUrl: e.target.value })}/>
                      </label>
                    )}
                  </div>}

                  {testRes && (
                    <p role="status" className={testRes.ok ? 'good' : 'bad'}>
                      {testRes.ok ? <CheckCircle2/> : <XCircle/>}
                      <span>{testRes.message} ({testRes.latencyMs}ms)</span>
                    </p>
                  )}
                </section>
              );
            })}
          </> : activeSection === 'clis' ? (
            <AgentsManager draft={draft} onDraft={setDraft} secretStatus={secretStatus} cliStatus={cliStatus} updates={updates}
              onCheckUpdates={onCheckUpdates} onUpdateCli={onUpdateCli} onCancelCliUpdate={onCancelCliUpdate}
              onTest={id => onTestProvider(id, draft.providers[id], keyInputs[id]?.trim())}
              onEdit={() => setActiveSection('providers')} onImported={onImported} initial={agent}/>
          ) : activeSection === 'general' ? (
            <GeneralSettings draft={draft} onDraft={setDraft}/>
          ) : <>
            <section className="setting-group">
              <h3>Limits and escalation</h3>
              <Row title="Steps per message" htmlFor="max-tool-steps"
                text="How many times an agent can read, edit or run something before it must answer. You can choose Continue to give it more. Workstream tasks use this limit too.">
                <input
                  id="max-tool-steps"
                  type="number"
                  min="5"
                  max="100"
                  value={draft.maxToolSteps}
                  onChange={(e) => setDraft({ ...draft, maxToolSteps: Number(e.target.value) })}
                  onBlur={() => setDraft({ ...draft, maxToolSteps: Math.min(100, Math.max(5, Math.round(draft.maxToolSteps) || 30)) })}
                />
              </Row>
              <Row title="Lead time before teammates join, in seconds"
                text="Calls in teammates when the lead is stuck. Time spent writing a reply, or waiting for your approval or a review, doesn't count.">
                <input
                  type="number"
                  min="10"
                  max="300"
                  value={draft.maxLeadSecondsBeforeCollaborate}
                  onChange={(e) => setDraft({ ...draft, maxLeadSecondsBeforeCollaborate: Math.max(10, Number(e.target.value) || 180) })}
                />
              </Row>
              <Row title="Unproductive lead steps before teammates join">
                <input
                  type="number"
                  min="1"
                  max="30"
                  value={draft.maxLeadStepsBeforeCollaborate}
                  onChange={(e) => setDraft({ ...draft, maxLeadStepsBeforeCollaborate: Math.max(1, Number(e.target.value) || 8) })}
                />
              </Row>
              <Row title="Who joins when the lead is stuck">
                <select value={draft.escalationStrategy} onChange={(e) => setDraft({ ...draft, escalationStrategy: e.target.value as EscalationStrategy })}>
                  <option value="war_room">War Room: everyone, then a judge</option>
                  <option value="teammate">One specialist, the fastest and cheapest</option>
                </select>
              </Row>
              <Row title="Consults per turn, at most">
                <input
                  type="number"
                  min="1"
                  max="10"
                  value={draft.maxHandoffsPerTurn}
                  onChange={(e) => setDraft({ ...draft, maxHandoffsPerTurn: Math.max(1, Number(e.target.value) || 3) })}
                />
              </Row>
              <Row title="Failed commands before the lead counts as stuck">
                <input
                  type="number"
                  min="1"
                  max="5"
                  value={draft.stuckFailureThreshold}
                  onChange={(e) => setDraft({ ...draft, stuckFailureThreshold: Math.max(1, Number(e.target.value) || 2) })}
                />
              </Row>
              <Row title="Call teammates when commands keep failing" text="Automatically summon teammates when builds or tests fail repeatedly.">
                <input type="checkbox" className="switch" checked={draft.autoEscalateTerminal}
                  onChange={(e) => setDraft({ ...draft, autoEscalateTerminal: e.target.checked })}/>
              </Row>
            </section>
            <section className="setting-group">
              <h3>Context and approvals</h3>
              <Row title="Context budget, in tokens" text="The app uses this estimate to decide when to summarize older messages.">
                <input
                  type="number"
                  step="2000"
                  min="4000"
                  max="64000"
                  value={draft.contextBudgetTokens}
                  onChange={(e) => setDraft({ ...draft, contextBudgetTokens: Math.max(4000, Number(e.target.value) || 16000) })}
                />
              </Row>
              <Row title="Summarize long rooms" text="Automatically distills older messages into a Rolling Brief once context passes 72%, also while a workstream runs.">
                <input type="checkbox" className="switch" checked={draft.autoCompactContext}
                  onChange={(e) => setDraft({ ...draft, autoCompactContext: e.target.checked })}/>
              </Row>
              <Row title="Review every file change" text="Automatically ask a second model to audit every proposed file diff.">
                <input type="checkbox" className="switch" checked={draft.autoReviewEdits}
                  onChange={e => setDraft({ ...draft, autoReviewEdits: e.target.checked,
                    autoApplyEdits: e.target.checked && draft.autoApplyEdits })}/>
              </Row>
              <Row title="Apply approved changes" text="Turn on review first. Only an explicit approval from another agent allows a write.">
                <input type="checkbox" className="switch" disabled={!draft.autoReviewEdits} checked={draft.autoReviewEdits && draft.autoApplyEdits}
                  onChange={(e) => setDraft({ ...draft, autoApplyEdits: e.target.checked })}/>
              </Row>
            </section>
          </>}
        </div>

        {failure && <p role="alert" className="settings-failure">{failure}</p>}
        <footer>
          <button onClick={onClose} className="btn">Cancel</button>
          <button onClick={()=>void handleSaveAndClose().catch(e=>setFailure(String(e)))} className="btn primary">Save Settings</button>
        </footer>
        </div>
      </div>
    </div>
  );
};
