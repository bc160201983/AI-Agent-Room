import { Attachment, checkAttachment, imageType, maxImageBytes, maxText, RawAttachment } from '../shared/attachments';

export async function fromBrowserFile(file: File): Promise<RawAttachment> {
  try {
    checkAttachment(file.name, file.size);
    return {name:file.name, size:file.size, bytes:new Uint8Array(await file.arrayBuffer())};
  } catch (err) {
    return {name:file.name, error:err instanceof Error && !(err instanceof DOMException)
      ? err.message : 'Could not read this file. Drop individual files or use Open project for folders.'};
  }
}

function pdfText(bytes: Uint8Array) {
  return new Promise<{text: string; truncated: boolean}>((resolve, reject) => {
    const worker = new Worker(new URL('./pdfWorker.ts', import.meta.url), {type:'module'});
    function close() { clearTimeout(timer); worker.terminate(); }
    function fail() { close(); reject(new Error('Could not read this PDF. Check that it is unlocked and contains text.')); }
    const timer = setTimeout(fail, 30000);
    worker.onerror = fail;
    worker.onmessage = event => {
      if (event.data?.kind !== 'attachment-text') return;
      close();
      if (event.data?.error) reject(new Error(event.data.error));
      else resolve(event.data);
    };
    worker.postMessage(bytes);
  });
}

async function wordText(bytes: Uint8Array) {
  const { unzipSync, strFromU8 } = await import('fflate');
  const part = 'word/document.xml';
  const files = unzipSync(bytes, {filter:file=>file.name === part && file.originalSize <= 12 * 1024 * 1024});
  if (!files[part]) throw new Error('Could not extract the document text.');
  const doc = new DOMParser().parseFromString(strFromU8(files[part]), 'application/xml');
  if (doc.querySelector('parsererror')) throw new Error('Invalid Word document.');
  return Array.from(doc.getElementsByTagNameNS('*','p'), p => p.textContent).join('\n');
}

function textContent(bytes: Uint8Array) {
  const unsupported = 'Unsupported file. Choose text, code, PDF, DOCX, PNG, JPEG or WebP.';
  const encoding = bytes[0] === 0xff && bytes[1] === 0xfe ? 'utf-16le'
    : bytes[0] === 0xfe && bytes[1] === 0xff ? 'utf-16be' : 'utf-8';
  let text: string;
  try { text = new TextDecoder(encoding,{fatal:true}).decode(bytes); }
  catch { throw new Error(unsupported); }
  if (text.includes('\0') || /[\x01-\x06\x0e-\x1a\x1c-\x1f]{2}/.test(text)) throw new Error(unsupported);
  return text;
}

export async function prepareFile(raw: RawAttachment, textLimit = maxText): Promise<Attachment> {
  if (raw.error !== undefined) throw new Error(raw.error);
  const {name, bytes, size} = raw;
  checkAttachment(name,size);
  const mime = imageType(bytes);
  if (mime) {
    if (size > maxImageBytes) throw new Error('Choose an image up to 5 MB.');
    const url = await new Promise<string>((resolve,reject) => {
      const reader = new FileReader();
      reader.onload = () => resolve(String(reader.result));
      reader.onerror = () => reject(new Error('Could not read image.'));
      reader.readAsDataURL(new Blob([new Uint8Array(bytes)], {type:mime}));
    });
    const image = new Image();
    image.src = url;
    try { await image.decode(); } catch { throw new Error('The image is damaged or unreadable.'); }
    return {name,size,kind:'image',mime,data:url.slice(url.indexOf(',')+1)};
  }
  const result = /\.pdf$/i.test(name) ? await pdfText(bytes) : {
    text: /\.docx$/i.test(name) ? await wordText(bytes) : textContent(bytes), truncated:false,
  };
  if (!result.text.trim()) throw new Error('No readable text found. For a scan, attach a screenshot.');
  return {name,size,kind:'text',data:result.text.slice(0,textLimit),truncated:result.truncated || result.text.length > textLimit};
}

// Clipboard images often all have the same filename. Keep distinct images
// while making a second drop of exactly the same file a no-op.
export function mergeAttachments(current: Attachment[], incoming: Attachment[]) {
  const files = current.slice();
  for (const item of incoming) {
    const file = item.kind === 'text' && item.data.length > maxText
      ? {...item, data:item.data.slice(0,maxText), truncated:true} : item;
    const dot = file.name.lastIndexOf('.');
    const split = dot > file.name.lastIndexOf('/') + 1 ? dot : file.name.length;
    let name = file.name;
    for (let n = 2; ; n++) {
      const existing = files.find(f => f.name === name);
      if (!existing) {
        files.push({...file, name});
        break;
      }
      if (existing.kind === file.kind && existing.size === file.size && existing.data === file.data) break;
      name = file.name.slice(0,split) + ' (' + n + ')' + file.name.slice(split);
    }
  }
  return files;
}

export function displaySize(bytes: number) {
  if (bytes < 1024) return bytes + ' B';
  if (bytes < 1024 * 1024) return Math.ceil(bytes / 1024) + ' KB';
  return (bytes / (1024 * 1024)).toFixed(1) + ' MB';
}
