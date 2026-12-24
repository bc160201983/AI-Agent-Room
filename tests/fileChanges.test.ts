import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { prepareChange, replaceText } from '../electron/orchestrator/fileChanges';
import { OrchestratorEngine, REREAD_WARNING, REREADS_AFTER_WARNING } from '../electron/orchestrator/orchestratorEngine';
import { ReadRanges } from '../electron/orchestrator/workspaceTools';
import type { ParsedToolCall } from '../electron/providers/types';
import type { ProviderRunner } from '../electron/providers/providerRegistry';
import { SecretAndDataStore } from '../electron/services/secretStore';
import { TerminalService } from '../electron/services/terminalService';
import { WorkspaceService } from '../electron/services/workspaceService';
import type { AppSettings, DiffProposal, StreamEvent } from '../shared/types';

const dirs: string[] = [];
afterEach(() => { for (const dir of dirs.splice(0)) fs.rmSync(dir, { recursive: true, force: true }); });
function folder(files: Record<string, string | Buffer> = {}) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'room-changes-'));
  dirs.push(dir);
  for (const [name, text] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(dir, name)), { recursive: true });
    fs.writeFileSync(path.join(dir, name), text);
  }
  return dir;
}
const ws = new WorkspaceService();
const about = { proposedBy: 'claude' as const, roomId: 'room', fallback: 'Change' };
const call = (name: string, args: Record<string, unknown>): ParsedToolCall => ({ id: name, name, arguments: args });
const read = (root: string, file: string) => fs.readFileSync(path.join(root, file), 'utf8');

describe('Replacing part of a file', () => {
  it('changes only the matching passage', () => {
    expect(replaceText('a', 'one\ntwo\nthree\n', 'two', 'TWO $& $1')).toBe('one\nTWO $& $1\nthree\n');
    expect(replaceText('a', 'one\ntwo\nthree\n', 'two\n', '')).toBe('one\nthree\n');
  });
  it('keeps Windows line endings when the agent writes plain ones', () => {
    expect(replaceText('a', 'one\r\ntwo\r\nthree\r\nfour\r\n', 'two\nthree', 'two\nnew\nthree')).toBe('one\r\ntwo\r\nnew\r\nthree\r\nfour\r\n');
    expect(replaceText('a', 'a\r\nb\r\n', 'b', 'b\nc')).toBe('a\r\nb\r\nc\r\n');
    expect(replaceText('a', 'a\nb\n', 'a\r\nb', 'x\r\ny')).toBe('x\ny\n');
  });
  it('leaves the rest of a file with mixed line endings alone', () => {
    expect(replaceText('a', 'a\r\nb\nc\r\nd\n', 'b\nc', 'B\nC')).toBe('a\r\nB\nC\r\nd\n');
  });
  it('refuses text that is missing or appears more than once', () => {
    expect(() => replaceText('a.ts', 'let a = 1;\n  let b = 2;\n', 'let b  = 2;', 'x')).toThrow('not found in a.ts');
    expect(() => replaceText('a.ts', 'one\n    two();\n', '  two();\nthree', 'x')).toThrow('Line 2 looks similar');
    expect(() => replaceText('a.ts', 'x\ny\nx\n', 'x', 'z')).toThrow('appears 2 times in a.ts (lines 1, 3)');
    expect(() => replaceText('a.ts', 'aaa', 'aa', 'b')).toThrow('appears 2 times');
    expect(() => replaceText('a.ts', 'a', '', 'b')).toThrow('empty');
    expect(() => replaceText('a.ts', 'a', 'a', 'a')).toThrow('nothing to change');
  });
  it('can replace every match', () => {
    expect(replaceText('a', 'x\r\ny\r\nx\r\n', 'x', 'z\nz', true)).toBe('z\r\nz\r\ny\r\nz\r\nz\r\n');
    expect(replaceText('a', 'aaaa', 'aa', 'b', true)).toBe('bb');
  });
});

describe('Preparing changes', () => {
  it('builds each edit on the one still waiting for the same file', () => {
    const root = folder({ 'a.ts': 'one\ntwo\nthree\n' });
    const first = prepareChange(ws, root, call('edit_file', { path: 'a.ts', old_text: 'one', new_text: '1', explanation: 'First' }), about, []);
    const second = prepareChange(ws, root, call('edit_file', { path: './a.ts', old_text: 'three', new_text: '3', explanation: 'Second' }), about, [first.proposal]);
    expect(second.revised).toBe(true);
    expect(second.proposal).toMatchObject({ id: first.proposal.id, originalContent: 'one\ntwo\nthree\n', newContent: '1\ntwo\n3\n', explanation: 'First\nSecond' });
    expect(read(root, 'a.ts')).toBe('one\ntwo\nthree\n');
    ws.applyProposal(root, second.proposal);
    expect(read(root, 'a.ts')).toBe('1\ntwo\n3\n');
  });
  it('withdraws a change the agent undoes', () => {
    const root = folder({ 'a.ts': 'one' });
    const first = prepareChange(ws, root, call('edit_file', { path: 'a.ts', old_text: 'one', new_text: 'two' }), about, []).proposal;
    expect(prepareChange(ws, root, call('edit_file', { path: 'a.ts', old_text: 'two', new_text: 'one' }), about, [first]).proposal.status).toBe('withdrawn');
    const created = prepareChange(ws, root, call('propose_file_edit', { path: 'new.ts', new_content: 'x' }), about, []).proposal;
    expect(prepareChange(ws, root, call('delete_file', { path: 'new.ts' }), about, [created]).proposal).toMatchObject({ status: 'withdrawn', newContent: null });
    expect(() => prepareChange(ws, root, call('propose_file_edit', { path: 'a.ts', new_content: 'one' }), about, [])).toThrow('already has this content');
  });
  it('explains requests that cannot work', () => {
    const root = folder({ 'a.ts': 'one', 'b.ts': 'two', 'dir/c.ts': 'three', 'logo.png': Buffer.from([0x89, 0x50, 0, 0xff]) });
    const prepare = (name: string, args: Record<string, unknown>, waiting: DiffProposal[] = []) => () => prepareChange(ws, root, call(name, args), about, waiting);
    expect(prepare('edit_file', { path: 'none.ts', old_text: 'a', new_text: 'b' })).toThrow('does not exist');
    expect(prepare('delete_file', { path: 'none.ts' })).toThrow('does not exist');
    expect(prepare('delete_file', { path: 'dir' })).toThrow('is a folder');
    expect(prepare('delete_file', {})).toThrow('Missing path');
    expect(prepare('delete_file', { path: 'logo.png' })).toThrow('not a plain text file');
    expect(prepare('rename_file', { path: 'a.ts', new_path: 'b.ts' })).toThrow('already a file at b.ts');
    expect(prepare('rename_file', { path: 'a.ts' })).toThrow('Missing new_path');
    expect(prepare('delete_file', { path: '../outside.ts' })).toThrow();
    expect(prepare('rename_file', { path: 'a.ts', new_path: '../outside.ts' })).toThrow();
    expect(prepare('rename_file', { path: 'a.ts', new_path: '.env' })).toThrow('Private');
    const moved = prepare('rename_file', { path: 'a.ts', new_path: 'z.ts' })().proposal;
    expect(prepare('edit_file', { path: 'a.ts', old_text: 'one', new_text: '1' }, [moved])).toThrow('already being renamed to z.ts');
  });
});

describe('Deleting and renaming', () => {
  it('deletes a file and can bring it back exactly', () => {
    const root = folder({ 'src/old.ts': '\uFEFFkeep\r\nme' });
    const { proposal } = prepareChange(ws, root, call('delete_file', { path: 'src/old.ts', explanation: 'Unused' }), about, []);
    expect(fs.existsSync(path.join(root, 'src/old.ts'))).toBe(true);
    const applied = ws.applyProposal(root, proposal);
    expect(fs.existsSync(path.join(root, 'src/old.ts'))).toBe(false);
    expect(ws.matchesAppliedVersion(root, applied)).toBe(true);
    ws.revertProposal(root, applied);
    expect(read(root, 'src/old.ts')).toBe('\uFEFFkeep\r\nme');
  });
  it('keeps a file that changed after the delete was prepared', () => {
    const root = folder({ 'a.ts': 'one' });
    const { proposal } = prepareChange(ws, root, call('delete_file', { path: 'a.ts' }), about, []);
    fs.writeFileSync(path.join(root, 'a.ts'), 'newer work');
    expect(() => ws.applyProposal(root, proposal)).toThrow('File changed');
    expect(read(root, 'a.ts')).toBe('newer work');
    expect(ws.refreshProposal(root, proposal)).toMatchObject({ originalContent: 'newer work', newContent: null });
  });
  it('moves an edited file, then puts it back', () => {
    const root = folder({ 'a.ts': 'one\n' });
    const edit = prepareChange(ws, root, call('edit_file', { path: 'a.ts', old_text: 'one', new_text: 'two' }), about, []).proposal;
    const { proposal } = prepareChange(ws, root, call('rename_file', { path: 'a.ts', new_path: 'lib/b.ts' }), about, [edit]);
    expect(proposal).toMatchObject({ id: edit.id, filePath: 'a.ts', newPath: 'lib/b.ts', newContent: 'two\n' });
    expect(proposal.unifiedDiff).toContain('rename to lib/b.ts');
    const applied = ws.applyProposal(root, proposal);
    expect([fs.existsSync(path.join(root, 'a.ts')), read(root, 'lib/b.ts')]).toEqual([false, 'two\n']);
    expect(ws.matchesAppliedVersion(root, applied)).toBe(true);
    ws.revertProposal(root, applied);
    expect([read(root, 'a.ts'), fs.existsSync(path.join(root, 'lib/b.ts'))]).toEqual(['one\n', false]);
  });
  it('never overwrites a file that appeared at the new path', () => {
    const root = folder({ 'a.ts': 'one' });
    const { proposal } = prepareChange(ws, root, call('rename_file', { path: 'a.ts', new_path: 'b.ts' }), about, []);
    fs.writeFileSync(path.join(root, 'b.ts'), 'mine');
    expect(() => ws.applyProposal(root, proposal)).toThrow('already a file at b.ts');
    expect([read(root, 'a.ts'), read(root, 'b.ts')]).toEqual(['one', 'mine']);
    expect(fs.readdirSync(root).sort()).toEqual(['a.ts', 'b.ts']);
  });
  it('can change only the case of a name', () => {
    const root = folder({ 'readme.md': 'hello' });
    const { proposal } = prepareChange(ws, root, call('rename_file', { path: 'readme.md', new_path: 'README.md' }), about, []);
    const applied = ws.applyProposal(root, proposal);
    expect(fs.readdirSync(root)).toEqual(['README.md']);
    expect(ws.matchesAppliedVersion(root, applied)).toBe(true);
    ws.revertProposal(root, applied);
    expect(fs.readdirSync(root)).toEqual(['readme.md']);
  });
  it('combines a refreshed edit with newer work in the file', () => {
    const lines = Array.from({ length: 30 }, (_, i) => 'line ' + i);
    const root = folder({ 'a.ts': lines.join('\n') });
    const { proposal } = prepareChange(ws, root, call('edit_file', { path: 'a.ts', old_text: 'line 25', new_text: 'agent' }), about, []);
    fs.writeFileSync(path.join(root, 'a.ts'), lines.join('\n').replace('line 2\n', 'mine\n'));
    const fresh = ws.refreshProposal(root, proposal);
    expect(fresh.newContent).toBe(lines.join('\n').replace('line 2\n', 'mine\n').replace('line 25', 'agent'));
    expect(fresh.reviewNote).toContain('combined');
    expect(fresh.review).toBeUndefined();
  });
});

const reply = (text: string, toolCalls: ParsedToolCall[] = []) => ({ text, toolCalls, inputTokens: 1, outputTokens: 1, rawModel: 'demo' });
function engineFor(complete: ProviderRunner['complete'], files: Record<string, string>, change: Partial<AppSettings> = {}) {
  const store = new SecretAndDataStore(folder());
  const root = folder(files);
  store.saveSettings({ ...store.getSettings(), ...change });
  const events: StreamEvent[] = [];
  const unused = async (): Promise<never> => { throw new Error('Not expected'); };
  const engine = new OrchestratorEngine(store, { complete, detectClis: unused, listOllamaModels: unused, listProviderModels: unused, testConnection: unused },
    ws, new TerminalService(), e => events.push(e));
  return { store, root, engine, events, room: store.createRoom('Changes', root) };
}

describe('Editing during a run', () => {
  it('reviews several edits to one file together and shows one card', async () => {
    let reviews = 0;
    const s = engineFor(async (_id, req) => {
      if (req.systemPrompt.startsWith('Review this diff')) { reviews++; return reply('VERDICT: APPROVED'); }
      const round = req.messages.filter(m => m.role === 'assistant').length;
      if (round === 0) return reply('', [
        { ...call('edit_file', { path: 'a.ts', old_text: 'one', new_text: '1', explanation: 'A' }), id: '1' },
        { ...call('edit_file', { path: 'a.ts', old_text: 'two', new_text: '2', explanation: 'B' }), id: '2' }]);
      if (round === 1) return reply('', [call('read_file', { path: 'a.ts' })]);
      if (round === 2) {
        expect(req.messages.at(-1)!.content).toContain('Your changed version');
        expect(req.messages.at(-1)!.content).toContain('1\n2\nthree');
        return reply('', [call('edit_file', { path: 'a.ts', old_text: 'three', new_text: '3', explanation: 'C' })]);
      }
      return reply('Done');
    }, { 'a.ts': 'one\ntwo\nthree\n' });
    const room = await s.engine.sendUserMessage(s.room.id, 'Use digits');
    expect(reviews).toBe(2);
    expect(room.diffProposals).toHaveLength(1);
    expect(room.diffProposals[0]).toMatchObject({ status: 'pending', newContent: '1\n2\n3\n', review: { verdict: 'approved' } });
    expect(room.messages.at(-1)!.diffProposalIds).toEqual([room.diffProposals[0].id]);
    expect(s.events.filter(e => e.type === 'diff_proposed' || e.type === 'diff_updated').map(e => e.type)).toEqual(['diff_proposed', 'diff_updated']);
    expect(read(s.root, 'a.ts')).toBe('one\ntwo\nthree\n');
  });
  it('continues from what the user already applied, and respects a rejection', async () => {
    for (const answer of ['applied', 'rejected'] as const) {
      const results: string[] = [];
      const s = engineFor(async (_id, req) => {
        const round = req.messages.filter(m => m.role === 'assistant').length;
        if (round) results.push(req.messages.at(-1)!.content);
        if (round === 0) return reply('', [call('edit_file', { path: 'a.ts', old_text: 'one', new_text: '1' })]);
        if (round === 1) return reply('', [call('edit_file', { path: 'a.ts', old_text: 'two', new_text: '2' })]);
        return reply('Done');
      }, { 'a.ts': 'one\ntwo\n' }, { autoReviewEdits: false });
      // The user answers the first version while the second one is being saved.
      const settle = vi.spyOn(s.engine as unknown as { settleChange: () => Promise<unknown> }, 'settleChange');
      const original = settle.getMockImplementation() ?? Object.getPrototypeOf(s.engine).settleChange;
      let count = 0;
      settle.mockImplementation(function (this: unknown, ...args: unknown[]) {
        if (++count === 2) {
          const room = s.store.getRoom(s.room.id)!;
          const p = room.diffProposals[0];
          s.store.saveRoom({ ...room, diffProposals: [answer === 'applied' ? ws.applyProposal(s.root, p) : { ...p, status: 'rejected' }] });
        }
        return original.apply(s.engine, args);
      } as never);
      const room = await s.engine.sendUserMessage(s.room.id, 'Use digits');
      if (answer === 'applied') {
        expect(room.diffProposals.map(p => [p.status, p.originalContent, p.newContent])).toEqual([
          ['pending', '1\ntwo\n', '1\n2\n'], ['applied', 'one\ntwo\n', '1\ntwo\n']]);
        expect(room.messages.at(-1)!.diffProposalIds).toHaveLength(2);
      } else {
        expect(room.diffProposals.map(p => p.status)).toEqual(['rejected']);
        expect(results.at(-1)).toContain('Do not propose it again');
      }
    }
  });
  it('always asks before an approved delete, even when edits apply themselves', async () => {
    const s = engineFor(async (_id, req) => {
      if (req.systemPrompt.startsWith('Review this diff')) return reply('VERDICT: APPROVED');
      return req.messages.at(-1)?.role === 'tool' ? reply('Done') : reply('', [
        { ...call('delete_file', { path: 'old.ts', explanation: 'Unused' }), id: '1' },
        { ...call('rename_file', { path: 'a.ts', new_path: 'b.ts', explanation: 'Clearer' }), id: '2' }]);
    }, { 'a.ts': 'one', 'old.ts': 'two' }, { autoApplyEdits: true });
    const room = await s.engine.sendUserMessage(s.room.id, 'Tidy up');
    expect(Object.fromEntries(room.diffProposals.map(p => [p.filePath, p.status]))).toEqual({ 'old.ts': 'pending', 'a.ts': 'applied' });
    expect(room.diffProposals.find(p => p.filePath === 'old.ts')!.reviewNote).toContain('waits for your approval');
    expect(fs.readdirSync(s.root).sort()).toEqual(['b.ts', 'old.ts']);
    expect(room.memory.filesChanged).toEqual(['b.ts']);
  });
  it('offers no editing tools in a read-only room', async () => {
    const s = engineFor(async (_id, req) => {
      expect(req.tools!.map(t => t.name).filter(n => /edit|delete|rename|run_command/.test(n))).toEqual([]);
      return reply('Nothing to change');
    }, { 'a.ts': 'one' });
    s.store.patchRoom(s.room.id, { readOnlyWorkspace: true });
    await s.engine.sendUserMessage(s.room.id, 'Look');
  });
});

describe('Longer tasks', () => {
  it('shortens a conversation that grows too long and carries on, instead of stopping', async () => {
    const files = Object.fromEntries(Array.from({ length: 40 }, (_, i) => ['f' + i + '.ts', ('line ' + i + ' ' + 'y'.repeat(90) + '\n').repeat(300)]));
    const requests: { tools: boolean; first: string; size: number; last: string }[] = [];
    const s = engineFor(async (_id, req) => {
      const round = requests.push({ tools: !!req.tools, first: req.messages[0].content, last: req.messages.at(-1)!.content,
        size: req.messages.reduce((sum, m) => sum + m.content.length, 0) });
      // Six files a step, about 72,000 characters, passes the limit after six steps.
      if (round <= 6) return reply('Reading part ' + round + '.', Array.from({ length: 6 }, (_, i) => ({ ...call('read_file', { path: 'f' + ((round - 1) * 6 + i) + '.ts' }), id: round + '-' + i })));
      if (round === 7) return reply('', [call('read_file', { path: 'f0.ts' })]);
      return reply('All files read.');
    }, files, { maxToolSteps: 30, maxLeadStepsBeforeCollaborate: 50 });
    const room = await s.engine.sendUserMessage(s.room.id, 'Read every file');
    expect(requests.map(r => r.tools)).toEqual([true, true, true, true, true, true, true, true]);
    expect(requests[5].size).toBeLessThan(400_000);
    expect(requests[5].size + 72_000).toBeGreaterThan(400_000);
    expect(requests[6].size).toBeLessThan(200_000);
    expect(requests[6].first).toContain('Read every file');
    // The latest steps that fit in half the limit stay whole.
    expect(requests[6].first).toContain('4 earlier steps were shortened to one line each');
    expect(requests[6].first).toContain('- read_file f0.ts: File: f0.ts (301 lines');
    expect(requests[6].first).toContain('You wrote: Reading part 4.');
    expect(requests[6].first).not.toContain('Reading part 5.');
    // What it read before is gone, so reading it again is not a repeat.
    expect(requests[7].last).toContain('line 0');
    expect(requests[7].last).not.toContain('already');
    const answer = room.messages.at(-1)!;
    expect(answer.content).toContain('All files read.');
    expect(answer.stepLimit).toBeUndefined();
    expect(answer.steps!.filter(step => step.kind === 'memory').map(step => [step.target, step.detail]))
      .toEqual([['Conversation history', 'Shortened 4 earlier steps to make room']]);
  });
  it('works through many steps, then answers on the last one', async () => {
    let round = 0;
    const s = engineFor(async (_id, req) => {
      round++;
      if (!req.tools) {
        expect(req.systemPrompt).toContain('This is the last step');
        expect(req.closedTools?.length).toBeGreaterThan(0);
        expect(req.messages.at(-1)!.content).toContain('The next reply must be your answer');
        return reply('Eleven files are done. One is left.');
      }
      return reply('', [call('propose_file_edit', { path: 'f' + round + '.ts', new_content: 'x', explanation: 'Add' })]);
    }, {}, { maxToolSteps: 12, autoReviewEdits: false, maxLeadStepsBeforeCollaborate: 1 });
    const room = await s.engine.sendUserMessage(s.room.id, 'Create the files');
    expect(room.diffProposals).toHaveLength(11);
    expect(room.messages.at(-1)).toMatchObject({ content: 'Eleven files are done. One is left.', stepLimit: 12 });
    expect(s.events.some(e => e.type === 'escalation_triggered')).toBe(false);
  });
  it('stops an agent that keeps rereading, after one warning', async () => {
    const lines = Array.from({ length: 120 }, (_, i) => 'line ' + (i + 1)).join('\n');
    const requests: { tools: boolean; system: string; last: string; messages: string[] }[] = [];
    // As one agent did: the same lines again, and lines it had already read under shifted numbers.
    const s = engineFor(async (_id, req) => {
      const round = requests.push({ tools: !!req.tools, system: req.systemPrompt, last: req.messages.at(-1)!.content,
        messages: req.messages.filter(m => m.role === 'tool').map(m => m.content) });
      if (!req.tools) return reply('I read the code but changed nothing.');
      if (round === 1) return reply('', [call('read_file', { path: 'a.ts', start_line: 40, end_line: 100 })]);
      return reply('', [call('read_file', { path: './a.ts', start_line: 40 + round, end_line: 90 }), call('read_file', { path: 'a.ts', start_line: 40, end_line: 100 })]);
    }, { 'a.ts': lines }, { maxToolSteps: 30, maxLeadStepsBeforeCollaborate: 50 });
    const room = await s.engine.sendUserMessage(s.room.id, 'Fix it');
    // Two repeats a step: warned once the count reaches the warning, stopped after as many more, then one answer.
    expect(REREAD_WARNING).toBe(4);
    expect(REREADS_AFTER_WARNING).toBe(4);
    expect(requests.map(r => r.tools)).toEqual([true, true, true, true, true, false]);
    expect(requests[2].messages.at(-2)).toContain('You already read lines 42–90 of a.ts');
    expect(requests[2].last).toContain('You already asked for exactly this');
    expect(requests[2].last).not.toContain('times for something you already read');
    expect(requests[3].last).toContain('You have asked 4 times for something you already read');
    expect(requests.flatMap(r => r.messages).filter(m => m.includes('times for something you already read'))).toHaveLength(3);
    expect(requests[5].system).toContain('You kept asking for what you had already read');
    expect(requests[5].system).not.toContain('This is the last step');
    expect(room.messages.at(-1)).toMatchObject({ content: 'I read the code but changed nothing.', stepLimit: 6, rereading: true });
    expect(room.messages.at(-1)!.steps!.filter(step => step.state === 'skipped')).toHaveLength(8);
  });
  it('warns before stopping, even after many repeats in one step', async () => {
    const tools: boolean[] = [];
    const s = engineFor(async (_id, req) => {
      const round = tools.push(!!req.tools);
      if (round === 1) return reply('', [call('read_file', { path: 'a.ts', start_line: 1, end_line: 3 })]);
      if (round === 2) return reply('', Array.from({ length: 9 }, () => call('read_file', { path: 'a.ts', start_line: 2, end_line: 3 })));
      if (round === 3) {
        expect(req.messages.at(-1)!.content).toContain('You have asked 9 times');
        return reply('', [call('edit_file', { path: 'a.ts', old_text: 'line 2', new_text: 'line two', explanation: 'Name it' })]);
      }
      return reply('Done');
    }, { 'a.ts': 'line 1\nline 2\nline 3\n' }, { autoReviewEdits: false, maxLeadStepsBeforeCollaborate: 50 });
    const room = await s.engine.sendUserMessage(s.room.id, 'Rename line 2');
    expect(tools).toEqual([true, true, true, true]);
    expect(room.messages.at(-1)).toMatchObject({ content: 'Done' });
    expect(room.messages.at(-1)!.rereading).toBeUndefined();
  });
  it('starts the count again after a change, so new reading is not stopped', async () => {
    let round = 0;
    const results: string[] = [];
    const s = engineFor(async (_id, req) => {
      round++;
      const tool = req.messages.at(-1)!;
      if (tool.role === 'tool') results.push(tool.content);
      if (round <= 3) return reply('', [call('read_file', { path: 'a.ts', start_line: 1, end_line: 3 }), call('read_file', { path: 'a.ts', start_line: 2, end_line: 3 })]);
      if (round === 4) return reply('', [call('edit_file', { path: 'a.ts', old_text: 'line 2', new_text: 'line two', explanation: 'Name it' })]);
      if (round <= 7) return reply('', [call('read_file', { path: 'a.ts', start_line: 1, end_line: 3 })]);
      return reply('Done');
    }, { 'a.ts': 'line 1\nline 2\nline 3\n' }, { autoReviewEdits: false, maxLeadStepsBeforeCollaborate: 50 });
    const room = await s.engine.sendUserMessage(s.room.id, 'Rename line 2');
    // 5 repeats before the change: warned, and the change cleared the count, so reading the changed file goes on.
    expect(results[2]).toContain('You have asked 5 times');
    expect(results[4]).toContain('line two');
    expect(results.slice(5).every(r => r.includes('You already asked for exactly this'))).toBe(true);
    expect(room.messages.at(-1)).toMatchObject({ content: 'Done' });
    expect(room.messages.at(-1)!.rereading).toBeUndefined();
    expect(room.messages.at(-1)!.stepLimit).toBeUndefined();
  });
  it('counts only lines it really got as read', async () => {
    const long = Array.from({ length: 300 }, (_, i) => 'x'.repeat(100) + i).join('\n');
    let results: string[] = [];
    const s = engineFor(async (_id, req) => {
      results = req.messages.filter(m => m.role === 'tool').map(m => m.content);
      const round = req.messages.filter(m => m.role === 'assistant').length;
      if (round === 0) return reply('', [call('read_file', { path: 'long.ts', start_line: 1 }), call('read_file', { path: 'gone.ts', start_line: 1, end_line: 50 })]);
      if (round === 1) return reply('', [call('read_file', { path: 'long.ts', start_line: 200, end_line: 210 }), call('read_file', { path: 'gone.ts', start_line: 5, end_line: 10 })]);
      return reply('Done');
    }, { 'long.ts': long }, { maxLeadStepsBeforeCollaborate: 50 });
    await s.engine.sendUserMessage(s.room.id, 'Read');
    // The first read stopped at its size limit, before line 200, and the other file was missing.
    expect(results[0]).toContain('...[truncated]');
    expect(results[0]).not.toContain('x'.repeat(100) + '199');
    expect(results[1]).toContain('Workspace error');
    expect(results[2]).toContain('x'.repeat(100) + '199');
    expect(results[3]).toContain('Workspace error');
  });
  it('knows which lines were read, under any numbers', () => {
    const read = new ReadRanges();
    const at = (args: Record<string, unknown>) => ReadRanges.of(call('read_file', { path: 'src/a.ts', ...args }))!;
    expect(ReadRanges.of(call('read_file', { path: 'a.ts' }))).toBeUndefined();
    expect(ReadRanges.of(call('search_files', { query: 'x', start_line: 1 }))).toBeUndefined();
    expect(at({ start_line: 10 })).toEqual({ path: 'src/a.ts', first: 10, last: 259 });
    expect(at({ end_line: 20 })).toEqual({ path: 'src/a.ts', first: 1, last: 20 });
    expect(at({ start_line: 30.7, end_line: 5 })).toEqual({ path: 'src/a.ts', first: 30, last: 30 });
    read.add(at({ start_line: 100, end_line: 150 }));
    read.add(at({ start_line: 151, end_line: 200 }));
    expect(read.has(at({ start_line: 120, end_line: 190 }))).toBe(true);
    expect(read.has(ReadRanges.of(call('read_file', { path: '.\\src\\a.ts', start_line: 140, end_line: 160 }))!)).toBe(true);
    expect(read.has(at({ start_line: 99, end_line: 120 }))).toBe(false);
    expect(read.has(at({ start_line: 190, end_line: 201 }))).toBe(false);
    expect(read.has(ReadRanges.of(call('read_file', { path: 'src/b.ts', start_line: 120, end_line: 130 }))!)).toBe(false);
    read.clear();
    expect(read.has(at({ start_line: 120, end_line: 130 }))).toBe(false);
  });
  it('does not mark a normal answer as cut short', async () => {
    const s = engineFor(async () => reply('Hello'), {});
    expect((await s.engine.sendUserMessage(s.room.id, 'Hi')).messages.at(-1)!.stepLimit).toBeUndefined();
  });
  it('answers early when a single step is too large to shorten', async () => {
    const s = engineFor(async (_id, req) => req.tools ? reply('x'.repeat(450_000), [call('list_files', { offset: req.messages.length })]) : reply('Summary'), {},
      { maxLeadStepsBeforeCollaborate: 50 });
    const room = await s.engine.sendUserMessage(s.room.id, 'Read everything');
    expect(room.messages.at(-1)).toMatchObject({ content: 'Summary', stepLimit: 2 });
  });
  it('carries on past the size limit when its steps can be shortened', async () => {
    let round = 0;
    const s = engineFor(async (_id, req) => !req.tools ? reply('Summary')
      : ++round < 6 ? reply('x'.repeat(150_000), [call('list_files', { offset: req.messages.length })]) : reply('Done'), {},
      { maxLeadStepsBeforeCollaborate: 50 });
    const room = await s.engine.sendUserMessage(s.room.id, 'Read everything');
    expect(room.messages.at(-1)!.content.endsWith('Done')).toBe(true);
    expect(room.messages.at(-1)!.stepLimit).toBeUndefined();
  });
  it('raises limits still at the old defaults once, and keeps chosen ones', () => {
    const dir = folder();
    const file = path.join(dir, 'settings.json');
    fs.writeFileSync(file, JSON.stringify({ maxToolSteps: 6, maxLeadStepsBeforeCollaborate: 4, maxLeadSecondsBeforeCollaborate: 45 }));
    const store = new SecretAndDataStore(dir);
    const settings = store.getSettings();
    expect(settings).toMatchObject({ maxToolSteps: 30, maxLeadStepsBeforeCollaborate: 4, maxLeadSecondsBeforeCollaborate: 180, limitsVersion: 2 });
    store.saveSettings({ ...settings, maxToolSteps: 6 });
    expect(store.getSettings().maxToolSteps).toBe(6);
  });
});
