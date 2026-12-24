import fs from 'node:fs';
import { isPrivateName } from '../../shared/attachments';
export { isPrivateName } from '../../shared/attachments';
import path from 'node:path';
import { StringDecoder } from 'node:string_decoder';
import type { SearchMatch, SearchResult } from '../../shared/types';

const IGNORED_EXACT_DIRS = new Set([
  '.git',
  '.cache',
  'coverage',
  '.gradle',
  '.pytest_cache',
  '.nuxt',
  '.hg',
  '.svn',
  '.vs',
  '.idea',
  'node_modules',
  'dist',
  'dist-electron',
  '.next',
  'build',
  'out',
  'obj',
  'x64',
  'Debug',
  'Release',
  'target',
  '.turbo',
  '__pycache__',
  '.venv',
  'shader-corpus',
  'logs',
]);

const IGNORED_DIR_PATTERNS = [
  /^target-/i,
  /^wt-/i,
  /^scratch-/i,
  /^pkg-/i,
  /-build(-|$)/i,
  /-captures$/i,
  /-logs$/i,
  /-scratch$/i,
  /^cmake-build-/i,
  /\.git$/i,
];

const BINARY_EXTENSIONS = new Set([
  '.exe',
  '.woff',
  '.woff2',
  '.ttf',
  '.db',
  '.sqlite',
  '.apk',
  '.class',
  '.jar',
  '.wav',
  '.ogg',
  '.flac',
  '.mpg',
  '.mkv',
  '.mov',
  '.glb',
  '.fbx',
  '.psd',
  '.dll',
  '.so',
  '.dylib',
  '.pdb',
  '.obj',
  '.o',
  '.a',
  '.lib',
  '.bin',
  '.pkg',
  '.png',
  '.jpg',
  '.jpeg',
  '.gif',
  '.webp',
  '.ico',
  '.zip',
  '.tar',
  '.gz',
  '.7z',
  '.wasm',
  '.mp4',
  '.mp3',
  '.pdf',
  '.lock',
]);

export function isIgnoredDirectoryName(name: string): boolean {
  if (IGNORED_EXACT_DIRS.has(name)) return true;
  return IGNORED_DIR_PATTERNS.some((re) => re.test(name));
}

export function resolveSafePath(workspaceRoot: string, targetPath: string): string {
  const rootResolved = path.resolve(workspaceRoot);
  const cleaned = targetPath.replace(/^[/\\]+/, '');
  const candidate = path.isAbsolute(targetPath)
    ? path.resolve(targetPath)
    : path.resolve(rootResolved, cleaned);

  const relative = path.relative(rootResolved, candidate);
  if (relative === '..' || relative.startsWith('..' + path.sep) || path.isAbsolute(relative)) {
    throw new Error(`Path "${targetPath}" escapes workspace root.`);
  }
  return candidate;
}

export function toRelativeWorkspacePath(workspaceRoot: string, absolutePath: string): string {
  return path.relative(path.resolve(workspaceRoot), absolutePath).replace(/\\/g, '/');
}

export function projectPath(root: string, relative: string) {
  const absolute = resolveSafePath(root, relative);
  const parts = path.relative(path.resolve(root), absolute).split(path.sep).filter(Boolean);
  let current = path.resolve(root);
  for (const part of parts) {
    if (isPrivateName(part)) throw new Error('Private project files are excluded.');
    current = path.join(current, part);
    const stat = fs.lstatSync(current, {throwIfNoEntry: false});
    if (stat?.isSymbolicLink()) throw new Error('Project links are excluded.');
    if (!stat) break;
  }
  return absolute;
}

export interface ProjectPageOptions {
  directory?: string;
  recursive?: boolean;
  offset?: number;
  filter?: string;
}

export interface SearchOptions {
  directory?: string;
  maxMatches?: number;
  offset?: number;
  cursor?: string;
  timeLimitMs?: number;
}

export interface ProjectPage {
  paths: string[];
  files: { path: string; text: string; truncated: boolean }[];
  nextOffset?: number;
  partial: boolean;
}

export function pageOffset(value: unknown) {
  return typeof value === 'number' && Number.isSafeInteger(value) && value > 0 ? value : 0;
}

const pictureEndings = ['.png', '.jpg', '.jpeg', '.webp'];

// Breadth first, with stable ordering so an offset can resume even in wide and deep repositories.
function* entries(root: string, options: ProjectPageOptions, status: {partial: boolean}) {
  const dirs = [projectPath(root, options.directory || '')];
  const filter = options.filter?.toLowerCase();
  for (let i = 0; i < dirs.length; i++) {
    const dir = dirs[i];
    let names: fs.Dirent[];
    try { names = fs.readdirSync(dir, { withFileTypes: true }); }
    catch { status.partial = true; continue; }
    names.sort((a, b) => Number(b.isDirectory()) - Number(a.isDirectory()) || a.name.localeCompare(b.name));
    for (const item of names) {
      if (isPrivateName(item.name) || item.isSymbolicLink()) continue;
      const absolute = path.join(dir, item.name);
      const directory = item.isDirectory();
      if (directory) {
        if (isIgnoredDirectoryName(item.name)) continue;
        if (options.recursive) dirs.push(absolute);
      } else {
        const ending = path.extname(item.name).toLowerCase();
        // Pictures are listed only when they are asked for by their ending, because a project can have thousands.
        const wanted = pictureEndings.includes(ending) && !!filter?.endsWith(ending);
        if (!item.isFile() || (BINARY_EXTENSIONS.has(ending) && !wanted)) continue;
      }
      const relative = toRelativeWorkspacePath(root, absolute) + (directory ? '/' : '');
      if (!filter || relative.toLowerCase().includes(filter)) yield {absolute, relative, directory};
    }
  }
}

export function projectPage(root: string, options: ProjectPageOptions, includeText = false): ProjectPage {
  const result: ProjectPage = {paths: [], files: [], partial: false};
  const offset = pageOffset(options.offset);
  let position = 0, remaining = includeText ? 16000 : 8500;
  for (const item of entries(root, options, result)) {
    if (includeText && item.directory) continue;
    if (position++ < offset) continue;
    const cost = item.relative.length + 10;
    if (result.paths.length && (result.paths.length >= (includeText ? 60 : 300) || remaining < cost + (includeText ? 512 : 0))) {
      result.nextOffset = position - 1;
      break;
    }
    if (includeText) {
      let fd: number | undefined;
      try {
        fd = fs.openSync(item.absolute, 'r');
        const size = fs.fstatSync(fd).size;
        if (result.files.length && size > remaining - cost) {
          result.nextOffset = position - 1;
          break;
        }
        const bytes = Buffer.alloc(Math.min(size, Math.max(1, remaining - cost)));
        const n = fs.readSync(fd, bytes, 0, bytes.length, 0);
        if (bytes.includes(0)) continue;
        const text = size > n ? new StringDecoder('utf8').write(bytes.subarray(0, n)) : bytes.toString('utf8', 0, n);
        result.files.push({path: item.relative, text, truncated: size > n});
        remaining -= n;
      } catch { result.partial = true; continue; }
      finally { if (fd !== undefined) fs.closeSync(fd); }
    }
    result.paths.push(item.relative);
    remaining -= cost;
  }
  return result;
}

// Search source and documentation before bulk logs and traces. All files remain
// reachable using the same stable traversal when a search continues.
function* searchFiles(root: string, directory: string | undefined, status: {partial: boolean}) {
  const deferred = [];
  for (const item of entries(root, {directory, recursive: true}, status)) {
    if (item.directory) continue;
    if (/\.(log|trace|csv|tsv|jsonl|ndjson|dump|out)$/i.test(item.relative)) deferred.push(item);
    else yield item;
  }
  yield* deferred;
}

// Only numeric positions cross the worker boundary. A cursor never supplies a
// filesystem path. Each page goes through the ordinary project exclusions.
function searchPosition(cursor?: string) {
  if (!cursor) return {file:0, byte:0, line:1, matched:false, skip:0};
  const parts = cursor.split('.').map(Number);
  if (!/^\d+\.\d+\.\d+\.[01]\.\d+$/.test(cursor) || !parts.every(Number.isSafeInteger) || parts[2] < 1)
    throw new Error('Invalid search cursor. Start the search again.');
  const [file, byte, line, matched, skip] = parts;
  return {file, byte, line, matched: !!matched, skip};
}

export type SearchProgress = {files: number; matches: number};

export function projectSearch(root: string, query: string, options: SearchOptions = {},
  progress?: (value: SearchProgress) => void): SearchResult {
  const needle = query.trim().toLowerCase();
  const matches: SearchMatch[] = [];
  if (!needle) return {matches, truncated: false};
  const limit = Math.min(60, Math.max(1, options.maxMatches ?? 35));
  const from = searchPosition(options.cursor);
  let skip = from.skip + pageOffset(options.offset);
  const status = {partial: false};
  const block = Buffer.alloc(64 * 1024);
  const started = Date.now();
  const deadline = started + (options.timeLimitMs ?? Infinity);
  let reportAt = started + 500;
  let file = -1;
  let scanned = false;
  for (const item of searchFiles(root, options.directory, status)) {
    if (++file < from.file) continue;
    const continuing = file === from.file;
    let byte = continuing ? from.byte : 0;
    let line = continuing ? from.line : 1;
    let matched = continuing && from.matched;
    let carry = '';
    let fd: number | undefined;
    try {
      const decoder = new StringDecoder('utf8');
      while (true) {
        const now = Date.now();
        if (scanned && now >= deadline) {
          return {matches, truncated:true, nextCursor:[file,byte,line,Number(matched),skip].join('.')};
        }
        if (progress && now >= reportAt) {
          progress({files:file - from.file + 1, matches:matches.length});
          reportAt = now + 500;
        }
        if (fd === undefined) {
          fd = fs.openSync(item.absolute, 'r');
          if (byte) {
            // Rebuild the boundary without putting project text in the cursor.
            const overlap = Buffer.alloc(Math.min(byte, Math.max(180,needle.length) * 4 + 3));
            const n = fs.readSync(fd, overlap, 0, overlap.length, byte - overlap.length);
            const preceding = decoder.write(overlap.subarray(0,n));
            carry = preceding.slice(preceding.lastIndexOf('\n') + 1);
          }
        }
        const count = fs.readSync(fd, block, 0, block.length, byte);
        scanned = true;
        const part = block.subarray(0,count);
        if (!count || part.includes(0)) break;
        const text = carry + decoder.write(part);
        const lower = text.toLowerCase();
        // Only split and allocate individual lines on blocks containing a hit.
        if (lower.includes(needle)) {
          const lines = text.split('\n');
          const firstLine = line;
          const firstMatched = matched;
          const before = matches.length;
          const initialSkip = skip;
          for (let i = 0; i < lines.length; i++) {
            if (i > 0) { line++; matched = false; }
            if (matched) continue;
            const index = lines[i].toLowerCase().indexOf(needle);
            if (index < 0) continue;
            matched = true;
            if (skip) { skip--; continue; }
            if (matches.length >= limit) {
              if (!options.cursor) return {matches, truncated:true, nextOffset:pageOffset(options.offset) + matches.length};
              // Revisit only this block, skipping the hits already returned.
              const cursor = [file,byte,firstLine,Number(firstMatched),initialSkip + matches.length - before].join('.');
              return {matches, truncated:true, nextCursor:cursor};
            }
            const start = Math.max(0,index - 75);
            matches.push({filePath:item.relative, line, preview:lines[i].slice(start,start + 180).trim()});
          }
        } else {
          for (let nl = text.indexOf('\n'); nl >= 0; nl = text.indexOf('\n',nl + 1)) {
            line++;
            matched = false;
          }
        }
        carry = text.slice(Math.max(text.lastIndexOf('\n') + 1, text.length - Math.max(needle.length,180)));
        byte += count;
        if (count < block.length) break;
      }
    } catch { status.partial = true; }
    finally { if (fd !== undefined) fs.closeSync(fd); }
  }
  return {matches, truncated: status.partial};
}
