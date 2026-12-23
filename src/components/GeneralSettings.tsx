import { useEffect, useState } from 'react';
import { CircleArrowUp, Download, Loader2, RefreshCw, RotateCw } from 'lucide-react';
import type { AppSettings, NotificationKind } from '../../shared/types';
import type { PhoneStatus } from '../../shared/phone';
import type { LinkedPc } from '../../shared/pcs';
import { RELEASES_URL, type AppUpdate } from '../../shared/appUpdates';

const kinds: Array<[NotificationKind, string, string]> = [
  ['approval', 'Approvals', 'An agent wants to run a command.'],
  ['finished', 'Finished work', 'Agents replied in a room you are not looking at.'],
  ['failed', 'Errors', 'A room stopped with an error.'],
  ['update', 'Updates', 'A newer AI Agent Room or agent CLI is available, or an update finished.'],
];

function Toggle({ checked, disabled, title, text, onChange }: { checked: boolean; disabled?: boolean; title: string; text: string; onChange: (on: boolean) => void }) {
  return <label className={'flex items-start gap-2.5 ' + (disabled ? 'opacity-50' : 'cursor-pointer')}>
    <input type="checkbox" className="mt-0.5 accent-blue-500" checked={checked} disabled={disabled} onChange={e => onChange(e.target.checked)}/>
    <div><div className="text-slate-200 font-medium">{title}</div><div className="text-slate-400">{text}</div></div>
  </label>;
}

const button = 'inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg text-xs disabled:opacity-60 ';
const plain = button + 'bg-slate-800 hover:bg-slate-700 text-slate-200';
const primary = button + 'bg-blue-600/30 hover:bg-blue-600/45 text-blue-100';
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
  return <div className="space-y-3">
    <div>
      <div className="text-slate-200 font-medium">AI Agent Room</div>
      <div className="text-slate-400" data-app-version>{update ? 'Version ' + update.current : 'Version unknown'}</div>
    </div>
    <p role="status" className={status === 'failed' ? 'text-red-300' : status === 'available' || status === 'ready' ? 'text-emerald-300' : 'text-slate-400'}>{line}</p>
    {status === 'downloading' && <div className="h-1.5 rounded-full bg-slate-800 overflow-hidden" aria-hidden>
      <div className="h-full bg-blue-500 transition-[width]" style={{ width: (update?.percent ?? 0) + '%' }}/>
    </div>}
    {failure && <p className="text-red-300">{failure}</p>}
    {update && status !== 'off' && <div className="flex items-center gap-2 flex-wrap">
      {(status === 'available' || (status === 'failed' && update.latest)) &&
        <button className={primary} onClick={() => run(() => window.agentRoom.appUpdates.download())}>
          {update.installs ? <CircleArrowUp className="w-3.5 h-3.5"/> : <Download className="w-3.5 h-3.5"/>}
          <span>{status === 'failed' ? 'Try the update again' : 'Update'}</span>
        </button>}
      {status === 'failed' && update.latest && update.installs &&
        <button className={plain} onClick={() => run(() => window.agentRoom.appUpdates.openRelease())}>
          <Download className="w-3.5 h-3.5"/><span>Open the download page</span>
        </button>}
      {status === 'ready' && <button className={primary} onClick={() => run(() => window.agentRoom.appUpdates.install())}>
        <RotateCw className="w-3.5 h-3.5"/><span>Restart to update</span>
      </button>}
      {status !== 'downloading' && status !== 'ready' &&
        <button className={plain} disabled={status === 'checking'} onClick={() => run(() => window.agentRoom.appUpdates.check())}>
          {status === 'checking' ? <Loader2 className="w-3.5 h-3.5 animate-spin"/> : <RefreshCw className="w-3.5 h-3.5"/>}
          <span>Check for updates</span>
        </button>}
      {status === 'downloading' && <Loader2 className="w-4 h-4 animate-spin text-blue-300" aria-label="Downloading"/>}
    </div>}
    {update && status !== 'off' && <label className="flex items-center gap-2 cursor-pointer text-slate-300">
      <input type="checkbox" className="accent-blue-500" checked={checks} onChange={e => onChecks(e.target.checked)}/>
      Check every 6 hours
    </label>}
    <a className="inline-block text-blue-400 hover:text-blue-300" href={RELEASES_URL} target="_blank" rel="noreferrer">
      Release notes and downloads
    </a>
  </div>;
}

// Notifications and the editor, in the style of the Collaboration tab.
export function GeneralSettings({ draft, onDraft }: { draft: AppSettings; onDraft: (next: AppSettings) => void }) {
  const [editors, setEditors] = useState<{ id: string; name: string }[] | null>(null);
  useEffect(() => { void window.agentRoom.editors.list().then(setEditors, () => setEditors([])); }, []);
  const alerts = draft.notifications;
  const set = (fields: Partial<AppSettings['notifications']>) => onDraft({ ...draft, notifications: { ...alerts, ...fields } });
  return <div className="grid grid-cols-1 md:grid-cols-2 gap-4 text-xs">
    <div className="p-4 rounded-xl border border-slate-800 bg-[#080c14] space-y-3">
      <h3 className="text-sm font-semibold text-white">Notifications</h3>
      <Toggle checked={alerts.enabled} title="Keep notifications" text="List them under the bell at the top of each room." onChange={enabled => set({ enabled })}/>
      <Toggle checked={alerts.desktop} disabled={!alerts.enabled} title="Desktop alerts" text="Show an alert while AI Agent Room is in the background." onChange={desktop => set({ desktop })}/>
      <Toggle checked={alerts.sound} disabled={!alerts.enabled || !alerts.desktop} title="Sound" text="Play the system sound for approvals and finished work." onChange={sound => set({ sound })}/>
      <div className="pt-1 space-y-3">
        <div className="text-slate-400">Notify me about</div>
        {kinds.map(([kind, title, text]) => <Toggle key={kind} checked={alerts.kinds[kind]} disabled={!alerts.enabled} title={title} text={text}
          onChange={on => set({ kinds: { ...alerts.kinds, [kind]: on } })}/>)}
      </div>
    </div>
    <div className="p-4 rounded-xl border border-slate-800 bg-[#080c14] space-y-3">
      <h3 className="text-sm font-semibold text-white">Editor</h3>
      <div>
        <label className="block text-slate-400 mb-1" htmlFor="default-editor">Open projects and files in</label>
        <select id="default-editor" value={draft.editor} onChange={e => onDraft({ ...draft, editor: e.target.value })}
          className="w-full rounded-lg bg-slate-900 border border-slate-700 px-2.5 py-1.5 text-slate-200">
          <option value="auto">{editors?.length ? 'First editor found (' + editors[0].name + ')' : 'First editor found'}</option>
          {editors?.map(editor => <option key={editor.id} value={editor.id}>{editor.name}</option>)}
          {draft.editor !== 'auto' && editors && !editors.some(editor => editor.id === draft.editor) && <option value={draft.editor}>{draft.editor} (not found)</option>}
        </select>
      </div>
      <p className="text-slate-400">
        {editors === null ? 'Looking for editors…' : editors.length
          ? 'Found ' + editors.map(editor => editor.name).join(', ') + '. Use Room actions or Ctrl K to open the project.'
          : 'No editor command was found on PATH. VS Code, Cursor, Windsurf and Zed work once their command is installed. Until then, projects open in the file manager.'}
      </p>
    </div>
    <div className="p-4 rounded-xl border border-slate-800 bg-[#080c14] space-y-3">
      <h3 className="text-sm font-semibold text-white">About</h3>
      <AppUpdates checks={draft.appUpdateChecks !== false} onChecks={appUpdateChecks => onDraft({ ...draft, appUpdateChecks })}/>
    </div>
    <PhoneSettings/>
    <OtherPcs/>
  </div>;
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
  return <div className="p-4 rounded-xl border border-slate-800 bg-[#080c14] space-y-3 md:col-span-2">
    <h3 className="text-sm font-semibold text-white">Phone and other PCs</h3>
    <p className="text-slate-400">Follow rooms, send messages, approve commands and stop or continue work from the AI Agent Room phone app, from anywhere.
      Your other PCs running AI Agent Room can connect the same way and show this PC's rooms.
      They reach this PC through Tailscale: install it on each device, and sign in to all of them with the same account. Changes here take effect at once.</p>
    <Toggle checked={status.enabled} title="Let phones and other PCs connect" text={'Listens only on this PC\'s Tailscale address, port ' + status.port + '. Only paired phones and PCs get in, and Tailscale encrypts the connection.'}
      onChange={on => act(window.agentRoom.phone.enable(on))}/>
    {status.enabled && <div className="pl-6 space-y-3">
      {status.state === 'listening' && <div className="flex items-center gap-2 flex-wrap">
        <span className="text-slate-400">This PC's address</span>
        <code className="px-2 py-0.5 rounded bg-slate-900 border border-slate-700 text-slate-100">{address}</code>
        <button className="px-2.5 py-1 rounded bg-slate-800 hover:bg-slate-700 text-slate-200"
          onClick={() => void navigator.clipboard.writeText(address).then(() => { setCopied(true); setTimeout(() => setCopied(false), 1500); })}>{copied ? 'Copied' : 'Copy'}</button>
      </div>}
      {status.state === 'waiting' && <p className="text-amber-300">Tailscale is not connected on this PC. Start Tailscale and sign in. The app looks for it again every 30 seconds.</p>}
      {status.state === 'error' && <p className="text-red-300">{status.error}</p>}
      {status.state === 'listening' && (code
        ? <div className="rounded-lg border border-slate-700 bg-slate-900/60 p-3 space-y-2">
            <div className="text-slate-400">Enter this address and code in the phone app, or under Other PCs on another PC.</div>
            <div className="font-mono text-2xl tracking-[0.2em] text-white" aria-label="Pairing code">{code}</div>
            <div className="text-slate-400">The code works for {minutes} more minute{minutes === 1 ? '' : 's'}, {status.code!.triesLeft} tr{status.code!.triesLeft === 1 ? 'y' : 'ies'} left.</div>
            <button className="px-2.5 py-1 rounded bg-slate-800 hover:bg-slate-700 text-slate-200" onClick={() => act(window.agentRoom.phone.cancelPair())}>Cancel</button>
          </div>
        : <button className="px-2.5 py-1 rounded bg-slate-800 hover:bg-slate-700 text-slate-200" onClick={() => act(window.agentRoom.phone.pair())}>Pair a phone or PC</button>)}
      {problem && <p className="text-red-300">{problem}</p>}
    </div>}
    {status.phones.length > 0 && <div className="space-y-2">
      <div className="text-slate-400">Paired phones and PCs</div>
      {status.phones.map(phone => <div key={phone.id} className="flex items-center justify-between gap-3 rounded-lg border border-slate-800 px-3 py-2">
        <div><div className="text-slate-200 font-medium">{phone.name}{phone.kind === 'pc' && <span className="ml-2 text-xs text-slate-500">PC</span>}</div>
          <div className="text-slate-500">Paired {when(phone.pairedAt)}{phone.lastSeen ? ' · last connected ' + when(phone.lastSeen) : ''}</div></div>
        <button className="px-2.5 py-1 rounded bg-slate-800 hover:bg-slate-700 text-slate-200" onClick={() => act(window.agentRoom.phone.remove(phone.id))}>Remove</button>
      </div>)}
    </div>}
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
  const field = 'rounded-lg bg-slate-900 border border-slate-700 px-2.5 py-1.5 text-slate-200';
  return <div className="p-4 rounded-xl border border-slate-800 bg-[#080c14] space-y-3 md:col-span-2">
    <h3 className="text-sm font-semibold text-white">Other PCs</h3>
    <p className="text-slate-400">See and steer the rooms on your other PCs that run AI Agent Room. Their rooms show in the sidebar under each PC's name,
      with what each agent is doing. Each PC keeps its own rooms and does its own work; nothing is copied between them.</p>
    <p className="text-slate-400">On the other PC, open Settings → General, turn on Let phones and other PCs connect, and choose Pair a phone or PC.
      Enter the address and code it shows here. To see this PC's rooms there too, pair the other way round as well.</p>
    <form className="flex items-end gap-2 flex-wrap" onSubmit={e => { e.preventDefault(); add(); }}>
      <label className="space-y-1"><span className="block text-slate-400">Address</span>
        <input className={field + ' w-56'} value={address} onChange={e => setAddress(e.target.value)} placeholder="100.101.102.103:47821" aria-label="Other PC's address"/></label>
      <label className="space-y-1"><span className="block text-slate-400">Code</span>
        <input className={field + ' w-32 font-mono uppercase'} value={code} onChange={e => setCode(e.target.value)} placeholder="ABCD-EFGH" aria-label="Pairing code from the other PC"/></label>
      <button className="px-2.5 py-1.5 rounded bg-slate-800 hover:bg-slate-700 text-slate-200 disabled:opacity-40" disabled={pairing || !address.trim() || !code.trim()}>
        {pairing ? 'Pairing…' : 'Add PC'}</button>
    </form>
    {problem && <p className="text-red-300" role="alert">{problem}</p>}
    {pcs.length > 0 && <div className="space-y-2" aria-label="Your other PCs">
      {pcs.map(pc => <div key={pc.id} className="flex items-center justify-between gap-3 rounded-lg border border-slate-800 px-3 py-2">
        <div className="min-w-0"><div className="text-slate-200 font-medium">{pc.name} <span className="text-xs text-slate-500">{pc.address}</span></div>
          <div className={pc.state === 'unpaired' ? 'text-red-300' : pc.state === 'offline' ? 'text-amber-300' : 'text-slate-500'}>
            {pc.state === 'online' ? 'Connected · ' + pc.rooms.length + (pc.rooms.length === 1 ? ' room' : ' rooms')
              : pc.state === 'connecting' ? 'Connecting…'
              : (pc.error ?? 'Can\'t reach it.') + (pc.state === 'offline' ? ' Trying again.' : '')}
          </div></div>
        <button className="px-2.5 py-1 rounded bg-slate-800 hover:bg-slate-700 text-slate-200"
          onClick={() => void window.agentRoom.pcs.remove(pc.id).then(setPcs, err => setProblem(clean(err)))}>Remove</button>
      </div>)}
    </div>}
  </div>;
}
