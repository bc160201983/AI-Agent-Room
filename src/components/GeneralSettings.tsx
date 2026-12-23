import { useEffect, useState } from 'react';
import { CircleArrowUp, Download, Loader2, RefreshCw, RotateCw } from 'lucide-react';
import type { AppSettings, NotificationKind } from '../../shared/types';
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
  </div>;
}
