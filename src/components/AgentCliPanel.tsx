import { useState } from 'react';
import { CircleArrowUp, Download, Loader2, RefreshCw } from 'lucide-react';
import type { ProviderId } from '../../shared/types';
import { PROVIDER_META } from '../../shared/pricing';
import { CliUpdate, sourceName, updateReady } from '../../shared/agentCli';
import { AgentMark } from './Brand';

interface Props {
  updates: CliUpdate[];
  checks: boolean;
  onChecks: (on: boolean) => void;
  onCheck: () => Promise<unknown>;
  onUpdate: (id: ProviderId) => Promise<unknown>;
  onCancel: (id: ProviderId) => void;
}

export function status(cli: CliUpdate) {
  if (cli.state === 'checking') return { text: 'Checking…', tone: 'muted' };
  if (cli.state === 'waiting') return { text: 'Waiting for agents', tone: 'warn' };
  if (cli.state === 'updating') return { text: cli.found ? 'Updating…' : 'Installing…', tone: 'info' };
  if (cli.state === 'failed') return { text: cli.found ? 'Update failed' : 'Install failed', tone: 'bad' };
  if (!cli.found) return { text: 'Not installed', tone: 'muted' };
  if (updateReady(cli)) return { text: 'Update available · ' + cli.latest, tone: 'info' };
  if (cli.state === 'updated') return { text: 'Updated', tone: 'good' };
  if (cli.latest && cli.installed) return { text: 'Up to date', tone: 'good' };
  return { text: cli.checkedAt ? 'Newest version unknown' : 'Not checked yet', tone: 'muted' };
}

export const tones: Record<string, string> = {
  muted: 'border-slate-700 bg-slate-900 text-slate-400',
  warn: 'border-amber-500/30 bg-amber-500/10 text-amber-200',
  info: 'border-blue-500/30 bg-blue-500/15 text-blue-300',
  bad: 'border-red-500/30 bg-red-500/10 text-red-300',
  good: 'border-emerald-500/30 bg-emerald-500/15 text-emerald-300',
};

const errorMessage = (error: unknown) => error instanceof Error ? error.message.replace(/^Error invoking remote method '[^']+': (Error: )?/, '') : String(error);

// The automatic check setting and the button that checks now.
export function UpdateChecks({ updates, checks, onChecks, onCheck, onFailure }: {
  updates: CliUpdate[]; checks: boolean; onChecks: (on: boolean) => void; onCheck: () => Promise<unknown>; onFailure: (text: string) => void;
}) {
  const checking = updates.some(cli => cli.state === 'checking');
  return <div className="flex items-center gap-3">
    <label className="flex items-center gap-2 cursor-pointer text-slate-300">
      <input type="checkbox" className="accent-blue-500" checked={checks} onChange={e => onChecks(e.target.checked)}/>
      Check every 6 hours
    </label>
    <button disabled={checking} onClick={() => { onFailure(''); void onCheck().catch(error => onFailure(errorMessage(error))); }}
      className="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg bg-slate-800 hover:bg-slate-700 text-xs text-slate-200 disabled:opacity-60">
      {checking ? <Loader2 className="w-3.5 h-3.5 animate-spin"/> : <RefreshCw className="w-3.5 h-3.5"/>}
      <span>Check for updates</span>
    </button>
  </div>;
}

// One CLI's version, where it came from, and its update, which runs only after you confirm the exact command.
export function CliUpdateCard({ cli, onUpdate, onCancel, onFailure }: {
  cli: CliUpdate; onUpdate: (id: ProviderId) => Promise<unknown>; onCancel: (id: ProviderId) => void; onFailure: (text: string) => void;
}) {
  const [confirm, setConfirm] = useState(false);
  const id = cli.providerId;
  const badge = status(cli);
  const busy = cli.state === 'updating' || cli.state === 'waiting' || cli.state === 'checking';
  const offer = !!cli.command && !busy && (!cli.found || updateReady(cli) || !cli.latest);
  const label = !cli.found ? 'Install' : 'Update';
  return <div className="rounded-xl border border-slate-800 bg-[#080c14] p-4 space-y-3" aria-label={cli.name}>
    <div className="flex items-center justify-between flex-wrap gap-2">
      <div className="flex items-center gap-2.5">
        <AgentMark id={id} size={21}/>
        <span className="text-sm font-semibold text-white">{cli.name}</span>
        <span className={'text-[11px] px-2 py-0.5 rounded border ' + tones[badge.tone]}>{badge.text}</span>
      </div>
      <div className="flex items-center gap-2">
        {cli.state === 'waiting' && <button onClick={() => onCancel(id)}
          className="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg bg-slate-800 hover:bg-slate-700 text-xs text-slate-200">Cancel update</button>}
        {cli.state === 'updating' && <Loader2 className="w-4 h-4 animate-spin text-blue-300" aria-label="Working"/>}
        {offer && <button onClick={() => { onFailure(''); setConfirm(!confirm); }}
          className="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg bg-blue-600/30 hover:bg-blue-600/45 text-xs text-blue-100">
          {cli.found ? <CircleArrowUp className="w-3.5 h-3.5"/> : <Download className="w-3.5 h-3.5"/>}<span>{label}…</span>
        </button>}
      </div>
    </div>
    <div className="grid grid-cols-2 md:grid-cols-4 gap-3">
      <div><div className="text-slate-400 mb-1">Installed</div><div className="font-mono text-slate-200">{cli.installed ?? (cli.found ? 'Unknown' : '—')}</div></div>
      <div><div className="text-slate-400 mb-1">Newest</div><div className="font-mono text-slate-200">{cli.latest ?? 'Unknown'}</div></div>
      <div><div className="text-slate-400 mb-1">Source</div><div className="text-slate-200">{sourceName(cli)}</div></div>
      <div className="min-w-0"><div className="text-slate-400 mb-1">Location</div>
        <div className="font-mono text-slate-300 truncate" title={cli.path}>{cli.path ?? 'Not found on PATH'}</div></div>
    </div>
    {cli.waitingFor && <p className="text-amber-200">{cli.waitingFor}</p>}
    {cli.result && <p role="status" className={cli.state === 'failed' ? 'text-red-300' : 'text-emerald-300'}>{cli.result}</p>}
    {(cli.manual || cli.checkNote) && !cli.result && <p className="text-slate-400">{cli.manual ?? cli.checkNote}</p>}
    {confirm && offer && <div className="rounded-lg border border-blue-500/30 bg-blue-500/10 p-3 space-y-2" role="group" aria-label={'Confirm ' + label.toLowerCase()}>
      <div className="text-slate-200">
        {cli.found ? <>Update {cli.name}{cli.installed && cli.latest ? <> from {cli.installed} to {cli.latest}</> : null}?</> : <>Install {cli.name}?</>} The app runs this command:
      </div>
      <code className="block font-mono text-[11.5px] text-blue-100 bg-slate-950/70 rounded px-2 py-1.5 break-all">{cli.command}</code>
      <div className="text-slate-400">
        {cli.found ? PROVIDER_META[id].shortLabel + ' work waits while it runs. If an agent is using it now, the update starts when that agent finishes.' : 'It is installed for your user with npm.'}
      </div>
      <div className="flex gap-2">
        <button onClick={() => { setConfirm(false); void onUpdate(id).catch(error => onFailure(errorMessage(error))); }}
          className="px-3 py-1.5 rounded-lg bg-blue-600 hover:bg-blue-500 text-xs font-medium text-white">{label} now</button>
        <button onClick={() => setConfirm(false)} className="px-3 py-1.5 rounded-lg bg-slate-800 hover:bg-slate-700 text-xs text-slate-200">Not now</button>
      </div>
    </div>}
    {cli.log && <details open={cli.state === 'updating' || cli.state === 'failed'}>
      <summary className="cursor-pointer text-slate-400">Output</summary>
      <pre className="mt-2 max-h-48 overflow-auto rounded-lg bg-slate-950/70 p-2 font-mono text-[11px] text-slate-300 whitespace-pre-wrap">{cli.log}</pre>
    </details>}
  </div>;
}

// Agent CLI versions and user-started updates, in the style of the provider cards.
export function AgentCliPanel({ updates, checks, onChecks, onCheck, onUpdate, onCancel }: Props) {
  const [failure, setFailure] = useState('');
  const checked = Math.max(0, ...updates.map(cli => cli.checkedAt ?? 0));
  return <div className="space-y-4 text-xs" aria-label="Agent CLIs">
    <div className="p-4 rounded-xl border border-slate-800 bg-[#080c14] flex items-start justify-between gap-4 flex-wrap">
      <div className="max-w-xl">
        <h3 className="text-sm font-semibold text-white">Agent CLIs</h3>
        <p className="text-slate-400 mt-1">
          The app looks up the newest versions of Claude Code, Codex CLI and Gemini’s CLI. Nothing is installed or updated until you choose Update and confirm the command.
          {checked > 0 && <> Last checked {new Date(checked).toLocaleString()}.</>}
        </p>
      </div>
      <UpdateChecks updates={updates} checks={checks} onChecks={onChecks} onCheck={onCheck} onFailure={setFailure}/>
    </div>
    {failure && <div role="alert" className="text-red-300">{failure}</div>}
    {updates.map(cli => <CliUpdateCard key={cli.providerId} cli={cli} onUpdate={onUpdate} onCancel={onCancel} onFailure={setFailure}/>)}
  </div>;
}
