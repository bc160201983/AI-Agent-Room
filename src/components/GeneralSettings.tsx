import { useEffect, useState } from 'react';
import type { AppSettings, NotificationKind } from '../../shared/types';

const kinds: Array<[NotificationKind, string, string]> = [
  ['approval', 'Approvals', 'An agent wants to run a command.'],
  ['finished', 'Finished work', 'Agents replied in a room you are not looking at.'],
  ['failed', 'Errors', 'A room stopped with an error.'],
  ['update', 'Agent CLI updates', 'A newer CLI is available, or an update finished.'],
];

function Toggle({ checked, disabled, title, text, onChange }: { checked: boolean; disabled?: boolean; title: string; text: string; onChange: (on: boolean) => void }) {
  return <label className={'flex items-start gap-2.5 ' + (disabled ? 'opacity-50' : 'cursor-pointer')}>
    <input type="checkbox" className="mt-0.5 accent-blue-500" checked={checked} disabled={disabled} onChange={e => onChange(e.target.checked)}/>
    <div><div className="text-slate-200 font-medium">{title}</div><div className="text-slate-400">{text}</div></div>
  </label>;
}

// Notifications and the editor, in the style of the Collaboration tab.
export function GeneralSettings({ draft, onDraft }: { draft: AppSettings; onDraft: (next: AppSettings) => void }) {
  const [editors, setEditors] = useState<{ id: string; name: string }[] | null>(null);
  const [version, setVersion] = useState<string | null>(null);
  useEffect(() => { void window.agentRoom.editors.list().then(setEditors, () => setEditors([])); }, []);
  useEffect(() => { void window.agentRoom.app.version().then(setVersion, () => setVersion(null)); }, []);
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
      <div>
        <div className="text-slate-200 font-medium">AI Agent Room</div>
        <div className="text-slate-400" data-app-version>{version ? 'Version ' + version : 'Version unknown'}</div>
      </div>
      <a className="inline-block text-blue-400 hover:text-blue-300" href="https://github.com/bc160201983/AI-Agent-Room/releases" target="_blank" rel="noreferrer">
        Release notes and downloads
      </a>
    </div>
  </div>;
}
