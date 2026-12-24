import type { DiffProposal, ProviderId, Room } from '../../shared/types';
import { currentPath } from '../../shared/changes';
import { PROVIDER_META } from '../../shared/pricing';
import { seesPictures } from '../providers/pictures';
import { fileTools, type ChatTurnMessage, type ParsedToolCall } from '../providers/types';
import { findFile } from '../services/namedFiles';
import type { WorkspaceService } from '../services/workspaceService';
import type { FinishStep, WorkLog } from './workLog';
import { pageOffset } from '../services/projectFiles';
import { COLLAB_TOOLS } from './tools';

export { fileTools };
export const inspectionTools = COLLAB_TOOLS.filter(tool => fileTools.has(tool.name));

// The line ranges an agent has read in each file. A read inside them only repeats what it already has,
// even when the numbers differ: agents asked for 8460–8520, then 8470–8520, then 8480–8520 of one file.
export class ReadRanges {
  private readonly files = new Map<string, [number, number][]>();

  // The lines a read_file call returns, as inspectWorkspace reads them. Reads without line numbers aren't tracked.
  static of(call: ParsedToolCall) {
    const { path, start_line: start, end_line: end } = call.arguments;
    if (call.name !== 'read_file' || typeof start !== 'number' && typeof end !== 'number') return undefined;
    const first = typeof start === 'number' ? Math.max(1, Math.trunc(start)) : 1;
    const last = typeof end === 'number' ? Math.max(first, Math.trunc(end)) : first + 249;
    return { path: String(path || '').replaceAll('\\', '/').replace(/^(\.\/)+/, ''), first, last };
  }

  has(read: { path: string; first: number; last: number }) {
    return this.files.get(read.path)?.some(([first, last]) => first <= read.first && read.last <= last) ?? false;
  }

  add(read: { path: string; first: number; last: number }) {
    const ranges = [...this.files.get(read.path) ?? [], [read.first, read.last] as [number, number]].sort((a, b) => a[0] - b[0]);
    const merged: [number, number][] = [];
    for (const range of ranges) {
      const end = merged.at(-1);
      if (end && range[0] <= end[1] + 1) end[1] = Math.max(end[1], range[1]);
      else merged.push([...range]);
    }
    this.files.set(read.path, merged);
  }

  clear() { this.files.clear(); }
}

// `shown` gets the picture when the file is one. It goes with the tool result, so the agent really sees it.
export async function inspectWorkspace(
  workspace: WorkspaceService, room: Room, provider: ProviderId, call: ParsedToolCall,
  log: WorkLog | undefined, signal: AbortSignal, repeated: boolean | string = false, waiting: DiffProposal[] = [], shown: Pick<ChatTurnMessage, 'image'> = {}
) {
  const args = call.arguments;
  const dir = typeof args.directory === 'string' ? args.directory : '';
  const path = String(args.path || '');
  const offset = pageOffset(args.offset);
  const filter = typeof args.filter === 'string' ? args.filter.trim() : '';
  const batch = call.name === 'read_project';
  const query = String(args.query || '');
  const startLine = typeof args.start_line === 'number' ? Math.max(1, Math.trunc(args.start_line)) : undefined;
  const endLine = typeof args.end_line === 'number' ? Math.max(startLine || 1, Math.trunc(args.end_line)) : undefined;
  const kind = call.name === 'list_files' || batch ? 'list' : call.name === 'read_file' ? 'read' : 'search';
  const target = kind === 'list' ? dir || 'Project folder' : kind === 'read' ? path
    : '“' + query + '”' + (dir ? ' in ' + dir : '');
  const finish: FinishStep = log?.start(provider, kind, target + (filter ? ' · ' + filter : '')) ?? (() => {});
  if (repeated) {
    finish('Already checked', 'skipped');
    return typeof repeated === 'string' ? repeated
      : 'You already asked for exactly this. The result is above in this conversation, so use it instead of asking again.';
  }
  const root = room.workspacePath;
  if (!root) {
    finish('No project folder', 'skipped');
    return 'No workspace attached.';
  }
  try {
    if (kind === 'search') {
      if (!query.trim()) throw new Error('Provide a search term.');
      const cursor = typeof args.cursor === 'string' ? args.cursor : undefined;
      const { matches, truncated, nextOffset, nextCursor } = await workspace.search(root, query,
        { directory: dir, maxMatches: 30, offset, cursor }, signal,
        progress => finish.progress?.(progress.files.toLocaleString() + ' files · ' + progress.matches + ' matches'));
      signal.throwIfAborted();
      const count = matches.length;
      const files = new Set(matches.map(hit => hit.filePath)).size;
      finish(count + (count === 1 ? ' match' : ' matches') +
        (files > 1 ? ' in ' + files + ' files' : '') + (truncated ? ' · partial' : ''),
        'done', { locations: matches.slice(0, 5).map(({filePath, line}) => ({filePath, line})) });
      const result = count ? matches.map(hit => hit.filePath + ':' + hit.line + ': ' + hit.preview).join('\n')
        : truncated ? 'No matches in the searched portion.' : 'No matches for "' + query + '".';
      if (nextCursor) return result + '\nPartial search. Continue only if needed with the same query and directory, cursor="' +
        nextCursor + '" and no offset. You may also narrow the directory.';
      return result + (nextOffset !== undefined ? '\nMore matches. Repeat this search with offset=' + nextOffset + '.'
        : truncated ? '\nSome paths were unreadable.' : '');
    }
    if (kind === 'list') {
      const page = await workspace.page(root, {
        directory: dir, offset, filter, recursive: batch || !!filter || args.recursive === true,
      }, batch, signal);
      signal.throwIfAborted();
      const count = page.paths.length;
      finish(count + (count === 1 ? ' entry' : ' entries') + (page.nextOffset !== undefined ? ' · more' : ''));
      const content = batch ? page.files.map(file => {
        log?.start(provider, 'read', file.path)(file.truncated ? 'Opening excerpt' : 'Full file');
        return '--- ' + file.path + ' ---\n' + file.text + (file.truncated ? '\n[Use read_file for further lines.]' : '');
      }).join('\n\n') : page.paths.join('\n');
      return (content || '(no matching files)') +
        (page.nextOffset !== undefined ? '\nMore files. Repeat ' + call.name + ' with offset=' + page.nextOffset + '.' : '') +
        (page.partial ? '\nSome paths were unreadable.' : '');
    }
    // The file on disk doesn't include changes this answer still has waiting.
    const draft = waiting.length ? waiting.find(p => currentPath(p) === workspace.relativePath(root, path)) : undefined;
    if (draft?.newContent === null) {
      finish('Deleted in this answer', 'skipped');
      return 'You deleted this file in this answer. The change is waiting for the user.';
    }
    const from = draft ? undefined : findFile(room, root, path);
    const picture = from && await workspace.openPicture(from.root, from.file, room.id);
    signal.throwIfAborted();
    if (picture) {
      if (!seesPictures(provider)) {
        finish('This agent can’t see pictures', 'skipped');
        return path + ' is a picture. ' + PROVIDER_META[provider].shortLabel + ' can’t be shown pictures here. Ask Claude, ChatGPT or Gemini to look at it.';
      }
      shown.image = picture.image;
      finish('Picture · ' + Math.max(1, Math.round(picture.size / 1024)) + ' KB');
      return 'The picture ' + path + ' is attached to this result. Look at the picture itself before you say what it shows.';
    }
    const result = draft?.newContent !== undefined
      ? workspace.readDraft(path, draft.newContent, { startLine, endLine, maxChars: 12000 })
      : await workspace.readSource(from!.root, from!.file, { startLine, endLine, maxChars: 12000 }, signal);
    signal.throwIfAborted();
    const first = startLine || 1;
    const last = Math.min(endLine ?? (startLine ? first + 249 : result.totalLines), result.totalLines);
    const range = startLine || endLine ? (first === last ? 'Line ' + first : 'Lines ' + first + '–' + last)
      : result.truncated ? 'Opening excerpt' : result.totalLines + (result.totalLines === 1 ? ' line' : ' lines');
    finish(range + (result.content.endsWith('...[truncated]') ? ' · partial' : ''));
    return draft ? '[Your changed version. It is waiting for the user, so the file on disk is still the old one.]\n' + result.content : result.content;
  } catch (error) {
    signal.throwIfAborted();
    const reason = error instanceof Error ? error.message : String(error);
    finish(reason.replaceAll(root, '.'), 'failed');
    return 'Workspace error. ' + reason;
  }
}
