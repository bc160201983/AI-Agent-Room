import { execFile } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import type { GitInfo } from '../../shared/types';

interface Result { code: number; stdout: string; stderr: string }

// Folders a project installs into and Git ignores. A task's copy links to the real ones,
// so its check can run without installing everything again.
const DEPENDENCY_FOLDERS = ['node_modules', '.venv', 'venv'];
// Used only when the repository has no name and email of its own.
const FALLBACK_IDENTITY = ['-c', 'user.name=AI Agent Room', '-c', 'user.email=agent-room@localhost'];

export class GitError extends Error {}

// Runs git directly, never through a shell, so names and paths are never read as commands.
export class GitService {
  constructor(private readonly bin = 'git') {}

  private run(cwd: string, args: string[], timeoutMs = 60_000, signal?: AbortSignal): Promise<Result> {
    return new Promise(resolve => {
      execFile(this.bin, args, {
        cwd, timeout: timeoutMs, windowsHide: true, maxBuffer: 8 * 1024 * 1024, signal,
        // Git can't ask for a password here. Without this it would wait for an answer that never comes.
        env: { ...process.env, GIT_TERMINAL_PROMPT: '0', LC_ALL: 'C' },
      }, (error, stdout, stderr) => {
        const code = error ? (typeof (error as { code?: unknown }).code === 'number' ? (error as { code: number }).code : 1) : 0;
        resolve({ code, stdout: String(stdout), stderr: String(stderr) || (error && code !== 0 && !stderr ? error.message : '') });
      });
    });
  }

  private async must(cwd: string, args: string[], what: string, timeoutMs?: number, signal?: AbortSignal) {
    const result = await this.run(cwd, args, timeoutMs, signal);
    if (result.code !== 0) throw new GitError(what + ': ' + (result.stderr || result.stdout).trim().split('\n').slice(-3).join(' '));
    return result.stdout.trim();
  }

  async info(folder: string): Promise<GitInfo> {
    if (!folder || !fs.existsSync(folder)) return { repo: false };
    const top = await this.run(folder, ['rev-parse', '--show-toplevel']);
    if (top.code !== 0) return { repo: false };
    const [branch, origin, status, head] = await Promise.all([
      this.run(folder, ['symbolic-ref', '--quiet', '--short', 'HEAD']),
      this.run(folder, ['remote', 'get-url', 'origin']),
      this.run(folder, ['status', '--porcelain', '--untracked-files=normal']),
      this.run(folder, ['rev-parse', '--verify', '--quiet', 'HEAD']),
    ]);
    return {
      repo: true,
      root: path.resolve(top.stdout.trim()),
      branch: branch.code === 0 ? branch.stdout.trim() : undefined,
      origin: origin.code === 0 ? origin.stdout.trim() : undefined,
      dirty: status.stdout.trim().length > 0,
      commits: head.code === 0,
    };
  }

  async branchExists(folder: string, name: string) {
    return (await this.run(folder, ['rev-parse', '--verify', '--quiet', 'refs/heads/' + name])).code === 0;
  }

  // Makes a new branch from where the folder is, and works on it. Changes not yet committed come along.
  async startBranch(folder: string, name: string) {
    if (await this.branchExists(folder, name)) throw new GitError('A branch named ' + name + ' already exists. Choose another name.');
    await this.must(folder, ['switch', '-c', name], 'Could not make the branch');
  }

  async switchTo(folder: string, name: string) {
    await this.must(folder, ['switch', name], 'Could not switch to ' + name);
  }

  // Publishes the branch to GitHub, or wherever origin points.
  async push(folder: string, name: string, signal?: AbortSignal) {
    await this.must(folder, ['push', '--set-upstream', 'origin', name], 'Could not push to GitHub', 180_000, signal);
  }

  private async identity(cwd: string) {
    const email = await this.run(cwd, ['config', 'user.email']);
    return email.code === 0 && email.stdout.trim() ? [] : FALLBACK_IDENTITY;
  }

  // A separate copy of the project on its own branch, made from the folder's latest commit.
  async addCopy(folder: string, dir: string, branch: string) {
    fs.mkdirSync(path.dirname(dir), { recursive: true });
    await this.must(folder, ['worktree', 'add', '-b', branch, dir, 'HEAD'], 'Could not make a copy for the task');
    for (const name of DEPENDENCY_FOLDERS) {
      const real = path.join(folder, name), link = path.join(dir, name);
      if (!fs.existsSync(real) || fs.existsSync(link)) continue;
      // Only folders Git ignores, so a link is never committed.
      if ((await this.run(folder, ['check-ignore', '-q', name])).code !== 0) continue;
      try { fs.symlinkSync(real, link, process.platform === 'win32' ? 'junction' : 'dir'); } catch { /* The check runs without it. */ }
    }
  }

  // Commits everything the agent changed in its copy. Returns false when nothing changed.
  async commitAll(dir: string, message: string) {
    await this.must(dir, ['add', '--all'], 'Could not record the changes');
    if ((await this.run(dir, ['diff', '--cached', '--quiet'])).code === 0) return false;
    await this.must(dir, [...await this.identity(dir), 'commit', '--no-verify', '-m', message], 'Could not commit the changes');
    return true;
  }

  // Brings a task's branch into the folder's branch. On a clash, the folder is left as it was.
  async merge(folder: string, branch: string, expected: string | undefined, message: string): Promise<{ merged: true } | { merged: false; reason: string; files: string[] }> {
    const now = await this.run(folder, ['symbolic-ref', '--quiet', '--short', 'HEAD']);
    const current = now.code === 0 ? now.stdout.trim() : '';
    if (expected && current !== expected) return { merged: false, files: [], reason: 'The folder is on ' + (current || 'a detached commit') + ' now, not ' + expected + '.' };
    const result = await this.run(folder, [...await this.identity(folder), 'merge', '--no-ff', '--no-edit', '-m', message, branch]);
    if (result.code === 0) return { merged: true };
    const files = (await this.run(folder, ['diff', '--name-only', '--diff-filter=U'])).stdout.split('\n').map(f => f.trim()).filter(Boolean);
    await this.run(folder, ['merge', '--abort']);
    const reason = files.length ? 'It clashes with work that went in first, in ' + files.slice(0, 8).join(', ') + '.'
      : (result.stderr || result.stdout).trim().split('\n').slice(-3).join(' ');
    return { merged: false, files, reason };
  }

  // Removes a task's copy and its branch. Links are removed first, so the real folders they point to stay.
  async removeCopy(folder: string, dir: string, branch: string) {
    for (const name of DEPENDENCY_FOLDERS) {
      const link = path.join(dir, name);
      try { if (fs.lstatSync(link).isSymbolicLink()) fs.unlinkSync(link); } catch { /* Not there. */ }
    }
    await this.run(folder, ['worktree', 'remove', '--force', dir]);
    // A file another program still has open can stop Git. Links were removed above, so nothing outside the copy goes.
    if (fs.existsSync(dir)) try { fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3 }); } catch { /* Removed next time. */ }
    await this.run(folder, ['worktree', 'prune']);
    await this.run(folder, ['branch', '-D', branch]);
  }
}
