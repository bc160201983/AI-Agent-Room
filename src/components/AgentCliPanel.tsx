import { useState } from 'react';
import { CircleArrowUp, Download, Loader2, SquareTerminal } from 'lucide-react';
import type { ProviderId } from '../../shared/types';
import { PROVIDER_META } from '../../shared/pricing';
import { CliUpdate, sourceName, updateReady } from '../../shared/agentCli';

function status(cli: CliUpdate) {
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

const errorMessage = (error: unknown) => error instanceof Error ? error.message.replace(/^Error invoking remote method '[^']+': (Error: )?/, '') : String(error);

// The automatic check setting and the button that checks now.
export function UpdateChecks({ updates, checks, onChecks, onCheck, onFailure }: {
  updates: CliUpdate[]; checks: boolean; onChecks: (on: boolean) => void; onCheck: () => Promise<unknown>; onFailure: (text: string) => void;
}) {
  const checking = updates.some(cli => cli.state === 'checking');
  return <div className="update-checks">
    <label><input type="checkbox" className="switch" checked={checks} onChange={e => onChecks(e.target.checked)}/>Check every 6 hours</label>
    <button className="btn" disabled={checking} onClick={() => { onFailure(''); void onCheck().catch(error => onFailure(errorMessage(error))); }}>
      {checking && <Loader2 className="animate-spin"/>}Check for updates</button>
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
  return <div className="cli-card" aria-label={cli.name}>
    <header>
      <SquareTerminal/>
      <span><b>{cli.name}</b><small className={badge.tone}>{badge.text}</small></span>
      {cli.state === 'waiting' && <button className="btn" onClick={() => onCancel(id)}>Cancel update</button>}
      {cli.state === 'updating' && <Loader2 className="animate-spin" aria-label="Working"/>}
      {offer && <button className="btn" onClick={() => { onFailure(''); setConfirm(!confirm); }}>
        {cli.found ? <CircleArrowUp/> : <Download/>}{label}…</button>}
    </header>
    <dl className="facts">
      <div><dt>Installed</dt><dd>{cli.installed ?? (cli.found ? 'Unknown' : '—')}</dd></div>
      <div><dt>Newest</dt><dd>{cli.latest ?? 'Unknown'}</dd></div>
      <div><dt>Source</dt><dd>{sourceName(cli)}</dd></div>
      <div><dt>Location</dt><dd title={cli.path}>{cli.path ?? 'Not found on PATH'}</dd></div>
    </dl>
    {cli.waitingFor && <p className="asks">{cli.waitingFor}</p>}
    {cli.result && <p role="status" className={cli.state === 'failed' ? 'bad' : 'good'}>{cli.result}</p>}
    {(cli.manual || cli.checkNote) && !cli.result && <p>{cli.manual ?? cli.checkNote}</p>}
    {confirm && offer && <div className="cli-confirm" role="group" aria-label={'Confirm ' + label.toLowerCase()}>
      <p>{cli.found ? <>Update {cli.name}{cli.installed && cli.latest ? <> from {cli.installed} to {cli.latest}</> : null}?</> : <>Install {cli.name}?</>} The app runs this command:</p>
      <pre>{cli.command}</pre>
      <p>{cli.found ? PROVIDER_META[id].shortLabel + ' work waits while it runs. If an agent is using it now, the update starts when that agent finishes.' : 'It is installed for your user with npm.'}</p>
      <div>
        <button className="btn primary" onClick={() => { setConfirm(false); void onUpdate(id).catch(error => onFailure(errorMessage(error))); }}>{label} now</button>
        <button className="btn" onClick={() => setConfirm(false)}>Not now</button>
      </div>
    </div>}
    {cli.log && <details open={cli.state === 'updating' || cli.state === 'failed'}>
      <summary>Output</summary>
      <pre>{cli.log}</pre>
    </details>}
  </div>;
}
