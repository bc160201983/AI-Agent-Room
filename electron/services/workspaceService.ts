import { Worker } from 'node:worker_threads';
import { workerScript } from './packagedApp';
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { applyPatch, createTwoFilesPatch } from 'diff';
import { currentPath } from '../../shared/changes';
import { imageType, maxImageBytes } from '../../shared/attachments';
import type { AttachmentStore, ProviderImage } from './attachments';
import {
  DiffProposal,
  FileTreeNode,
  MemoryState,
  ProviderId,
} from '../../shared/types';

import {
  isIgnoredDirectoryName, isPrivateName, projectPage, projectPath, projectSearch,
  ProjectPageOptions, resolveSafePath, SearchOptions, SearchProgress, toRelativeWorkspacePath,
} from './projectFiles';
export { isIgnoredDirectoryName, resolveSafePath, toRelativeWorkspacePath } from './projectFiles';

interface FileVersion { path: string; content: string | null }

function hasContent(file: string, content: string | null) {
  if (!fs.existsSync(file)) return content === null;
  return content !== null && fs.readFileSync(file).equals(Buffer.from(content));
}

function sameFile(a: string, b: string) {
  return a.toLowerCase() === b.toLowerCase() && fs.existsSync(a) && fs.existsSync(b) &&
    fs.statSync(a, { bigint: true }).ino === fs.statSync(b, { bigint: true }).ino;
}

const MAX_READ_BYTES = 180 * 1024;
const MAX_ENTRIES_PER_DIR = 200;

export class WorkspaceService {
  listTree(workspaceRoot: string, maxDepth = 0, subDir = ''): FileTreeNode[] {
    const rootAbs = subDir ? projectPath(workspaceRoot, subDir) : path.resolve(workspaceRoot);
    if (!fs.existsSync(rootAbs)) {
      return [];
    }
    return this.walkDir(workspaceRoot, rootAbs, 0, maxDepth);
  }

  listDirectory(workspaceRoot: string, relativeDir = ''): FileTreeNode[] {
    const dirAbs = relativeDir
      ? projectPath(workspaceRoot, relativeDir)
      : path.resolve(workspaceRoot);
    if (!fs.existsSync(dirAbs)) return [];
    return this.walkDir(workspaceRoot, dirAbs, 0, 0);
  }

  private walkDir(
    workspaceRoot: string,
    currentDir: string,
    depth: number,
    maxDepth: number
  ): FileTreeNode[] {
    if (depth > maxDepth) return [];
    let entries: fs.Dirent[];
    try {
      entries = fs.readdirSync(currentDir, { withFileTypes: true });
    } catch {
      return [];
    }

    entries.sort((a, b) => {
      if (a.isDirectory() !== b.isDirectory()) {
        return a.isDirectory() ? -1 : 1;
      }
      return a.name.localeCompare(b.name);
    });

    const nodes: FileTreeNode[] = [];
    for (const entry of entries) {
      if (nodes.length >= MAX_ENTRIES_PER_DIR) break;
      if (isPrivateName(entry.name) || (entry.isDirectory() && isIgnoredDirectoryName(entry.name))) {
        continue;
      }
      const absPath = path.join(currentDir, entry.name);
      const relPath = toRelativeWorkspacePath(workspaceRoot, absPath);

      if (entry.isDirectory()) {
        const children =
          depth < maxDepth
            ? this.walkDir(workspaceRoot, absPath, depth + 1, maxDepth)
            : undefined;
        nodes.push({
          name: entry.name,
          relativePath: relPath,
          type: 'directory',
          hasChildren: true,
          children,
        });
      } else if (entry.isFile()) {
        let size = 0;
        try {
          size = fs.statSync(absPath).size;
        } catch {
          size = 0;
        }
        nodes.push({
          name: entry.name,
          relativePath: relPath,
          type: 'file',
          size,
        });
      }
    }
    return nodes;
  }

  readFile(
    workspaceRoot: string,
    relativePath: string,
    options?: { startLine?: number; endLine?: number; maxChars?: number }
  ): { content: string; truncated: boolean; totalLines: number } {
    const abs = projectPath(workspaceRoot, relativePath);
    if (!fs.existsSync(abs)) {
      throw new Error(`File not found: ${relativePath}`);
    }
    const stat = fs.statSync(abs);
    if (!stat.isFile()) {
      throw new Error(`Not a file: ${relativePath}`);
    }

    const fd = fs.openSync(abs, 'r');
    const raw = Buffer.alloc(Math.min(stat.size, MAX_READ_BYTES));
    const rawTruncated = stat.size > MAX_READ_BYTES;
    try {
      if (options && (options.startLine !== undefined || options.endLine !== undefined || (rawTruncated && options.maxChars))) {
        const start = Math.max(1, Math.trunc(options.startLine ?? 1));
        const end = Math.max(start, Math.trunc(options.endLine ?? start + 249));
        const limit = Math.min(MAX_READ_BYTES, options.maxChars ?? 16000);
        const block = Buffer.alloc(64 * 1024);
        const parts: Buffer[] = [];
        let line = 1, size = 0, n = 0;
        while ((n = fs.readSync(fd, block, 0, block.length, null))) {
          for (let i = 0; i < n;) {
            let nl = block.indexOf(10, i);
            if (nl >= n || nl < 0) nl = n;
            const next = Math.min(n, nl + 1);
            if (line >= start && line <= end && size < limit * 4) {
              const part = block.subarray(i, Math.min(next, i + limit * 4 - size));
              parts.push(Buffer.from(part));
              size += part.length;
            }
            if (nl < n) line++;
            i = next;
          }
        }
        if (start > line) throw new Error('Line out of range. File has ' + line + ' lines.');
        const last = Math.min(end, line);
        const slice = Buffer.concat(parts).toString('utf8').split(/\r?\n/)
          .slice(0, last - start + 1).map((v,i) => (i + start) + ': ' + v).join('\n');
        return { content: `File: ${relativePath} (lines ${start}-${last} of ${line})\n` + slice.slice(0,limit)
            + (slice.length > limit ? '\n...[truncated]' : ''),
          truncated: slice.length > limit || last < line || start > 1, totalLines: line };
      }
      fs.readSync(fd, raw, 0, raw.length, 0);
    } finally {
      fs.closeSync(fd);
    }
    const text = raw.toString('utf8');
    const lines = text.split(/\r?\n/);
    const totalLines = lines.length;
    if (options?.maxChars && text.length > options.maxChars) {
      const previewLines = lines.slice(0, 220).map((line, i) => `${i + 1}: ${line}`).join('\n');
      const capped = previewLines.slice(0, options.maxChars);
      return {
        content:
          `File: ${relativePath} (${totalLines} lines, opening excerpt only. Use start_line and end_line to read more.)\n` +
          capped,
        truncated: true,
        totalLines,
      };
    }

    return {
      content: rawTruncated ? `${text}\n\n...[truncated at 180KB]` : text,
      truncated: rawTruncated,
      totalLines,
    };
  }

  private runFileTask<T>(data: object, inline: () => T, signal?: AbortSignal,
    onProgress?: (value: SearchProgress) => void): T | Promise<T> {
    signal?.throwIfAborted();
    const script = workerScript(__dirname, 'search.cjs');
    if (!fs.existsSync(script)) return inline();
    return new Promise<T>((resolve, reject) => {
      const worker = new Worker(script, {workerData: data});
      // A blocked filesystem call cannot check the in-worker search deadline.
      const timer = 'query' in data ? setTimeout(() => {
        void worker.terminate();
        reject(new Error('Search took too long. Try a narrower directory.'));
      }, 12000) : undefined;
      const abort = () => { void worker.terminate(); reject(signal?.reason); };
      signal?.addEventListener('abort', abort, {once: true});
      worker.on('message', value => {
        if (value.searchProgress) {
          if (!signal?.aborted) onProgress?.(value.searchProgress);
        } else resolve(value);
      });
      worker.once('error', reject);
      worker.once('exit', () => {
        clearTimeout(timer);
        signal?.removeEventListener('abort', abort);
        reject(new Error('File lookup ended early.'));
      });
    });
  }

  // The same excerpts as readFile, for a version that isn't on disk.
  readDraft(file: string, text: string, options: { startLine?: number; endLine?: number; maxChars: number }) {
    const lines = text.split(/\r?\n/);
    const totalLines = lines.length;
    if (!options.startLine && !options.endLine && text.length <= options.maxChars) return { content: text, truncated: false, totalLines };
    const start = Math.max(1, options.startLine ?? 1);
    if (start > totalLines) throw new Error('Line out of range. File has ' + totalLines + ' lines.');
    const end = Math.min(totalLines, options.endLine ?? start + 249);
    const slice = lines.slice(start - 1, end).map((line, i) => (start + i) + ': ' + line).join('\n');
    const cut = slice.length > options.maxChars;
    return { content: 'File: ' + file + ' (lines ' + start + '-' + end + ' of ' + totalLines + ')\n' +
      slice.slice(0, options.maxChars) + (cut ? '\n...[truncated]' : ''), truncated: cut || start > 1 || end < totalLines, totalLines };
  }

  // Keeps a copy of a picture an agent opened. The engine sets this, because it knows where the app's data is.
  keepPicture?: AttachmentStore['keepOpened'];

  // The picture in a file, or nothing when the file holds text. Other files can't be shown to an agent.
  async openPicture(root: string, file: string, roomId: string): Promise<{ image: ProviderImage; size: number } | undefined> {
    const absolute = projectPath(root, file);
    const stat = await fs.promises.stat(absolute).catch(() => undefined);
    if (!stat?.isFile()) return undefined;
    const handle = await fs.promises.open(absolute, 'r');
    let start: Buffer;
    try {
      const head = Buffer.alloc(Math.min(stat.size, 8192));
      start = head.subarray(0, (await handle.read(head, 0, head.length, 0)).bytesRead);
    } finally { await handle.close(); }
    const mime = imageType(start);
    if (!mime) {
      // Text saved as UTF-16 has empty bytes too. It starts with a mark.
      const wide = (start[0] === 0xff && start[1] === 0xfe) || (start[0] === 0xfe && start[1] === 0xff);
      if (start.includes(0) && !wide) throw new Error('This file isn’t text, so it can’t be read here. PNG, JPEG and WebP pictures can be opened.');
      return undefined;
    }
    if (stat.size > maxImageBytes) throw new Error('This picture is larger than 5 MB. Open a smaller copy of it.');
    const bytes = await fs.promises.readFile(absolute);
    return { size: bytes.length, image: this.keepPicture?.(roomId, bytes, mime) ?? { path: absolute, mime } };
  }

  async readSource(root: string, file: string, options: Parameters<WorkspaceService['readFile']>[2], signal: AbortSignal) {
    return this.runFileTask({root, file, options}, () => this.readFile(root, file, options), signal);
  }

  page(root: string, options: ProjectPageOptions, includeText = false, signal?: AbortSignal) {
    return this.runFileTask({root, options, includeText}, () => projectPage(root, options, includeText), signal);
  }

  async search(root: string, query: string, options?: SearchOptions, signal?: AbortSignal,
    onProgress?: (value: SearchProgress) => void) {
    const page = {timeLimitMs:5000, ...options};
    return this.runFileTask({root, query, options:page, reportProgress:!!onProgress},
      () => projectSearch(root, query, page, onProgress), signal, onProgress);
  }

  searchInFiles(root: string, query: string, options?: SearchOptions) {
    return projectSearch(root, query, options).matches;
  }

  searchDetailed(root: string, query: string, options?: SearchOptions) {
    return projectSearch(root, query, options);
  }

  createDiffProposal(
    workspaceRoot: string,
    relativePath: string,
    newContent: string,
    proposedBy: ProviderId,
    roomId: string,
    explanation: string
  ): DiffProposal {
    return this.createChange(workspaceRoot, {
      filePath: relativePath, originalContent: this.readText(workspaceRoot, relativePath), newContent,
    }, { proposedBy, roomId, explanation });
  }

  relativePath(root: string, file: string) {
    return toRelativeWorkspacePath(root, projectPath(root, file));
  }

  exists(root: string, file: string) {
    return fs.existsSync(projectPath(root, file));
  }

  // The complete text of a file, or null if there is none. Changes are compared and undone as text,
  // so a file that text can't represent exactly is refused here instead of being damaged later.
  readText(root: string, file: string): string | null {
    const abs = projectPath(root, file);
    const stat = fs.statSync(abs, { throwIfNoEntry: false });
    if (!stat) return null;
    if (!stat.isFile()) throw new Error(file + ' is a folder. Choose a file.');
    const bytes = fs.readFileSync(abs);
    const text = bytes.toString('utf8');
    if (bytes.includes(0) || !Buffer.from(text).equals(bytes)) {
      throw new Error(file + ' is not a plain text file, so it can only be changed with a command.');
    }
    return text;
  }

  createChange(root: string,
    change: Pick<DiffProposal, 'filePath' | 'newPath' | 'originalContent' | 'newContent'>,
    about: Pick<DiffProposal, 'proposedBy' | 'roomId' | 'explanation'>): DiffProposal {
    const filePath = this.relativePath(root, change.filePath);
    const newPath = change.newPath && this.relativePath(root, change.newPath);
    const { originalContent, newContent } = change;
    const { proposedBy, roomId, explanation } = about;
    const patch = createTwoFilesPatch('a/' + filePath, 'b/' + (newPath || filePath), originalContent ?? '', newContent ?? '',
      originalContent === null ? 'new file' : 'original', newContent === null ? 'deleted' : 'proposed');
    return {
      id: crypto.randomUUID(),
      roomId, filePath, ...(newPath && { newPath }), proposedBy, explanation, originalContent, newContent,
      workspaceRoot: fs.realpathSync(root),
      sourceFolder: root,
      unifiedDiff: newPath ? 'rename from ' + filePath + '\nrename to ' + newPath + '\n' + patch : patch,
      status: 'pending',
      createdAt: Date.now(),
    };
  }

  applyProposal(
    workspaceRoot: string,
    proposal: DiffProposal,
    readOnly = false
  ): DiffProposal {
    if (readOnly) {
      throw new Error('Workspace is locked in Read-Only mode. Unlock it to write files.');
    }
    if (proposal.status !== 'pending') throw new Error('Only pending edits can be applied.');
    this.replaceVersion(workspaceRoot, proposal, { path: proposal.filePath, content: proposal.originalContent },
      { path: currentPath(proposal), content: proposal.newContent });
    return { ...proposal, status: 'applied', appliedAt: Date.now(),
      verification: { status: 'untested', timestamp: Date.now() } };
  }

  revertProposal(workspaceRoot: string, proposal: DiffProposal, readOnly = false): DiffProposal {
    if (readOnly) throw new Error('Workspace is locked in Read-Only mode.');
    if (proposal.status !== 'applied') throw new Error('Only applied edits can be reverted.');
    this.replaceVersion(workspaceRoot, proposal, { path: currentPath(proposal), content: proposal.newContent },
      { path: proposal.filePath, content: proposal.originalContent });
    return { ...proposal, status: 'reverted', verification: undefined };
  }

  private proposalPath(root: string, proposal: DiffProposal, file = proposal.filePath): string {
    if (fs.realpathSync(root) !== proposal.workspaceRoot) {
      throw new Error('This proposal belongs to another workspace. Reopen the original folder or request a new diff.');
    }
    const abs = resolveSafePath(root, file);
    let parent = abs;
    while (!fs.existsSync(parent)) parent = path.dirname(parent);
    resolveSafePath(proposal.workspaceRoot, fs.realpathSync(parent));
    return abs;
  }

  matchesAppliedVersion(root: string, proposal: DiffProposal): boolean {
    try {
      if (proposal.status !== 'applied') return false;
      const file = this.proposalPath(root, proposal, currentPath(proposal));
      if (proposal.newPath) {
        const old = this.proposalPath(root, proposal);
        if (fs.existsSync(old) && !sameFile(old, file)) return false;
      }
      return hasContent(file, proposal.newContent);
    } catch {
      return false;
    }
  }

  refreshProposal(root: string, proposal: DiffProposal): DiffProposal {
    this.proposalPath(root, proposal);
    if (proposal.status !== 'pending') throw new Error('Only pending proposals can be refreshed.');
    const current = this.readText(root, proposal.filePath);
    if (current === null && (proposal.newContent === null || proposal.newPath)) {
      throw new Error('This file no longer exists. Reject the change or ask for a new one.');
    }
    // Carry over what the file gained since then, so applying this doesn't undo it.
    let { newContent } = proposal;
    const { originalContent } = proposal;
    if (current !== null && originalContent !== null && newContent !== null && current !== originalContent) {
      const merged = newContent === originalContent ? current
        : applyPatch(current, createTwoFilesPatch('a', 'b', originalContent, newContent));
      if (merged !== false) newContent = merged;
    }
    const merged = newContent !== proposal.newContent;
    const fresh = this.createChange(root, { filePath: proposal.filePath, newPath: proposal.newPath, originalContent: current, newContent }, proposal);
    return { ...fresh, id: proposal.id, reviewNote: merged
      ? 'The file changed, so this was combined with the newer version. Check the diff before applying.'
      : 'Base changed. Inspect the refreshed diff before applying.' };
  }

  private replaceVersion(root: string, proposal: DiffProposal, from: FileVersion, to: FileVersion) {
    const file = this.proposalPath(root, proposal, from.path);
    const target = this.proposalPath(root, proposal, to.path);
    const check = () => {
      if (!hasContent(file, from.content)) {
        throw new Error('File changed since the diff was prepared. Your file was kept. Refresh the diff or request a new edit.');
      }
    };
    check();
    if (to.content === null) return fs.unlinkSync(file);
    const moving = file !== target;
    // Changing only upper or lower case finds the same file under both names on Windows and macOS.
    const recase = moving && sameFile(file, target);
    if (moving && !recase && fs.existsSync(target)) {
      throw new Error('There is already a file at ' + to.path + '. Both files were kept.');
    }
    fs.mkdirSync(path.dirname(target), { recursive: true });
    const tmp = path.join(path.dirname(target), '.agent-' + crypto.randomUUID() + '.tmp');
    try {
      fs.writeFileSync(tmp, to.content, { flag: 'wx', mode: from.content === null ? 0o666 : fs.statSync(file).mode });
      check();
      if (recase) {
        fs.renameSync(tmp, file);
        fs.renameSync(file, target);
      } else if (moving) {
        fs.copyFileSync(tmp, target, fs.constants.COPYFILE_EXCL);
        try {
          check();
          fs.unlinkSync(file);
        } catch (error) {
          fs.unlinkSync(target);
          throw error;
        }
      } else if (from.content === null) fs.copyFileSync(tmp, file, fs.constants.COPYFILE_EXCL);
      else fs.renameSync(tmp, file);
    } finally {
      if (fs.existsSync(tmp)) fs.unlinkSync(tmp);
    }
  }

  exportMemoryToWorkspace(
    workspaceRoot: string,
    memory: MemoryState,
    readOnly = false
  ): string {
    if (readOnly) {
      throw new Error('Workspace is locked in Read-Only mode. Cannot write TASK_STATE.md.');
    }
    const relPath = '.ai-agent-room/TASK_STATE.md';
    const abs = resolveSafePath(workspaceRoot, relPath);
    fs.mkdirSync(path.dirname(abs), { recursive: true });

    const lines = [
      '# AI Agent Room — Shared Task State',
      '',
      `Updated: ${new Date(memory.updatedAt).toISOString()}`,
      '',
      '## Goal',
      memory.goal || '_No goal recorded yet._',
      '',
      '## Pinned Architectural Invariants',
      ...(memory.invariants.length ? memory.invariants.map((inv) => `- ${inv}`) : ['- None']),
      '',
      '## Decisions',
      ...(memory.decisions.length ? memory.decisions.map((d) => `- ${d}`) : ['- None yet']),
      '',
      '## Dead-Ends Already Tried (Do Not Repeat)',
      ...(memory.deadEnds.length ? memory.deadEnds.map((de) => `- ${de}`) : ['- None']),
      '',
      '## Files Changed',
      ...(memory.filesChanged.length ? memory.filesChanged.map((f) => `- \`${f}\``) : ['- None yet']),
      '',
      '## Known Blockers',
      ...(memory.blockers.length ? memory.blockers.map((b) => `- ${b}`) : ['- None']),
      '',
      '## Rolling Context Brief',
      memory.rollingBrief || '_Not compacted yet._',
      '',
      '## Notes',
      memory.notes || '_No notes._',
      '',
    ];
    fs.writeFileSync(abs, lines.join('\n'), 'utf8');
    return relPath;
  }
}
