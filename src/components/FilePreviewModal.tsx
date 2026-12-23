import { useEffect, useMemo, useRef } from 'react';
import { FileText, Image, Paperclip, X } from 'lucide-react';
import { Attachment, maxText } from '../../shared/attachments';
import { displaySize } from '../attachments';
import { citedLines, LineRange } from '../references';

interface Props {
  file: Attachment;
  lines?: LineRange;
  onClose: () => void;
  onAttach?: () => void;
}

export function FilePreviewModal({file,onClose,onAttach,lines}: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(()=>{
    const node = dialog.current!;
    node.showModal();
    return ()=>node.close();
  },[]);
  const rows = useMemo(()=>lines && file.kind === 'text' ? citedLines(file.data,lines) : null, [lines,file]);
  const excerpt = !lines && file.kind === 'text' && (file.truncated || file.data.length > maxText);
  const Icon = file.kind === 'image' ? Image : FileText;
  return <dialog ref={dialog} aria-labelledby="preview-title" className="attachment-preview"
    onCancel={onClose} onClick={e=>{if(e.target === e.currentTarget) onClose();}}>
    <header>
      <Icon size={20}/>
      <div><strong id="preview-title" title={file.name}>{file.name}</strong>
        <small>{displaySize(file.size)}
          {lines && (lines.start === lines.end ? ' · Line ' + lines.start : ' · Lines ' + lines.start + '–' + lines.end)}
          {excerpt && <em> · Opening excerpt up to {maxText.toLocaleString('en-US')} characters</em>}</small>
      </div>
      {onAttach && <button className="preview-add" aria-label="Attach to prompt"
        onClick={()=>{onClose();onAttach();}}><Paperclip size={15}/>Attach to prompt</button>}
      <button className="icon-button" onClick={onClose} aria-label="Close preview"><X/></button>
    </header>
    {file.kind === 'image' ? <img src={'data:' + file.mime + ';base64,' + file.data} alt={file.name}/> :
      rows ? <pre tabIndex={0} className="source-lines">
        {rows.some(row=>row.selected) ? rows.map(row=>
          <span key={row.n} data-line={row.n} className={row.selected ? 'cited' : undefined}>{row.text || ' '}</span>)
          : 'The cited lines are no longer in this file.'}
        {lines && rows.length > 0 && rows.at(-1)!.n < lines.end && <small>End of available preview</small>}
      </pre> : <pre tabIndex={0}>{file.data}</pre>}
  </dialog>;
}
