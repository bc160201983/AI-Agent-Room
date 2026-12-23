import type { DiffProposal, ProviderId, Room } from '../../shared/types';
import { currentPath } from '../../shared/changes';
import { fileTools, type ParsedToolCall } from '../providers/types';
import type { WorkspaceService } from '../services/workspaceService';
import type { FinishStep, WorkLog } from './workLog';
import { pageOffset } from '../services/projectFiles';
import { COLLAB_TOOLS } from './tools';

export { fileTools };
export const inspectionTools = COLLAB_TOOLS.filter(tool => fileTools.has(tool.name));

export async function inspectWorkspace(
  workspace: WorkspaceService, room: Room, provider: ProviderId, call: ParsedToolCall,
  log: WorkLog | undefined, signal: AbortSignal, repeated = false, waiting: DiffProposal[] = []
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
    return 'Already checked this exact input. Use the earlier result or try a different question.';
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
    const result = draft?.newContent !== undefined
      ? workspace.readDraft(path, draft.newContent, { startLine, endLine, maxChars: 12000 })
      : await workspace.readSource(root, path, { startLine, endLine, maxChars: 12000 }, signal);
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
