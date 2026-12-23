import { getDocumentProxy, extractText } from 'unpdf';
import { maxText } from '../shared/attachments';

self.onmessage = async ({data}) => {
  try {
    const pdf = await getDocumentProxy(new Uint8Array(data), {maxImageSize: 16_777_216});
    const pages: string[] = [];
    let length = 0;
    for (let page = 1; page <= Math.min(pdf.numPages, 80) && length <= maxText; page++) {
      const {text} = await extractText(pdf, {pages:[page], mergePages:true});
      pages.push(text);
      length += text.length;
    }
    self.postMessage({kind:'attachment-text', text:pages.join('\n'),truncated:pages.length < pdf.numPages});
  } catch {
    self.postMessage({kind:'attachment-text', error:'Could not extract PDF text. Check that the file is unlocked.'});
  }
};
