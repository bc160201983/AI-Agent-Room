import { DiffProposal, Room, TerminalResult } from '../../shared/types';
import { SecretAndDataStore } from '../services/secretStore';
import { WorkspaceService } from '../services/workspaceService';
import { EventEmitter } from './runManager';

type RunCommand = (room: Room, command: string, signal: AbortSignal, timeout: number) => Promise<TerminalResult>;

export class VerificationService {
  constructor(
    private readonly store: SecretAndDataStore,
    private readonly workspace: WorkspaceService,
    private readonly emit: EventEmitter,
    private readonly runCommand: RunCommand
  ) {}

  // Check the same proposal versions at both ends of the command, including any intervening revert.
  private matches(room: Room, selected: DiffProposal[]) {
    const root = room.workspacePath;
    return !!root && !room.readOnlyWorkspace && selected.length > 0 && selected.every(original => {
      const current = room.diffProposals.find(p => p.id === original.id);
      return current?.status === 'applied' && current.appliedAt === original.appliedAt &&
        current.newContent === original.newContent && this.workspace.matchesAppliedVersion(root, original);
    });
  }

  async check(initial: Room, selected: DiffProposal[], signal: AbortSignal, manual = false) {
    signal.throwIfAborted();
    const command = initial.testCommand.trim();
    const ready = this.matches(initial, selected);
    if (manual && !command) throw new Error('Enter a test command in Terminal first.');
    if (manual && !ready) throw new Error('Check the workspace and applied file version before testing.');
    if (!ready || !command) return { room: initial, report: 'Untested. Changes are pending or unavailable for verification.' };

    const result = await this.runCommand(initial, command, signal, 900_000);
    signal.throwIfAborted();
    const latest = this.store.getRoom(initial.id);
    if (!latest) throw new Error('Room no longer exists');
    const unchanged = latest.workspacePath === initial.workspacePath && this.matches(latest, selected);
    const verification: NonNullable<DiffProposal['verification']> = {
      status: !unchanged || result.killed ? 'untested' : result.exitCode === 0 ? 'passed' : 'failed',
      command, timestamp: Date.now(),
      reason: !unchanged ? 'The file changed during verification.' : result.killed ? 'The command stopped early.' : undefined,
    };
    const ids = new Set(selected.map(p => p.id));
    const room = this.store.saveRoom({
      ...latest,
      diffProposals: latest.diffProposals.map(p => ids.has(p.id) && p.status === 'applied' ? { ...p, verification } : p),
    });
    this.emit({ type: 'room_updated', room });
    const report = verification.reason ? 'Untested. ' + verification.reason :
      ['Verification ' + verification.status, command, (result.stdout + '\n' + result.stderr).slice(-3500)].join('\n');
    return { room, report };
  }
}
