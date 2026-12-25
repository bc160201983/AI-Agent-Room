import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { runsWithoutAsking } from '../shared/autonomy';
import { branchProblem, separateCopies, setupProblem, streamAgents, streamParallel, suggestedBranch } from '../shared/workstream';
import { OrchestratorEngine } from '../electron/orchestrator/orchestratorEngine';
import type { CompletionRequest, ParsedToolCall } from '../electron/providers/types';
import { SecretAndDataStore } from '../electron/services/secretStore';
import { TerminalService } from '../electron/services/terminalService';
import { WorkspaceService } from '../electron/services/workspaceService';
import { GitService } from '../electron/services/gitService';
import type { AgentChoice, ProviderId, StreamEvent, WorkstreamSetup } from '../shared/types';

// Real Git repositories in temporary folders. Nothing reaches GitHub: "origin" is a local bare repository.
const dirs: string[] = [];
afterEach(() => {
  vi.restoreAllMocks();
  for (const dir of dirs.splice(0)) fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3 });
});
function folder(prefix = 'room-team-') {
  const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), prefix)));
  dirs.push(dir);
  return dir;
}
const git = (cwd: string, ...args: string[]) =>
  execFileSync('git', args, { cwd, encoding: 'utf8', env: { ...process.env, GIT_TERMINAL_PROMPT: '0' } }).trim();
function repo() {
  const dir = folder();
  git(dir, 'init', '-q', '-b', 'main');
  git(dir, 'config', 'user.email', 'test@example.com');
  git(dir, 'config', 'user.name', 'Test');
  // Files keep the line endings the agents wrote, whatever this computer's Git does by default.
  git(dir, 'config', 'core.autocrlf', 'false');
  fs.writeFileSync(path.join(dir, 'a.ts'), 'one\n');
  // The check fails while bad.txt exists.
  fs.writeFileSync(path.join(dir, 'check.js'), "process.exit(require('fs').existsSync('bad.txt') ? 1 : 0)\n");
  fs.writeFileSync(path.join(dir, '.gitignore'), 'node_modules\n');
  git(dir, 'add', '-A');
  git(dir, 'commit', '-q', '-m', 'Start');
  return dir;
}

let ids = 0;
const call = (name: string, args: Record<string, unknown> = {}): ParsedToolCall => ({ id: 't' + ++ids, name, arguments: args });
const reply = (text: string, ...toolCalls: ParsedToolCall[]) => ({ text, toolCalls, inputTokens: 1, outputTokens: 1, rawModel: '' });
const write = (file: string, content: string) => call('propose_file_edit', { path: file, new_content: content, explanation: 'Write ' + file });
type Req = Omit<CompletionRequest, 'providerId' | 'mode' | 'model'>;
type Reply = ReturnType<typeof reply>;
const choice = (providerId: ProviderId): AgentChoice => ({ providerId, model: 'default', reasoningEffort: 'default' });
const taskOf = (req: Req) => Number(/Your task \(TASK-(\d+)\)/.exec(req.messages[0].content)?.[1] ?? 0);
const worked = (req: Req) => req.messages.some(m => m.role === 'tool');

function team(root: string, options: Partial<WorkstreamSetup>, scripts: {
  orchestrator: (req: Req, round: number) => Reply | Promise<Reply>;
  agent: (req: Req, provider: ProviderId) => Reply | Promise<Reply>;
}) {
  const store = new SecretAndDataStore(folder('room-team-data-'));
  const events: StreamEvent[] = [];
  const unused = async (): Promise<never> => { throw new Error('Not expected'); };
  const asked: { provider: ProviderId; cwd?: string; task: number }[] = [];
  let rounds = 0;
  const engine = new OrchestratorEngine(store, {
    complete: async (provider, req) => {
      if (req.systemPrompt.includes('You are the ORCHESTRATOR')) return scripts.orchestrator(req, ++rounds);
      asked.push({ provider, cwd: req.cwd, task: taskOf(req) });
      return scripts.agent(req, provider);
    },
    detectClis: unused, listOllamaModels: unused, listProviderModels: unused, testConnection: unused,
  }, new WorkspaceService(), new TerminalService(), e => events.push(e));
  const room = store.createWorkstream({
    name: 'Team', template: 'general', goal: 'Write the files', workspacePath: root, autonomy: 'high',
    orchestrator: choice('gemini'), agent: choice('chatgpt'), ...options,
  });
  const stream = () => store.getRoom(room.id)!.workstream!;
  const task = (n: number) => stream().tasks.find(t => t.number === n)!;
  return { store, engine, events, room, stream, task, asked, start: () => engine.sendUserMessage(room.id, 'Start') };
}
const plan = (...titles: string[]) => call('add_tasks', { tasks: titles.join('\n') });
const run = (n: number, extra: Record<string, unknown> = {}) => call('run_task', { task: n, instructions: 'Do task ' + n, ...extra });
const toolResults = (req: Req) => req.messages.filter(m => m.role === 'tool').map(m => m.content).join('\n');

describe('Workstream agents working at once', () => {
  it('runs tasks given together at the same time, each in its own copy, and merges what passes its check', async () => {
    const root = repo();
    let release!: () => void;
    const together = new Promise<void>(resolve => { release = resolve; });
    let working = 0, most = 0;
    const s = team(root, { agents: [choice('chatgpt'), choice('claude')], parallel: 2, check: 'node check.js' }, {
      orchestrator: (_req, round) => round === 1 ? reply('Plan', plan('One | write one.txt', 'Two | write two.txt'))
        : round === 2 ? reply('Both at once', run(1), run(2, { agent: 'claude' })) : reply('All done'),
      agent: async req => {
        const n = taskOf(req);
        if (worked(req)) return reply('Wrote task ' + n);
        working++; most = Math.max(most, working);
        if (working === 2) release();
        // Both agents must be working before either one goes on.
        await Promise.race([together, new Promise(resolve => setTimeout(resolve, 8000))]);
        working--;
        return reply('Writing', write(n === 1 ? 'one.txt' : 'two.txt', 'task ' + n + '\n'));
      },
    });
    await s.start();

    expect(most).toBe(2);
    const first = s.asked.filter(a => a.task === 1), second = s.asked.filter(a => a.task === 2);
    expect(first[0].provider).toBe('chatgpt');
    expect(second[0].provider).toBe('claude');
    // Each agent worked in a copy of its own, never in the folder itself.
    const copies = s.store.copiesDir(s.room.id);
    expect(path.dirname(first[0].cwd!)).toBe(copies);
    expect(path.dirname(second[0].cwd!)).toBe(copies);
    expect(first[0].cwd).not.toBe(second[0].cwd);

    expect(fs.readFileSync(path.join(root, 'one.txt'), 'utf8')).toBe('task 1\n');
    expect(fs.readFileSync(path.join(root, 'two.txt'), 'utf8')).toBe('task 2\n');
    const log = git(root, 'log', '--oneline', 'main');
    expect(log).toContain('Merge TASK-1: One');
    expect(log).toContain('Merge TASK-2: Two');
    for (const n of [1, 2]) {
      expect(s.task(n).status).toBe('done');
      expect(s.task(n).gate).toMatchObject({ check: 'passed', outcome: 'in' });
    }
    expect(s.task(1).agent).toBe('chatgpt');
    expect(s.task(2).agent).toBe('claude');
    // Merged changes belong to the folder now, so Revert works there.
    for (const proposal of s.store.getRoom(s.room.id)!.diffProposals) expect(proposal).toMatchObject({ status: 'applied', workspaceRoot: root, sourceFolder: root });
    // Copies and their branches are gone, and the folder is clean.
    expect(fs.existsSync(copies) ? fs.readdirSync(copies) : []).toEqual([]);
    expect(git(root, 'branch', '--list', 'agent-room/*')).toBe('');
    expect(git(root, 'worktree', 'list').split('\n')).toHaveLength(1);
    expect(git(root, 'status', '--porcelain')).toBe('');
    // The agent's reply shows the check and the merge.
    const agentMessage = s.store.getRoom(s.room.id)!.messages.find(m => m.workstream?.by === 'agent' && m.workstream.taskId === s.task(1).id)!;
    expect(agentMessage.steps!.map(step => step.target)).toEqual(expect.arrayContaining(['node', 'git merge TASK-1']));
  }, 60_000);

  it('passes a message sent while two agents work to both of them and to the orchestrator', async () => {
    const root = repo();
    let release!: () => void;
    const together = new Promise<void>(resolve => { release = resolve; });
    let working = 0;
    const heard: ProviderId[] = [];
    let told = '';
    let s!: ReturnType<typeof team>;
    s = team(root, { agents: [choice('chatgpt'), choice('claude')], parallel: 2 }, {
      orchestrator: (req, round) => {
        if (round === 3) told = req.messages.at(-1)!.content;
        return round === 1 ? reply('Plan', plan('One', 'Two')) : round === 2 ? reply('Both', run(1), run(2, { agent: 'claude' })) : reply('Stopped as asked.');
      },
      agent: async (req, provider) => {
        if (worked(req)) {
          if (req.messages.some(m => m.content.includes('Save your work and stop.'))) heard.push(provider);
          return reply('Saved task ' + taskOf(req));
        }
        // Once both agents are at work, the user sends a message.
        if (++working === 2) {
          expect(s.engine.addNote(s.room.id, { id: 'n1', text: 'Save your work and stop.' })).toBe(true);
          release();
        }
        await Promise.race([together, new Promise(resolve => setTimeout(resolve, 8000))]);
        return reply('Looking', call('list_files', {}));
      },
    });
    await s.start();
    expect(heard.sort()).toEqual(['chatgpt', 'claude']);
    expect(told).toContain('Save your work and stop.');
  }, 60_000);

  it('keeps work that fails its check out of the project and sends the task back', async () => {
    const root = repo();
    let report = '';
    const s = team(root, { check: 'node check.js' }, {
      orchestrator: (req, round) => {
        if (round === 3) report = toolResults(req);
        return round === 1 ? reply('Plan', plan('Bad | write bad.txt')) : round === 2 ? reply('Go', run(1)) : reply('Stopping here');
      },
      agent: req => worked(req) ? reply('Wrote bad.txt') : reply('Writing', write('bad.txt', 'breaks the check\n')),
    });
    await s.start();
    expect(fs.existsSync(path.join(root, 'bad.txt'))).toBe(false);
    expect(git(root, 'log', '--oneline')).not.toContain('Merge TASK-1');
    expect(s.task(1).status).toBe('todo');
    expect(s.task(1).gate).toMatchObject({ check: 'failed', outcome: 'out' });
    expect(report).toContain('TASK-1 is not done. The check `node check.js` failed, so its work was not merged.');
    const proposal = s.store.getRoom(s.room.id)!.diffProposals.find(p => p.filePath === 'bad.txt')!;
    expect(proposal).toMatchObject({ status: 'withdrawn', reviewNote: 'It failed its check, so it was not merged.' });
  }, 60_000);

  it('keeps a stopped task’s work and merges it once the task is done', async () => {
    const root = repo();
    let stopped = false;
    const s = team(root, { check: 'node check.js' }, {
      orchestrator: (req, round) => stopped ? toolResults(req).includes('TASK-1 is marked done') ? reply('Done.\nWORKSTREAM_END: goal met') : reply('Going on', run(1))
        : round === 1 ? reply('Plan', plan('Two files | write both')) : reply('Go', run(1)),
      agent: async req => {
        if (stopped) return worked(req) ? reply('Wrote the second') : reply('Writing', write('second.txt', 'two\n'));
        if (!worked(req)) return reply('Writing', write('first.txt', 'one\n'));
        stopped = true;
        s.engine.abortRoom(s.room.id);
        throw new Error('Stopped');
      },
    });
    await s.start().catch(() => undefined);
    const proposal = (file: string) => s.store.getRoom(s.room.id)!.diffProposals.find(p => p.filePath === file)!;
    expect(fs.existsSync(path.join(root, 'first.txt'))).toBe(false);
    // Stop answers at once. Saving the work follows, and the next run waits for it.
    await vi.waitFor(() => expect(proposal('first.txt')).toMatchObject({ status: 'withdrawn', reviewNote: expect.stringContaining('This is kept') }), 10_000);
    expect(git(root, 'branch', '--list', 'agent-room/*').split('\n')).toHaveLength(1);
    expect(git(root, 'worktree', 'list').split('\n')).toHaveLength(1);

    await s.start();
    expect([fs.readFileSync(path.join(root, 'first.txt'), 'utf8'), fs.readFileSync(path.join(root, 'second.txt'), 'utf8')]).toEqual(['one\n', 'two\n']);
    expect(s.task(1).status).toBe('done');
    for (const file of ['first.txt', 'second.txt']) expect(proposal(file)).toMatchObject({ status: 'applied', workspaceRoot: root });
    expect(proposal('first.txt').reviewNote).toBeUndefined();
    expect(git(root, 'branch', '--list', 'agent-room/*')).toBe('');
  }, 60_000);

  it('keeps finished work that the project refuses, and brings it in on the next run', async () => {
    const root = repo();
    let again = false;
    const heard: string[] = [];
    const s = team(root, { check: 'node check.js' }, {
      orchestrator: (req, round) => {
        heard.push(toolResults(req));
        if (again) return toolResults(req).includes('TASK-1 is marked done') ? reply('Done.\nWORKSTREAM_END: goal met') : reply('Again', run(1));
        return round === 1 ? reply('Plan', plan('One | write one.txt')) : round === 2 ? reply('Go', run(1))
          : round === 3 ? reply('Good enough', call('update_task', { task: 1, status: 'done' })) : reply('Waiting for the user');
      },
      agent: req => {
        // The user makes a file of the same name while the agent works.
        if (!again) fs.writeFileSync(path.join(root, 'one.txt'), 'mine\n');
        return again || worked(req) ? reply('Wrote it') : reply('Writing', write('one.txt', '1\n'));
      },
    });
    await s.start();
    const proposal = () => s.store.getRoom(s.room.id)!.diffProposals.find(p => p.filePath === 'one.txt')!;
    expect(s.task(1)).toMatchObject({ status: 'blocked', gate: { check: 'passed', outcome: 'out' } });
    expect(s.task(1).gate!.detail).toContain('The work is finished and kept on its branch.');
    expect(proposal()).toMatchObject({ status: 'withdrawn', reviewNote: expect.stringContaining('This is kept') });
    expect(heard.join('\n')).toContain('TASK-1 was not set to done, because its work is kept on its own branch');
    expect(fs.readFileSync(path.join(root, 'one.txt'), 'utf8')).toBe('mine\n');
    expect(git(root, 'branch', '--list', 'agent-room/*').split('\n')).toHaveLength(1);

    fs.rmSync(path.join(root, 'one.txt'));
    again = true;
    await s.start();
    expect(s.task(1).status).toBe('done');
    expect(fs.readFileSync(path.join(root, 'one.txt'), 'utf8')).toBe('1\n');
    expect(proposal()).toMatchObject({ status: 'applied', workspaceRoot: root });
    expect(git(root, 'branch', '--list', 'agent-room/*')).toBe('');
  }, 60_000);

  it('sends back the second of two tasks that change the same lines', async () => {
    const root = repo();
    let release!: () => void;
    const together = new Promise<void>(resolve => { release = resolve; });
    let started = 0;
    const s = team(root, { parallel: 2 }, {
      orchestrator: (_req, round) => round === 1 ? reply('Plan', plan('Left | rewrite a.ts', 'Right | rewrite a.ts'))
        : round === 2 ? reply('Both', run(1), run(2)) : reply('Done'),
      agent: async req => {
        const n = taskOf(req);
        if (worked(req)) return reply('Rewrote a.ts');
        if (++started === 2) release();
        await Promise.race([together, new Promise(resolve => setTimeout(resolve, 8000))]);
        return reply('Writing', write('a.ts', n === 1 ? 'left\n' : 'right\n'));
      },
    });
    await s.start();
    const states = [s.task(1), s.task(2)];
    const kept = states.find(t => t.status === 'done')!, clashed = states.find(t => t.status === 'todo')!;
    expect(kept.gate).toMatchObject({ outcome: 'in' });
    expect(clashed.gate).toMatchObject({ outcome: 'out' });
    expect(clashed.gate!.detail).toContain('It clashes with work that went in first, in a.ts.');
    expect(fs.readFileSync(path.join(root, 'a.ts'), 'utf8')).toBe(kept.number === 1 ? 'left\n' : 'right\n');
    expect(fs.existsSync(path.join(root, '.git', 'MERGE_HEAD'))).toBe(false);
    expect(git(root, 'status', '--porcelain')).toBe('');
  }, 60_000);
});

describe('Workstream branches', () => {
  it('makes a local branch before it starts, and leaves main as it was', async () => {
    const root = repo();
    const s = team(root, { branch: { mode: 'local', name: 'workstream/digits' } }, {
      orchestrator: (_req, round) => round === 1 ? reply('Plan', plan('One | write one.txt')) : round === 2 ? reply('Go', run(1)) : reply('Done'),
      agent: req => worked(req) ? reply('Wrote it') : reply('Writing', write('one.txt', '1\n')),
    });
    await s.start();
    expect(git(root, 'symbolic-ref', '--short', 'HEAD')).toBe('workstream/digits');
    expect(s.stream().branch).toMatchObject({ mode: 'local', name: 'workstream/digits', created: true, base: 'main' });
    // With one agent and no check, work goes straight into the folder, as before.
    expect(s.asked[0].cwd).toBe(root);
    expect(fs.existsSync(path.join(root, 'one.txt'))).toBe(true);
    expect(git(root, 'ls-tree', '--name-only', 'main')).not.toContain('one.txt');
    // Starting again goes back to the branch instead of making it twice.
    git(root, 'stash', '-u');
    git(root, 'switch', 'main');
    await s.start();
    expect(git(root, 'symbolic-ref', '--short', 'HEAD')).toBe('workstream/digits');
  }, 60_000);

  it('pushes a GitHub branch at the start and each task’s work once it goes in', async () => {
    const root = repo();
    const origin = folder('room-team-origin-');
    git(origin, 'init', '-q', '--bare', '-b', 'main');
    git(root, 'remote', 'add', 'origin', origin);
    const s = team(root, { branch: { mode: 'github', name: 'workstream/shared' }, check: 'node check.js' }, {
      orchestrator: (_req, round) => round === 1 ? reply('Plan', plan('One | write one.txt')) : round === 2 ? reply('Go', run(1)) : reply('Done'),
      agent: req => worked(req) ? reply('Wrote it') : reply('Writing', write('one.txt', '1\n')),
    });
    await s.start();
    expect(s.stream().branch).toMatchObject({ created: true, pushed: true });
    expect(git(origin, 'log', '--oneline', 'workstream/shared')).toContain('Merge TASK-1: One');
    expect(git(origin, 'ls-tree', '--name-only', 'workstream/shared')).toContain('one.txt');
    // Only the workstream's branch went to the origin.
    expect(git(origin, 'for-each-ref', '--format=%(refname)')).toBe('refs/heads/workstream/shared');
  }, 60_000);

  it('won’t start a GitHub branch without an origin, and says why', async () => {
    const root = repo();
    const s = team(root, { branch: { mode: 'github', name: 'workstream/shared' } }, {
      orchestrator: () => reply('Not reached'), agent: () => reply('Not reached'),
    });
    await s.start();
    expect(git(root, 'symbolic-ref', '--short', 'HEAD')).toBe('main');
    expect(git(root, 'branch', '--list', 'workstream/*')).toBe('');
    const messages = s.store.getRoom(s.room.id)!.messages;
    expect(messages.at(-1)).toMatchObject({ role: 'system', content: 'Error: This repository has no origin to push to. Add your GitHub repository as origin, or choose a local branch.' });
    // Nothing was planned or handed out, and no empty orchestrator reply was left behind.
    expect(messages.filter(m => m.workstream)).toEqual([]);
    expect(s.asked).toEqual([]);
  }, 60_000);

  it('works one agent at a time in a folder without Git, checking after each task', async () => {
    const root = folder();
    fs.writeFileSync(path.join(root, 'check.js'), "process.exit(require('fs').existsSync('bad.txt') ? 1 : 0)\n");
    const s = team(root, { parallel: 3, check: 'node check.js' }, {
      orchestrator: (_req, round) => round === 1 ? reply('Plan', plan('Bad | write bad.txt')) : round === 2 ? reply('Go', run(1)) : reply('Done'),
      agent: req => worked(req) ? reply('Wrote it') : reply('Writing', write('bad.txt', 'x\n')),
    });
    await s.start();
    expect(s.asked[0].cwd).toBe(root);
    expect(s.task(1).gate).toMatchObject({ check: 'failed', outcome: 'in' });
    expect(s.task(1).status).toBe('todo');
    const steps = s.store.getRoom(s.room.id)!.messages.flatMap(m => m.steps ?? []);
    expect(steps.some(step => step.target === 'Agents at once' && step.detail?.startsWith('One at a time'))).toBe(true);
  }, 60_000);
});

describe('Git copies', () => {
  it('link ignored dependency folders into a copy, and removing the copy keeps the real ones', async () => {
    const root = repo();
    fs.mkdirSync(path.join(root, 'node_modules', 'pkg'), { recursive: true });
    fs.writeFileSync(path.join(root, 'node_modules', 'pkg', 'index.js'), 'module.exports = 1\n');
    const service = new GitService();
    const copy = path.join(folder(), 'copy');
    await service.addCopy(root, copy, 'agent-room/test/1');
    expect(fs.readFileSync(path.join(copy, 'node_modules', 'pkg', 'index.js'), 'utf8')).toBe('module.exports = 1\n');
    fs.writeFileSync(path.join(copy, 'new.txt'), 'new\n');
    expect(await service.commitAll(root, copy, 'Add new.txt')).toBe(true);
    expect(git(copy, 'show', '--name-only', '--format=', 'HEAD')).toBe('new.txt');
    expect(await service.commitAll(root, copy, 'Nothing')).toBe(false);
    await service.removeCopy(root, copy, 'agent-room/test/1');
    expect(fs.existsSync(copy)).toBe(false);
    expect(fs.readFileSync(path.join(root, 'node_modules', 'pkg', 'index.js'), 'utf8')).toBe('module.exports = 1\n');
    expect(git(root, 'branch', '--list', 'agent-room/*')).toBe('');
  }, 60_000);

  it('take in what the agent committed itself, never the linked packages, and are not stopped by a commit hook', async () => {
    const root = repo();
    fs.mkdirSync(path.join(root, 'node_modules', 'pkg'), { recursive: true });
    fs.writeFileSync(path.join(root, 'node_modules', 'pkg', 'index.js'), 'module.exports = 1\n');
    fs.writeFileSync(path.join(root, '.git', 'hooks', 'commit-msg'), '#!/bin/sh\necho "Use a conventional commit"\nexit 1\n', { mode: 0o755 });
    const service = new GitService();
    const copy = path.join(folder(), 'copy');
    await service.addCopy(root, copy, 'agent-room/test/1');
    fs.writeFileSync(path.join(copy, 'new.txt'), 'new\n');
    git(copy, 'add', '-f', 'new.txt', 'node_modules/pkg/index.js');
    git(copy, 'commit', '-q', '--no-verify', '-m', 'Mine');
    expect(await service.commitAll(root, copy, 'TASK-1', 'main')).toBe(true);
    // Nothing is left to commit, and the task still has work to merge.
    expect(await service.commitAll(root, copy, 'TASK-1', 'main')).toBe(true);
    expect(await service.merge(root, 'agent-room/test/1', 'main', 'Merge TASK-1')).toEqual({ merged: true });
    expect(git(root, 'ls-files').split('\n')).toEqual(['.gitignore', 'a.ts', 'check.js', 'new.txt']);
    await service.removeCopy(root, copy, 'agent-room/test/1');
    expect(fs.readFileSync(path.join(root, 'node_modules', 'pkg', 'index.js'), 'utf8')).toBe('module.exports = 1\n');
  }, 60_000);

  it('leave a merge alone that the user is in the middle of', async () => {
    const root = repo();
    git(root, 'switch', '-q', '-c', 'other');
    fs.writeFileSync(path.join(root, 'a.ts'), 'other\n');
    git(root, 'commit', '-q', '-a', '-m', 'Other');
    git(root, 'switch', '-q', 'main');
    fs.writeFileSync(path.join(root, 'a.ts'), 'main\n');
    git(root, 'commit', '-q', '-a', '-m', 'Main');
    git(root, 'branch', 'task');
    expect(() => execFileSync('git', ['merge', 'other'], { cwd: root, stdio: 'pipe' })).toThrow();
    fs.writeFileSync(path.join(root, 'a.ts'), 'worked out\n');
    expect(await new GitService().merge(root, 'task', 'main', 'Merge TASK-1')).toMatchObject({ merged: false, reason: expect.stringContaining('Another merge is not finished') });
    expect(fs.existsSync(path.join(root, '.git', 'MERGE_HEAD'))).toBe(true);
    expect(fs.readFileSync(path.join(root, 'a.ts'), 'utf8')).toBe('worked out\n');
  }, 60_000);

  it('are never thrown away with work that is only there', async () => {
    const root = repo();
    const service = new GitService();
    const copy = path.join(folder(), 'copy');
    const branches = () => git(root, 'branch', '--list', 'agent-room/*');
    await service.addCopy(root, copy, 'agent-room/test/1');
    fs.writeFileSync(path.join(copy, 'one.txt'), '1\n');
    // Git wants to sign and can't.
    git(root, 'config', 'commit.gpgsign', 'true');
    git(root, 'config', 'gpg.program', 'no-such-program');
    expect(await service.keepCopy(root, copy, 'agent-room/test/1', 'Unfinished')).toBe(true);
    expect(fs.readFileSync(path.join(copy, 'one.txt'), 'utf8')).toBe('1\n');
    git(root, 'config', '--unset', 'commit.gpgsign');
    // A Git that was ended halfway left its lock, and the project is on a commit without a branch.
    fs.writeFileSync(path.resolve(copy, git(copy, 'rev-parse', '--git-path', 'index.lock')), '');
    git(root, 'checkout', '-q', '--detach');
    expect(await service.keepCopy(root, copy, 'agent-room/test/1', 'Unfinished')).toBe(true);
    expect([fs.existsSync(copy), git(root, 'show', 'agent-room/test/1:one.txt')]).toEqual([false, '1']);
    // Another program held the folder open, so only an empty shell was left of it.
    fs.mkdirSync(copy);
    await service.keepCopy(root, copy, 'agent-room/test/1', 'Unfinished');
    expect(git(root, 'show', 'agent-room/test/1:one.txt')).toBe('1');
    // Nothing was done in this one.
    await service.addCopy(root, copy, 'agent-room/test/2');
    expect(await service.keepCopy(root, copy, 'agent-room/test/2', 'Unfinished')).toBe(false);
    expect(branches()).toBe('agent-room/test/1');
  }, 60_000);

  it('work in the same subfolder that is open', async () => {
    const root = repo();
    const app = path.join(root, 'packages', 'app');
    fs.mkdirSync(path.join(app, 'node_modules', 'inner'), { recursive: true });
    fs.mkdirSync(path.join(root, 'node_modules', 'outer'), { recursive: true });
    fs.writeFileSync(path.join(app, 'index.ts'), 'app\n');
    git(root, 'add', '-A');
    git(root, 'commit', '-q', '-m', 'App');
    const service = new GitService();
    const copy = path.join(folder(), 'copy');
    const work = await service.addCopy(app, copy, 'agent-room/test/1');
    expect(work).toBe(path.join(copy, 'packages', 'app'));
    expect(fs.readFileSync(path.join(work, 'index.ts'), 'utf8')).toBe('app\n');
    expect([path.join(work, 'node_modules', 'inner'), path.join(copy, 'node_modules', 'outer')].map(dir => fs.existsSync(dir))).toEqual([true, true]);
    fs.writeFileSync(path.join(work, 'new.ts'), 'new\n');
    expect(await service.commitAll(app, copy, 'TASK-1', 'main')).toBe(true);
    expect(await service.merge(app, 'agent-room/test/1', 'main', 'Merge TASK-1')).toEqual({ merged: true });
    expect(fs.readFileSync(path.join(app, 'new.ts'), 'utf8')).toBe('new\n');
    await service.removeCopy(app, copy, 'agent-room/test/1');
    expect([copy, path.join(app, 'node_modules', 'inner'), path.join(root, 'node_modules', 'outer')].map(dir => fs.existsSync(dir))).toEqual([false, true, true]);
  }, 60_000);

  it('test the copy’s own packages in a workspace, not the original ones', async () => {
    const root = repo();
    const junction = (real: string, link: string) => { fs.mkdirSync(path.dirname(link), { recursive: true }); fs.symlinkSync(real, link, process.platform === 'win32' ? 'junction' : 'dir'); };
    const put = (file: string, text: string) => { fs.mkdirSync(path.dirname(path.join(root, file)), { recursive: true }); fs.writeFileSync(path.join(root, file), text); };
    put('packages/lib/index.js', 'module.exports = "good"\n');
    put('packages/tools/index.js', 'module.exports = "tools"\n');
    put('test.js', 'if (require("lib") + require("@my/tools") + require("dep") !== "goodtoolsdep") throw new Error("broken")\n');
    put('node_modules/dep/index.js', 'module.exports = "dep"\n');
    put('node_modules/@other/thing/index.js', 'module.exports = "thing"\n');
    junction(path.join(root, 'packages', 'lib'), path.join(root, 'node_modules', 'lib'));
    junction(path.join(root, 'packages', 'tools'), path.join(root, 'node_modules', '@my', 'tools'));
    git(root, 'add', '-A');
    git(root, 'commit', '-q', '-m', 'Packages');
    const service = new GitService();
    const copy = path.join(folder(), 'copy');
    await service.addCopy(root, copy, 'agent-room/test/1');
    const check = () => execFileSync(process.execPath, ['test.js'], { cwd: copy, stdio: 'pipe' });
    check();
    fs.writeFileSync(path.join(copy, 'packages', 'lib', 'index.js'), 'module.exports = "bad"\n');
    expect(check).toThrow('broken');
    expect(fs.existsSync(path.join(copy, 'node_modules', '@other', 'thing', 'index.js'))).toBe(true);
    expect(await service.commitAll(root, copy, 'TASK-1', 'main')).toBe(true);
    expect(git(copy, 'show', '--name-only', '--format=', 'HEAD')).toBe('packages/lib/index.js');
    await service.removeCopy(root, copy, 'agent-room/test/1');
    expect(fs.existsSync(copy)).toBe(false);
    for (const file of ['packages/lib/index.js', 'packages/tools/index.js', 'node_modules/dep/index.js', 'node_modules/@other/thing/index.js', 'node_modules/lib/index.js'])
      expect(fs.existsSync(path.join(root, file)), file).toBe(true);
  }, 60_000);

  it('describe a folder', async () => {
    const service = new GitService();
    expect(await service.info(folder())).toEqual({ repo: false });
    const root = repo();
    expect(await service.info(root)).toMatchObject({ repo: true, branch: 'main', commits: true, dirty: false, origin: undefined });
    fs.writeFileSync(path.join(root, 'b.ts'), 'two\n');
    expect(await service.info(root)).toMatchObject({ dirty: true });
    await expect(service.startBranch(root, 'main')).rejects.toThrow('A branch named main already exists.');
  }, 60_000);
});

describe('Workstream choices', () => {
  it('check agents, agents at once and branch names', () => {
    expect(streamAgents({ agent: choice('chatgpt') })).toEqual([choice('chatgpt')]);
    expect(streamAgents({ agent: choice('chatgpt'), agents: [choice('claude'), choice('claude'), choice('gemini')] }).map(a => a.providerId)).toEqual(['claude', 'gemini']);
    expect(streamParallel({ agent: choice('chatgpt'), parallel: 3 })).toBe(3);
    expect(streamParallel({ agent: choice('chatgpt'), parallel: 9 })).toBe(4);
    expect(streamParallel({ agent: choice('chatgpt'), parallel: 3 }, false)).toBe(1);
    expect(separateCopies({ agent: choice('chatgpt'), parallel: 1 }, true)).toBe(false);
    expect(separateCopies({ agent: choice('chatgpt'), parallel: 1, check: 'npm test' }, true)).toBe(true);
    expect(separateCopies({ agent: choice('chatgpt'), parallel: 2 }, false)).toBe(false);
    expect(suggestedBranch('Fix the Login page!')).toBe('workstream/fix-the-login-page');
    expect(suggestedBranch('')).toBe('workstream/work');
    for (const bad of ['', 'has space', '-start', 'end/', 'a..b', 'x.lock', 'a/.hidden', 'c:d', 'a//b'])
      expect(branchProblem(bad), bad).not.toBe('');
    expect(branchProblem('workstream/login-v2')).toBe('');
    expect(setupProblem({ parallel: 0 })).toContain('Choose from 1 to 4');
    expect(setupProblem({ agents: [] })).toBe('Allow at least one agent to take tasks.');
    expect(setupProblem({ branch: { mode: 'local', name: 'bad name' } })).toContain('Branch names can’t have spaces');
    expect(setupProblem({ branch: { mode: 'current' }, parallel: 2 })).toBe('');
  });

  it('are saved with the workstream, checked again by the store, and can be changed later', () => {
    const store = new SecretAndDataStore(folder('room-team-data-'));
    const base = { name: 'Team', template: 'general' as const, goal: 'Goal', workspacePath: folder(), autonomy: 'low' as const,
      orchestrator: choice('gemini'), agent: choice('chatgpt') };
    expect(() => store.createWorkstream({ ...base, parallel: 9 })).toThrow('Choose from 1 to 4');
    expect(() => store.createWorkstream({ ...base, branch: { mode: 'local', name: 'bad name' } })).toThrow('Branch names');
    const room = store.createWorkstream({ ...base, agents: [choice('chatgpt'), choice('claude')], parallel: 2, check: '  npm test  ',
      branch: { mode: 'local', name: 'workstream/x', created: true, pushed: true } });
    expect(room.workstream).toMatchObject({ agent: choice('chatgpt'), parallel: 2, check: 'npm test', branch: { mode: 'local', name: 'workstream/x' } });
    // Only the user's choice is saved. The app records when the branch is made.
    expect(room.workstream!.branch!.created).toBeUndefined();
    expect(room.workstream!.agents!.map(a => a.providerId)).toEqual(['chatgpt', 'claude']);

    const changed = store.patchRoom(room.id, { workstream: { agents: [choice('gemini')], parallel: 1, check: '' } });
    expect(changed.workstream).toMatchObject({ agent: choice('gemini'), agents: [choice('gemini')], parallel: 1 });
    expect(changed.workstream!.check).toBeUndefined();
    expect(() => store.patchRoom(room.id, { workstream: { parallel: 7 } })).toThrow('Choose from 1 to 4');
    // An older window sends one agent. It replaces the list.
    expect(store.patchRoom(room.id, { workstream: { agent: choice('claude') } }).workstream!.agents).toEqual([choice('claude')]);
    expect(store.patchRoom(room.id, { workstream: { autonomy: 'bogus' as never } }).workstream!.autonomy).toBe('low');
    expect(store.patchRoom(room.id, { workstream: { autonomy: 'full' } }).workstream!.autonomy).toBe('full');
  });
});

describe('Running commands without asking', () => {
  it('Full access runs every command, including ones High asks about', () => {
    for (const command of ['rm -rf build', 'git push origin main', 'curl https://example.com', 'powershell -c "Remove-Item x"']) {
      expect(runsWithoutAsking('high', command), command).toBe(false);
      expect(runsWithoutAsking('full', command), command).toBe(true);
    }
    expect(runsWithoutAsking('full', '   ')).toBe(false);
  });

  it('a room set to run commands without asking never asks, and asks again once turned off', async () => {
    const store = new SecretAndDataStore(folder('room-team-data-'));
    const root = folder();
    const terminal = new TerminalService();
    const ran = vi.spyOn(terminal, 'runCommand').mockImplementation(async o => ({ runId: o.runId!, command: o.command, exitCode: 0, stdout: 'ok', stderr: '', durationMs: 1 }));
    const events: StreamEvent[] = [];
    const unused = async (): Promise<never> => { throw new Error('Not expected'); };
    const engine = new OrchestratorEngine(store, {
      complete: async (_id, req) => req.messages.some(m => m.role === 'tool') ? reply('Done') : reply('Running', call('run_command', { command: 'curl https://example.com' })),
      detectClis: unused, listOllamaModels: unused, listProviderModels: unused, testConnection: unused,
    }, new WorkspaceService(), terminal, e => {
      events.push(e);
      if (e.type === 'command_requested') queueMicrotask(() => engine.answerCommand(e.request.id, false));
    });
    const room = store.createRoom('Commands', root, false);
    expect(store.patchRoom(room.id, { autoCommands: 'yes' as never }).autoCommands).toBeUndefined();
    store.patchRoom(room.id, { autoCommands: true });
    await engine.sendUserMessage(room.id, 'Fetch it');
    expect(events.some(e => e.type === 'command_requested')).toBe(false);
    expect(ran).toHaveBeenCalledTimes(1);
    store.patchRoom(room.id, { autoCommands: false });
    await engine.sendUserMessage(room.id, 'Fetch it again');
    expect(events.filter(e => e.type === 'command_requested')).toHaveLength(1);
    expect(ran).toHaveBeenCalledTimes(1);
    // The newer app has a list of commands the user wants to see first. This one can't tell which, so it asks for all.
    store.saveRoom({ ...store.getRoom(room.id)!, autoCommands: true, commandRules: { ask: ['git push'] } });
    await engine.sendUserMessage(room.id, 'And again');
    expect(events.filter(e => e.type === 'command_requested')).toHaveLength(2);
    expect(ran).toHaveBeenCalledTimes(1);
  });
});

describe('Replies shown as working', () => {
  it('include every agent with a task in progress, but only its newest reply', async () => {
    const { workingReplies, liveFor, nextProgress } = await import('../src/activity');
    const msg = (id: string, taskId?: string) => ({ id, role: 'assistant' as const, content: '', timestamp: 1,
      ...(taskId && { workstream: { by: 'agent' as const, taskId, label: taskId } }) });
    const messages = [msg('lead'), msg('old', 'a'), msg('one', 'a'), msg('two', 'b'), msg('three', 'c')];
    const stream = { tasks: [{ id: 'a', status: 'doing' }, { id: 'b', status: 'doing' }, { id: 'c', status: 'done' }] } as never;
    let run: import('../src/activity').LiveRun = { id: 'r', start: 0, status: '', agent: 'claude', text: '', streams: {} };
    run = nextProgress(run, { type: 'progress', roomId: 'x', providerId: 'chatgpt', messageId: 'two', text: 'Writing two', phase: 'answer' } as never);
    run = nextProgress(run, { type: 'progress', roomId: 'x', providerId: 'claude', messageId: 'one', text: 'Writing one', phase: 'answer' } as never);
    const working = workingReplies(run, messages as never, stream);
    expect([...working].sort()).toEqual(['one', 'two']);
    expect(liveFor(run, messages[2] as never, working)!.text).toBe('Writing one');
    // The other agent keeps its own text while the latest progress is for someone else.
    expect(liveFor(run, messages[3] as never, working)).toMatchObject({ messageId: 'two', text: 'Writing two' });
    expect(liveFor(run, messages[1] as never, working)).toBeUndefined();
    expect(liveFor(run, messages[4] as never, working)).toBeUndefined();
    expect(workingReplies(undefined, messages as never, stream).size).toBe(0);
  });
});

describe('Turning a room into a workstream', () => {
  const setupFor = (root: string, extra: Partial<WorkstreamSetup> = {}): WorkstreamSetup => ({
    name: '', template: 'general', goal: 'Make saving keep the last edit', workspacePath: root, autonomy: 'low',
    orchestrator: choice('claude'), agent: choice('claude'), ...extra });

  it('keeps the room, its conversation, changes and memory, and records when it changed', () => {
    const data = folder('room-team-data-');
    const store = new SecretAndDataStore(data);
    const root = folder();
    const room = store.createRoom('Notes', root);
    const proposal = { id: 'p1', roomId: room.id, filePath: 'a.ts', proposedBy: 'claude' as const, explanation: 'x', workspaceRoot: root,
      originalContent: 'a', newContent: 'b', unifiedDiff: '', status: 'pending' as const, createdAt: 1 };
    store.saveRoom({ ...room, autoCommands: true, diffProposals: [proposal],
      memory: { ...room.memory, decisions: ['Keep drafts by room'] },
      messages: [{ id: 'm1', role: 'user', content: 'Why does saving lose my edit?', timestamp: 1 },
        { id: 'm2', role: 'assistant', providerId: 'claude', content: 'It reads the old value.', timestamp: 2 }] });
    const before = Date.now();
    const changed = store.toWorkstream(room.id, setupFor(root, { autonomy: 'full', agents: [choice('claude'), choice('chatgpt')] }));
    expect(changed.id).toBe(room.id);
    expect(changed.name).toBe('Notes');
    expect(changed.messages.map(m => m.id)).toEqual(['m1', 'm2']);
    expect(changed.diffProposals).toEqual([proposal]);
    expect(changed.memory).toMatchObject({ goal: 'Make saving keep the last edit', decisions: ['Keep drafts by room'] });
    expect(changed.autoCommands).toBeUndefined();
    expect(changed.leadProvider).toBe('claude');
    expect(changed.workstream).toMatchObject({ goal: 'Make saving keep the last edit', autonomy: 'full', tasks: [], side: [] });
    expect(changed.workstream!.agents!.map(a => a.providerId)).toEqual(['claude', 'chatgpt']);
    expect(changed.workstream!.since).toBeGreaterThanOrEqual(before);
    // It is saved, and is now listed as a workstream.
    expect(new SecretAndDataStore(data).getRoom(room.id)!.workstream!.since).toBe(changed.workstream!.since);
    expect(() => store.toWorkstream(room.id, setupFor(root))).toThrow('This is already a workstream.');
    expect(() => store.forkRoom(room.id, 'm2')).toThrow('Workstreams can’t be forked.');
  });

  it('checks the choices like a new workstream, and an empty room needs no marker', () => {
    const store = new SecretAndDataStore(folder('room-team-data-'));
    const root = folder();
    const room = store.createRoom('Empty', null);
    expect(() => store.toWorkstream(room.id, setupFor(root, { goal: '  ' }))).toThrow('Describe the goal first.');
    expect(() => store.toWorkstream(room.id, setupFor(root, { parallel: 9 }))).toThrow('Choose from 1 to 4');
    expect(() => store.toWorkstream('missing', setupFor(root))).toThrow('Room no longer exists');
    expect(store.getRoom(room.id)!.workstream).toBeUndefined();
    const changed = store.toWorkstream(room.id, setupFor(root, { name: 'Saving' }));
    expect(changed).toMatchObject({ name: 'Saving', workspacePath: root });
    expect(changed.workstream!.since).toBeUndefined();
  });

  it('gives the orchestrator the earlier conversation as background', async () => {
    const store = new SecretAndDataStore(folder('room-team-data-'));
    const root = folder();
    let seen: Req | undefined;
    const unused = async (): Promise<never> => { throw new Error('Not expected'); };
    const engine = new OrchestratorEngine(store, {
      complete: async (_id, req) => {
        if (!req.systemPrompt.includes('You are the ORCHESTRATOR')) return reply('It reads the old value before saving.');
        seen ??= req;
        return reply('The cause is known from the chat above. Nothing more to plan.');
      },
      detectClis: unused, listOllamaModels: unused, listProviderModels: unused, testConnection: unused,
    }, new WorkspaceService(), new TerminalService(), () => {});
    const room = store.createRoom('Notes', root);
    await engine.sendUserMessage(room.id, 'Why does saving lose my last edit?');
    store.toWorkstream(room.id, setupFor(root));
    await engine.sendUserMessage(room.id, 'Make saving keep the last edit');
    expect(seen!.systemPrompt).toContain('This workstream started from a room.');
    const history = seen!.messages.map(m => m.content).join('\n');
    expect(history).toContain('Why does saving lose my last edit?');
    expect(history).toContain('It reads the old value before saving.');
    expect(seen!.messages.at(-1)!.content).toContain('Make saving keep the last edit');
    const messages = store.getRoom(room.id)!.messages;
    expect(messages.map(m => m.role)).toEqual(['user', 'assistant', 'user', 'assistant']);
    expect(messages[3].workstream).toEqual({ by: 'orchestrator' });
    // The conversation before the change is before the marker, the goal after it.
    const since = store.getRoom(room.id)!.workstream!.since!;
    expect(messages.findIndex(m => m.timestamp >= since)).toBe(2);
  });
});
