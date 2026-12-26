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

const isThere = (file: string) => { try { return !!fs.lstatSync(file); } catch { return false; } };
const isLink = (file: string) => { try { return fs.lstatSync(file).isSymbolicLink(); } catch { return false; } };
const link = (real: string, at: string) => fs.symlinkSync(real, at, process.platform === 'win32' && fs.statSync(real).isDirectory() ? 'junction' : undefined);
// The whole folder is one link, or it holds links that linkPackages made.
const isLinked = (folder: string) => isLink(folder) || isThere(path.join(folder, LINKED));
// Marks a folder whose entries are links, so only those are ever removed.
const LINKED = '.agent-room-links';

// Lets a copy use the packages the project installed. In a workspace, some entries are links to the project's own
// packages. Those must lead to the copy's versions, or a check there would test the original code.
function linkPackages(real: string, at: string, realTop: string, copyTop: string) {
  const own = new Map<string, string>();
  const top = fs.realpathSync(realTop), installed = fs.realpathSync(real);
  const names = path.basename(real) !== 'node_modules' ? [] : fs.readdirSync(real).flatMap(name =>
    name.startsWith('@') && !isLink(path.join(real, name)) ? fs.readdirSync(path.join(real, name)).map(inner => name + '/' + inner) : [name]);
  for (const name of names) {
    if (!isLink(path.join(real, name))) continue;
    let target: string;
    try { target = fs.realpathSync(path.join(real, name)); } catch { continue; }
    const within = path.relative(top, target);
    if (!within.startsWith('..') && !path.isAbsolute(within) && path.relative(installed, target).startsWith('..')) own.set(name, path.join(copyTop, within));
  }
  if (!own.size) return link(real, at);
  fs.mkdirSync(at);
  fs.writeFileSync(path.join(at, LINKED), '');
  for (const name of names) {
    if (name.includes('/')) fs.mkdirSync(path.join(at, path.dirname(name)), { recursive: true });
    const target = own.get(name) ?? path.join(real, name);
    // Files need extra rights to link on Windows, and nothing loads the few that are here.
    if (fs.existsSync(target) && (process.platform !== 'win32' || fs.statSync(target).isDirectory())) link(target, path.join(at, name));
  }
}

// Removes what linkPackages made. False when a link could not be removed.
function unlinkPackages(at: string) {
  const remove = (file: string) => { try { fs.unlinkSync(file); } catch { /* Checked below. */ } return !isThere(file); };
  if (isLink(at)) return remove(at);
  if (!isThere(path.join(at, LINKED))) return true;
  let gone = true;
  for (const name of fs.readdirSync(at)) {
    const entry = path.join(at, name);
    if (isLink(entry)) gone = remove(entry) && gone;
    else if (name.startsWith('@')) for (const inner of fs.readdirSync(entry)) if (isLink(path.join(entry, inner))) gone = remove(path.join(entry, inner)) && gone;
  }
  return gone;
}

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

  // Where the folder is inside its repository, or nothing when it is the repository's own folder.
  async inside(folder: string) {
    const prefix = await this.run(folder, ['rev-parse', '--show-prefix']);
    return prefix.code === 0 ? path.normalize(prefix.stdout.trim().replace(/\/$/, '') || '.') : '.';
  }

  // The places in a copy where the project's installed packages belong: at its top, and in the folder that is open.
  private async dependencies(folder: string, dir: string) {
    const inside = await this.inside(folder);
    const places = inside === '.' ? [inside] : ['.', inside];
    const top = path.resolve(folder, path.relative(inside, '.'));
    return places.flatMap(place => DEPENDENCY_FOLDERS.map(name => ({ name: path.join(place, name).replaceAll('\\', '/'), real: path.join(top, place, name), link: path.join(dir, place, name) })));
  }

  // A separate copy of the project on its own branch, made from the folder's latest commit. A branch that is still there
  // holds the task's unfinished work, so the copy continues from it. Returns the folder to work in.
  async addCopy(folder: string, dir: string, branch: string) {
    fs.mkdirSync(path.dirname(dir), { recursive: true });
    const from = await this.branchExists(folder, branch) ? [dir, branch] : ['-b', branch, dir, 'HEAD'];
    await this.must(folder, ['worktree', 'add', ...from], 'Could not make a copy for the task');
    const work = path.join(dir, await this.inside(folder));
    fs.mkdirSync(work, { recursive: true });
    for (const { real, link } of await this.dependencies(folder, dir)) {
      if (!fs.existsSync(real) || isThere(link)) continue;
      // Only folders Git ignores, so a link is never committed.
      if ((await this.run(folder, ['check-ignore', '-q', path.relative(folder, real)])).code !== 0) continue;
      try { linkPackages(real, link, path.resolve(real, path.relative(link, dir)), dir); } catch { /* The check runs without it. */ }
    }
    return work;
  }

  // Commits everything the agent changed in its copy. Returns false when the task has changed nothing.
  // The agent may have committed some of it by itself, so commits that the target doesn't have count too. The target is
  // any name Git knows a commit by.
  async commitAll(folder: string, dir: string, message: string, target?: string) {
    await this.must(dir, ['add', '--all'], 'Could not record the changes');
    // Git takes a link for a file, so a rule for a folder such as node_modules/ doesn't leave it out.
    const links = (await this.dependencies(folder, dir)).filter(d => isLinked(d.link)).map(d => ':(top,literal)' + d.name);
    if (links.length) await this.run(dir, ['rm', '-r', '--cached', '--quiet', '--ignore-unmatch', '--', ...links]);
    if ((await this.run(dir, ['diff', '--cached', '--quiet'])).code === 0) {
      // When Git can't tell, the work may be there, so nothing may be thrown away.
      return !!target && Number(await this.must(dir, ['rev-list', '--count', target + '..HEAD'], 'Could not look through the commits')) > 0;
    }
    await this.must(dir, [...await this.identity(dir), 'commit', '--no-verify', '-m', message], 'Could not commit the changes');
    return true;
  }

  // Brings a task's branch into the folder's branch. On a clash, the folder is left as it was.
  async merge(folder: string, branch: string, expected: string | undefined, message: string): Promise<{ merged: true } | { merged: false; reason: string; files: string[] }> {
    const now = await this.run(folder, ['symbolic-ref', '--quiet', '--short', 'HEAD']);
    const current = now.code === 0 ? now.stdout.trim() : '';
    if (expected && current !== expected) return { merged: false, files: [], reason: 'The folder is on ' + (current || 'a detached commit') + ' now, not ' + expected + '.' };
    // Someone may be in the middle of a merge of their own here. Ours can't start then, and calling it off would call off
    // theirs, with every clash they already worked out.
    if ((await this.run(folder, ['rev-parse', '--verify', '--quiet', 'MERGE_HEAD'])).code === 0)
      return { merged: false, files: [], reason: 'Another merge is not finished in the folder. Finish it or call it off first.' };
    // The user's hooks check commits people write. One that refuses this message would stop every task's finished work.
    const result = await this.run(folder, [...await this.identity(folder), 'merge', '--no-ff', '--no-edit', '--no-verify', '-m', message, branch]);
    if (result.code === 0) return { merged: true };
    const files = (await this.run(folder, ['diff', '--name-only', '--diff-filter=U'])).stdout.split('\n').map(f => f.trim()).filter(Boolean);
    await this.run(folder, ['merge', '--abort']);
    const reason = files.length ? 'It clashes with work that went in first, in ' + files.slice(0, 8).join(', ') + '.'
      : (result.stderr || result.stdout).trim().split('\n').slice(-3).join(' ');
    return { merged: false, files, reason };
  }

  // Removes a task's copy, and its branch unless its work is kept. Links are removed first, so the real folders they point to stay.
  async removeCopy(folder: string, dir: string, branch: string, keepWork = false) {
    let held = false;
    for (const { link } of await this.dependencies(folder, dir)) held = !unlinkPackages(link) || held;
    // Something still holds a link open. Removing the copy now could reach the real folder, so it waits for the next run.
    if (held) return;
    await this.run(folder, ['worktree', 'remove', '--force', dir]);
    // A file another program still has open can stop Git. Links were removed above, so nothing outside the copy goes.
    if (fs.existsSync(dir)) try { fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3 }); } catch { /* Removed next time. */ }
    await this.run(folder, ['worktree', 'prune']);
    if (!keepWork) await this.run(folder, ['branch', '-D', branch]);
  }

  // Saves what an agent made so far on its task's branch and removes the copy. Says whether there is work to go on from.
  async keepCopy(folder: string, dir: string, branch: string, message: string) {
    if (!fs.existsSync(path.join(dir, '.git'))) {
      // A folder that another program held open when its copy was put away. The work is on the branch already.
      await this.removeCopy(folder, dir, branch, true);
      return false;
    }
    // The folder may be on a commit without a branch, such as during a rebase, so its latest commit is what counts.
    const head = await this.run(folder, ['rev-parse', '--verify', '--quiet', 'HEAD']);
    const save = () => this.commitAll(folder, dir, message, head.stdout.trim() || undefined);
    let kept: boolean;
    try {
      try { kept = await save(); }
      catch (e) {
        // A Git that was ended halfway leaves its lock behind. No agent works in this copy any more, so nobody needs it.
        const lock = (await this.run(dir, ['rev-parse', '--git-path', 'index.lock'])).stdout.trim();
        if (!lock || !fs.existsSync(path.resolve(dir, lock))) throw e;
        fs.rmSync(path.resolve(dir, lock), { force: true });
        kept = await save();
      }
    } catch {
      // Git couldn't save it, such as when it may not sign or the disk is full. This is the only place the work is, so the
      // copy stays and the next run tries again.
      return true;
    }
    // Without a commit to compare with, the work may be on the branch.
    kept ||= !head.stdout.trim();
    await this.removeCopy(folder, dir, branch, kept);
    return kept;
  }

  // Branches whose names start with this, without it.
  async branchesUnder(folder: string, start: string) {
    const result = await this.run(folder, ['for-each-ref', '--format=%(refname)', 'refs/heads/' + start]);
    return result.stdout.split('\n').map(line => line.trim().slice(('refs/heads/' + start).length)).filter(Boolean);
  }

  async deleteBranch(folder: string, branch: string) {
    await this.run(folder, ['branch', '-D', branch]);
  }
}
