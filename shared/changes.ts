import type { DiffProposal } from './types';

// The UI compares the selected folder. The main process also checks the resolved path on disk.
export function proposalFolderIssue(folder: string | null, proposal: DiffProposal) {
  if (!proposal.workspaceRoot) return 'This older change has no saved folder. Ask for a new proposal.';
  const source = proposal.sourceFolder || proposal.workspaceRoot;
  if (folder !== source && folder !== proposal.workspaceRoot) return 'Reopen the original folder to use this change. ' + source;
  return null;
}

// Where the file is once the change has been applied.
export function currentPath(proposal: Pick<DiffProposal, 'filePath' | 'newPath'>) {
  return proposal.newPath ?? proposal.filePath;
}

// The files a room has changed, after applying one more change.
export function filesAfter(files: string[], proposal: Pick<DiffProposal, 'filePath' | 'newPath'>) {
  return [...new Set([...files.filter(file => !proposal.newPath || file !== proposal.filePath), currentPath(proposal)])];
}

export function changeKind(proposal: Pick<DiffProposal, 'originalContent' | 'newContent' | 'newPath'>) {
  if (proposal.newPath) return 'rename';
  if (proposal.newContent === null) return 'delete';
  return proposal.originalContent === null ? 'create' : 'edit';
}

export function changeLabel(proposal: Pick<DiffProposal, 'filePath' | 'newPath'>) {
  return proposal.newPath ? proposal.filePath + ' → ' + proposal.newPath : proposal.filePath;
}

// Lines added and removed, for a short summary beside the file name.
export function changeSize(proposal: Pick<DiffProposal, 'unifiedDiff'>) {
  let added = 0, removed = 0, inside = false;
  for (const line of proposal.unifiedDiff.split('\n')) {
    if (line.startsWith('@@')) inside = true;
    else if (inside && line.startsWith('+')) added++;
    else if (inside && line.startsWith('-')) removed++;
  }
  return { added, removed };
}

// Leave out the ruler some patches start with.
export function readableDiff({ unifiedDiff }: Pick<DiffProposal, 'unifiedDiff'>) {
  return unifiedDiff.replace(/^(Index: [^\n]*\n)?\s*=+\r?\n/, '');
}
