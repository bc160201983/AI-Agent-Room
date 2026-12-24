import { AppSettings, CouncilEntry, ProviderConfig, ProviderId, Room, RoomMessage } from '../../shared/types';
import { enabledProviders, ProviderRouter } from './providerRouter';
import { EventEmitter } from './runManager';
import { ChatTurnMessage, ParsedToolCall } from '../providers/types';
import { SecretAndDataStore } from '../services/secretStore';
import { WorkspaceService } from '../services/workspaceService';
import { COLLAB_TOOLS } from './tools';
import { WorkLog } from './workLog';
import { fileTools, inspectWorkspace } from './workspaceTools';
import { changeTools, prepareChange } from './fileChanges';
import { formatMemoryForPrompt } from './contextManager';
import { changeLabel } from '../../shared/changes';

type Save = (room: Room, msg: RoomMessage) => Room;

// Every teammate works at the same time, so each one gets a shorter turn than a lead agent.
export const teamSteps = (settings: AppSettings) => Math.max(1, Math.min(6, settings.maxToolSteps));

export function pending(cfg: ProviderConfig): CouncilEntry {
  return { providerId: cfg.id, model: cfg.model, mode: cfg.mode, content: '', status: 'pending',
    tokens: { input: 0, output: 0 }, costUsd: 0, durationMs: 0 };
}

export class Collaboration {
  constructor(private router: ProviderRouter, private emit: EventEmitter, private update: Save,
    private prompt: (room: Room, cfg: ProviderConfig, settings: AppSettings) => string,
    private store: SecretAndDataStore, private workspace: WorkspaceService,
    private track: (roomId: string, message: RoomMessage, signal: AbortSignal, onStop?: (saved: RoomMessage) => void) => WorkLog) {}

  private request(room: Room, msg: RoomMessage) {
    const original = msg.warRoom?.request || msg.council?.request;
    if (original) return original;
    const idx = room.messages.findIndex(m => m.id === msg.id);
    const question = room.messages.slice(0, idx).reverse().find(m => m.role === 'user')?.content;
    return question || room.memory.goal || msg.warRoom?.triggerReason || 'Review this task';
  }

  private waiting(room: Room, entry: CouncilEntry) {
    return room.diffProposals.filter(p => p.status === 'pending' && entry.diffProposalIds?.includes(p.id));
  }

  // Council agents may suggest changes. Only the user's Apply action can write these to disk.
  private propose(room: Room, msg: RoomMessage, entry: CouncilEntry, call: ParsedToolCall, log: WorkLog) {
    const filePath = String(call.arguments.path || '');
    const finish = log.start(entry.providerId, 'edit', filePath || 'File');
    try {
      const latest = this.store.getRoom(room.id);
      if (!msg.council || !latest?.workspacePath || latest.readOnlyWorkspace || latest.workspacePath !== room.workspacePath) {
        finish('Unavailable in this workspace', 'skipped');
        return 'File proposals are unavailable. Explain the suggested changes in the answer.';
      }
      const { proposal, revised } = prepareChange(this.workspace, latest.workspacePath, call,
        { proposedBy: entry.providerId, roomId: room.id, fallback: 'Council suggestion' }, this.waiting(latest, entry));
      proposal.reviewNote = 'Council suggestion. Review the comparison before applying.';
      const linked = [...new Set([...(msg.diffProposalIds || []), proposal.id])];
      this.store.saveRoom({
        ...latest, diffProposals: [proposal, ...latest.diffProposals.filter(p => p.id !== proposal.id)],
        messages: latest.messages.map(m => m.id === msg.id ? { ...m, diffProposalIds: linked } : m),
      });
      msg.diffProposalIds = linked;
      entry.diffProposalIds = [...new Set([...(entry.diffProposalIds || []), proposal.id])];
      finish(proposal.status === 'withdrawn' ? 'Withdrawn' : 'Pending review', 'done', {proposalId: proposal.id});
      this.emit({type: revised ? 'diff_updated' : 'diff_proposed', roomId: room.id, proposal});
      return proposal.status === 'withdrawn' ? 'Your suggestion for ' + proposal.filePath + ' was withdrawn, because it no longer changes the file.'
        : (revised ? 'Updated your' : 'Created a') + ' pending proposal for ' + changeLabel(proposal) + '. The file on disk is unchanged. Further edits build on your proposed version.';
    } catch (error) {
      finish('Could not prepare change', 'failed');
      return error instanceof Error ? error.message : String(error);
    }
  }

  private async respond(room: Room, msg: RoomMessage, entry: CouncilEntry, request: string,
    settings: AppSettings, signal: AbortSignal, log: WorkLog) {
    const cfg = settings.providers[entry.providerId];
    const messages: ChatTurnMessage[] = [{ role: 'user', content: request }];
    const available = room.workspacePath
      ? COLLAB_TOOLS.filter(t => fileTools.has(t.name) || (msg.council && !room.readOnlyWorkspace && changeTools.has(t.name)))
      : [];
    const maxSteps = available.length ? teamSteps(settings) : 1;
    const seen = new Set<string>();
    let toolCount = 0;
    const system = msg.warRoom
      ? 'You are a specialist debugger. Respect the attached evidence and constraints. Give the root cause, a minimal fix and verification steps.'
      : [this.prompt(room, cfg, settings),
        'Respond independently to the Council. Use the available workspace tools when you need evidence. Cite files and lines.',
        'Only suggest a file edit when the user requests an implementation. A suggestion is pending manual approval.',
        'Do not run commands or edit the workspace directly. Finish with a concise answer.'].join('\n');
    for (let i = 0; i < maxSteps; i++) {
      const last = i + 1 === maxSteps;
      const result = await this.router.call(room.id, entry.providerId, settings, () => ({
        systemPrompt: last ? system + '\nAnswer now using the evidence available. Do not request more tools.' : system,
        onWork: (kind, target) => log.start(entry.providerId, kind, target),
        onPlan: plan => log.plan(entry.providerId, plan),
        messages, images: this.store.attachments.imagesFor(room, msg.id), tools: last ? undefined : available, closedTools: available, cwd: room.workspacePath || undefined, readOnly: true, signal,
      }), { single: true, messageId: msg.id, phase: 'answer' });
      signal.throwIfAborted();
      const { response, costUsd, model } = result;
      entry.model = model;
      entry.tokens.input += response.inputTokens;
      entry.tokens.output += response.outputTokens;
      entry.costUsd = Number((entry.costUsd + costUsd).toFixed(6));
      msg.costUsd = Number(((msg.costUsd || 0) + costUsd).toFixed(6));
      if (last || !response.toolCalls.length) {
        if (!response.text.trim() && !entry.diffProposalIds?.length) throw new Error('No answer returned. Try again.');
        entry.content = response.text || 'A proposed change is ready for review.';
        return;
      }
      messages.push({role:'assistant', content:response.text, toolCalls:response.toolCalls, replay:response.replay});
      for (const call of response.toolCalls) {
        signal.throwIfAborted();
        const shown: Pick<ChatTurnMessage, 'image'> = {};
        let content = 'This tool is unavailable in Council. Use the available evidence.';
        const key = call.name + JSON.stringify(call.arguments);
        if (call.error) content = call.error;
        else if (++toolCount > maxSteps * 2) content = 'Tool limit reached. Finish the answer.';
        else if (fileTools.has(call.name)) {
          content = await inspectWorkspace(this.workspace, room, entry.providerId, call, log, signal, seen.has(key),
            this.waiting(this.store.getRoom(room.id) ?? room, entry), shown);
        } else if (changeTools.has(call.name)) {
          content = this.propose(room, msg, entry, call, log);
          seen.clear();
        }
        seen.add(key);
        messages.push({role:'tool', toolCallId:call.id, toolName:call.name, content, ...shown});
      }
      signal.throwIfAborted();
      this.update(room, msg);
    }
  }

  async collect(room: Room, msg: RoomMessage, settings: AppSettings, signal: AbortSignal, retry?: ProviderId) {
    const group = msg.warRoom || msg.council;
    if (!group) throw new Error('No team responses for this message.');
    if (retry && group.workspacePath !== undefined && group.workspacePath !== room.workspacePath)
      throw new Error('Reopen the original folder before retrying this response.');
    const entries = group.entries;
    const request = this.request(room, msg);
    const retryIndex = retry ? entries.findIndex(e => e.providerId === retry) : -1;
    const previous = entries[retryIndex];
    const synthesis = group.synthesis;
    const content = msg.content;
    if (retry) {
      if (!previous || !settings.providers[retry].enabled) throw new Error('Enable this agent before retrying.');
      entries[retryIndex] = pending(settings.providers[retry]);
      group.synthesis = undefined;
      if (msg.warRoom) msg.content = '';
    }
    const log = this.track(room.id, msg, signal, saved => {
      const team = saved.warRoom || saved.council;
      if (!team) return;
      team.entries = team.entries.map(entry => {
        if (entry.status !== 'pending' || (retry && retry !== entry.providerId)) return entry;
        // A cancelled retry hasn't replaced the evidence behind the old comparison.
        if (retry) {
          team.synthesis = synthesis;
          saved.content = content;
          if (previous.status === 'done') return previous;
        }
        return { ...entry, status: 'stopped' };
      });
    });
    room = this.update(room, msg);
    await Promise.all(entries.map(async (entry, idx) => {
      const id = entry.providerId;
      if (retry && retry !== id) return;
      const start = Date.now();
      try {
        await this.respond(room, msg, entry, request, settings, signal, log);
        signal.throwIfAborted();
        entries[idx] = { ...entry, status: 'done', durationMs: Date.now() - start };
      } catch (e) {
        signal.throwIfAborted();
        entries[idx] = { ...entry, status: 'error', error: e instanceof Error ? e.message : String(e),
          durationMs: Date.now() - start };
      }
      signal.throwIfAborted();
      room = this.update(room, msg);
      this.emit({ type: 'council_entry', roomId: room.id, messageId: msg.id, entry: entries[idx] });
    }));
    signal.throwIfAborted();
    const done = entries.filter(e => e.status === 'done');
    if (done.length && (msg.warRoom || (done.length > 1 && !retry))) {
      return this.synthesize(room, msg, settings, signal);
    }
    return room;
  }

  async synthesize(room: Room, msg: RoomMessage, settings: AppSettings, signal: AbortSignal, judge?: ProviderId) {
    const group = msg.council || msg.warRoom;
    if (!group) throw new Error('No team responses to combine.');
    if (group.workspacePath !== undefined && group.workspacePath !== room.workspacePath)
      throw new Error('Reopen the original folder before combining responses.');
    const proposals = group.entries.filter(e => e.status === 'done');
    if (!proposals.length) throw new Error('Retry a response before asking for a synthesis.');
    const selected = judge || room.judgeProvider;
    const judgeId = settings.providers[selected].enabled ? selected : enabledProviders(settings)[0]?.id;
    if (!judgeId) throw new Error('Enable a judge in Settings.');
    this.emit({ type: 'status', roomId: room.id, text: 'Combining team responses' });
    for (let i = proposals.length - 1; i > 0; i--) {
      const j = Math.floor(Math.random() * (i + 1));
      [proposals[i], proposals[j]] = [proposals[j], proposals[i]];
    }
    const blindKey = proposals.map((p, i) => ({ label: 'Proposal ' + String.fromCharCode(65 + i), providerId: p.providerId }));
    const latest = this.store.getRoom(room.id);
    const responses = proposals.map((e,i) => {
      const changes = latest?.diffProposals.filter(p => e.diffProposalIds?.includes(p.id)) || [];
      return [blindKey[i].label, e.content, ...changes.map(p => changeLabel(p) + ' (' + p.status + ')\n' + p.unifiedDiff)]
        .join('\n').slice(0, 48000);
    });
    const content = ['Original task and evidence', this.request(room, msg), formatMemoryForPrompt(room.memory), ...responses].join('\n\n');
    const log = this.track(room.id, msg, signal);
    const res = await this.router.inspect(room, judgeId, settings, signal, () => ({
      systemPrompt: msg.warRoom ? 'War Room Coordinator. Compare diagnoses against the task. Provide one justified fix and verification steps.'
        : 'Blind Council Judge. Evaluate the anonymous proposals against the original request and constraints. Identify agreement, conflicts, evidence and a prioritized final plan. Refer to proposal letters. Verify claims against project files when needed.',
      messages: [{ role: 'user', content }], images: this.store.attachments.imagesFor(room, msg.id),
    }), { messageId: msg.id, phase: 'judge' }, log);
    signal.throwIfAborted();
    const synthesis = { providerId: res.providerId, model: res.model, content: res.response.text, costUsd: res.costUsd };
    if (msg.council) msg.council.synthesis = { ...synthesis, blindKey, fallbackFrom: res.fallbackFrom };
    if (msg.warRoom) {
      msg.warRoom.synthesis = synthesis;
      msg.content = synthesis.content;
    }
    msg.costUsd = Number(((msg.costUsd || 0) + res.costUsd).toFixed(6));
    return this.update(room, msg);
  }
}
