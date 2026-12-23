import { useEffect, useMemo, useState } from 'react';
import { AlertTriangle, CheckCircle2, CircleHelp, Copy, Download, Loader2, XCircle } from 'lucide-react';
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

type Tone = 'ok' | 'warn' | 'bad' | 'none';
function Mark({ kind }: { kind: Tone }) {
  const Icon = kind === 'ok' ? CheckCircle2 : kind === 'warn' ? AlertTriangle : kind === 'bad' ? XCircle : CircleHelp;
  return <Icon className={'tone-mark ' + kind} aria-label={{ ok: 'Fine', warn: 'Warning', bad: 'Problem', none: 'Unknown' }[kind]}/>;
}
const supportMark: Record<Support, Tone> = { yes: 'ok', partly: 'warn', no: 'none' };

function UsageRow({ window }: { window: UsageWindow }) {
  const share = used(window);
  const reset = window.resetsAt ? when(window.resetsAt) + ' · ' + untilText(window.resetsAt) : window.resetText;
  return <div className={'usage-row' + (share === undefined ? '' : share >= 95 ? ' bad' : share >= 80 ? ' warn' : '')} aria-label={window.label + (window.scope ? ' ' + window.scope : '')}>
    <p><span>{window.label}{window.scope && ' · ' + window.scope}</span>
      <b>{window.usedPercent !== undefined ? Math.round(window.usedPercent) + '% used'
        : window.remainingPercent !== undefined ? Math.round(window.remainingPercent) + '% left' : 'Not reported'}</b></p>
    <div className="meter" role="meter" aria-valuemin={0} aria-valuemax={100} aria-valuenow={share} aria-label={window.label + ' used'}>
      <i style={{ width: Math.max(0, Math.min(100, share ?? 0)) + '%' }}/>
    </div>
    <small>{reset ? 'Resets ' + reset : 'No reset time reported'}</small>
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
      return <div className="manager-block">
        <h4>{selected === 'ollama' ? 'Local server' : 'API key'}</h4>
        {selected === 'ollama'
          ? <p>Ollama runs on this computer at <code>{cfg.baseUrl || 'http://127.0.0.1:11434'}</code>. It has no account or usage limits.</p>
          : <p>{secret?.hasApiKey ? <>Saved: <code>{secret.maskedKey}</code></> : 'No API key saved.'} Change it on the Agents tab.</p>}
        {selected !== 'ollama' && <p>API use is billed per request, so there are no plan limits to show. The app tracks spending under Costs.</p>}
        {meta.supportsCli && <p>Switch {meta.shortLabel} to CLI mode to see the signed-in account and its plan limits.</p>}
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
      <div className="manager-block" aria-label="Account">
        <header>
          <h4>Account</h4>
          <span className={'state ' + badge.kind}><Mark kind={badge.kind}/>{badge.text}</span>
          <button className="btn small" disabled={accountLoading} onClick={() => loadAccount(selected, true)}>
            {accountLoading && <Loader2 className="animate-spin"/>}Check again</button>
        </header>
        <dl className="facts">
          <div><dt>Signed in as</dt><dd title={account?.identity}>{account?.identity ?? '—'}</dd></div>
          <div><dt>Method</dt><dd>{account?.method ?? '—'}</dd></div>
          <div><dt>Plan</dt><dd>{account?.plan ?? '—'}</dd></div>
        </dl>
        {(account?.detail || accountFailed) && <p className={state === 'error' || accountFailed ? 'bad' : undefined}>{accountFailed ?? account?.detail}</p>}
        {account?.signIn && <div className="sign-in">
          <span>Sign in from a terminal:</span><code>{account.signIn}</code>
          <button className="btn small" onClick={() => copy(account.signIn!)}><Copy/>{copied === account.signIn ? 'Copied' : 'Copy'}</button>
        </div>}
        <p className="fine">{name} reports this itself. The app does not sign in for you or open its sign-in files.</p>
      </div>
      <div className="manager-block" aria-label="Usage limits">
        <h4>Usage limits</h4>
        {accountLoading && <p className="busy"><Loader2 className="animate-spin"/>Asking {name}…</p>}
        {!accountLoading && account?.usage && <>
          {account.usage.windows.map((window, index) => <UsageRow key={index} window={window}/>)}
          {account.usage.note && <p>{account.usage.note}</p>}
          {account.usage.raw && <pre>{account.usage.raw}</pre>}
          <p className="fine">From {account.usage.source} · checked {when(account.usage.checkedAt)}</p>
        </>}
        {!accountLoading && !account?.usage && <p>{account?.usageNote ?? (accountFailed ? 'Limits could not be read.' : 'Not checked yet.')}</p>}
      </div>
      {update && <div className="manager-block">
        <header>
          <h4>Installation and updates</h4>
          <UpdateChecks updates={updates} checks={draft.cliUpdateChecks} onChecks={cliUpdateChecks => onDraft({ ...draft, cliUpdateChecks })}
            onCheck={onCheckUpdates} onFailure={setFailure}/>
        </header>
        <CliUpdateCard cli={update} onUpdate={onUpdateCli} onCancel={onCancelCliUpdate} onFailure={setFailure}/>
      </div>}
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
    return <div className="manager-block" aria-label="Models">
      <header>
        <p>Ticked models appear in the model pickers for rooms and workstreams.
          {custom ? ' You chose this list.' : ' Until you change this, the pickers show the models the app knows.'}</p>
        {custom && <button className="btn small" onClick={reset}>Use the app’s list</button>}
        <button className="btn small" disabled={models[key] === 'loading'} onClick={() => loadModels(selected)}>
          {models[key] === 'loading' && <Loader2 className="animate-spin"/>}List again</button>
      </header>
      {models[key] === 'loading' && <p className="busy"><Loader2 className="animate-spin"/>Listing models…</p>}
      {failedText(models[key]) && <p className="bad">{failedText(models[key])}</p>}
      {modelList?.error && <p className="bad">{modelList.error}</p>}
      {modelList?.note && <p>{modelList.note}</p>}
      <div className="model-rows">
        {rows.map(model => {
          const on = chosen.includes(model.id);
          const isDefault = cfg.model === model.id;
          return <div key={model.id}>
            <input type="checkbox" checked={on} aria-label={'Show ' + (model.name ?? model.id) + ' in pickers'}
              onChange={event => setPicker(event.target.checked ? [...chosen, model.id] : chosen.filter(id => id !== model.id))}/>
            <span>
              <b>{model.id === 'default' ? 'Default model' : model.name ?? model.id}
                {model.hiddenByAgent && <em>Hidden by {name}</em>}
                {fromAgent && !model.listed && model.id !== 'default' && <em className="asks">Not listed by {name}</em>}
              </b>
              {(() => {
                const details = [model.efforts?.length ? 'effort ' + model.efforts.join(', ') : '',
                  model.contextWindow ? Math.round(model.contextWindow / 1000) + 'K context' : '', model.description ?? ''].filter(Boolean).join(' · ');
                const id = model.id !== 'default' && model.name;
                if (model.id === 'default') return <small>The agent chooses its own model.</small>;
                const line = (id ? model.id : '') + (id && details ? ' · ' : '') + details;
                return line ? <small title={line}>{line}</small> : null;
              })()}
            </span>
            {isDefault ? <strong>Default</strong>
              : <button className="btn quiet small" onClick={() => onDraft({ ...draft, providers: { ...draft.providers, [selected]: { ...cfg, model: model.id } } })}>Make default</button>}
          </div>;
        })}
        {!rows.length && <p>No models to show.</p>}
      </div>
      {modelList && <p className="fine">From {modelList.source} · {when(modelList.checkedAt)}</p>}
    </div>;
  };

  const healthTab = () => {
    const checks: Array<{ label: string; kind: Tone; text: string }> = [];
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
    return <div className="manager-block" aria-label="Health">
      <ul className="health">
        {checks.map(check => <li key={check.label}><Mark kind={check.kind}/><b>{check.label}</b><span>{check.text}</span></li>)}
        {result && <li><Mark kind={result.ok ? 'ok' : 'bad'}/><b>Test</b><span>{result.message} ({result.latencyMs} ms)</span></li>}
        {failedText(test) && <li><Mark kind="bad"/><b>Test</b><span className="bad">{failedText(test)}</span></li>}
      </ul>
      <div className="test-line">
        <button className="btn" disabled={test === 'loading'} onClick={() => {
          setTests(prev => ({ ...prev, [selected]: 'loading' }));
          onTest(selected).then(res => setTests(prev => ({ ...prev, [selected]: res })))
            .catch(error => setTests(prev => ({ ...prev, [selected]: { failed: message(error) } })));
        }}>{test === 'loading' && <Loader2 className="animate-spin"/>}Test connection</button>
        <small>Sends one short message, which counts toward usage.</small>
      </div>
    </div>;
  };

  const abilitiesTab = () => {
    const source = selected === 'claude' ? 'claude' : selected === 'chatgpt' ? 'codex' : undefined;
    const found = source ? sessions[source] : undefined;
    const list = ready(found);
    return <>
      <div className="manager-block" aria-label="Abilities">
        <h4>What the app can do with {meta.shortLabel}</h4>
        <table className="abilities">
          <thead><tr>
            <th>Ability</th>
            <th>API mode{cfg.mode === 'api' && ' (current)'}</th>
            {meta.supportsCli && <th>CLI mode{cfg.mode === 'cli' && ' (current)'}</th>}
          </tr></thead>
          <tbody>
            {abilities.map(row => <tr key={row.id}>
              <th scope="row">{row.label}</th>
              {[row.api, ...(meta.supportsCli ? [row.cli] : [])].map((cell, index) => <td key={index}>
                {cell ? <span><Mark kind={supportMark[cell.support]}/>{cell.how}</span> : '—'}
              </td>)}
            </tr>)}
          </tbody>
        </table>
        {meta.supportsCli && <p className="fine">MCP servers, plugins and skills set up in {cliName(selected, cliStatus[selected])} still work when it runs, but the app does not list them here.</p>}
      </div>
      {source && <div className="manager-block" aria-label="Import sessions">
        <header>
          <h4>Import past {source === 'claude' ? 'Claude Code' : 'Codex'} sessions</h4>
          <button className="btn small" disabled={found === 'loading'} onClick={() => {
            setSessions(prev => ({ ...prev, [source]: 'loading' }));
            api.sessions(source).then(items => setSessions(prev => ({ ...prev, [source]: items })))
              .catch(error => setSessions(prev => ({ ...prev, [source]: { failed: message(error) } })));
          }}>{found === 'loading' && <Loader2 className="animate-spin"/>}{found ? 'Look again' : 'Find sessions'}</button>
        </header>
        <p>Copies a session’s messages into a new room. Tool calls, tool output and the agent’s own instructions are left out, and the original stays as it is.
          The app reads {source === 'claude' ? 'Claude Code' : 'Codex'}’s session folder only when you ask.</p>
        {failedText(found) && <p className="bad">{failedText(found)}</p>}
        {list && !list.length && <p>No sessions found.</p>}
        {list && list.length > 0 && <div className="model-rows sessions">
          {list.map(session => <div key={session.file}>
            <span>
              <b title={session.title}>{session.title}</b>
              <small title={session.folder}>{when(session.updatedAt)}{session.folder ? ' · ' + session.folder : ''}</small>
            </span>
            <button className="btn small" disabled={!!importing} onClick={() => {
              setImporting(session.file);
              setFailure('');
              api.import(source, session.file).then(room => onImported?.(room)).catch(error => setFailure(message(error))).finally(() => setImporting(''));
            }}>{importing === session.file ? <Loader2 className="animate-spin"/> : <Download/>}Import</button>
          </div>)}
        </div>}
      </div>}
      {selected === 'gemini' && cliMode && <p>{abilities.find(a => a.id === 'import')?.cli?.how}</p>}
    </>;
  };

  const tabs: Array<[Tab, string]> = useMemo(() => [['account', 'Account'], ['models', 'Models'], ['health', 'Health'], ['abilities', 'Abilities & import']], []);
  return <div className="manager" aria-label="Manage agents">
    <nav aria-label="Agents">
      {PROVIDER_IDS.map(id => {
        const config = draft.providers[id];
        const newer = config.mode === 'cli' && updates.some(cli => cli.providerId === id && updateReady(cli));
        return <button key={id} onClick={() => setSelected(id)} aria-current={id === selected ? 'true' : undefined} className={config.enabled ? undefined : 'off'}>
          <AgentMark id={id} size={18}/>
          <span><b>{PROVIDER_META[id].shortLabel}</b><small>{config.enabled ? summary(id) : 'Off'}</small></span>
          {newer && <i aria-label="Update available"/>}
        </button>;
      })}
    </nav>
    <section aria-label={meta.label}>
      <header>
        <AgentMark id={selected} size={22}/>
        <h3>{name}<small>{cliMode ? 'Local CLI' : 'API'}{!cfg.enabled && ', off'}</small></h3>
        <button className="btn" onClick={onEdit}>Edit connection</button>
      </header>
      <div className="manager-tabs" role="tablist">
        {tabs.map(([id, label]) => <button key={id} role="tab" aria-selected={tab === id} onClick={() => setTab(id)}>{label}</button>)}
      </div>
      {failure && <p role="alert" className="bad">{failure}</p>}
      {tab === 'account' ? accountTab() : tab === 'models' ? modelsTab() : tab === 'health' ? healthTab() : abilitiesTab()}
    </section>
  </div>;
}
