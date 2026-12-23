import { currentPath } from '../../shared/changes';
import type { DiffProposal, ProviderId } from '../../shared/types';
import type { ParsedToolCall } from '../providers/types';
import type { WorkspaceService } from '../services/workspaceService';

export const changeTools = new Set(['edit_file', 'propose_file_edit', 'delete_file', 'rename_file']);

const samePath = (a: string, b: string) => process.platform === 'win32' || process.platform === 'darwin'
  ? a.toLowerCase() === b.toLowerCase() : a === b;

function positions(text: string, part: string) {
  const found: number[] = [];
  for (let at = text.indexOf(part); at >= 0; at = text.indexOf(part, at + 1)) found.push(at);
  return found;
}

function lineOf(text: string, at: number) {
  return text.slice(0, at).split('\n').length;
}

function missing(file: string, text: string, wanted: string) {
  const first = wanted.split('\n').map(line => line.trim()).find(Boolean);
  const near = first ? text.split('\n').findIndex(line => line.includes(first)) : -1;
  return new Error('old_text was not found in ' + file + ', so nothing changed. ' + (near >= 0
    ? 'Line ' + (near + 1) + ' looks similar. Read that part again and copy it exactly, including the spaces, without line numbers.'
    : 'Read the file again and copy the text exactly, without line numbers.'));
}

// Replace a passage that must be found exactly. Line endings may differ, and the file keeps its own.
export function replaceText(file: string, content: string, oldText: string, newText: string, everywhere = false) {
  const flat = content.replace(/\r\n/g, '\n');
  const wanted = oldText.replace(/\r\n/g, '\n');
  const wantedNew = newText.replace(/\r\n/g, '\n');
  if (!wanted) throw new Error('old_text is empty. Give the exact text to replace, or use propose_file_edit to write the whole file.');
  if (wanted === wantedNew) throw new Error('old_text and new_text are the same, so there is nothing to change.');
  const found = positions(flat, wanted);
  if (!found.length) throw missing(file, flat, wanted);
  if (found.length > 1 && !everywhere) {
    const lines = found.slice(0, 6).map(at => lineOf(flat, at)).join(', ');
    throw new Error('old_text appears ' + found.length + ' times in ' + file + ' (lines ' + lines + (found.length > 6 ? ', …' : '') +
      '), so nothing changed. Include more of the text around the one you mean, or set replace_all to true.');
  }
  // Where each flattened line break was two characters, later positions sit one further along in the file.
  const wide: number[] = [];
  for (let at = content.indexOf('\r\n'); at >= 0; at = content.indexOf('\r\n', at + 2)) wide.push(at - wide.length);
  const breaks = flat.split('\n').length - 1;
  const replacement = wide.length * 2 > breaks ? wantedNew.replace(/\n/g, '\r\n') : wantedNew;
  let next = 0;
  const original = (at: number) => {
    while (next < wide.length && wide[next] < at) next++;
    return at + next;
  };
  let result = '', from = 0, end = 0;
  for (const at of found) {
    if (at < end) continue;
    result += content.slice(from, original(at)) + replacement;
    end = at + wanted.length;
    from = original(end);
  }
  return result + content.slice(from);
}

export interface PreparedChange {
  proposal: DiffProposal;
  // This continues a change that was already waiting, so it replaces that card.
  revised: boolean;
}

// Turn a tool call into a change to review. Changes this answer already has waiting are the
// starting point, because the file on disk doesn't include them yet.
export function prepareChange(workspace: WorkspaceService, root: string, call: ParsedToolCall,
  about: { proposedBy: ProviderId; roomId: string; fallback: string }, waiting: DiffProposal[]): PreparedChange {
  const args = call.arguments;
  if (typeof args.path !== 'string' || !args.path.trim()) throw new Error('Missing path.');
  const file = workspace.relativePath(root, args.path);
  const draft = waiting.find(p => samePath(currentPath(p), file));
  const moved = !draft && waiting.find(p => p.newPath && samePath(p.filePath, file));
  if (moved) throw new Error(file + ' is already being renamed to ' + moved.newPath + ' in this answer. Use the new path.');

  const base = draft ? draft.newContent : workspace.readText(root, file);
  const explanation = String(args.explanation || about.fallback);
  const save = (change: { newContent: string | null; newPath?: string }, start = draft?.filePath ?? file): PreparedChange => {
    const original = draft ? draft.originalContent : base;
    // An answer can undo its own earlier change. Nothing is left to apply then.
    const undone = change.newContent === original && !change.newPath;
    if (undone && !draft) throw new Error(change.newContent === null ? file + ' does not exist.' : file + ' already has this content.');
    const proposal = workspace.createChange(root, { filePath: start, originalContent: original, ...change }, {
      proposedBy: about.proposedBy, roomId: about.roomId,
      explanation: draft && draft.explanation !== explanation ? draft.explanation + '\n' + explanation : explanation,
    });
    return { revised: !!draft, proposal: {
      ...proposal, ...(draft && { id: draft.id, createdAt: draft.createdAt }), ...(undone && { status: 'withdrawn' as const }),
    } };
  };

  if (call.name === 'propose_file_edit') {
    if (typeof args.new_content !== 'string') throw new Error('Missing the complete file content.');
    return save({ newContent: args.new_content, newPath: draft?.newPath });
  }
  if (base === null) {
    throw new Error(draft ? file + ' is deleted in this answer. Use propose_file_edit to create it again.'
      : file + ' does not exist. Check the path, or use propose_file_edit to create it.');
  }
  if (call.name === 'edit_file') {
    if (typeof args.old_text !== 'string' || typeof args.new_text !== 'string') throw new Error('Missing old_text or new_text.');
    const everywhere = args.replace_all === true || args.replace_all === 'true';
    return save({ newContent: replaceText(file, base, args.old_text, args.new_text, everywhere), newPath: draft?.newPath });
  }
  if (call.name === 'delete_file') return save({ newContent: null });

  if (typeof args.new_path !== 'string' || !args.new_path.trim()) throw new Error('Missing new_path.');
  const target = workspace.relativePath(root, args.new_path);
  if (target === file) throw new Error('The new path is the same as the current one.');
  const taken = waiting.some(p => p !== draft && samePath(currentPath(p), target)) ||
    (!samePath(target, file) && !(draft && samePath(target, draft.filePath)) && workspace.exists(root, target));
  if (taken) throw new Error('There is already a file at ' + target + '. Choose another name.');
  // A file that only exists in this answer has nothing to move yet.
  if (draft?.originalContent === null) return save({ newContent: base }, target);
  return save({ newContent: base, newPath: target === (draft?.filePath ?? file) ? undefined : target });
}
