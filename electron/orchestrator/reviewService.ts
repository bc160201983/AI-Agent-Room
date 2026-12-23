import { AppSettings, DiffProposal, ProviderId, Room } from '../../shared/types';
import { WorkspaceService } from '../services/workspaceService';
import { SecretAndDataStore } from '../services/secretStore';
import { ProviderRouter } from './providerRouter';
import { WorkLog } from './workLog';
import { EventEmitter } from './runManager';

export class ReviewService {
  constructor(private store: SecretAndDataStore, private workspace: WorkspaceService,
    private router: ProviderRouter, private emit: EventEmitter) {}

  async prepare(room: Room, proposal: DiffProposal, reviewer: ProviderId | undefined,
    settings: AppSettings, signal: AbortSignal, log?: WorkLog): Promise<DiffProposal> {
    if (!settings.autoReviewEdits || !reviewer) {
      return { ...proposal, reviewNote: settings.autoReviewEdits
        ? 'Waiting for a separate reviewer. You can review manually.' : 'Manual review required.' };
    }
    this.emit({ type: 'status', roomId: room.id, text: 'Reviewing ' + proposal.filePath });
    const reviewed = log?.start(reviewer, 'review', proposal.filePath);
    try {
      const res = await this.router.inspect(room, reviewer, settings, signal, () => ({
        systemPrompt: 'Review this diff for correctness and missing tests. First line must be exactly VERDICT: APPROVED or VERDICT: CHANGES_REQUESTED. Then explain briefly.',
        messages: [{ role: 'user', content: [room.memory.goal, proposal.explanation, proposal.unifiedDiff].join('\n\n') }],
      }), { exclude: [proposal.proposedBy] }, log);
      const verdictLine = res.response.text.trim().split(/\r?\n/, 1)[0].trim();
      // An incomplete review may be missing the problems it was about to list.
      const verdict = verdictLine === 'VERDICT: APPROVED' && !res.response.truncated ? 'approved'
        : verdictLine === 'VERDICT: CHANGES_REQUESTED' ? 'changes_requested' : 'comment';
      proposal = { ...proposal, review: {
        verdict, reviewerProvider: res.providerId, reviewerModel: res.model,
        timestamp: Date.now(), comments: res.response.text,
      }};
      reviewed?.(verdict === 'approved' ? 'Approved' : verdict === 'comment' ? 'Needs review' : 'Changes requested');
      if (verdict !== 'approved') return { ...proposal, reviewNote: 'No explicit approval. Review this change manually.' };
    } catch (error) {
      signal.throwIfAborted();
      reviewed?.('Review unavailable', 'failed');
      return { ...proposal, reviewNote: 'Review incomplete. ' + (error instanceof Error ? error.message : String(error)) };
    }
    signal.throwIfAborted();
    const latest = this.store.getRoom(room.id);
    if (!latest || latest.workspacePath !== room.workspacePath || latest.readOnlyWorkspace) {
      throw new Error('The workspace changed during review.');
    }
    const saved = latest.diffProposals.find(p => p.id === proposal.id);
    // The user may have answered an earlier version of this change during the review.
    if (saved && saved.status !== 'pending') return proposal;
    const current = this.store.getSettings();
    if (settings.autoApplyEdits && proposal.newContent === null) {
      return { ...proposal, reviewNote: 'Deleting a file always waits for your approval.' };
    }
    if (settings.autoApplyEdits && current.autoApplyEdits && current.autoReviewEdits && latest.workspacePath) {
      try {
        return this.workspace.applyProposal(latest.workspacePath, proposal, latest.readOnlyWorkspace);
      } catch (error) {
        return { ...proposal, reviewNote: String(error) };
      }
    }
    return proposal;
  }
}
