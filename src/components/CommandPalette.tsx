import { KeyboardEvent, ReactNode, useEffect, useMemo, useRef, useState } from 'react';
import { FileCode2, Search } from 'lucide-react';

export interface PaletteItem {
  id: string;
  group: 'Needs you' | 'Rooms' | 'Actions';
  title: string;
  detail?: string;
  icon: ReactNode;
  keys?: string;
  // Why it can't be used right now.
  blocked?: string;
  run: () => void;
}

const GROUPS = ['Needs you', 'Rooms', 'Actions', 'Files'] as const;

function rank(item: PaletteItem, query: string) {
  if (!query) return 0;
  const title = item.title.toLowerCase();
  const words = (title + ' ' + (item.detail ?? '') + ' ' + item.group).toLowerCase().split(/[^a-z0-9]+/);
  const parts = query.split(/\s+/).filter(Boolean);
  if (title.startsWith(query)) return 0;
  if (parts.every(part => words.some(word => word.startsWith(part)))) return 1;
  if (parts.every(part => title.includes(part))) return 2;
  return -1;
}

// Jump to rooms, run actions and open project files from the keyboard.
export function CommandPalette({ items, root, onFile, onClose }: {
  items: PaletteItem[]; root?: string; onFile: (path: string) => void; onClose: () => void;
}) {
  const [query, setQuery] = useState('');
  const [files, setFiles] = useState<{ query: string; paths: string[] }>({ query: '', paths: [] });
  const [active, setActive] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  const wanted = query.trim().toLowerCase();
  useEffect(() => {
    if (!root || wanted.length < 2) return;
    let current = true;
    const timer = window.setTimeout(() => void window.agentRoom.workspace.find(root, query.trim())
      .then(paths => { if (current) setFiles({ query: wanted, paths: paths.filter(p => !p.endsWith('/')).slice(0, 8) }); }, () => undefined), 120);
    return () => { current = false; window.clearTimeout(timer); };
  }, [root, wanted]);
  const shown = useMemo(() => {
    const matches = items.map(item => ({ item, score: rank(item, wanted) })).filter(entry => entry.score >= 0)
      .sort((a, b) => GROUPS.indexOf(a.item.group) - GROUPS.indexOf(b.item.group) || a.score - b.score).map(entry => entry.item);
    const rooms = matches.filter(item => item.group === 'Rooms');
    const trimmed = [...matches.filter(item => item.group === 'Needs you'), ...(wanted ? rooms : rooms.slice(0, 8)),
      ...matches.filter(item => item.group === 'Actions')];
    const paths = wanted.length >= 2 && files.query === wanted ? files.paths : [];
    return [...trimmed, ...paths.map(path => ({
      id: 'file:' + path, group: 'Files' as const, title: path.split('/').at(-1)!, detail: path, icon: <FileCode2/>, run: () => onFile(path),
    }))];
  }, [items, wanted, files, onFile]);
  useEffect(() => setActive(0), [wanted]);
  useEffect(() => { list.current?.querySelector('[aria-selected=true]')?.scrollIntoView({ block: 'nearest' }); }, [active]);
  function choose(index: number) {
    const item = shown[index];
    if (!item || ('blocked' in item && item.blocked)) return;
    onClose();
    item.run();
  }
  function onKeyDown(event: KeyboardEvent) {
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      if (shown.length) setActive((active + (event.key === 'ArrowDown' ? 1 : shown.length - 1)) % shown.length);
    } else if (event.key === 'Enter') {
      event.preventDefault();
      choose(active);
    } else if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      onClose();
    }
  }
  let group = '';
  return <div className="overlay palette-overlay" onMouseDown={event => { if (event.target === event.currentTarget) onClose(); }}>
    <section className="palette" role="dialog" aria-modal="true" tabIndex={-1} aria-label="Command palette">
      <div className="palette-search"><Search size={16}/>
        <input autoFocus value={query} onChange={e => setQuery(e.target.value)} onKeyDown={onKeyDown} role="combobox" aria-expanded="true"
          aria-controls="palette-list" aria-label="Search rooms, actions and files" placeholder={'Search rooms, actions' + (root ? ' and files' : '') + '…'}/>
        <kbd>Esc</kbd>
      </div>
      <div className="palette-list" id="palette-list" role="listbox" ref={list}>
        {shown.map((item, index) => {
          const heading = item.group !== group ? (group = item.group) : '';
          const blocked = 'blocked' in item ? item.blocked : undefined;
          return <div key={item.id} role="presentation">
            {heading && <strong>{heading}</strong>}
            <button className="menu-item" role="option" aria-selected={index === active} aria-disabled={!!blocked} title={blocked || item.detail}
              onMouseMove={() => { if (active !== index) setActive(index); }} onClick={() => choose(index)}>
              {item.icon}<span><b>{item.title}</b>{(blocked || item.detail) && <small>{blocked || item.detail}</small>}</span>
              {'keys' in item && item.keys && <kbd>{item.keys}</kbd>}
            </button>
          </div>;
        })}
        {!shown.length && <p>{wanted.length >= 2 && root && files.query !== wanted ? 'Searching…' : 'No matches'}</p>}
      </div>
    </section>
  </div>;
}

export const SHORTCUTS: Array<[string, string]> = [
  ['Ctrl K', 'Search rooms, actions and files'],
  ['Ctrl /', 'Show keyboard shortcuts'],
  ['Ctrl N', 'New room'],
  ['Ctrl Shift N', 'New workstream'],
  ['Ctrl F', 'Find in this chat'],
  ['Ctrl L', 'Quote the selected text in your message'],
  ['Ctrl ,', 'Settings'],
  ['Ctrl B', 'Show or hide the sidebar'],
  ['Ctrl J', 'Show or hide the inspector'],
  ['Ctrl PageUp / PageDown', 'Previous or next room'],
  ['Ctrl 1 – 9', 'Go to a room in sidebar order'],
  ['Enter', 'Send, or queue while agents work'],
  ['Shift Enter', 'New line'],
  ['↑', 'Edit your last message or a queued one'],
  ['/', 'Commands, such as /btw to ask on the side'],
  ['@', 'Choose a lead agent or mention a file'],
  ['Esc', 'Stop the agents, or close a window'],
];
