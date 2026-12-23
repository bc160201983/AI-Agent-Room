import { useEffect, useMemo, useState } from 'react';
import { AlertTriangle, CheckCircle2, CircleHelp, Copy, Download, Loader2, RefreshCw, XCircle } from 'lucide-react';
import type { AppSettings, CliStatus, ProviderConfig, ProviderId, ProviderTestResult, Room, SecretStatus } from '../../shared/types';
import { PROVIDER_IDS, PROVIDER_META } from '../../shared/pricing';
import { CliUpdate, updateReady } from '../../shared/agentCli';
import { AgentAccount, agentAbilities, AgentModels, pickerModels, Support, UsageWindow } from '../../shared/agents';
import type { SessionSummary } from '../../electron/services/sessionImport';
import { AgentMark } from './Brand';
import { CliUpdateCard, UpdateChecks } from './AgentCliPanel';

type Tab = 'account' | 'models' | 'health' | 'abilities';
type Loaded<T> = T | 'loading' | { failed: string };

interface Props {
  draft: AppSettings;
  onDraft: (next: AppSettings) => void;
  secretStatus: Record<ProviderId, SecretStatus>;
  cliStatus: Record<ProviderId, CliStatus>;
  updates: CliUpdate[];
  onCheckUpdates: () => Promise<unknown>;
  onUpdateCli: (id: ProviderId) => Promise<unknown>;
  onCancelCliUpdate: (id: ProviderId) => void;
  onTest: (id: ProviderId) => Promise<ProviderTestResult>;
  onEdit: () => void;
  onImported?: (room: Room) => void;
  initial?: ProviderId;
}

const card = 'rounded-xl border border-slate-800 bg-[#080c14] p-4';
const smallButton = 'inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg bg-slate-800 hover:bg-slate-700 text-xs text-slate-200 disabled:opacity-60';
const message = (error: unknown) => error instanceof Error ? error.message.replace(/^Error invoking remote method '[^']+': (Error: )?/, '') : String(error);
const ready = <T,>(value: Loaded<T> | undefined): T | undefined =>
  value && value !== 'loading' && !(typeof value === 'object' && 'failed' in value) ? value as T : undefined;
const failedText = (value: Loaded<unknown> | undefined) => value && typeof value === 'object' && 'failed' in value ? (value as { failed: string }).failed : undefined;
const isAgy = (cli?: CliStatus) => !!cli?.path && /^agy(\.|$)/i.test(cli.path.split(/[\\/]/).pop() ?? '');
const cliName = (id: ProviderId, cli?: CliStatus) => id === 'claude' ? 'Claude Code' : id === 'chatgpt' ? 'Codex' : isAgy(cli) ? 'Antigravity CLI' : 'Gemini CLI';
const when = (time: number) => new Date(time).toLocaleString([], { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' });

function untilText(time: number) {
  const minutes = Math.round((time - Date.now()) / 60_000);
  if (minutes <= 0) return 'now';
  if (minutes < 60) return 'in ' + minutes + ' min';
  const hours = Math.floor(minutes / 60);
  if (hours < 48) return 'in ' + hours + ' h' + (minutes % 60 ? ' ' + (minutes % 60) + ' min' : '');
  return 'in ' + Math.round(hours / 24) + ' days';
}

function used(window: UsageWindow) {
  return window.usedPercent ?? (window.remainingPercent !== undefined ? 100 - window.remainingPercent : undefined);
}

const tone = { ok: 'text-emerald-300', warn: 'text-amber-200', bad: 'text-red-300', none: 'text-slate-400' } as const;
function Mark({ kind }: { kind: keyof typeof tone }) {
  const Icon = kind === 'ok' ? CheckCircle2 : kind === 'warn' ? AlertTriangle : kind === 'bad' ? XCircle : CircleHelp;
  return <Icon className={'w-4 h-4 shrink-0 ' + tone[kind]} aria-label={{ ok: 'Fine', warn: 'Warning', bad: 'Problem', none: 'Unknown' }[kind]}/>;
}
const supportMark: Record<Support, keyof typeof tone> = { yes: 'ok', partly: 'warn', no: 'none' };

function UsageRow({ window }: { window: UsageWindow }) {
  const share = used(window);
  const level = share === undefined ? 'bg-slate-600' : share >= 95 ? 'bg-red-400' : share >= 80 ? 'bg-amber-400' : 'bg-blue-500';
  const reset = window.resetsAt ? when(window.resetsAt) + ' · ' + untilText(window.resetsAt) : window.resetText;
  return <div className="space-y-1.5" aria-label={window.label + (window.scope ? ' ' + window.scope : '')}>
    <div className="flex items-baseline justify-between gap-3">
      <span className="text-slate-200">{window.label}{window.scope && <span className="text-slate-400"> · {window.scope}</span>}</span>
      <span className="text-slate-200 font-medium tabular-nums">
        {window.usedPercent !== undefined ? Math.round(window.usedPercent) + '% used'
          : window.remainingPercent !== undefined ? Math.round(window.remainingPercent) + '% left' : 'Not reported'}
      </span>
    </div>
    <div className="h-1.5 rounded-full bg-slate-800 overflow-hidden" role="meter" aria-valuemin={0} aria-valuemax={100} aria-valuenow={share}
      aria-label={window.label + ' used'}>
      <div className={'h-full rounded-full ' + level} style={{ width: Math.max(0, Math.min(100, share ?? 0)) + '%' }}/>
    </div>
    <div className="text-[11px] text-slate-400">{reset ? 'Resets ' + reset : 'No reset time reported'}</div>
  </div>;
}

// Each agent's account, usage limits, models, health and abilities, as the agent itself reports them.
export function AgentsManager({ draft, onDraft, secretStatus, cliStatus, updates, onCheckUpdates, onUpdateCli, onCancelCliUpdate, onTest, onEdit, onImported, initial }: Props) {
  const [selected, setSelected] = useState<ProviderId>(() => initial ?? PROVIDER_IDS.find(id => draft.providers[id].enabled) ?? 'claude');
  const [tab, setTab] = useState<Tab>('account');
  const [accounts, setAccounts] = useState<Record<string, Loaded<AgentAccount>>>({});
  const [models, setModels] = useState<Record<string, Loaded<AgentModels>>>({});
  const [tests, setTests] = useState<Partial<Record<ProviderId, Loaded<ProviderTestResult>>>>({});
  const [sessions, setSessions] = useState<Partial<Record<'claude' | 'codex', Loaded<SessionSummary[]>>>>({});
  const [importing, setImporting] = useState('');
  const [failure, setFailure] = useState('');
  const [copied, setCopied] = useState('');
  const api = window.agentRoom.agents;

  const cfg = draft.providers[selected];
  const meta = PROVIDER_META[selected];
  const cliMode = cfg.mode === 'cli' && meta.supportsCli;
  // Results belong to the connection they were read with, so switching mode or CLI path reads again.
  const keyOf = (id: ProviderId, config: ProviderConfig = draft.providers[id]) => id + ':' + config.mode + ':' + (config.cliPath ?? '') + ':' + (config.baseUrl ?? '');
  const key = keyOf(selected);

  const loadAccount = (id: ProviderId, withUsage: boolean) => {
    const config = draft.providers[id];
    const at = keyOf(id, config) + (withUsage ? ':usage' : '');
    setAccounts(prev => ({ ...prev, [at]: 'loading' }));
    api.account(id, withUsage, config)
      .then(account => setAccounts(prev => ({ ...prev, [at]: account, ...(withUsage && { [keyOf(id, config)]: account }) })))
      .catch(error => setAccounts(prev => ({ ...prev, [at]: { failed: message(error) } })));
  };
  const loadModels = (id: ProviderId) => {
    const at = keyOf(id);
    setModels(prev => ({ ...prev, [at]: 'loading' }));
    api.models(id, draft.providers[id])
      .then(list => setModels(prev => ({ ...prev, [at]: list })))
      .catch(error => setModels(prev => ({ ...prev, [at]: { failed: message(error) } })));
  };

  // Sign-in status for every CLI agent, so the list can show who is signed in. Limits only for the agent you open.
  useEffect(() => {
    for (const id of PROVIDER_IDS) {
      const config = draft.providers[id];
      if (config.mode !== 'cli' || !PROVIDER_META[id].supportsCli || !cliStatus[id]?.available) continue;
      if (id !== selected && !accounts[keyOf(id)]) loadAccount(id, false);
    }
  }, [draft.providers, cliStatus]);
  useEffect(() => {
    if ((tab === 'account' || tab === 'health') && cliMode && !accounts[key + ':usage']) loadAccount(selected, true);
    if ((tab === 'models' || tab === 'health') && !models[key]) loadModels(selected);
  }, [selected, tab, key]);

  const account = ready(accounts[key + ':usage']) ?? ready(accounts[key]);
  const accountLoading = accounts[key + ':usage'] === 'loading';
  const accountFailed = failedText(accounts[key + ':usage']);
  const modelList = ready(models[key]);
  const update = updates.find(cli => cli.providerId === selected);
  const abilities = agentAbilities(selected, { agy: isAgy(cliStatus.gemini) });
  const name = cliMode ? cliName(selected, cliStatus[selected]) : meta.label;

  const summary = (id: ProviderId) => {
    const config = draft.providers[id];
    if (config.mode === 'cli' && PROVIDER_META[id].supportsCli) {
      if (!cliStatus[id]?.available) return 'CLI not found';
      const known = ready(accounts[keyOf(id) + ':usage']) ?? ready(accounts[keyOf(id)]);
      if (!known) return accounts[keyOf(id)] === 'loading' || accounts[keyOf(id) + ':usage'] === 'loading' ? 'Checking…' : 'CLI found';
      return known.identity ?? ({ 'signed-in': 'Signed in', 'signed-out': 'Signed out', unknown: 'Sign-in unknown', missing: 'CLI not found', error: 'Status unavailable' } as const)[known.state];
    }
    if (id === 'ollama') return 'Local server';
    return secretStatus[id]?.hasApiKey ? 'API key saved' : 'No API key';
  };

  const copy = (text: string) => {
    void navigator.clipboard.writeText(text).then(() => { setCopied(text); setTimeout(() => setCopied(''), 1500); }).catch(() => undefined);
  };

  const accountTab = () => {
    if (!cliMode) {
      const secret = secretStatus[selected];
      return <div className={card + ' space-y-2'}>
        <h4 className="text-sm font-semibold text-white">{selected === 'ollama' ? 'Local server' : 'API key'}</h4>
        {selected === 'ollama'
          ? <p className="text-slate-400">Ollama runs on this computer at <span className="font-mono text-slate-300">{cfg.baseUrl || 'http://127.0.0.1:11434'}</span>. It has no account or usage limits.</p>
          : <p className="text-slate-300">{secret?.hasApiKey ? <>Saved: <span className="font-mono">{secret.maskedKey}</span></> : 'No API key saved.'} <span className="text-slate-400">Change it on the Agents tab.</span></p>}
        {selected !== 'ollama' && <p className="text-slate-400">API use is billed per request, so there are no plan limits to show. The app tracks spending under Costs.</p>}
        {meta.supportsCli && <p className="text-slate-400">Switch {meta.shortLabel} to CLI mode to see the signed-in account and its plan limits.</p>}
      </div>;
    }
    const state = account?.state;
    const badge = accountLoading && !account ? { text: 'Checking…', kind: 'none' as const }
      : state === 'signed-in' ? { text: 'Signed in', kind: 'ok' as const }
      : state === 'signed-out' ? { text: 'Signed out', kind: 'bad' as const }
      : state === 'missing' ? { text: 'Not installed', kind: 'bad' as const }
      : state === 'error' || accountFailed ? { text: 'Could not check', kind: 'bad' as const }
      : { text: 'Unknown', kind: 'none' as const };
    return <>
      <div className={card + ' space-y-3'} aria-label="Account">
        <div className="flex items-center justify-between gap-2 flex-wrap">
          <div className="flex items-center gap-2">
            <h4 className="text-sm font-semibold text-white">Account</h4>
            <span className={'inline-flex items-center gap-1 text-[11px] ' + tone[badge.kind]}><Mark kind={badge.kind}/>{badge.text}</span>
          </div>
          <button className={smallButton} disabled={accountLoading} onClick={() => loadAccount(selected, true)}>
            {accountLoading ? <Loader2 className="w-3.5 h-3.5 animate-spin"/> : <RefreshCw className="w-3.5 h-3.5"/>}<span>Check again</span>
          </button>
        </div>
        <div className="grid grid-cols-3 gap-3">
          <div className="min-w-0"><div className="text-slate-400 mb-1">Signed in as</div><div className="text-slate-200 truncate" title={account?.identity}>{account?.identity ?? '—'}</div></div>
          <div><div className="text-slate-400 mb-1">Method</div><div className="text-slate-200">{account?.method ?? '—'}</div></div>
          <div><div className="text-slate-400 mb-1">Plan</div><div className="text-slate-200">{account?.plan ?? '—'}</div></div>
        </div>
        {(account?.detail || accountFailed) && <p className={state === 'error' || accountFailed ? 'text-red-300' : 'text-slate-400'}>{accountFailed ?? account?.detail}</p>}
        {account?.signIn && <div className="flex items-center gap-2 flex-wrap">
          <span className="text-slate-300">Sign in from a terminal:</span>
          <code className="font-mono text-[11.5px] text-blue-100 bg-slate-950/70 rounded px-2 py-1">{account.signIn}</code>
          <button className={smallButton} onClick={() => copy(account.signIn!)}><Copy className="w-3.5 h-3.5"/><span>{copied === account.signIn ? 'Copied' : 'Copy'}</span></button>
        </div>}
        <p className="text-[11px] text-slate-500">{name} reports this itself. The app does not sign in for you or open its sign-in files.</p>
      </div>
      <div className={card + ' space-y-3'} aria-label="Usage limits">
        <h4 className="text-sm font-semibold text-white">Usage limits</h4>
        {accountLoading && <p className="text-slate-400 inline-flex items-center gap-2"><Loader2 className="w-3.5 h-3.5 animate-spin"/>Asking {name}…</p>}
        {!accountLoading && account?.usage && <>
          {account.usage.windows.map((window, index) => <UsageRow key={index} window={window}/>)}
          {account.usage.note && <p className="text-slate-400">{account.usage.note}</p>}
          {account.usage.raw && <pre className="max-h-48 overflow-auto rounded-lg bg-slate-950/70 p-2 font-mono text-[11px] text-slate-300 whitespace-pre-wrap">{account.usage.raw}</pre>}
          <p className="text-[11px] text-slate-500">From {account.usage.source} · checked {when(account.usage.checkedAt)}</p>
        </>}
        {!accountLoading && !account?.usage && <p className="text-slate-400">{account?.usageNote ?? (accountFailed ? 'Limits could not be read.' : 'Not checked yet.')}</p>}
      </div>
      {update && <>
        <div className="flex items-center justify-between gap-2 flex-wrap">
          <h4 className="text-sm font-semibold text-white">Installation and updates</h4>
          <UpdateChecks updates={updates} checks={draft.cliUpdateChecks} onChecks={cliUpdateChecks => onDraft({ ...draft, cliUpdateChecks })}
            onCheck={onCheckUpdates} onFailure={setFailure}/>
        </div>
        <CliUpdateCard cli={update} onUpdate={onUpdateCli} onCancel={onCancelCliUpdate} onFailure={setFailure}/>
      </>}
    </>;
  };

  const modelsTab = () => {
    const chosen = pickerModels(draft, selected);
    const custom = !!draft.pickerModels?.[selected];
    const reported = modelList?.models ?? [];
    const rows = [...reported.map(model => ({ ...model, listed: true })),
      ...chosen.filter(id => !reported.some(m => m.id === id)).map(id => ({ id, listed: false } as AgentModels['models'][number] & { listed: boolean }))];
    const fromAgent = !!modelList && modelList.source !== 'Names the app knows';
    const setPicker = (next: string[]) => onDraft({ ...draft, pickerModels: { ...draft.pickerModels, [selected]: next } });
    const reset = () => {
      const rest = { ...draft.pickerModels };
      delete rest[selected];
      onDraft({ ...draft, pickerModels: rest });
    };
    return <div className={card + ' space-y-3'} aria-label="Models">
      <div className="flex items-start justify-between gap-3 flex-wrap">
        <div>
          <h4 className="text-sm font-semibold text-white">Models</h4>
          <p className="text-slate-400 mt-1">Ticked models appear in the model pickers for rooms and workstreams.
            {custom ? ' You chose this list.' : ' Until you change this, the pickers show the models the app knows.'}</p>
        </div>
        <div className="flex gap-2">
          {custom && <button className={smallButton} onClick={reset}>Use the app’s list</button>}
          <button className={smallButton} disabled={models[key] === 'loading'} onClick={() => loadModels(selected)}>
            {models[key] === 'loading' ? <Loader2 className="w-3.5 h-3.5 animate-spin"/> : <RefreshCw className="w-3.5 h-3.5"/>}<span>List again</span>
          </button>
        </div>
      </div>
      {models[key] === 'loading' && <p className="text-slate-400 inline-flex items-center gap-2"><Loader2 className="w-3.5 h-3.5 animate-spin"/>Listing models…</p>}
      {failedText(models[key]) && <p className="text-red-300">{failedText(models[key])}</p>}
      {modelList?.error && <p className="text-red-300">{modelList.error}</p>}
      {modelList?.note && <p className="text-slate-400">{modelList.note}</p>}
      {modelList && <p className="text-[11px] text-slate-500">From {modelList.source} · {when(modelList.checkedAt)}</p>}
      <div className="divide-y divide-slate-800/80">
        {rows.map(model => {
          const on = chosen.includes(model.id);
          const isDefault = cfg.model === model.id;
          return <div key={model.id} className="flex items-center gap-3 py-2">
            <input type="checkbox" className="accent-blue-500" checked={on} aria-label={'Show ' + (model.name ?? model.id) + ' in pickers'}
              onChange={event => setPicker(event.target.checked ? [...chosen, model.id] : chosen.filter(id => id !== model.id))}/>
            <div className="min-w-0 flex-1">
              <div className="text-slate-200">{model.id === 'default' ? 'Default model' : model.name ?? model.id}
                {model.hiddenByAgent && <span className="ml-2 text-[11px] text-slate-400">Hidden by {name}</span>}
                {fromAgent && !model.listed && model.id !== 'default' && <span className="ml-2 text-[11px] text-amber-200">Not listed by {name}</span>}
              </div>
              {(() => {
                const details = [model.efforts?.length ? 'effort ' + model.efforts.join(', ') : '',
                  model.contextWindow ? Math.round(model.contextWindow / 1000) + 'K context' : '', model.description ?? ''].filter(Boolean).join(' · ');
                const id = model.id !== 'default' && model.name;
                if (model.id === 'default') return <div className="text-[11px] text-slate-400">The agent chooses its own model.</div>;
                return (id || details) ? <div className="text-[11px] text-slate-400 truncate">
                  {id && <span className="font-mono">{model.id}</span>}{id && details ? ' · ' : ''}{details}
                </div> : null;
              })()}
            </div>
            {isDefault ? <span className="text-[11px] px-2 py-0.5 rounded border border-blue-500/30 bg-blue-500/15 text-blue-300">Default</span>
              : <button className={smallButton} onClick={() => onDraft({ ...draft, providers: { ...draft.providers, [selected]: { ...cfg, model: model.id } } })}>Make default</button>}
          </div>;
        })}
        {!rows.length && <p className="py-2 text-slate-400">No models to show.</p>}
      </div>
    </div>;
  };

  const healthTab = () => {
    const checks: Array<{ label: string; kind: keyof typeof tone; text: string }> = [];
    checks.push(cfg.enabled ? { label: 'Team', kind: 'ok', text: 'On. Rooms can use it.' } : { label: 'Team', kind: 'warn', text: 'Off. Turn it on in the Agents tab.' });
    if (cliMode) {
      const cli = cliStatus[selected];
      checks.push(cli?.available ? { label: 'CLI', kind: 'ok', text: name + (cli.version ? ' ' + cli.version : '') + ' found.' }
        : { label: 'CLI', kind: 'bad', text: cli?.installHint || name + ' was not found.' });
      if (cli?.available) {
        const state = account?.state;
        checks.push(accountLoading && !account ? { label: 'Sign-in', kind: 'none', text: 'Checking…' }
          : state === 'signed-in' ? { label: 'Sign-in', kind: 'ok', text: 'Signed in' + (account?.identity ? ' as ' + account.identity : '') + '.' }
          : state === 'signed-out' ? { label: 'Sign-in', kind: 'bad', text: 'Signed out. Run ' + account?.signIn + ' in a terminal.' }
          : { label: 'Sign-in', kind: state === 'error' ? 'bad' : 'none', text: account?.detail ?? accountFailed ?? 'Not checked.' });
      }
      if (update) {
        checks.push(updateReady(update) ? { label: 'Updates', kind: 'warn', text: 'Version ' + update.latest + ' is available. You have ' + update.installed + '.' }
          : update.latest && update.installed ? { label: 'Updates', kind: 'ok', text: 'Up to date.' }
          : { label: 'Updates', kind: 'none', text: update.checkNote ?? 'Newest version not known yet.' });
      }
      const windows = account?.usage?.windows ?? [];
      const top = windows.reduce<UsageWindow | undefined>((max, w) => (used(w) ?? -1) > (max ? used(max) ?? -1 : -1) ? w : max, undefined);
      const share = top ? used(top) : undefined;
      if (share !== undefined && top) {
        const where = top.label + (top.scope ? ' (' + top.scope + ')' : '');
        checks.push(share >= 100 ? { label: 'Limits', kind: 'bad', text: where + ' is used up' + (top.resetsAt ? ' until ' + when(top.resetsAt) : top.resetText ? ' until ' + top.resetText : '') + '.' }
          : share >= 80 ? { label: 'Limits', kind: 'warn', text: where + ' is ' + Math.round(share) + '% used.' }
          : { label: 'Limits', kind: 'ok', text: 'Every reported limit is under 80% used.' });
      }
    } else if (selected !== 'ollama') {
      checks.push(secretStatus[selected]?.hasApiKey ? { label: 'API key', kind: 'ok', text: 'Saved.' } : { label: 'API key', kind: 'bad', text: 'No API key saved.' });
    }
    if (models[key] === 'loading') checks.push({ label: 'Models', kind: 'none', text: 'Listing…' });
    else if (modelList) {
      const fromAgent = modelList.source !== 'Names the app knows';
      checks.push(modelList.error ? { label: 'Models', kind: 'bad', text: modelList.error }
        : fromAgent ? { label: 'Models', kind: 'ok', text: modelList.models.length + ' listed by ' + modelList.source + '.' }
        : { label: 'Models', kind: 'none', text: modelList.note ?? 'Not listed by the agent.' });
      if (fromAgent && !modelList.error && cfg.model !== 'default' && !modelList.models.some(m => m.id === cfg.model)) {
        checks.push({ label: 'Default model', kind: 'warn', text: cfg.model + ' is not in the list. Rooms may fail until you choose another.' });
      }
    }
    const test = tests[selected];
    const result = ready(test);
    return <div className={card + ' space-y-3'} aria-label="Health">
      <h4 className="text-sm font-semibold text-white">Health</h4>
      <ul className="space-y-2">
        {checks.map(check => <li key={check.label} className="flex items-start gap-2">
          <Mark kind={check.kind}/><span className="w-24 shrink-0 text-slate-400">{check.label}</span><span className="text-slate-200">{check.text}</span>
        </li>)}
        {result && <li className="flex items-start gap-2"><Mark kind={result.ok ? 'ok' : 'bad'}/><span className="w-24 shrink-0 text-slate-400">Test</span>
          <span className="text-slate-200">{result.message} ({result.latencyMs} ms)</span></li>}
        {failedText(test) && <li className="flex items-start gap-2"><Mark kind="bad"/><span className="w-24 shrink-0 text-slate-400">Test</span><span className="text-red-300">{failedText(test)}</span></li>}
      </ul>
      <div className="flex items-center gap-3 flex-wrap">
        <button className={smallButton} disabled={test === 'loading'} onClick={() => {
          setTests(prev => ({ ...prev, [selected]: 'loading' }));
          onTest(selected).then(res => setTests(prev => ({ ...prev, [selected]: res })))
            .catch(error => setTests(prev => ({ ...prev, [selected]: { failed: message(error) } })));
        }}>{test === 'loading' ? <Loader2 className="w-3.5 h-3.5 animate-spin"/> : <RefreshCw className="w-3.5 h-3.5"/>}<span>Test connection</span></button>
        <span className="text-[11px] text-slate-500">Sends one short message, which counts toward usage.</span>
      </div>
    </div>;
  };

  const abilitiesTab = () => {
    const source = selected === 'claude' ? 'claude' : selected === 'chatgpt' ? 'codex' : undefined;
    const found = source ? sessions[source] : undefined;
    const list = ready(found);
    return <>
      <div className={card} aria-label="Abilities">
        <h4 className="text-sm font-semibold text-white mb-3">What the app can do with {meta.shortLabel}</h4>
        <table className="w-full text-left">
          <thead><tr className="text-slate-400">
            <th className="font-normal pb-2 w-48">Ability</th>
            <th className="font-normal pb-2">API mode{cfg.mode === 'api' && ' (current)'}</th>
            {meta.supportsCli && <th className="font-normal pb-2">CLI mode{cfg.mode === 'cli' && ' (current)'}</th>}
          </tr></thead>
          <tbody className="align-top">
            {abilities.map(row => <tr key={row.id} className="border-t border-slate-800/80">
              <td className="py-2 pr-3 text-slate-200">{row.label}</td>
              {[row.api, ...(meta.supportsCli ? [row.cli] : [])].map((cell, index) => <td key={index} className="py-2 pr-3">
                {cell ? <span className="flex items-start gap-1.5"><Mark kind={supportMark[cell.support]}/><span className="text-slate-300">{cell.how}</span></span>
                  : <span className="text-slate-500">—</span>}
              </td>)}
            </tr>)}
          </tbody>
        </table>
        {meta.supportsCli && <p className="text-[11px] text-slate-500 mt-3">MCP servers, plugins and skills set up in {cliName(selected, cliStatus[selected])} still work when it runs, but the app does not list them here.</p>}
      </div>
      {source && <div className={card + ' space-y-3'} aria-label="Import sessions">
        <div className="flex items-start justify-between gap-3 flex-wrap">
          <div className="max-w-xl">
            <h4 className="text-sm font-semibold text-white">Import past {source === 'claude' ? 'Claude Code' : 'Codex'} sessions</h4>
            <p className="text-slate-400 mt-1">Copies a session’s messages into a new room. Tool calls, tool output and the agent’s own instructions are left out, and the original stays as it is.
              The app reads {source === 'claude' ? 'Claude Code' : 'Codex'}’s session folder only when you ask.</p>
          </div>
          <button className={smallButton} disabled={found === 'loading'} onClick={() => {
            setSessions(prev => ({ ...prev, [source]: 'loading' }));
            api.sessions(source).then(items => setSessions(prev => ({ ...prev, [source]: items })))
              .catch(error => setSessions(prev => ({ ...prev, [source]: { failed: message(error) } })));
          }}>{found === 'loading' ? <Loader2 className="w-3.5 h-3.5 animate-spin"/> : <RefreshCw className="w-3.5 h-3.5"/>}<span>{found ? 'Look again' : 'Find sessions'}</span></button>
        </div>
        {failedText(found) && <p className="text-red-300">{failedText(found)}</p>}
        {list && !list.length && <p className="text-slate-400">No sessions found.</p>}
        {list && list.length > 0 && <div className="divide-y divide-slate-800/80 max-h-72 overflow-y-auto">
          {list.map(session => <div key={session.file} className="flex items-center gap-3 py-2">
            <div className="min-w-0 flex-1">
              <div className="text-slate-200 truncate" title={session.title}>{session.title}</div>
              <div className="text-[11px] text-slate-400 truncate" title={session.folder}>{when(session.updatedAt)}{session.folder ? ' · ' + session.folder : ''}</div>
            </div>
            <button className={smallButton} disabled={!!importing} onClick={() => {
              setImporting(session.file);
              setFailure('');
              api.import(source, session.file).then(room => onImported?.(room)).catch(error => setFailure(message(error))).finally(() => setImporting(''));
            }}>{importing === session.file ? <Loader2 className="w-3.5 h-3.5 animate-spin"/> : <Download className="w-3.5 h-3.5"/>}<span>Import</span></button>
          </div>)}
        </div>}
      </div>}
      {selected === 'gemini' && cliMode && <p className="text-slate-400 px-1">{abilities.find(a => a.id === 'import')?.cli?.how}</p>}
    </>;
  };

  const tabs: Array<[Tab, string]> = useMemo(() => [['account', 'Account'], ['models', 'Models'], ['health', 'Health'], ['abilities', 'Abilities & import']], []);
  return <div className="grid grid-cols-[13rem_minmax(0,1fr)] gap-4 text-xs" aria-label="Manage agents">
    <nav className="space-y-1" aria-label="Agents">
      {PROVIDER_IDS.map(id => {
        const config = draft.providers[id];
        const active = id === selected;
        const newer = config.mode === 'cli' && updates.some(cli => cli.providerId === id && updateReady(cli));
        return <button key={id} onClick={() => setSelected(id)} aria-current={active ? 'true' : undefined}
          className={'w-full flex items-center gap-2.5 rounded-lg px-2.5 py-2 text-left border ' + (active ? 'border-blue-500/40 bg-blue-500/10' : 'border-transparent hover:bg-slate-800/60')}>
          <AgentMark id={id} size={21}/>
          <span className="min-w-0 flex-1">
            <span className="flex items-center gap-1.5">
              <span className={'font-medium ' + (config.enabled ? 'text-white' : 'text-slate-400')}>{PROVIDER_META[id].shortLabel}</span>
              <span className="text-[10px] uppercase text-slate-500">{PROVIDER_META[id].supportsCli ? config.mode : 'api'}</span>
              {newer && <span className="inline-block w-1.5 h-1.5 rounded-full bg-blue-400" aria-label="Update available"/>}
            </span>
            <span className="block truncate text-[11px] text-slate-400">{config.enabled ? summary(id) : 'Off'}</span>
          </span>
        </button>;
      })}
    </nav>
    <section className="min-w-0 space-y-4" aria-label={meta.label}>
      <div className="flex items-center justify-between gap-2 flex-wrap">
        <div className="flex items-center gap-2.5">
          <AgentMark id={selected} size={24}/>
          <span className="text-sm font-semibold text-white">{name}</span>
          <span className="text-[11px] px-2 py-0.5 rounded border border-slate-700 bg-slate-900 text-slate-400">{cliMode ? 'CLI' : 'API'}</span>
          {!cfg.enabled && <span className="text-[11px] text-slate-400">Off</span>}
        </div>
        <button className={smallButton} onClick={onEdit}>Edit connection</button>
      </div>
      <div className="flex gap-2 border-b border-slate-800" role="tablist">
        {tabs.map(([id, label]) => <button key={id} role="tab" aria-selected={tab === id} onClick={() => setTab(id)}
          className={'px-3 py-2 text-xs font-medium border-b-2 -mb-px transition-colors ' + (tab === id ? 'border-blue-500 text-blue-300' : 'border-transparent text-slate-400 hover:text-slate-200')}>
          {label}
        </button>)}
      </div>
      {failure && <div role="alert" className="text-red-300">{failure}</div>}
      {tab === 'account' ? accountTab() : tab === 'models' ? modelsTab() : tab === 'health' ? healthTab() : abilitiesTab()}
    </section>
  </div>;
}
