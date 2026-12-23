import { useRef, useState } from 'react';
import type { DragEvent, ClipboardEvent, Dispatch, SetStateAction } from 'react';
import { Attachment, RawAttachment, fileDragType, maxFiles } from '../shared/attachments';
import { fromBrowserFile, mergeAttachments, prepareFile } from './attachments';
import type { Draft } from './components/Composer';

type Drafts = Record<string, Draft>;

function accepts(event: DragEvent) {
  const types = event.dataTransfer.types;
  return types.includes('Files') || types.includes(fileDragType);
}

export function useAttachments(roomId: string, root: string | null, modal: boolean,
  setDrafts: Dispatch<SetStateAction<Drafts>>, notify: (error: unknown) => void) {
  const [dragging, setDragging] = useState(false);
  const [reading, setReading] = useState<Record<string, number>>({});
  const depth = useRef(0);
  const versions = useRef(new Map<string, number>());
  const active = useRef(roomId);
  active.current = roomId;
  const api = window.agentRoom.workspace;
  const key = JSON.stringify([roomId,root]);
  const pending = !!reading[key];

  function resetAttachments() {
    versions.current.set(key, (versions.current.get(key) || 0) + 1);
    setDrafts(prev => ({...prev,[roomId]:{text:prev[roomId]?.text || '',files:[]}}));
  }

  function attachPrepared(incoming: Attachment[]) {
    setDrafts(prev => {
      const draft = prev[roomId] || {text:'',files:[]};
      const files = mergeAttachments(draft.files, incoming);
      return {...prev, [roomId]:{...draft,files}};
    });
    if (active.current === roomId) document.querySelector<HTMLTextAreaElement>('.prompt-box textarea')?.focus();
  }

  async function add(load: () => Promise<RawAttachment[]>) {
    const version = versions.current.get(key);
    setReading(prev => ({...prev,[key]:(prev[key] || 0) + 1}));
    try {
      const sources = await load();
      const incoming: Attachment[] = [];
      const failed: string[] = [];
      for (const source of sources) {
        try { incoming.push(await prepareFile(source)); }
        catch (error) { failed.push(source.name + ' — ' + (error instanceof Error ? error.message : 'Unable to read file.')); }
      }
      if (version !== versions.current.get(key)) return;
      if (incoming.length) attachPrepared(incoming);
      if (failed.length) notify(failed.slice(0,2).join(' · ') + (failed.length > 2 ? ' and ' + (failed.length-2) + ' more' : ''));
    } catch(error) { notify(error); }
    finally { setReading(prev=>({...prev,[key]:Math.max(0, (prev[key] || 1) - 1)})); }
  }
  const attach = (path: string) => void add(async()=>[await api.attach(roomId,path)]);
  const browse = () => void add(()=>api.pickFiles(roomId));
  function addExternal(files: File[]) {
    if (!files.length) return;
    if (files.length > maxFiles) return notify('Choose up to ' + maxFiles + ' files.');
    void add(async () => Promise.all(files.map(fromBrowserFile)));
  }
  function paste(event: ClipboardEvent<HTMLTextAreaElement>) {
    const files = Array.from(event.clipboardData.files);
    if (!files.length) return;
    event.preventDefault();
    addExternal(files);
  }
  function finish() { depth.current = 0; setDragging(false); }
  const dropHandlers = {
    onDragEnter(event: DragEvent) {
      if (!accepts(event)) return;
      event.preventDefault();
      depth.current++;
      if (!modal) setDragging(true);
    },
    onDragOver(event: DragEvent) {
      if (!accepts(event)) return;
      event.preventDefault();
      event.dataTransfer.dropEffect = modal ? 'none' : 'copy';
    },
    onDragLeave() {
      if (depth.current > 0 && --depth.current === 0) finish();
    },
    onDragEnd: finish,
    onDrop(event: DragEvent) {
      finish();
      if (!accepts(event)) return;
      event.preventDefault();
      if (modal) return;
      const relative = event.dataTransfer.getData(fileDragType);
      if (relative) { attach(relative); return; }
      const items = Array.from(event.dataTransfer.items);
      if (items.some(item=>item.webkitGetAsEntry?.()?.isDirectory)) {
        notify('Drop individual files here. Use Open project to add a folder.');
        return;
      }
      addExternal(Array.from(event.dataTransfer.files));
    },
  };
  return {attach,attachPrepared,browse,paste,dragging,pending,dropHandlers,resetAttachments};
}
