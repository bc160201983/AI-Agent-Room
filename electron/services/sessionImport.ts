import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import type { ProviderId, RoomMessage } from '../../shared/types';

export type SessionSource = 'claude' | 'codex';

export interface SessionSummary {
  source: SessionSource;
  // The file, relative to the agent's session folder.
  file: string;
  title: string;
  folder?: string;
  updatedAt: number;
  size: number;
}

export interface ImportedSession {
  title: string;
  folder?: string;
  messages: RoomMessage[];
  // Tool calls, tool output and instructions the agent added, which are not imported.
  skipped: number;
}

const HEAD_BYTES = 256 * 1024;
const MAX_FILE = 64 * 1024 * 1024;
const MAX_MESSAGES = 600;
const MAX_TEXT = 40_000;

export interface ImportDeps { home: string; env: Record<string, string | undefined> }

// Text the agents add to a conversation themselves, not something the person wrote.
const CLAUDE_NOISE = /^\s*(<command-(name|message|args)>|<local-command-std(out|err)>|Caveat: The messages below|\[Request interrupted)/;
const CODEX_NOISE = /^\s*(<environment_context>|<user_instructions>|<permissions instructions>|<INSTRUCTIONS>|# AGENTS\.md instructions|<user_shell_command>|<turn_aborted>)/;

function text(content: unknown, types: string[]): string {
  if (typeof content === 'string') return content;
  if (!Array.isArray(content)) return '';
  return content.filter(part => part && types.includes(part.type) && typeof part.text === 'string').map(part => part.text).join('\n\n');
}
const clean = (value: string) => value.replace(/<system-reminder>[\s\S]*?<\/system-reminder>/g, '').trim();
const titleOf = (value: string) => clean(value).replace(/\s+/g, ' ').slice(0, 90) || 'Untitled session';
const time = (value: unknown) => {
  const parsed = typeof value === 'string' ? Date.parse(value) : typeof value === 'number' ? value : NaN;
  return Number.isNaN(parsed) ? undefined : parsed;
};

function lines(data: string) {
  const parsed: Array<Record<string, any>> = [];
  for (const line of data.split('\n')) {
    if (!line.trim()) continue;
    try { parsed.push(JSON.parse(line)); } catch { /* A line cut off at the end of a read. */ }
  }
  return parsed;
}

type Turn = { role: 'user' | 'assistant'; content: string; at?: number };

function claudeTurns(entries: Array<Record<string, any>>) {
  const turns: Turn[] = [];
  let skipped = 0, folder: string | undefined, summary: string | undefined;
  for (const entry of entries) {
    if (entry.type === 'summary' && typeof entry.summary === 'string') summary ??= entry.summary;
    if (entry.type === 'custom-title' && typeof entry.customTitle === 'string') summary = entry.customTitle;
    if (typeof entry.cwd === 'string') folder ??= entry.cwd;
    if (entry.type !== 'user' && entry.type !== 'assistant') continue;
    if (entry.isSidechain || entry.isMeta || entry.isCompactSummary) { skipped++; continue; }
    const role = entry.message?.role === 'assistant' ? 'assistant' : 'user';
    const content = clean(text(entry.message?.content, ['text']));
    if (!content || (role === 'user' && CLAUDE_NOISE.test(content))) { skipped++; continue; }
    const last = turns.at(-1);
    // Claude Code writes each part of a reply on its own line.
    if (last && last.role === 'assistant' && role === 'assistant') last.content += '\n\n' + content;
    else turns.push({ role, content, at: time(entry.timestamp) });
  }
  return { turns, skipped, folder, title: summary ?? titleOf(turns.find(t => t.role === 'user')?.content ?? '') };
}

function codexTurns(entries: Array<Record<string, any>>) {
  const turns: Turn[] = [];
  let skipped = 0, folder: string | undefined;
  for (const entry of entries) {
    const item = entry.payload && typeof entry.type === 'string' ? entry.payload : entry;
    if (entry.type === 'session_meta' && typeof item.cwd === 'string') folder ??= item.cwd;
    if (entry.type === 'turn_context' && typeof item.cwd === 'string') folder ??= item.cwd;
    if (item.type !== 'message') {
      if (entry.type === 'response_item') skipped++;
      continue;
    }
    if (item.role !== 'user' && item.role !== 'assistant') { skipped++; continue; }
    const content = clean(text(item.content, ['input_text', 'output_text', 'text']));
    if (!content || (item.role === 'user' && CODEX_NOISE.test(content))) { skipped++; continue; }
    turns.push({ role: item.role, content, at: time(entry.timestamp) });
  }
  return { turns, skipped, folder, title: titleOf(turns.find(t => t.role === 'user')?.content ?? '') };
}

// Finds and reads past Claude Code and Codex sessions. Only runs when you ask, and only reads their own session folders.
export class SessionImporter {
  private readonly deps: ImportDeps;
  constructor(deps: Partial<ImportDeps> = {}) {
    this.deps = { home: os.homedir(), env: process.env, ...deps };
  }

  root(source: SessionSource) {
    const { home, env } = this.deps;
    return source === 'claude' ? path.join(env.CLAUDE_CONFIG_DIR || path.join(home, '.claude'), 'projects')
      : path.join(env.CODEX_HOME || path.join(home, '.codex'), 'sessions');
  }

  private files(source: SessionSource) {
    const root = this.root(source);
    const found: string[] = [];
    const walk = (dir: string, depth: number) => {
      let names: fs.Dirent[];
      try { names = fs.readdirSync(dir, { withFileTypes: true }); } catch { return; }
      for (const entry of names) {
        const full = path.join(dir, entry.name);
        // Claude Code keeps one folder per project. Codex sorts sessions by year, month and day.
        if (entry.isDirectory() && depth < (source === 'claude' ? 1 : 3)) walk(full, depth + 1);
        else if (entry.isFile() && entry.name.endsWith('.jsonl') && (source === 'claude' ? depth === 1 : entry.name.startsWith('rollout-'))) found.push(full);
      }
    };
    walk(root, 0);
    return found;
  }

  list(source: SessionSource, limit = 40): SessionSummary[] {
    const root = this.root(source);
    return this.files(source).map(file => ({ file, stat: fs.statSync(file) }))
      .sort((a, b) => b.stat.mtimeMs - a.stat.mtimeMs).slice(0, limit).flatMap(({ file, stat }) => {
        const head = Buffer.alloc(Math.min(HEAD_BYTES, stat.size));
        const handle = fs.openSync(file, 'r');
        try { fs.readSync(handle, head, 0, head.length, 0); } finally { fs.closeSync(handle); }
        const read = (source === 'claude' ? claudeTurns : codexTurns)(lines(head.toString('utf8')));
        if (!read.turns.length) return [];
        return [{ source, file: path.relative(root, file), title: read.title, folder: read.folder, updatedAt: stat.mtimeMs, size: stat.size }];
      });
  }

  read(source: SessionSource, relative: string): ImportedSession {
    const root = path.resolve(this.root(source));
    const file = path.resolve(root, relative);
    const rest = path.relative(root, file);
    if (!relative || rest.startsWith('..') || path.isAbsolute(rest) || !file.endsWith('.jsonl')) throw new Error('That session is not in the agent’s session folder.');
    if (!fs.existsSync(file)) throw new Error('That session no longer exists.');
    if (fs.statSync(file).size > MAX_FILE) throw new Error('That session is too large to import.');
    const read = (source === 'claude' ? claudeTurns : codexTurns)(lines(fs.readFileSync(file, 'utf8')));
    if (!read.turns.length) throw new Error('That session has no messages the app can import.');
    const provider: ProviderId = source === 'claude' ? 'claude' : 'chatgpt';
    const kept = read.turns.slice(-MAX_MESSAGES);
    const now = Date.now();
    return {
      title: read.title, folder: read.folder,
      skipped: read.skipped + read.turns.length - kept.length,
      messages: kept.map((turn, index) => ({
        id: crypto.randomUUID(), role: turn.role, timestamp: turn.at ?? now - (kept.length - index),
        content: turn.content.length > MAX_TEXT ? turn.content.slice(0, MAX_TEXT) + '\n\n[Shortened on import]' : turn.content,
        ...(turn.role === 'assistant' && { providerId: provider }),
      })),
    };
  }
}
