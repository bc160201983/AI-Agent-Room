import React, { useEffect, useState } from 'react';
import {
  CheckCircle2,
  Cpu,
  KeyRound,
  Loader2,
  RefreshCw,
  TerminalSquare,
  X,
  XCircle,
} from 'lucide-react';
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
import { GeneralSettings } from './GeneralSettings';

export type SettingsSection = 'providers' | 'orchestration' | 'clis' | 'general';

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
        if (!models.includes(draft.providers[id].model)) {
          updateProvider(id, { model: models[0] });
        }
      }
    } catch(e) {setFailure(String(e));} finally {
      setFetchingModelsId(null);
    }
  };

  return (
    <div className="fixed inset-0 z-50 bg-black/75 backdrop-blur-sm flex items-center justify-center p-4">
      <div className="w-full max-w-4xl max-h-[90vh] rounded-2xl border border-slate-700/90 bg-[#0c121e] shadow-2xl flex flex-col overflow-hidden">
        {/* Header */}
        <div className="px-5 py-4 border-b border-slate-800 flex items-center justify-between">
          <div>
            <h2 className="text-base font-semibold text-white">Settings</h2>
            <p className="text-xs text-slate-400">
              Connect agents and choose how they collaborate.
            </p>
          </div>
          <button
            onClick={onClose}
            className="p-1.5 rounded-lg hover:bg-slate-800 text-slate-400 hover:text-white"
          >
            <X className="w-4 h-4" />
          </button>
        </div>

        {/* Section Tabs */}
        <div className="px-5 pt-3 border-b border-slate-800 flex items-center justify-between">
          <div className="flex gap-2">
            <button
              onClick={() => setActiveSection('providers')}
              className={`px-3 py-2 text-xs font-medium border-b-2 transition-colors ${
                activeSection === 'providers'
                  ? 'border-blue-500 text-blue-300'
                  : 'border-transparent text-slate-400 hover:text-slate-200'
              }`}
            >
              Agents
            </button>
            <button
              onClick={() => setActiveSection('orchestration')}
              className={`px-3 py-2 text-xs font-medium border-b-2 transition-colors ${
                activeSection === 'orchestration'
                  ? 'border-blue-500 text-blue-300'
                  : 'border-transparent text-slate-400 hover:text-slate-200'
              }`}
            >
              Collaboration
            </button>
            <button
              onClick={() => setActiveSection('clis')}
              className={`px-3 py-2 text-xs font-medium border-b-2 transition-colors ${
                activeSection === 'clis'
                  ? 'border-blue-500 text-blue-300'
                  : 'border-transparent text-slate-400 hover:text-slate-200'
              }`}
            >
              Manage agents{updates.some(updateReady) && <span className="ml-1.5 inline-block w-1.5 h-1.5 rounded-full bg-blue-400 align-middle" aria-label="Update available"/>}
            </button>
            <button
              onClick={() => setActiveSection('general')}
              className={`px-3 py-2 text-xs font-medium border-b-2 transition-colors ${
                activeSection === 'general'
                  ? 'border-blue-500 text-blue-300'
                  : 'border-transparent text-slate-400 hover:text-slate-200'
              }`}
            >
              General
            </button>
          </div>

          {activeSection === 'providers' && (
            <Tooltip
              title="Scan Local CLIs"
              description="Re-scans your computer for installed claude, codex, and gemini CLIs and refreshes their versions."
            >
              <button
                onClick={onRefreshClis}
                className="mb-1.5 inline-flex items-center gap-1.5 px-2.5 py-1 rounded bg-slate-800 hover:bg-slate-700 text-xs text-slate-200"
              >
                <RefreshCw className="w-3 h-3" />
                <span>Detect Local CLIs</span>
              </button>
            </Tooltip>
          )}
        </div>

        {/* Body */}
        <div className="flex-1 overflow-y-auto p-5 space-y-4">
          {activeSection === 'providers' ? (
            PROVIDER_IDS.map((id) => {
              const meta = PROVIDER_META[id];
              const cfg = draft.providers[id];
              const secret = secretStatus[id];
              const cli = cliStatus[id];
              const testRes = testResults[id];
              const dynamicList = fetchedModels[id] || [];
              const modelChoices = Array.from(new Set([...pickerModels(draft, id), ...dynamicList]));

              return (
                <div
                  key={id}
                  className="rounded-xl border border-slate-800 bg-[#080c14] p-4 space-y-3"
                >
                  <div className="flex items-center justify-between flex-wrap gap-2">
                    <div className="flex items-center gap-2.5">
                      <input
                        type="checkbox"
                        checked={cfg.enabled}
                        onChange={(e) => updateProvider(id, { enabled: e.target.checked })}
                        className="w-4 h-4 rounded border-slate-600 accent-blue-500"
                      />
                      <AgentMark id={id} size={21}/>
                      <span className="text-sm font-semibold text-white">{meta.label}</span>
                      {meta.supportsCli && (
                        <span
                          className={`text-[11px] px-2 py-0.5 rounded border ${
                            cli?.available
                              ? 'border-emerald-500/30 bg-emerald-500/15 text-emerald-300'
                              : 'border-slate-700 bg-slate-900 text-slate-400'
                          }`}
                        >
                          {cli?.available
                            ? `CLI detected · ${cli.version || meta.cliCommand}`
                            : cli ? 'CLI unavailable' : 'Checking CLI…'}
                        </span>
                      )}
                      {meta.supportsCli && cfg.mode === 'cli' && updates.some(u => u.providerId === id && updateReady(u)) && (
                        <button onClick={() => setActiveSection('clis')}
                          className="text-[11px] px-2 py-0.5 rounded border border-blue-500/30 bg-blue-500/15 text-blue-300 hover:bg-blue-500/25">
                          Update {updates.find(u => u.providerId === id)!.latest} available
                        </button>
                      )}
                    </div>

                    <div className="flex items-center gap-2">
                      {meta.supportsCli && (
                        <div className="flex rounded-lg bg-slate-900 border border-slate-800 p-0.5 text-xs">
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
                              <button
                                onClick={() => { if (mode!==cfg.mode) updateProvider(id, { mode, model: 'default', reasoningEffort: 'default' }); }}
                                className={`inline-flex items-center gap-1 px-2.5 py-1 rounded-md transition-colors ${
                                  cfg.mode === mode
                                    ? 'bg-blue-600/30 text-blue-200'
                                    : 'text-slate-400 hover:text-slate-200'
                                }`}
                              >
                                {mode === 'api' ? (
                                  <KeyRound className="w-3 h-3" />
                                ) : (
                                  <TerminalSquare className="w-3 h-3" />
                                )}
                                <span>{mode === 'api' ? 'API Key' : 'Local CLI'}</span>
                              </button>
                            </Tooltip>
                          ))}
                        </div>
                      )}

                      <Tooltip
                        title="Test Connection"
                        description="Sends a tiny 'OK' ping using the selected mode, model, and effort to confirm this account works."
                      >
                        <button
                          onClick={() => handleTest(id)}
                          disabled={testingId === id}
                          className="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg bg-slate-800 hover:bg-slate-700 text-xs text-slate-200"
                        >
                          {testingId === id ? (
                            <Loader2 className="w-3.5 h-3.5 animate-spin" />
                          ) : (
                            <Cpu className="w-3.5 h-3.5" />
                          )}
                          <span>Test</span>
                        </button>
                      </Tooltip>
                    </div>
                  </div>

                  {/* Config Grid */}
                  <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-4 gap-3 text-xs">
                    <div>
                      <label className="block text-slate-400 mb-1">Role in Team</label>
                      <select
                        value={cfg.role}
                        onChange={(e) => updateProvider(id, { role: e.target.value as AgentRole })}
                        className="w-full rounded-lg bg-slate-900 border border-slate-700 px-2.5 py-1.5 text-slate-200"
                      >
                        {AGENT_ROLES.map((r) => (
                          <option key={r.id} value={r.id}>
                            {r.label}
                          </option>
                        ))}
                      </select>
                    </div>

                    <div>
                      <label className="block text-slate-400 mb-1 flex items-center justify-between">
                        <span>Model (or type any ID)</span>
                        {(cfg.mode === 'api' || id === 'ollama' || id === 'gemini') && (
                          <button
                            onClick={() => void handleFetchModels(id)}
                            disabled={fetchingModelsId === id}
                            className="text-blue-300 hover:underline text-[11px] disabled:opacity-50"
                          >
                            {fetchingModelsId === id ? 'Loading...' : 'Fetch Live'}
                          </button>
                        )}
                      </label>
                      <input list={'models-'+id} aria-label={meta.shortLabel+' model'} value={cfg.model}
                        onChange={e=>updateProvider(id,{model:e.target.value})}
                        className="w-full rounded-lg bg-slate-900 border border-slate-700 px-2.5 py-1.5 text-slate-200"
                        placeholder="default or model ID"/>
                      <datalist id={'models-'+id}>
                        {modelChoices.map(m=><option key={m} value={m}/>)}
                      </datalist>
                      {cfg.mode === 'api' && id !== 'ollama' &&
                        <p className="mt-1 text-[11px] leading-snug text-slate-400">{priceNote(id, cfg.model)}</p>}
                    </div>

                    <div>
                      <label className="block text-slate-400 mb-1">Reasoning Effort</label>
                      <select
                        value={effectiveEffort(id, cfg, usesAgy(cli))}
                        disabled={effortLevels(id, cfg, usesAgy(cli)).length < 2}
                        title={effortLevels(id, cfg, usesAgy(cli)).length < 2 ? meta.shortLabel + ' has no effort setting here.' : undefined}
                        onChange={(e) =>
                          updateProvider(id, {
                            reasoningEffort: e.target.value as ReasoningEffort,
                          })
                        }
                        className="w-full rounded-lg bg-slate-900 border border-indigo-500/40 px-2.5 py-1.5 text-indigo-200"
                      >
                        {REASONING_EFFORTS.filter((ef) => effortLevels(id, cfg, usesAgy(cli)).includes(ef.id)).map((ef) => (
                          <option key={ef.id} value={ef.id}>
                            {ef.label}
                          </option>
                        ))}
                      </select>
                    </div>

                    {cfg.mode === 'api' && id !== 'ollama' ? (
                      <div>
                        <label className="block text-slate-400 mb-1">
                          API Key {secret?.hasApiKey ? `(${secret.maskedKey})` : '(Not set)'}
                        </label>
                        <div className="flex gap-1">
                          <input
                            type="password"
                            value={keyInputs[id] ?? ''}
                            onChange={(e) =>
                              setKeyInputs((prev) => ({ ...prev, [id]: e.target.value }))
                            }
                            placeholder={
                              secret?.hasApiKey ? 'Enter new key to replace...' : 'Paste API key...'
                            }
                            className="min-w-0 flex-1 rounded-lg bg-slate-900 border border-slate-700 px-2.5 py-1.5 text-slate-200"
                          />
                          {secret?.hasApiKey && keyInputs[id] === '' && <small>Clears on save</small>}
                          {secret?.hasApiKey && keyInputs[id] !== '' && (
                            <button
                              onClick={() => setKeyInputs(prev=>({...prev,[id]:''}))}
                              className="px-2 rounded-lg bg-slate-800 hover:bg-red-500/20 text-slate-400 hover:text-red-300"
                              title="Clear saved API key"
                            >
                              Clear
                            </button>
                          )}
                        </div>
                      </div>
                    ) : cfg.mode === 'cli' ? (
                      <div>
                        <label className="block text-slate-400 mb-1">
                          CLI Binary Override (optional)
                        </label>
                        <input
                          value={cfg.cliPath || ''}
                          onChange={(e) => updateProvider(id, { cliPath: e.target.value })}
                          placeholder={cli?.path || meta.cliCommand || 'auto-detected'}
                          className="w-full rounded-lg bg-slate-900 border border-slate-700 px-2.5 py-1.5 font-mono text-slate-200"
                        />
                        {!cli?.available && (
                          <div className="text-[11px] text-amber-300/90 mt-1">
                            Install: <code className="font-mono">{meta.cliInstallHint}</code>
                          </div>
                        )}
                      </div>
                    ) : (
                      <div>
                        <label className="block text-slate-400 mb-1">Ollama Base URL</label>
                        <input
                          value={cfg.baseUrl || 'http://127.0.0.1:11434'}
                          onChange={(e) => updateProvider(id, { baseUrl: e.target.value })}
                          className="w-full rounded-lg bg-slate-900 border border-slate-700 px-2.5 py-1.5 font-mono text-slate-200"
                        />
                      </div>
                    )}
                  </div>

                  {testRes && (
                    <div
                      className={`flex items-center gap-2 px-3 py-1.5 rounded-lg text-xs ${
                        testRes.ok
                          ? 'bg-emerald-500/10 text-emerald-300 border border-emerald-500/30'
                          : 'bg-red-500/10 text-red-300 border border-red-500/30'
                      }`}
                    >
                      {testRes.ok ? (
                        <CheckCircle2 className="w-4 h-4 shrink-0" />
                      ) : (
                        <XCircle className="w-4 h-4 shrink-0" />
                      )}
                      <span>
                        {testRes.message} ({testRes.latencyMs}ms)
                      </span>
                    </div>
                  )}
                </div>
              );
            })
          ) : activeSection === 'clis' ? (
            <AgentsManager draft={draft} onDraft={setDraft} secretStatus={secretStatus} cliStatus={cliStatus} updates={updates}
              onCheckUpdates={onCheckUpdates} onUpdateCli={onUpdateCli} onCancelCliUpdate={onCancelCliUpdate}
              onTest={id => onTestProvider(id, draft.providers[id], keyInputs[id]?.trim())}
              onEdit={() => setActiveSection('providers')} onImported={onImported} initial={agent}/>
          ) : activeSection === 'general' ? (
            <GeneralSettings draft={draft} onDraft={setDraft}/>
          ) : (
            <div className="grid grid-cols-1 md:grid-cols-2 gap-4 text-xs">
              <div className="p-4 rounded-xl border border-slate-800 bg-[#080c14] space-y-3">
                <h3 className="text-sm font-semibold text-white">Fast Focus & Escalation Limits</h3>
                <div>
                  <label className="block text-slate-400 mb-1" htmlFor="max-tool-steps">Steps per message</label>
                  <input
                    id="max-tool-steps"
                    type="number"
                    min="5"
                    max="100"
                    value={draft.maxToolSteps}
                    onChange={(e) => setDraft({ ...draft, maxToolSteps: Number(e.target.value) })}
                    onBlur={() => setDraft({ ...draft, maxToolSteps: Math.min(100, Math.max(5, Math.round(draft.maxToolSteps) || 30)) })}
                    className="w-full rounded-lg bg-slate-900 border border-slate-700 px-2.5 py-1.5 font-mono text-slate-200"
                  />
                  <p className="text-[11px] text-slate-500 mt-1">
                    How many times an agent can read, edit or run something before it must answer. You can choose Continue to give it more. Workstream tasks use this limit too.
                  </p>
                </div>
                <div>
                  <label className="block text-slate-400 mb-1">
                    Max Lead Time Before Collaborating (seconds)
                  </label>
                  <input
                    type="number"
                    min="10"
                    max="300"
                    value={draft.maxLeadSecondsBeforeCollaborate}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        maxLeadSecondsBeforeCollaborate: Math.max(10, Number(e.target.value) || 180),
                      })
                    }
                    className="w-full rounded-lg bg-slate-900 border border-slate-700 px-2.5 py-1.5 font-mono text-slate-200"
                  />
                  <p className="text-[11px] text-slate-500 mt-1">
                    Calls in teammates when the lead is stuck. Time spent writing a reply, or waiting for your approval or a review, doesn't count.
                  </p>
                </div>

                <div>
                  <label className="block text-slate-400 mb-1">
                    Max Unproductive Lead Steps Before Collaborating
                  </label>
                  <input
                    type="number"
                    min="1"
                    max="30"
                    value={draft.maxLeadStepsBeforeCollaborate}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        maxLeadStepsBeforeCollaborate: Math.max(1, Number(e.target.value) || 8),
                      })
                    }
                    className="w-full rounded-lg bg-slate-900 border border-slate-700 px-2.5 py-1.5 font-mono text-slate-200"
                  />
                </div>

                <div>
                  <label className="block text-slate-400 mb-1">Escalation Strategy</label>
                  <select
                    value={draft.escalationStrategy}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        escalationStrategy: e.target.value as EscalationStrategy,
                      })
                    }
                    className="w-full rounded-lg bg-slate-900 border border-slate-700 px-2.5 py-1.5 text-slate-200"
                  >
                    <option value="war_room">
                      All-Hands War Room (Parallel teammates + Judge fix)
                    </option>
                    <option value="teammate">
                      Single Specialist Teammate (Fastest, lowest token use)
                    </option>
                  </select>
                </div>

                <div className="grid grid-cols-2 gap-2">
                  <div>
                    <label className="block text-slate-400 mb-1">Max Consults/Turn</label>
                    <input
                      type="number"
                      min="1"
                      max="10"
                      value={draft.maxHandoffsPerTurn}
                      onChange={(e) =>
                        setDraft({
                          ...draft,
                          maxHandoffsPerTurn: Math.max(1, Number(e.target.value) || 3),
                        })
                      }
                      className="w-full rounded-lg bg-slate-900 border border-slate-700 px-2 py-1.5 font-mono text-slate-200"
                    />
                  </div>
                  <div>
                    <label className="block text-slate-400 mb-1">Terminal Fail Threshold</label>
                    <input
                      type="number"
                      min="1"
                      max="5"
                      value={draft.stuckFailureThreshold}
                      onChange={(e) =>
                        setDraft({
                          ...draft,
                          stuckFailureThreshold: Math.max(1, Number(e.target.value) || 2),
                        })
                      }
                      className="w-full rounded-lg bg-slate-900 border border-slate-700 px-2 py-1.5 font-mono text-slate-200"
                    />
                  </div>
                </div>
              </div>

              <div className="p-4 rounded-xl border border-slate-800 bg-[#080c14] space-y-3">
                <h3 className="text-sm font-semibold text-white">Context and approvals</h3>
                <div>
                  <label className="block text-slate-400 mb-1">
                    Clean Context Window Budget (tokens)
                  </label>
                  <input
                    type="number"
                    step="2000"
                    min="4000"
                    max="64000"
                    value={draft.contextBudgetTokens}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        contextBudgetTokens: Math.max(4000, Number(e.target.value) || 16000),
                      })
                    }
                    className="w-full rounded-lg bg-slate-900 border border-slate-700 px-2.5 py-1.5 font-mono text-slate-200"
                  />
                  <p className="text-[11px] text-slate-500 mt-1">
                    The app uses this estimate to decide when to summarize older messages.
                  </p>
                </div>

                <label className="flex items-start gap-2.5 cursor-pointer pt-1">
                  <input
                    type="checkbox"
                    checked={draft.autoCompactContext}
                    onChange={(e) => setDraft({ ...draft, autoCompactContext: e.target.checked })}
                    className="mt-0.5 accent-blue-500"
                  />
                  <div>
                    <div className="text-slate-200 font-medium">Auto-Compact Crowded Threads</div>
                    <div className="text-slate-400">
                      Automatically distills older messages into a Rolling Brief once context passes 72%.
                    </div>
                  </div>
                </label>

                <label className="flex items-start gap-2.5 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={draft.autoReviewEdits}
                    onChange={e => setDraft({ ...draft, autoReviewEdits: e.target.checked,
                      autoApplyEdits: e.target.checked && draft.autoApplyEdits })}
                    className="mt-0.5 accent-blue-500"
                  />
                  <div>
                    <div className="text-slate-200 font-medium">Auto Code Review</div>
                    <div className="text-slate-400">
                      Automatically ask a second model to audit every proposed file diff.
                    </div>
                  </div>
                </label>

                <label className="flex items-start gap-2.5 cursor-pointer">
                  <input
                    type="checkbox"
                    disabled={!draft.autoReviewEdits}
                    checked={draft.autoReviewEdits && draft.autoApplyEdits}
                    onChange={(e) => setDraft({ ...draft, autoApplyEdits: e.target.checked })}
                    className="mt-0.5 accent-blue-500"
                  />
                  <div>
                    <div className="text-slate-200 font-medium">Auto-Apply Approved Diffs</div>
                    <div className="text-slate-400">
                      Turn on auto review first. Only an explicit approval from another agent allows a write.
                    </div>
                  </div>
                </label>

                <label className="flex items-start gap-2.5 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={draft.autoEscalateTerminal}
                    onChange={(e) =>
                      setDraft({ ...draft, autoEscalateTerminal: e.target.checked })
                    }
                    className="mt-0.5 accent-blue-500"
                  />
                  <div>
                    <div className="text-slate-200 font-medium">Auto-Escalate Stuck Terminal</div>
                    <div className="text-slate-400">
                      Automatically summon teammates when builds/tests fail repeatedly.
                    </div>
                  </div>
                </label>
              </div>
            </div>
          )}
        </div>

        {failure && <div role="alert" className="text-xs text-red-300 px-5 py-2">{failure}</div>}
        {/* Footer */}
        <div className="px-5 py-3 border-t border-slate-800 flex items-center justify-end gap-2 bg-[#080c14]">
          <button
            onClick={onClose}
            className="px-4 py-2 rounded-lg bg-slate-800 hover:bg-slate-700 text-xs text-slate-200"
          >
            Cancel
          </button>
          <button
            onClick={()=>void handleSaveAndClose().catch(e=>setFailure(String(e)))}
            className="px-4 py-2 rounded-lg bg-blue-600 hover:bg-blue-500 text-xs font-medium text-white"
          >
            Save Settings
          </button>
        </div>
      </div>
    </div>
  );
};
