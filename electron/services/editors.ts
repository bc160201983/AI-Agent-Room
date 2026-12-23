import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { commandLine, resolveBinaryPath } from '../providers/cliAdapters';

export interface EditorInfo { id: string; name: string }

// Editors that open a folder, or a file at a line, from their command.
const EDITORS: Array<EditorInfo & { command: string; at: (file: string, line: number) => string[] }> = [
  { id: 'code', name: 'VS Code', command: 'code', at: (file, line) => ['-g', file + ':' + line] },
  { id: 'cursor', name: 'Cursor', command: 'cursor', at: (file, line) => ['-g', file + ':' + line] },
  { id: 'windsurf', name: 'Windsurf', command: 'windsurf', at: (file, line) => ['-g', file + ':' + line] },
  { id: 'code-insiders', name: 'VS Code Insiders', command: 'code-insiders', at: (file, line) => ['-g', file + ':' + line] },
  { id: 'zed', name: 'Zed', command: 'zed', at: (file, line) => [file + ':' + line] },
];

let found: { at: number; list: Array<EditorInfo & { path: string }> } | undefined;

export async function findEditors(fresh = false) {
  if (!fresh && found && Date.now() - found.at < 60_000) return found.list;
  const paths = await Promise.all(EDITORS.map(editor => resolveBinaryPath(editor.command)));
  found = { at: Date.now(), list: EDITORS.flatMap((editor, i) => paths[i] ? [{ id: editor.id, name: editor.name, path: paths[i]! }] : []) };
  return found.list;
}

// A path inside the project, or an error. Agents and pages never choose what opens.
export function insideProject(root: string, relative = '') {
  const base = path.resolve(root);
  const target = path.resolve(base, relative);
  const rest = path.relative(base, target);
  if (rest.startsWith('..') || path.isAbsolute(rest)) throw new Error('That file is outside the open project.');
  if (!fs.existsSync(target)) throw new Error('That file no longer exists.');
  return target;
}

export async function openInEditor(preferred: string | undefined, target: string, line?: number) {
  const list = await findEditors();
  const editor = list.find(e => e.id === preferred) ?? list[0];
  if (!editor) return undefined;
  const info = EDITORS.find(e => e.id === editor.id)!;
  const file = fs.statSync(target).isFile();
  const args = file && line ? info.at(target, line) : [target];
  const run = commandLine(editor.path, args);
  const child = spawn(run.command, run.args, { detached: true, stdio: 'ignore', windowsHide: true, windowsVerbatimArguments: run.verbatim });
  child.on('error', () => undefined);
  child.unref();
  return editor.name;
}
