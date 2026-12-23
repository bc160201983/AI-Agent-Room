import { useEffect, useState } from 'react';
import { CircleArrowUp, Download, Loader2, Monitor, RotateCw, Smartphone } from 'lucide-react';
import type { AppSettings, NotificationKind } from '../../shared/types';
import type { PhoneStatus } from '../../shared/phone';
import type { LinkedPc } from '../../shared/pcs';
import { RELEASES_URL, type AppUpdate } from '../../shared/appUpdates';
import { Logo, Ring } from './Brand';

const kinds: Array<[NotificationKind, string, string]> = [
  ['approval', 'Approvals', 'An agent wants to run a command.'],
  ['finished', 'Finished work', 'Agents replied in a room you are not looking at.'],
  ['failed', 'Errors', 'A room stopped with an error.'],
  ['update', 'Updates', 'A newer AI Agent Room or agent CLI is available, or an update finished.'],
];

// The parts of General, in the order they are shown. The settings list links to each one.
export const generalParts = [
  { id: 'about', title: 'About and updates' }, { id: 'notifications', title: 'Notifications' }, { id: 'editor', title: 'Editor' },
  { id: 'phone', title: 'Phone and other PCs' }, { id: 'pcs', title: 'Other PCs' },
];

function Toggle({ checked, disabled, title, text, onChange }: { checked: boolean; disabled?: boolean; title: string; text: string; onChange: (on: boolean) => void }) {
  return <label className={'setting' + (disabled ? ' disabled' : '')}>
    <span><b>{title}</b><small>{text}</small></span>
    <input type="checkbox" className="switch" checked={checked} disabled={disabled} onChange={e => onChange(e.target.checked)}/>
  </label>;
}

const errorText = (error: unknown) => error instanceof Error ? error.message.replace(/^Error invoking remote method '[^']+': (Error: )?/, '') : String(error);

// The app's version and its own updates. Nothing downloads or installs until you choose to.
function AppUpdates({ checks, onChecks }: { checks: boolean; onChecks: (on: boolean) => void }) {
  const [update, setUpdate] = useState<AppUpdate | null>(null);
  const [failure, setFailure] = useState('');
  useEffect(() => {
    void window.agentRoom.appUpdates.get().then(setUpdate, () => setUpdate(null));
    return window.agentRoom.onEvent(event => { if (event.type === 'app_update') setUpdate(event.update); });
  }, []);
  const run = (action: () => Promise<unknown>) => { setFailure(''); void action().catch(error => setFailure(errorText(error))); };
  const status = update?.status;
  const checked = update?.checkedAt ? ' Checked at ' + new Date(update.checkedAt).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' }) + '.' : '';
  const line = !update ? 'Reading the version…'
    : status === 'off' ? 'This copy runs from source, so it doesn’t update itself.'
    : status === 'checking' ? 'Checking for updates…'
    : status === 'current' ? 'You have the latest version.' + checked
    : status === 'available' ? 'Version ' + update.latest + ' is available. ' + (update.installs ? 'Nothing changes until you choose Update.' : 'Update opens its download page.')
    : status === 'downloading' ? 'Downloading version ' + update.latest + '… ' + (update.percent ?? 0) + '%'
    : status === 'ready' ? 'Version ' + update.latest + ' is ready. Save your work, then restart to install it.'
    : status === 'failed' ? update.error
    : 'Not checked yet.';
  return <>
    <div className="about-app">
      <Logo size={41}/>
      <div>
        <b>AI Agent Room <span data-app-version>{update ? 'Version ' + update.current : 'Version unknown'}</span></b>
        <p role="status" className={status === 'failed' ? 'bad' : status === 'available' || status === 'ready' ? 'good' : undefined}>{line}</p>
        {failure && <p className="bad">{failure}</p>}
      </div>
      {update && status !== 'off' && <div className="about-actions">
        {status !== 'downloading' && status !== 'ready' &&
          <button className="btn" disabled={status === 'checking'} onClick={() => run(() => window.agentRoom.appUpdates.check())}>
            {status === 'checking' && <Loader2 className="animate-spin"/>}Check for updates</button>}
        {status === 'failed' && update.latest && update.installs &&
          <button className="btn" onClick={() => run(() => window.agentRoom.appUpdates.openRelease())}><Download/>Open the download page</button>}
        {(status === 'available' || (status === 'failed' && update.latest)) &&
          <button className="btn primary" onClick={() => run(() => window.agentRoom.appUpdates.download())}>
            {update.installs ? <CircleArrowUp/> : <Download/>}{status === 'failed' ? 'Try the update again' : 'Update'}</button>}
        {status === 'ready' && <button className="btn primary" onClick={() => run(() => window.agentRoom.appUpdates.install())}><RotateCw/>Restart to update</button>}
        {status === 'downloading' && <Ring size={16}/>}
      </div>}
    </div>
    {status === 'downloading' && <div className="meter" aria-hidden><i style={{ width: (update?.percent ?? 0) + '%' }}/></div>}
    {update && status !== 'off' && <Toggle checked={checks} title="Check every 6 hours" text="You choose when to download and install." onChange={onChecks}/>}
    <a className="link" href={RELEASES_URL} target="_blank" rel="noreferrer">Release notes and downloads</a>
  </>;
}

// Everything that isn't about agents, on one page.
export function GeneralSettings({ draft, onDraft }: { draft: AppSettings; onDraft: (next: AppSettings) => void }) {
  const [editors, setEditors] = useState<{ id: string; name: string }[] | null>(null);
  useEffect(() => { void window.agentRoom.editors.list().then(setEditors, () => setEditors([])); }, []);
  const alerts = draft.notifications;
  const set = (fields: Partial<AppSettings['notifications']>) => onDraft({ ...draft, notifications: { ...alerts, ...fields } });
  return <>
    <div className="setting-group rounded-xl" data-part="about">
      <h3>About and updates</h3>
      <AppUpdates checks={draft.appUpdateChecks !== false} onChecks={appUpdateChecks => onDraft({ ...draft, appUpdateChecks })}/>
    </div>
    <div className="setting-group" data-part="notifications">
      <h3>Notifications</h3>
      <Toggle checked={alerts.enabled} title="Keep notifications" text="List them under the bell at the top of each room." onChange={enabled => set({ enabled })}/>
      <Toggle checked={alerts.desktop} disabled={!alerts.enabled} title="Desktop alerts" text="Show an alert while AI Agent Room is in the background." onChange={desktop => set({ desktop })}/>
      <Toggle checked={alerts.sound} disabled={!alerts.enabled || !alerts.desktop} title="Sound" text="Play the system sound for approvals and finished work." onChange={sound => set({ sound })}/>
      <fieldset className="setting-picks" disabled={!alerts.enabled}>
        <legend>Notify me about</legend>
        {kinds.map(([kind, title, text]) => <label key={kind} title={text}>
          <input type="checkbox" checked={alerts.kinds[kind]} onChange={e => set({ kinds: { ...alerts.kinds, [kind]: e.target.checked } })}/>{title}</label>)}
      </fieldset>
    </div>
    <div className="setting-group" data-part="editor">
      <h3>Editor</h3>
      <label className="setting" htmlFor="default-editor">
        <span><b>Open projects and files in</b><small>
          {editors === null ? 'Looking for editors…' : editors.length
            ? 'Found ' + editors.map(editor => editor.name).join(', ') + '. Use Room actions or Ctrl K to open the project.'
            : 'No editor command was found on PATH. VS Code, Cursor, Windsurf and Zed work once their command is installed. Until then, projects open in the file manager.'}</small></span>
        <select id="default-editor" value={draft.editor} onChange={e => onDraft({ ...draft, editor: e.target.value })}>
          <option value="auto">{editors?.length ? 'First editor found (' + editors[0].name + ')' : 'First editor found'}</option>
          {editors?.map(editor => <option key={editor.id} value={editor.id}>{editor.name}</option>)}
          {draft.editor !== 'auto' && editors && !editors.some(editor => editor.id === draft.editor) && <option value={draft.editor}>{draft.editor} (not found)</option>}
        </select>
      </label>
    </div>
    <PhoneSettings/>
    <OtherPcs/>
  </>;
}

const when = (time: number) => new Date(time).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' });

// Phone access works at once, without Save, because it starts or stops listening.
function PhoneSettings() {
  const [status, setStatus] = useState<PhoneStatus | null>(null);
  const [problem, setProblem] = useState('');
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    let live = true;
    const load = () => void window.agentRoom.phone.status().then(next => { if (live) setStatus(next); }, () => {});
    load();
    const timer = setInterval(load, 2000);
    return () => { live = false; clearInterval(timer); };
  }, []);
  const act = (work: Promise<PhoneStatus>) => void work.then(next => { setStatus(next); setProblem(''); },
    (err: unknown) => setProblem(err instanceof Error ? err.message.replace(/^Error invoking remote method '[^']+': (Error: )?/, '') : String(err)));
  if (!status) return null;
  const address = status.address ? status.address + ':' + status.port : '';
  const code = status.code && status.code.value.slice(0, 4) + '-' + status.code.value.slice(4);
  const minutes = status.code ? Math.max(1, Math.ceil((status.code.expiresAt - Date.now()) / 60000)) : 0;
  return <div className="setting-group" data-part="phone">
    <h3>Phone and other PCs</h3>
    <p>Follow rooms, send messages, approve commands and stop or continue work from the AI Agent Room phone app, from anywhere.
      Your other PCs running AI Agent Room can connect the same way and show this PC's rooms.
      They reach this PC through Tailscale: install it on each device, and sign in to all of them with the same account. Changes here take effect at once.</p>
    <Toggle checked={status.enabled} title="Let phones and other PCs connect" text={'Listens only on this PC\'s Tailscale address, port ' + status.port + '. Only paired phones and PCs get in, and Tailscale encrypts the connection.'}
      onChange={on => act(window.agentRoom.phone.enable(on))}/>
    {status.enabled && <>
      {status.state === 'waiting' && <p className="asks">Tailscale is not connected on this PC. Start Tailscale and sign in. The app looks for it again every 30 seconds.</p>}
      {status.state === 'error' && <p className="bad">{status.error}</p>}
      {status.state === 'listening' && <div className="pairing">
        <div><small>This PC's address</small><code>{address}</code></div>
        {code && <div><small>Pairing code</small><strong aria-label="Pairing code">{code}</strong></div>}
        <div>
          {code && <small>Works for {minutes} more minute{minutes === 1 ? '' : 's'}, {status.code!.triesLeft} tr{status.code!.triesLeft === 1 ? 'y' : 'ies'} left</small>}
          <span><button className="btn" onClick={() => void navigator.clipboard.writeText(address).then(() => { setCopied(true); setTimeout(() => setCopied(false), 1500); })}>
            {copied ? 'Copied' : 'Copy address'}</button>
          {code ? <button className="btn" onClick={() => act(window.agentRoom.phone.cancelPair())}>Cancel</button>
            : <button className="btn primary" onClick={() => act(window.agentRoom.phone.pair())}>Pair a phone or PC</button>}</span>
        </div>
        {code && <p>Enter this address and code in the phone app, or under Other PCs on another PC.</p>}
      </div>}
      {problem && <p className="bad">{problem}</p>}
    </>}
    {status.phones.length > 0 && <ul className="devices" aria-label="Paired phones and PCs">
      {status.phones.map(phone => <li key={phone.id}>
        {phone.kind === 'pc' ? <Monitor/> : <Smartphone/>}
        <span><b>{phone.name}</b><small>Paired {when(phone.pairedAt)}{phone.lastSeen ? ', last connected ' + when(phone.lastSeen) : ''}</small></span>
        <button className="btn" onClick={() => act(window.agentRoom.phone.remove(phone.id))}>Remove</button>
      </li>)}
    </ul>}
  </div>;
}

const clean = (err: unknown) => err instanceof Error ? err.message.replace(/^Error invoking remote method '[^']+': (Error: )?/, '') : String(err);

// This PC shows the rooms of the user's other PCs in the sidebar, and passes on what the user does there.
function OtherPcs() {
  const [pcs, setPcs] = useState<LinkedPc[] | null>(null);
  const [address, setAddress] = useState('');
  const [code, setCode] = useState('');
  const [pairing, setPairing] = useState(false);
  const [problem, setProblem] = useState('');
  useEffect(() => {
    let live = true;
    void window.agentRoom.pcs.list().then(next => { if (live) setPcs(next); }, () => {});
    const off = window.agentRoom.pcs.onEvent(event => { if (event.type === 'pcs') setPcs(event.pcs); });
    return () => { live = false; off(); };
  }, []);
  if (!pcs) return null;
  const add = () => {
    setPairing(true);
    void window.agentRoom.pcs.add(address, code).then(next => { setPcs(next); setAddress(''); setCode(''); setProblem(''); },
      err => setProblem(clean(err))).finally(() => setPairing(false));
  };
  return <div className="setting-group" data-part="pcs">
    <h3>Other PCs</h3>
    <p>See and steer the rooms on your other PCs that run AI Agent Room. Their rooms show in the sidebar under each PC's name,
      with what each agent is doing. Each PC keeps its own rooms and does its own work; nothing is copied between them.</p>
    {pcs.length > 0 && <ul className="devices" aria-label="Your other PCs">
      {pcs.map(pc => <li key={pc.id}>
        <Monitor/>
        <span><b>{pc.name}</b>
          <small className={pc.state === 'unpaired' ? 'bad' : pc.state === 'offline' ? 'asks' : undefined}>
            {pc.state === 'online' ? <><em>Connected</em>{' · ' + pc.rooms.length + (pc.rooms.length === 1 ? ' room' : ' rooms')}</>
              : pc.state === 'connecting' ? 'Connecting…'
              : (pc.error ?? 'Can\'t reach it.') + (pc.state === 'offline' ? ' Trying again.' : '')}{' · ' + pc.address}
          </small></span>
        <button className="btn" onClick={() => void window.agentRoom.pcs.remove(pc.id).then(setPcs, err => setProblem(clean(err)))}>Remove</button>
      </li>)}
    </ul>}
    <p>On the other PC, open Settings → General, turn on Let phones and other PCs connect, and choose Pair a phone or PC.
      Enter the address and code it shows here. To see this PC's rooms there too, pair the other way round as well.</p>
    <form className="add-pc" onSubmit={e => { e.preventDefault(); add(); }}>
      <label><span>Address</span>
        <input className="mono" value={address} onChange={e => setAddress(e.target.value)} placeholder="100.101.102.103:47821" aria-label="Other PC's address"/></label>
      <label><span>Code</span>
        <input className="mono code" value={code} onChange={e => setCode(e.target.value)} placeholder="ABCD-EFGH" aria-label="Pairing code from the other PC"/></label>
      <button className="btn primary" disabled={pairing || !address.trim() || !code.trim()}>{pairing ? 'Pairing…' : 'Add PC'}</button>
    </form>
    {problem && <p className="bad" role="alert">{problem}</p>}
  </div>;
}
