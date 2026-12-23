export type LineRange = {start:number; end:number};

// File references are data for the app's project preview, never navigation URLs.
export function fileReference(href: string) {
  const [target, anchor = ''] = href.split('#');
  if (!target || target.startsWith('//')) return;
  let path: string;
  try {
    if (/^file:/i.test(target)) {
      const url = new URL(target);
      if (url.hostname) return;
      path = decodeURIComponent(url.pathname);
    } else {
      path = decodeURIComponent(target);
    }
  } catch { return; }
  path = path.replace(/\\/g, '/').replace(/^\/([A-Za-z]:\/)/, '$1');
  if (!path || path.startsWith('//') || /[\0-\x1f]/.test(path)) return;
  if (/^[a-z][a-z\d+.-]*:/i.test(path) && !/^[a-z]:\//i.test(path)) return;
  const match = /^L(\d+)(?:-L?(\d+))?$/i.exec(anchor);
  const start = Number(match?.[1]);
  const end = Number(match?.[2] || start);
  const lines = start > 0 && end >= start && Number.isSafeInteger(end) ? {start,end} : undefined;
  return {path, lines};
}

export function citedLines(text: string, {start, end}: LineRange) {
  // Keep previews bounded even for references deep inside a large log.
  const first = Math.max(1, start - 3);
  const last = Math.min(end + 3, start + 249);
  let offset = 0;
  for (let line = 1; line < first; line++) {
    offset = text.indexOf('\n',offset) + 1;
    if (!offset) break;
  }
  if (first > 1 && !offset) return [];
  const rows = [];
  for (let n = first; n <= last && offset < text.length; n++) {
    const next = text.indexOf('\n',offset);
    const line = text.slice(offset, next < 0 ? undefined : next).replace(/\r$/, '');
    rows.push({n, text:line.length > 4000 ? line.slice(0,4000)+'…' : line, selected:n>=start && n<=end});
    if (next < 0) break;
    offset = next + 1;
  }
  return rows;
}
