import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import {
  isIgnoredDirectoryName,
  resolveSafePath,
  WorkspaceService,
} from '../electron/services/workspaceService';
import { createEmptyMemory } from '../shared/pricing';

const tempDirs: string[] = [];

function makeTempDir(): string {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'ai-agent-room-ws-'));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  for (const d of tempDirs.splice(0)) {
    fs.rmSync(d, { recursive: true, force: true });
  }
});

describe('WorkspaceService', () => {
  it('blocks path traversal outside workspace root', () => {
    const root = makeTempDir();
    expect(() => resolveSafePath(root, '../outside.txt')).toThrow(/escapes workspace/i);
    expect(() => resolveSafePath(root, path.resolve(root, '..', 'secret.txt'))).toThrow(
      /escapes workspace/i
    );
  });

  it('ignores heavy build, worktree, capture, and package directories', () => {
    expect(isIgnoredDirectoryName('target-live')).toBe(true);
    expect(isIgnoredDirectoryName('wt-saros')).toBe(true);
    expect(isIgnoredDirectoryName('fps-captures')).toBe(true);
    expect(isIgnoredDirectoryName('kyty-capture-build')).toBe(true);
    expect(isIgnoredDirectoryName('pkg-main')).toBe(true);
    expect(isIgnoredDirectoryName('src')).toBe(false);
    expect(isIgnoredDirectoryName('gcore')).toBe(false);
  });

  it('searches source files and supports line-ranged reads cleanly', () => {
    const root = makeTempDir();
    fs.mkdirSync(path.join(root, 'src'), { recursive: true });
    fs.mkdirSync(path.join(root, 'target-live'), { recursive: true });
    fs.writeFileSync(
      path.join(root, 'src/queue.rs'),
      'fn a() {}\nfn submit_command_ring() {}\nfn b() {}\n',
      'utf8'
    );
    fs.writeFileSync(
      path.join(root, 'target-live/ignored.rs'),
      'fn submit_command_ring() {}\n',
      'utf8'
    );

    const svc = new WorkspaceService();
    const hits = svc.searchInFiles(root, 'submit_command_ring');
    expect(hits).toHaveLength(1);
    expect(hits[0].filePath).toBe('src/queue.rs');
    expect(hits[0].line).toBe(2);

    const slice = svc.readFile(root, 'src/queue.rs', { startLine: 2, endLine: 2 });
    expect(slice.content).toContain('2: fn submit_command_ring() {}');
    expect(slice.totalLines).toBe(4);
  });

  it('enforces Read-Only workspace lock on apply, revert, and exportMemory', () => {
    const root = makeTempDir();
    const svc = new WorkspaceService();
    const proposal = svc.createDiffProposal(
      root,
      'protected.rs',
      'pub fn x() {}',
      'claude',
      'r1',
      'Test'
    );
    expect(() => svc.applyProposal(root, proposal, true)).toThrow(/Read-Only/i);
    expect(() => svc.revertProposal(root, proposal, true)).toThrow(/Read-Only/i);
    expect(() => svc.exportMemoryToWorkspace(root, createEmptyMemory(), true)).toThrow(/Read-Only/i);
    expect(fs.existsSync(path.join(root, 'protected.rs'))).toBe(false);
  });

  it('creates unified diff, applies edit, and cleanly reverts existing and new files', () => {
    const root = makeTempDir();
    const svc = new WorkspaceService();

    const target = path.join(root, 'hello.ts');
    fs.writeFileSync(target, 'export const v = 1;\n', 'utf8');

    const proposal = svc.createDiffProposal(
      root,
      'hello.ts',
      'export const v = 2;\n',
      'claude',
      'room-1',
      'Bump version'
    );
    expect(proposal.unifiedDiff).toContain('-export const v = 1;');
    expect(proposal.unifiedDiff).toContain('+export const v = 2;');

    const applied = svc.applyProposal(root, proposal);
    expect(applied.status).toBe('applied');
    expect(fs.readFileSync(target, 'utf8')).toBe('export const v = 2;\n');

    const reverted = svc.revertProposal(root, applied);
    expect(reverted.status).toBe('reverted');
    expect(fs.readFileSync(target, 'utf8')).toBe('export const v = 1;\n');

    const newProposal = svc.createDiffProposal(
      root,
      'nested/newFile.ts',
      'export const fresh = true;\n',
      'chatgpt',
      'room-1',
      'Create new file'
    );
    expect(newProposal.originalContent).toBeNull();
    const appliedNew = svc.applyProposal(root, newProposal);
    expect(fs.existsSync(path.join(root, 'nested/newFile.ts'))).toBe(true);

    svc.revertProposal(root, appliedNew);
    expect(fs.existsSync(path.join(root, 'nested/newFile.ts'))).toBe(false);
  });
});
