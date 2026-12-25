import { SendOptions } from '../../shared/attachments';
import { validateAttachments } from '../services/attachments';
import { WorkLog, commandLabel, FinishStep } from './workLog';
import { fileTools, inspectWorkspace, ReadRanges } from './workspaceTools';
import { VerificationService } from './verification';
import { pipelineTeam, resolveLead } from '../../shared/team';
import crypto from 'node:crypto';
import {
  AppSettings,
  ConsultationEvent,
  ContextHealth,
  DiffProposal,
  MemoryState,
  ProviderConfig,
  ProviderId,
  Room,
  RoomMessage,
} from '../../shared/types';
import { PROVIDER_IDS, PROVIDER_META } from '../../shared/pricing';
import { ProviderRunner } from '../providers/providerRegistry';
import { ChatTurnMessage } from '../providers/types';
import { SecretAndDataStore } from '../services/secretStore';
import { TerminalService } from '../services/terminalService';
import { WorkspaceService } from '../services/workspaceService';
import {
  analyzeContextHealth,
  buildCleanHistory,
  buildDeterministicBrief,
  buildEscalationPacket,
  compactConversation,
  contentSize,
  contextLimit,
  formatMemoryForPrompt,
  getActiveMessagesWindow,
  shortenedNote,
} from './contextManager';
import { CostTracker } from './costTracker';
import { hasExplicitStuckSignal, StuckDetector } from './stuckDetector';
import { RunManager, EventEmitter, runWithTimeBox } from './runManager';
import { Patience } from './patience';
import { enabledProviders, ProviderRouter } from './providerRouter';
import { ReviewService } from './reviewService';
import { Collaboration, pending } from './collaboration';
import { COLLAB_TOOLS } from './tools';
import { awaitingApproval } from '../../shared/workSteps';
import { CommandApprovals } from './commandApprovals';
import { changeTools, prepareChange } from './fileChanges';
import { WorkstreamRunner, type AgentTask } from './workstream';
import { GitService } from '../services/gitService';
import { SideChats } from './sideChat';
import { changeKind, changeLabel, currentPath, filesAfter } from '../../shared/changes';
import { runsWithoutAsking } from '../../shared/autonomy';
import { agentIds } from '../../shared/workstream';

// What one message has used and done so far. Handing over to another agent continues the same turn.
interface Turn {
  handoffs: number;
  steps: number;
  started: number;
  // Reset by each change or passing command, along with the time that didn't count since then.
  progressAt: number;
  pausedMs: number;
  declined: Set<string>;
  attempts: Map<string, number>;
  // What the agent has read since its last change or command, how often it asked again for something
  // it already had, the count when it was warned about that, and whether it is stopped for it.
  read: ReadRanges;
  repeats: number;
  warnedAt?: number;
  rereading?: boolean;
  changes: Set<string>;
  // Set when a workstream gave this agent one task.
  task?: AgentTask;
  // The user's messages this agent has read. In a workstream each agent at work reads every one.
  heard: Set<string>;
  // A task's own copy of the project. The agent reads, edits and runs commands there.
  folder?: string;
  message?: RoomMessage;
}

export interface CommandOutcome {
  outcome: 'skipped' | 'declined' | 'passed' | 'failed';
  report: string;
  output: string;
  exitCode: number | null;
}

function newTurn(task?: Turn['task']): Turn {
  const now = Date.now();
  return { handoffs: 0, steps: 0, started: now, progressAt: now, pausedMs: 0,
    declined: new Set(), attempts: new Map(), read: new ReadRanges(), repeats: 0, changes: new Set(), task, heard: new Set() };
}

// A change or a command can change what is on disk, so reading again after one is new work.
function changedDisk(turn: Turn) {
  turn.attempts.clear();
  turn.read.clear();
  turn.repeats = 0;
  turn.warnedAt = undefined;
}

// An agent that keeps asking for what it already read is warned once. After this many more such requests it
// answers with what it has, so a workstream's orchestrator can move on. One agent spent 23 steps this way.
export const REREAD_WARNING = 4;
export const REREADS_AFTER_WARNING = 4;
const rereadWarning = (count: number) => 'You have asked ' + count + ' times for something you already read. Everything you read is above' +
  ' in this conversation. Stop reading: make the change now, or finish with your answer and say what is blocking you.' +
  ' If you keep asking again for what you have, this message is stopped.';

// Messages the user sends while an agent works join its conversation as a message from the user.
function addNotes(messages: ChatTurnMessage[], notes: { text: string }[]) {
  const text = (notes.length > 1 ? 'While you were working, the user sent these messages.' : 'While you were working, the user sent this message.')
    + ' Take it into account from here on:\n\n' + notes.map(n => n.text.trim()).join('\n\n');
  const last = messages.at(-1);
  if (last?.role === 'user') messages[messages.length - 1] = { ...last, content: last.content + '\n\n' + text };
  else messages.push({ role: 'user', content: text, note: true });
}
export const MAX_NOTE_CHARS = 20_000;

const LAST_STEP = 'This is the last step for this message, so tools are closed. Give your answer now: what is done, how it was checked, and exactly what is left to do.';
const REREAD_STOP = 'You kept asking for what you had already read, so tools are closed. Give your answer now: what is done, how it was checked, and exactly what is left to do.';

// A summary of older messages that takes longer than this holds up the work, so the quick summary is used instead.
export const SUMMARY_TIME_MS = 60_000;
// Messages that stay as they are when older ones are summarized.
const KEEP_RECENT = 4;

// What older messages came down to. They end before the message with this ID.
interface Summary { brief: string; before: string; count: number }

export class OrchestratorEngine {
  private readonly stuckDetector = new StuckDetector();
  private readonly costTracker: CostTracker;
  private readonly runs: RunManager;
  // Messages for the agent working in a room, and how many agent loops are running there.
  private readonly notes = new Map<string, { id: string; text: string }[]>();
  private readonly listening = new Map<string, number>();
  // In a workstream the orchestrator reads the user's messages too, before its next turn.
  private readonly forOrchestrator = new Map<string, { id: string; text: string }[]>();
  private readonly orchestrating = new Set<string>();
  private readonly router: ProviderRouter;
  private readonly reviews: ReviewService;
  private readonly team: Collaboration;
  private readonly verification: VerificationService;
  private readonly workstreams: WorkstreamRunner;
  private readonly sides: SideChats;
  private readonly approvals: CommandApprovals;
  private readonly getEnabledProviders = enabledProviders;
  // The message each agent is writing, by room. Agents working on tasks at the same time each have their own.
  private readonly tracked = new Map<string, {
    message: RoomMessage;
    signal: AbortSignal;
    onStop?: (saved: RoomMessage) => void;
  }>();

  constructor(
    private readonly store: SecretAndDataStore,
    private registry: ProviderRunner,
    private readonly workspace: WorkspaceService,
    private readonly terminal: TerminalService,
    private readonly emit: EventEmitter,
    // Workstreams use Git for branches and for each task's own copy.
    git: GitService = new GitService()
  ) {
    this.costTracker = new CostTracker(store);
    workspace.keepPicture = (...picture) => store.attachments.keepOpened(...picture);
    this.runs = new RunManager(event => {
      if (event.type === 'run_complete') {
        // Messages nobody read stay in the room's queue and send as the next message.
        this.notes.delete(event.roomId);
        this.forOrchestrator.delete(event.roomId);
        this.finishWork(event.roomId);
        this.workstreams.release(event.roomId);
      }
      emit(event);
    });
    this.approvals = new CommandApprovals(emit);
    this.router = new ProviderRouter(registry, this.costTracker, emit, workspace);
    this.verification = new VerificationService(store, workspace, emit, this.runCommand.bind(this));
    this.reviews = new ReviewService(store, workspace, this.router, emit);
    this.team = new Collaboration(this.router, emit, (room, msg) => {
      const saved = this.updateMessageInRoom(room, msg);
      emit({ type: 'message_updated', roomId: room.id, message: msg });
      return saved;
    }, (room, cfg, settings) => this.buildSystemPrompt(room, cfg, settings, 'none'),
      store, workspace, this.track.bind(this));
    this.sides = new SideChats(store, this.router, emit);
    this.workstreams = new WorkstreamRunner(store, this.router, workspace, emit, {
      append: this.append.bind(this), update: this.updateMessageInRoom.bind(this),
      track: (roomId, message, signal, task) => this.track(roomId, message, signal, undefined, task),
      images: room => this.store.attachments.imagesFor(room),
      command: (room, provider, command, state, log, signal) => this.performCommand(room, provider, command, state, log, signal),
      hear: (roomId, on) => {
        if (on) this.orchestrating.add(roomId);
        else { this.orchestrating.delete(roomId); this.forOrchestrator.delete(roomId); }
      },
      // No agent works while the orchestrator takes its turn, so messages no agent read yet are done with too.
      takeNotes: roomId => {
        const notes = this.forOrchestrator.get(roomId) ?? [];
        this.forOrchestrator.delete(roomId);
        this.notes.delete(roomId);
        return notes;
      },
      tidy: this.tidier.bind(this),
      runAgent: async (room, provider, settings, task, signal, folder) => {
        const turn = newTurn(task);
        turn.folder = folder;
        await this.runLeadLoop(room, provider, task.label, '', settings, signal, undefined, turn);
        return turn.message;
      },
      runCheck: async (roomId, command, cwd, signal) => {
        const runId = crypto.randomUUID();
        const result = await this.terminal.runCommand({ command, cwd, runId, signal, timeoutMs: 15 * 60_000,
          onChunk: (stream, text) => { if (!signal.aborted) this.emit({ type: 'terminal_chunk', roomId, runId, stream, text }); } });
        signal.throwIfAborted();
        this.emit({ type: 'terminal_done', roomId, result });
        return { passed: result.exitCode === 0 && !result.killed, exitCode: result.exitCode, output: (result.stdout + '\n' + result.stderr).trim() };
      },
    }, git);
  }

  private track(roomId: string, message: RoomMessage, signal: AbortSignal, onStop?: (saved: RoomMessage) => void, task?: string) {
    this.tracked.set(task ? roomId + '\n' + task : roomId, { message, signal, onStop });
    return new WorkLog(roomId, message, signal, this.emit);
  }

  // Finalize synchronously on Stop, before another run can own this room.
  // Merge the interrupted work into the latest saved message, never a stale room.
  private finishWork(roomId: string) {
    for (const key of [...this.tracked.keys()]) if (key === roomId || key.startsWith(roomId + '\n')) this.finishTracked(roomId, key);
  }

  private finishTracked(roomId: string, key: string) {
    const tracked = this.tracked.get(key);
    this.tracked.delete(key);
    if (!tracked) return;
    const onStop = tracked.signal.aborted ? tracked.onStop : undefined;
    if (!onStop && !tracked.message.steps?.length && !tracked.message.plans?.length) return;
    try {
      const room = this.store.getRoom(roomId);
      const message = room?.messages.find(m => m.id === tracked.message.id);
      if (!room || !message) return;
      const steps = tracked.message.steps?.map(s => s.state === 'running'
        ? { ...s, state: 'stopped' as const, finishedAt: Date.now() } : s);
      const plans = tracked.message.plans;
      if (!onStop && JSON.stringify(steps) === JSON.stringify(message.steps)
        && JSON.stringify(plans) === JSON.stringify(message.plans)) return;
      if (steps) message.steps = steps;
      if (plans) message.plans = plans;
      onStop?.(message);
      this.emit({type:'room_updated', room: this.store.saveRoom(room)});
    } catch (err) {
      this.emit({type:'run_error', roomId, error: 'Could not save the activity history. ' + String(err)});
    }
  }

  private settings() {
    const settings = this.store.getSettings();
    if (this.registry.available) {
      for (const cfg of Object.values(settings.providers)) {
        if (cfg.enabled && !this.registry.available(cfg.id)) cfg.enabled = false;
      }
    }
    return settings;
  }

  abortRoom(id: string) { return this.runs.stop(id); }

  // Passes a message to the agent working in a room. It reads it before its next step, so its
  // current step isn't interrupted. In a workstream the agents at work and the orchestrator each read it.
  // Returns false when nobody there can read it right now.
  addNote(roomId: string, note: { id: string; text: string }) {
    const text = typeof note?.text === 'string' ? note.text.trim().slice(0, MAX_NOTE_CHARS) : '';
    const agents = !!this.listening.get(roomId);
    if (!text || typeof note.id !== 'string' || !this.runs.active(roomId) || !(agents || this.orchestrating.has(roomId))) return false;
    const add = (queues: Map<string, { id: string; text: string }[]>) => {
      const notes = queues.get(roomId) ?? [];
      if (!notes.some(n => n.id === note.id)) notes.push({ id: note.id, text });
      queues.set(roomId, notes);
    };
    if (agents) add(this.notes);
    if (this.orchestrating.has(roomId)) add(this.forOrchestrator);
    return true;
  }
  isRunning(id: string) { return this.runs.active(id); }
  abortAll() { this.runs.stopAll(); }
  askSide(roomId: string, question: string) {
    return this.current(roomId).workstream ? this.workstreams.ask(roomId, question, this.settings(), text => this.passOn(roomId, text)) : this.sides.ask(roomId, question, this.settings());
  }

  // A workstream's side chat passes the user's instruction to the orchestrator: as a note while it works, otherwise as a message that starts it.
  private passOn(roomId: string, text: string): 'read' | 'started' | 'busy' {
    if (this.isRunning(roomId)) return this.addNote(roomId, { id: crypto.randomUUID(), text }) ? 'read' : 'busy';
    // The run takes as long as the work does, so it isn't waited for. Its problems show in the room.
    void this.sendUserMessage(roomId, text).catch((error: unknown) =>
      this.emit({ type: 'run_error', roomId, error: error instanceof Error ? error.message : String(error) }));
    return 'started';
  }
  stopSide(roomId: string) { return this.workstreams.stopSide(roomId) || this.sides.stop(roomId); }
  commandRequests() { return this.approvals.list(); }
  answerCommand(id: string, approved: boolean) { return this.approvals.answer(id, approved); }
  private current(id: string) {
    const room = this.store.getRoom(id);
    if (!room) throw new Error('Room no longer exists');
    return room;
  }

  private async runRoom(room: Room, provider: ProviderId, work: (signal: AbortSignal) => Promise<Room>) {
    const result = await this.runs.run(room.id, provider, work);
    // IPC callers expect a room even when Stop interrupted the operation.
    return result ?? this.store.getRoom(room.id) ?? room;
  }

  private append(roomId: string, message: RoomMessage) {
    const latest = this.current(roomId);
    const saved = this.store.saveRoom({ ...latest, messages: [...latest.messages, message] });
    this.emit({ type: 'message_added', roomId, message });
    return saved;
  }

  private updateMessageInRoom(room: Room, updatedMsg: RoomMessage) {
    const latest = this.current(room.id);
    return this.store.saveRoom({ ...latest, messages: latest.messages.map(m => m.id === updatedMsg.id ? updatedMsg : m) });
  }

  getCostTracker(): CostTracker {
    return this.costTracker;
  }

  getContextHealth(roomId: string): ContextHealth {
    const room = this.store.getRoom(roomId);
    const settings = this.settings();
    if (!room) {
      return {
        usedTokens: 0,
        budgetTokens: settings.contextBudgetTokens,
        ratio: 0,
        status: 'fresh',
        activeMessageCount: 0,
        compactedMessageCount: 0,
        hasBrief: false,
      };
    }
    return analyzeContextHealth(room, settings.contextBudgetTokens);
  }
  private pickBackupProvider(
    settings: AppSettings,
    exclude: ProviderId[],
    preferredRoles: string[] = []
  ): ProviderId | undefined {
    const enabled = this.getEnabledProviders(settings).filter((p) => !exclude.includes(p.id));
    if (enabled.length === 0) return undefined;
    for (const role of preferredRoles) {
      const match = enabled.find((p) => p.role === role);
      if (match) return match.id;
    }
    return enabled[0].id;
  }

  private parseMentionOverride(
    prompt: string,
    enabledIds: ProviderId[]
  ): { providerOverride?: ProviderId; cleanPrompt: string } {
    const match = prompt.match(/^\s*@(claude|chatgpt|gemini|ollama|openrouter)\b[:,\s]*/i);
    if (!match) return { cleanPrompt: prompt };
    const candidate = match[1].toLowerCase() as ProviderId;
    if (!enabledIds.includes(candidate)) {
      return { cleanPrompt: prompt };
    }
    return {
      providerOverride: candidate,
      cleanPrompt: prompt.slice(match[0].length).trim() || prompt,
    };
  }

  private buildSystemPrompt(
    room: Room,
    provider: ProviderConfig,
    settings: AppSettings,
    rules: 'none' | 'lead' | 'task' = 'lead'
  ): string {
    const enabled = this.getEnabledProviders(settings);
    const teammates = enabled
      .filter((p) => p.id !== provider.id)
      .map((p) => `- ${p.id} (${PROVIDER_META[p.id].shortLabel}, role: ${p.role}, model: ${p.model})`)
      .join('\n');

    const memoryBlock = formatMemoryForPrompt(room.memory);

    let workspaceBlock = 'No local workspace folder attached.';
    if (room.workspacePath) {
      const roNote = room.readOnlyWorkspace
        ? ' [READ-ONLY LOCKED: NEVER attempt to write/modify files; provide exact code patches in your reply instead]'
        : '';
      workspaceBlock = `Attached workspace: ${room.workspacePath}${roNote}`;
    }

    const context = [
      `You are ${PROVIDER_META[provider.id].label} acting as **${provider.role.toUpperCase()}** inside AI Agent Room.` +
        (rules === 'task' ? ' The role says what you are best at. It does not limit what you may do for your task.' : ''),
      provider.customPrompt ? `Custom instructions: ${provider.customPrompt}` : '',
      '',
      '=== SHARED ROOM MEMORY (CLEAN STATE) ===',
      memoryBlock,
      '',
      ...(rules === 'task' ? [] : ['=== TEAMMATES IN THIS ROOM ===', teammates || 'No other models currently enabled.', '']),
      '=== WORKSPACE ===',
      workspaceBlock,
    ];
    const undecided = room.workstream ? [] : room.diffProposals.filter(p => p.status === 'pending').slice(0, 12);
    if (undecided.length) {
      context.push('=== CHANGES WAITING FOR THE USER ===', 'These are proposed but not on disk. Do not propose the same change again.',
        ...undecided.map(p => '- ' + changeLabel(p) + ' (' + changeKind(p) + ', by ' + p.proposedBy + '): ' + p.explanation.split('\n')[0].slice(0, 160)));
    }
    if (rules === 'none') return context.filter(Boolean).join('\n');
    const editing = room.readOnlyWorkspace
      ? '4. Workspace is READ-ONLY: do NOT edit files or run mutating commands; inspect relevant files only and present exact targeted diagnosis & patch recommendations.'
      : '4. Change files with `edit_file` for part of a file, `propose_file_edit` for a new file or a full rewrite, `rename_file` and `delete_file`. Read a file before you change it. Keep each change small, and do not use commands to edit files.' +
        // The CLI's own tools are off so every change goes through the room. Agents took that for a read-only project.
        (provider.mode === 'cli' && room.workspacePath ? ' Your CLI’s own edit and shell tools are off on purpose, so it may say it is in plan or read-only mode. That does not apply here:' +
          ' the project is writable through these room tools, and `run_command` runs commands. Never stop or block a task because of plan mode, read-only mode or your role.' : '');
    if (rules === 'task') {
      return [...context, '=== RULES ===',
        '1. Do only the task you were given. Say so if you notice something else that needs work, but leave it.',
        '2. Read the related code first and follow how the project already does things. Each step takes time, so ask for everything you need at once:' +
          ' several reads and searches in one step, and whole functions rather than small slices. What you read stays in this conversation, so never read it again unless a note here says earlier steps were shortened.',
        '3. Respect every PINNED INVARIANT and NEVER repeat any DEAD-END already tried.',
        editing,
        '5. Check your work, for example by running the tests, when you can. Never say something works if you did not check it.',
        '6. Finish with a short report: what you changed, how you checked it, and anything that is not done or still uncertain.',
      ].filter(Boolean).join('\n');
    }
    return [
      ...context,
      '=== COLLABORATION RULES ===',
      `1. Focus limit: after ${settings.maxLeadStepsBeforeCollaborate} steps or ${settings.maxLeadSecondsBeforeCollaborate}s without a change or a passing command, the team is called in. If you are stuck, call \`consult_model\` or \`record_dead_end\` instead of spinning.`,
      '2. Follow the evidence across the entire project. Read related code, tests and documentation together with read_project when useful.',
      '3. Respect every PINNED INVARIANT and NEVER repeat any DEAD-END already tried.',
      editing,
      `5. You have ${settings.maxToolSteps} steps for this message. Use them to finish the job: make the changes, check them, then give a short summary of what is done and what is not.`,
    ]
      .filter(Boolean)
      .join('\n');
  }

  private formatAttachedFiles(room: Room, attachedFiles?: string[]): string {
    if (!room.workspacePath || !attachedFiles?.length) return '';
    const blocks: string[] = [];
    for (const rel of attachedFiles) {
      try {
        const res = this.workspace.readFile(room.workspacePath, rel, { maxChars: 12_000 });
        blocks.push(`--- Attached File: ${rel} ---\n\`\`\`\n${res.content}\n\`\`\``);
      } catch (err) {
        blocks.push(
          `--- Attached File: ${rel} (unreadable: ${err instanceof Error ? err.message : String(err)}) ---`
        );
      }
    }
    return blocks.join('\n\n');
  }

  async compactRoomContext(
    roomId: string,
    options: { keepRecent?: number; useModel?: boolean; signal?: AbortSignal } = {}
  ): Promise<{ room: Room; health: ContextHealth }> {
    let room = this.current(roomId);
    if (!options.signal) {
      const result = await this.runs.run(roomId, room.leadProvider, signal =>
        this.compactRoomContext(roomId, { ...options, signal }));
      if (result) return result;
      room = this.store.getRoom(roomId) ?? room;
      return { room, health: analyzeContextHealth(room, this.settings().contextBudgetTokens) };
    }

    const settings = this.settings();
    const summary = await this.summarize(room, settings, Math.max(2, options.keepRecent ?? KEEP_RECENT), options.signal, options.useModel !== false);
    options.signal.throwIfAborted();
    return summary ? this.saveSummary(roomId, summary) : { room, health: analyzeContextHealth(room, settings.contextBudgetTokens) };
  }

  // Summarizes everything but the latest messages. Nothing is saved yet.
  // beside: work goes on meanwhile, so it leaves the live view alone, takes its time, and fails if no agent can write it.
  private async summarize(room: Room, settings: AppSettings, keepRecent: number, signal: AbortSignal, useModel = true, beside = false): Promise<Summary | undefined> {
    const { activeMessages } = getActiveMessagesWindow(room);
    if (activeMessages.length <= keepRecent) return undefined;

    const cutoffIndex = activeMessages.length - keepRecent;
    const toCompact = activeMessages.slice(0, cutoffIndex);
    let distilledBrief = buildDeterministicBrief(room.memory.rollingBrief, toCompact, room.memory);

    // A workstream names its team, so nobody else writes its summary.
    const team = room.workstream && [room.workstream.orchestrator.providerId, ...agentIds(room.workstream)];
    const enabled = this.getEnabledProviders(settings).filter(p => !team || team.includes(p.id));
    if (useModel && enabled.length > 0) {
      const summarizer = enabled.find((p) => p.role === 'researcher') || enabled[0];
      // A slow summary would hold up the work, so after a while the quick summary is used instead.
      const late = new AbortController();
      const timer = setTimeout(() => late.abort(), beside ? SUMMARY_TIME_MS * 5 : SUMMARY_TIME_MS);
      try {
        if (!beside) this.emit({
          type: 'status',
          roomId: room.id,
          text: `Compacting ${toCompact.length} older messages via ${PROVIDER_META[summarizer.id].shortLabel} to prevent context confusion...`,
        });
        const transcript = toCompact
          .map((m) => {
            const speaker =
              m.role === 'user'
                ? 'USER'
                : m.providerId
                  ? PROVIDER_META[m.providerId].shortLabel.toUpperCase()
                  : 'SYSTEM';
            return `[${speaker}]: ${m.content.slice(0, 1400)}`;
          })
          .join('\n\n');

        const res = await this.router.call(room.id, summarizer.id, settings, () => ({
          systemPrompt:
            'Distill this engineering conversation into a crisp, high-signal technical brief under 350 words with 4 bullet sections: 1) Confirmed Facts & Code Paths, 2) Decisions Made, 3) Dead-Ends Already Tried (Do Not Repeat), 4) Current Open Issue. Omit chatter.',
          messages: [
            {
              role: 'user',
              content: `${room.memory.rollingBrief ? `Existing Brief:\n${room.memory.rollingBrief}\n\n` : ''}Conversation to compact:\n${transcript}`,
            },
          ],
          signal: AbortSignal.any([signal, late.signal]),
        }), { only: team, quiet: beside });
        if (res.response.text.trim() && !res.response.truncated) {
          distilledBrief = res.response.text.trim();
        } else if (beside) throw new Error('The summary was not finished.');
      } catch (error) {
        // The quick summary will do when a message is waiting for it.
        if (beside) throw error;
      } finally {
        clearTimeout(timer);
      }
    } else if (beside) throw new Error('No agent can write a summary.');
    return { brief: distilledBrief, before: activeMessages[cutoffIndex].id, count: toCompact.length };
  }

  private saveSummary(roomId: string, summary: Summary) {
    const room = this.current(roomId);
    const updatedMemory: MemoryState = {
      ...room.memory,
      rollingBrief: summary.brief,
      updatedAt: Date.now(),
    };

    const markerMsg: RoomMessage = {
      id: crypto.randomUUID(),
      role: 'system',
      content: `Context compacted (${summary.count} older turns distilled into Rolling Brief). Models now see a fresh, focused context window.`,
      timestamp: Date.now(),
      compactionMarker: {
        compactedCount: summary.count,
        briefPreview: summary.brief.slice(0, 260),
      },
    };

    // Insert visual marker right before boundary message
    const boundaryFullIdx = room.messages.findIndex((m) => m.id === summary.before);
    const nextMessages = [...room.messages];
    if (boundaryFullIdx >= 0) {
      nextMessages.splice(boundaryFullIdx, 0, markerMsg);
    } else {
      nextMessages.push(markerMsg);
    }

    const updatedRoom = this.store.saveRoom({
      ...room,
      compactedBeforeMessageId: summary.before,
      memory: updatedMemory,
      messages: nextMessages,
    });

    const health = analyzeContextHealth(updatedRoom, this.settings().contextBudgetTokens);
    this.emit({ type: 'memory_updated', roomId, memory: updatedMemory });
    this.emit({ type: 'context_compacted', roomId, health, brief: summary.brief });
    this.emit({ type: 'room_updated', room: updatedRoom });
    return { room: updatedRoom, health };
  }

  // A run can add messages for hours. Its older ones are summarized beside the work once the room gets crowded.
  // Call the result between steps, when no agent is writing: a finished summary is saved then, never under an agent's hands.
  private tidier(roomId: string, signal: AbortSignal) {
    let ready: Summary | undefined;
    let writing = false;
    // After a failure it waits for a few more messages before it asks again.
    let waitFor = 0;
    return (ending = false) => {
      if (signal.aborted) return;
      try {
        const summary = ready;
        ready = undefined;
        if (summary) this.saveSummary(roomId, summary);
        const settings = this.settings();
        if (ending || writing || !settings.autoCompactContext) return;
        const room = this.current(roomId);
        const health = analyzeContextHealth(room, settings.contextBudgetTokens);
        // It takes out at least as many messages as it keeps, so long reports don't mean a summary at every step.
        if (health.status !== 'crowded' || health.activeMessageCount < Math.max(KEEP_RECENT * 2, waitFor)) return;
        writing = true;
        this.summarize(room, settings, KEEP_RECENT, signal, true, true)
          .then(summary => { ready = summary; waitFor = 0; }, () => { waitFor = health.activeMessageCount + KEEP_RECENT; })
          .finally(() => { writing = false; });
      } catch {
        // The work matters more. The next message summarizes the room before it starts.
      }
    };
  }

  async sendUserMessage(
    roomId: string,
    rawPrompt: string,
    options: SendOptions = {}
  ): Promise<Room> {
    let room = this.current(roomId);
    const settings = this.settings();
    const enabled = this.getEnabledProviders(settings);
    const enabledIds = enabled.map((p) => p.id);

    const mode = options.modeOverride || room.mode;
    const { providerOverride, cleanPrompt } = mode === 'lead' && !room.workstream
      ? this.parseMentionOverride(rawPrompt, enabledIds)
      : { providerOverride: undefined, cleanPrompt: rawPrompt };
    const files = options.attachments || [];
    validateAttachments(files);
    const attachedFiles = [...(options.attachedFiles || []), ...files.map(f => f.name)];
    const snippets = files.map(file => file.kind === 'image'
      ? 'Attached image: ' + file.name
      : '--- Attached file: ' + file.name + (file.truncated ? ' (opening excerpt)' : '') + ' ---\n' + file.data + '\n--- End of file ---');
    const leadId = room.workstream?.orchestrator.providerId ?? (providerOverride || resolveLead(settings, room.leadProvider));
    this.costTracker.resetTaskCost(roomId);
    return this.runRoom(room, leadId, async signal => {
      try {
        room = this.current(roomId);
        // Keep the current request outside the summary.
        const preHealth = analyzeContextHealth(room, settings.contextBudgetTokens);
        if (settings.autoCompactContext && preHealth.status === 'crowded' && preHealth.activeMessageCount > 5) {
          const compacted = await this.compactRoomContext(roomId, {
            signal,
          });
          signal.throwIfAborted();
          room = compacted.room;
        }

        const userMsg: RoomMessage = {
          id: crypto.randomUUID(),
          role: 'user',
          content: rawPrompt.trim(),
          timestamp: Date.now(),
          attachedFiles: attachedFiles.length ? attachedFiles : undefined,
          imageSet: this.store.attachments.saveImages(files),
        };

        room = {
          ...room,
          mode,
          messages: [...room.messages, userMsg],
        };
        if (!room.memory.goal && cleanPrompt) {
          room.memory = {
            ...room.memory,
            goal: cleanPrompt.slice(0, 240),
            updatedAt: Date.now(),
          };
          this.emit({ type: 'memory_updated', roomId, memory: room.memory });
        }
        room = this.store.saveRoom(room);
        this.emit({ type: 'message_added', roomId, message: userMsg });

        if (!enabled.length) throw new Error('Connect an agent in Settings to start.');
        const attachedContent = [this.formatAttachedFiles(room, options.attachedFiles), ...snippets].filter(Boolean).join('\n\n');
        if (room.workstream) {
          await this.workstreams.run(roomId, attachedContent, settings, signal);
        } else if (mode === 'council') {
          await this.runCouncilMode(room, cleanPrompt, attachedContent, settings, signal);
        } else if (mode === 'pipeline') {
          await this.runPipelineMode(room, cleanPrompt, attachedContent, settings, signal);
        } else {
          await this.runLeadLoop(room, leadId, cleanPrompt, attachedContent, settings, signal);
        }
        signal.throwIfAborted();
        return this.current(roomId);
      } catch (err) {
        const latest = this.store.getRoom(roomId);
        if (!latest || signal.aborted) return latest || room;
        const error = err instanceof Error ? err.message : String(err);
        this.emit({ type: 'run_error', roomId, error });
        return this.append(roomId, { id: crypto.randomUUID(), role: 'system',
          content: 'Error: ' + error, timestamp: Date.now() });
      }
    });
  }


  private async runLeadLoop(
    initialRoom: Room, startingProvider: ProviderId, problemStatement: string, attachedContent: string, settings: AppSettings,
    signal: AbortSignal, escalationBanner?: { reason: string; from?: ProviderId }, turn: Turn = newTurn()
  ): Promise<Room> {
    // While an agent works in steps, messages from the user can reach it between steps.
    const id = initialRoom.id;
    this.listening.set(id, (this.listening.get(id) ?? 0) + 1);
    try {
      return await this.leadLoop(initialRoom, startingProvider, problemStatement, attachedContent, settings, signal, escalationBanner, turn);
    } finally {
      const left = (this.listening.get(id) ?? 1) - 1;
      if (left > 0) this.listening.set(id, left);
      else this.listening.delete(id);
    }
  }

  private async leadLoop(
    initialRoom: Room,
    startingProvider: ProviderId,
    problemStatement: string,
    attachedContent: string,
    settings: AppSettings,
    signal: AbortSignal,
    escalationBanner?: { reason: string; from?: ProviderId },
    turn: Turn = newTurn()
  ): Promise<Room> {
    let room = initialRoom;
    let activeProviderId = startingProvider;

    let unproductiveSteps = 0;
    let collaboratedThisTurn = turn.handoffs > 0;
    const runStart = turn.started;
    const task = turn.task;
    // A task with a copy of its own works there. The room keeps its own folder, so this view of it is never saved.
    const here = (r: Room): Room => turn.folder ? { ...r, workspacePath: turn.folder, readOnlyWorkspace: false } : r;
    const attemptedSteps: string[] = [];
    let latestEvidence = '';
    // A task waits out a plan limit or an outage, so its work so far isn't lost.
    const patience = task && new Patience(signal, task.reassigned);

    // An agent working on one task gets its instructions, not the whole conversation.
    const loopMessages: ChatTurnMessage[] = task ? [{ role: 'user', content: task.brief }]
      : buildCleanHistory(room, settings.contextBudgetTokens, attachedContent);
    // Where the instructions end. A conversation that grows too long keeps them and shortens what came after.
    let head = loopMessages.length;

    const assistantMsg: RoomMessage = {
      id: crypto.randomUUID(),
      role: 'assistant',
      providerId: activeProviderId,
      model: settings.providers[activeProviderId].model,
      mode: settings.providers[activeProviderId].mode,
      agentRole: settings.providers[activeProviderId].role,
      content: '',
      timestamp: Date.now(),
      consultations: [],
      diffProposalIds: [],
      isAutoEscalation: escalationBanner,
      ...(task && { workstream: { by: 'agent' as const, taskId: task.id, label: task.label } }),
      tokens: { input: 0, output: 0 },
      costUsd: 0,
    };

    room = this.append(room.id, assistantMsg);
    turn.message = assistantMsg;
    const log = this.track(room.id, assistantMsg, signal, undefined, task?.id);

    // The last step is for the answer, so tools need at least one step before it.
    const maxSteps = Math.max(2, settings.maxToolSteps);
    const leadStepLimit = Math.max(1, settings.maxLeadStepsBeforeCollaborate);
    const leadTimeBudgetMs = Math.max(0, settings.maxLeadSecondsBeforeCollaborate * 1000);
    // The orchestrator decides what happens when a workstream's agent is stuck.
    const hasTeammates = !task && turn.handoffs < settings.maxHandoffsPerTurn && this.getEnabledProviders(settings).some((p) => p.id !== activeProviderId);

    // Changes from the current reply. Several edits to one file are reviewed and shown together.
    const held = new Map<string, { proposal: DiffProposal; answers: { answer: ChatTurnMessage; edited: FinishStep }[] }>();
    const waiting = () => [...[...held.values()].map(h => h.proposal), ...this.current(room.id).diffProposals
      .filter(p => p.status === 'pending' && turn.changes.has(p.id) && !held.has(p.id))];
    const settle = async () => {
      for (const [id, { proposal, answers }] of held) {
        const started = Date.now();
        let report: string, detail: string, saved: DiffProposal | undefined;
        try {
          const outcome = await this.settleChange(here(room), proposal, assistantMsg, activeProviderId, settings, signal, log, turn.folder);
          ({ report, detail, proposal: saved } = outcome);
          if (saved) turn.changes.add(saved.id);
        } catch (e) {
          signal.throwIfAborted();
          report = 'Failed to propose edit: ' + (e instanceof Error ? e.message : String(e));
          detail = 'Could not prepare change';
        }
        turn.pausedMs += Date.now() - started;
        for (const { answer, edited } of answers) {
          answer.content = report;
          edited(detail, saved ? 'done' : 'failed', saved && { proposalId: saved.id });
        }
        held.delete(id);
      }
      room = this.current(room.id);
    };

    while (turn.steps < maxSteps) {
      const step = turn.steps++;
      if (signal.aborted) break;

      // Messages the user sent during the last step reach the agent before this one.
      const notes = (this.notes.get(room.id) ?? []).filter(n => !turn.heard.has(n.id));
      if (notes.length) {
        // A workstream's orchestrator clears them at its next turn, so every agent at work reads each one.
        if (turn.task) for (const n of notes) turn.heard.add(n.id);
        else this.notes.delete(room.id);
        addNotes(loopMessages, notes);
        assistantMsg.notes = [...(assistantMsg.notes ?? []), ...notes.map(n => ({ ...n, at: Date.now() }))];
        room = this.updateMessageInRoom(room, assistantMsg);
        this.emit({ type: 'message_updated', roomId: room.id, message: assistantMsg });
        this.emit({ type: 'note_read', roomId: room.id, messageId: assistantMsg.id, noteIds: notes.map(n => n.id) });
      }

      // Time spent writing, or waiting for the user or a reviewer, doesn't count against the lead.
      // Real progress starts the count again, so long work isn't mistaken for being stuck.
      const elapsedMs = Date.now() - turn.progressAt - turn.pausedMs;
      const activeCfg = settings.providers[activeProviderId];
      this.emit({
        type: 'status',
        roomId: room.id,
        text: task ? `${task.label.split(' · ')[0]} · ${PROVIDER_META[activeProviderId].shortLabel} · step ${step + 1}/${maxSteps}`
          : `${PROVIDER_META[activeProviderId].shortLabel} (${activeCfg.role}) · step ${step + 1}/${maxSteps}`,
        step: step + 1,
        maxSteps,
        elapsedMs,
      });

      const view = here(room);
      const tools = COLLAB_TOOLS.filter(t => (!view.readOnlyWorkspace && view.workspacePath) || (t.name !== 'run_command' && !changeTools.has(t.name)))
        .filter(t => !task || !['consult_model', 'request_handoff', 'update_memory'].includes(t.name));
      // A conversation that has grown too long is shortened, so the work carries on instead of stopping.
      if (contentSize(loopMessages) > contextLimit(activeProviderId)) {
        const shortened = compactConversation(loopMessages, head, contextLimit(activeProviderId));
        head = shortened.head;
        if (shortened.steps) {
          // What it read is no longer in the conversation, so reading it again is not a repeat.
          changedDisk(turn);
          log.start(activeProviderId, 'memory', 'Conversation history')(shortenedNote(shortened.steps));
        }
      }
      // Finish with an answer while there is still room for one, instead of stopping without a word.
      const last = step + 1 >= maxSteps || contentSize(loopMessages) > contextLimit(activeProviderId) || !!turn.rereading;

      // Compute remaining time-box for lead before forcing collaboration
      const remainingLeadMs =
        hasTeammates && !collaboratedThisTurn && leadTimeBudgetMs > 0
          ? Math.max(1000, leadTimeBudgetMs - elapsedMs)
          : 0;

      const ask = () => runWithTimeBox(signal, remainingLeadMs, (attemptSignal, writing) =>
        this.router.call(room.id, activeProviderId, settings, (cfg) => ({
          systemPrompt: this.buildSystemPrompt(view, cfg, settings, task ? 'task' : 'lead') + (last ? '\n' + (turn.rereading ? REREAD_STOP : LAST_STEP) : ''),
          messages: loopMessages, images: this.store.attachments.imagesFor(room),
          tools: last ? undefined : tools,
          closedTools: tools,
          cwd: view.workspacePath || undefined,
          readOnly: view.readOnlyWorkspace,
          onWork: (kind, target) => {
            writing(false);
            return log.start(cfg.id, kind, target);
          },
          onPlan: plan => log.plan(cfg.id, plan),
          onWriting: () => writing(),
          signal: attemptSignal,
        }), {messageId: assistantMsg.id, phase: 'answer', only: task?.team})
      );
      const boxed = await ask().catch(async error => {
        if (!patience) throw error;
        for (;;) {
          if (await patience.after(error, activeProviderId, () => log) !== 'again') throw error;
          try { return await ask(); } catch (e) { error = e; }
        }
      });
      patience?.answered();
      turn.pausedMs += boxed.writingMs;

      signal.throwIfAborted();
      room = this.current(room.id);
      if (boxed.timedOut && hasTeammates && !collaboratedThisTurn) {
        collaboratedThisTurn = true;
        const reason = `Time-box reached (${settings.maxLeadSecondsBeforeCollaborate}s without solution)`;
        room = await this.triggerFastCollaboration(
          room,
          assistantMsg,
          activeProviderId,
          problemStatement,
          reason,
          attemptedSteps,
          latestEvidence,
          settings,
          signal
        );
        return room;
      }

      const callRes = boxed.value!;
      activeProviderId = callRes.providerId;
      assistantMsg.providerId = callRes.providerId;
      assistantMsg.model = callRes.model;
      assistantMsg.mode = callRes.mode;
      assistantMsg.agentRole = settings.providers[callRes.providerId].role;
      if (callRes.fallbackFrom && !assistantMsg.isFallback) {
        assistantMsg.isFallback = callRes.fallbackFrom;
      }
      assistantMsg.tokens = {
        input: (assistantMsg.tokens?.input || 0) + callRes.response.inputTokens,
        output: (assistantMsg.tokens?.output || 0) + callRes.response.outputTokens,
      };
      assistantMsg.costUsd = Number(((assistantMsg.costUsd || 0) + callRes.costUsd).toFixed(6));
      assistantMsg.durationMs = Date.now() - runStart;

      const { text } = callRes.response;
      const toolCalls = last ? [] : callRes.response.toolCalls;

      // Explicit stuck detection in plain text if no tool call was made
      if (
        toolCalls.length === 0 &&
        hasExplicitStuckSignal(text) &&
        hasTeammates &&
        !collaboratedThisTurn &&
        turn.handoffs < settings.maxHandoffsPerTurn
      ) {
        collaboratedThisTurn = true;
        turn.handoffs++;
        assistantMsg.content = text;
        room = this.updateMessageInRoom(room, assistantMsg);
        this.emit({ type: 'message_updated', roomId: room.id, message: assistantMsg });
        return this.triggerFastCollaboration(
          room,
          assistantMsg,
          activeProviderId,
          problemStatement,
          'Lead model signaled it is stuck',
          [...attemptedSteps, text.slice(0, 400)],
          latestEvidence,
          settings,
          signal
        );
      }

      if (toolCalls.length === 0) {
        assistantMsg.content = text || (last ? 'I used all the steps for this message. Check the changes above, then ask me to continue.' : text);
        if (last) assistantMsg.stepLimit = step + 1;
        if (last && turn.rereading) assistantMsg.rereading = true;
        assistantMsg.durationMs = Date.now() - runStart;
        room = this.updateMessageInRoom(room, assistantMsg);
        this.emit({ type: 'message_updated', roomId: room.id, message: assistantMsg });
        break;
      }

      // Record assistant turn with tool calls
      loopMessages.push({ role: 'assistant', content: text, toolCalls, replay: callRes.response.replay });
      if (text) {
        assistantMsg.content = assistantMsg.content ? `${assistantMsg.content}\n\n${text}` : text;
        room = this.updateMessageInRoom(room, assistantMsg);
        this.emit({ type: 'message_updated', roomId: room.id, message: assistantMsg });
      }

      let handoffTarget: { target: ProviderId; reason: string; summary: string } | null = null;
      let madeConcreteFixThisStep = false;
      let consultedThisStep = false;
      let declinedThisStep = false;
      for (const tc of toolCalls) {
        signal.throwIfAborted();
        room = this.current(room.id);
        if (tc.error) {
          if (changeTools.has(tc.name) || tc.name === 'run_command') {
            log.start(activeProviderId, tc.name === 'run_command' ? 'command' : 'edit',
              String(tc.arguments.path || 'Incomplete request'))('Cut off before it was complete', 'failed');
          }
          loopMessages.push({ role: 'tool', toolCallId: tc.id, toolName: tc.name, content: tc.error });
        } else if (fileTools.has(tc.name)) {
          const key = tc.name + JSON.stringify(tc.arguments);
          const visits = (turn.attempts.get(key) || 0) + 1;
          turn.attempts.set(key, visits);
          const lines = ReadRanges.of(tc);
          const repeated = visits > 1 || (lines && turn.read.has(lines) ? 'You already read lines ' + lines.first + '–' + lines.last + ' of ' + lines.path +
            ' for this. That text is above in this conversation, so use it instead of reading it again.' : false);
          if (repeated) turn.repeats++;
          const shown: Pick<ChatTurnMessage, 'image'> = {};
          const content = await inspectWorkspace(this.workspace, here(room), activeProviderId, tc, log, signal, repeated, waiting(), shown);
          signal.throwIfAborted();
          // Only lines it really got count as read: not an error, and not an excerpt cut short.
          if (!repeated && lines && !content.endsWith('...[truncated]') && !/^(Workspace error|No workspace|You deleted)/.test(content)) turn.read.add(lines);
          attemptedSteps.push(tc.name + ' ' + (tc.arguments.path || tc.arguments.query || tc.arguments.directory || '.'));
          if (visits === 1) latestEvidence = content.slice(0, 2400);
          loopMessages.push({ role: 'tool', toolCallId: tc.id, toolName: tc.name, content, ...shown });
        } else if (task && !tools.some(t => t.name === tc.name)) {
          loopMessages.push({ role: 'tool', toolCallId: tc.id, toolName: tc.name, content: 'This tool is not available for a task. Finish with your report and say what you need.' });
        } else if (tc.name === 'consult_model') {
          consultedThisStep = true;
          const requested = String(tc.arguments.target_provider || '').toLowerCase() as ProviderId;
          const question = String(tc.arguments.question || '');
          const codeCtx = String(tc.arguments.code_or_context || '');
          const reason = String(tc.arguments.reason || 'Requested second opinion');

          if (turn.handoffs >= settings.maxHandoffsPerTurn) {
            loopMessages.push({
              role: 'tool',
              toolCallId: tc.id,
              toolName: tc.name,
              content: `Handoff/consultation limit (${settings.maxHandoffsPerTurn}) reached for this turn. Conclude with your best answer.`,
            });
            continue;
          }

          const targetId =
            PROVIDER_IDS.includes(requested) &&
            requested !== activeProviderId &&
            settings.providers[requested]?.enabled
              ? requested
              : this.pickBackupProvider(settings, [activeProviderId]);

          if (!targetId) {
            loopMessages.push({
              role: 'tool',
              toolCallId: tc.id,
              toolName: tc.name,
              content: 'No other enabled teammate models are available to consult.',
            });
            continue;
          }

          turn.handoffs++;
          collaboratedThisTurn = true;
          const consulted = log.start(activeProviderId, 'consult', PROVIDER_META[targetId].shortLabel);
          const consult = await this.executeConsultation(
            room,
            activeProviderId,
            targetId,
            question,
            codeCtx,
            reason,
            settings,
            signal,
            log
          );
          signal.throwIfAborted();
          consulted('Reply received');
          assistantMsg.consultations!.push(consult);
          assistantMsg.costUsd = Number(((assistantMsg.costUsd || 0) + consult.costUsd).toFixed(6));
          room = this.updateMessageInRoom(room, assistantMsg);
          this.emit({
            type: 'consultation_end',
            roomId: room.id,
            messageId: assistantMsg.id,
            consultation: consult,
          });
          this.emit({ type: 'message_updated', roomId: room.id, message: assistantMsg });

          loopMessages.push({
            role: 'tool',
            toolCallId: tc.id,
            toolName: tc.name,
            content: `Response from ${PROVIDER_META[targetId].shortLabel}:\n${consult.answer}`,
          });
        } else if (tc.name === 'request_handoff') {
          const requested = String(tc.arguments.target_provider || '').toLowerCase() as ProviderId;
          const reason = String(tc.arguments.reason || 'Handoff requested');
          const summary = String(tc.arguments.summary || '');

          if (turn.handoffs < settings.maxHandoffsPerTurn && turn.steps < maxSteps) {
            const targetId =
              PROVIDER_IDS.includes(requested) && settings.providers[requested]?.enabled
                ? requested
                : this.pickBackupProvider(settings, [activeProviderId]);
            if (targetId && targetId !== activeProviderId) {
              turn.handoffs++;
              handoffTarget = { target: targetId, reason, summary };
              log.start(activeProviderId, 'handoff', PROVIDER_META[targetId].shortLabel)('Transferred');
              loopMessages.push({
                role: 'tool',
                toolCallId: tc.id,
                toolName: tc.name,
                content: `Handoff accepted to ${PROVIDER_META[targetId].shortLabel}.`,
              });
              break;
            }
          }
          loopMessages.push({
            role: 'tool',
            toolCallId: tc.id,
            toolName: tc.name,
            content: 'Cannot hand off further; complete the response directly.',
          });
        } else if (changeTools.has(tc.name)) {
          const target = String(tc.arguments.path || 'File');
          const edited = log.start(activeProviderId, 'edit',
            tc.name === 'rename_file' ? target + ' → ' + String(tc.arguments.new_path || '') : target);
          const answer: ChatTurnMessage = { role: 'tool', toolCallId: tc.id, toolName: tc.name, content: '' };
          loopMessages.push(answer);
          const view = here(room);
          if (!view.workspacePath || view.readOnlyWorkspace) {
            edited(view.workspacePath ? 'Read only' : 'No project folder', 'skipped');
            answer.content = view.workspacePath
              ? 'BLOCKED: Workspace is locked in Read-Only mode. Present the exact recommended diff in your response instead.'
              : 'Cannot edit files because no workspace folder is attached.';
            continue;
          }
          try {
            const { proposal } = prepareChange(this.workspace, view.workspacePath, tc,
              { proposedBy: activeProviderId, roomId: room.id, fallback: 'Proposed edit' }, waiting());
            held.set(proposal.id, { proposal, answers: [...(held.get(proposal.id)?.answers ?? []), { answer, edited }] });
            turn.changes.add(proposal.id);
            changedDisk(turn);
            madeConcreteFixThisStep = true;
            attemptedSteps.push(tc.name + ' ' + changeLabel(proposal) + ': ' + proposal.explanation);
          } catch (e) {
            edited('Could not prepare change', 'failed');
            answer.content = 'Failed to propose edit: ' + (e instanceof Error ? e.message : String(e));
          }
        } else if (tc.name === 'run_command') {
          // Changes from this reply come first, so an applied one is on disk before the command runs.
          await settle();
          const cmd = String(tc.arguments.command || '');
          const run = await this.performCommand(here(room), activeProviderId, cmd, turn, log, signal, turn.folder);
          room = this.current(room.id);
          loopMessages.push({ role: 'tool', toolCallId: tc.id, toolName: tc.name, content: run.report });
          if (run.outcome === 'skipped') continue;
          if (run.outcome === 'declined') {
            declinedThisStep = true;
            attemptedSteps.push(`Command declined by the user: "${cmd}"`);
            continue;
          }
          const succeeded = run.outcome === 'passed';
          changedDisk(turn);
          latestEvidence = run.output.slice(-2600);
          attemptedSteps.push(`Ran "${cmd}" -> exit ${run.exitCode}`);

          if (succeeded) {
            madeConcreteFixThisStep = true;
            room = this.dropDeadEnds(room, cmd);
          } else {
            // Auto-record failing command summary into dead-ends so teammates don't repeat it
            room = this.appendDeadEnd(
              room,
              `Command "${cmd}" failed (exit ${run.exitCode}): ${run.output.split(/\r?\n/).slice(-2).join(' ').slice(0, 140)}`
            );
          }

          const stuckStatus = this.stuckDetector.recordOutcome(
            `${room.id}:${cmd}`,
            succeeded,
            run.output,
            settings.stuckFailureThreshold
          );

          if (
            !succeeded &&
            stuckStatus.isStuck &&
            settings.autoEscalateTerminal &&
            hasTeammates &&
            !collaboratedThisTurn
          ) {
            collaboratedThisTurn = true;
            return this.triggerFastCollaboration(
              room,
              assistantMsg,
              activeProviderId,
              problemStatement,
              `Command "${cmd}" failed ${stuckStatus.consecutiveFailures} times in a row`,
              attemptedSteps,
              run.output.slice(-3000),
              settings,
              signal
            );
          }
        } else if (tc.name === 'record_dead_end') {
          const deadEnd = String(tc.arguments.dead_end || '').trim();
          if (deadEnd) {
            room = this.appendDeadEnd(room, deadEnd);
            attemptedSteps.push(`Dead-end: ${deadEnd}`);
          }
          loopMessages.push({
            role: 'tool',
            toolCallId: tc.id,
            toolName: tc.name,
            content: 'Dead-end recorded in shared memory.',
          });
        } else if (tc.name === 'update_memory') {
          const nextMem: MemoryState = { ...room.memory, updatedAt: Date.now() };
          if (typeof tc.arguments.goal === 'string' && tc.arguments.goal.trim()) {
            nextMem.goal = tc.arguments.goal.trim();
          }
          if (typeof tc.arguments.add_invariant === 'string' && tc.arguments.add_invariant.trim()) {
            const inv = tc.arguments.add_invariant.trim();
            if (!nextMem.invariants.includes(inv)) {
              nextMem.invariants = [...nextMem.invariants, inv];
            }
          }
          if (typeof tc.arguments.add_decision === 'string' && tc.arguments.add_decision.trim()) {
            nextMem.decisions = [...nextMem.decisions, tc.arguments.add_decision.trim()];
          }
          if (typeof tc.arguments.add_blocker === 'string' && tc.arguments.add_blocker.trim()) {
            nextMem.blockers = [...nextMem.blockers, tc.arguments.add_blocker.trim()];
          }
          if (
            typeof tc.arguments.resolve_blocker === 'string' &&
            tc.arguments.resolve_blocker.trim()
          ) {
            const needle = tc.arguments.resolve_blocker.trim().toLowerCase();
            nextMem.blockers = nextMem.blockers.filter((b) => !b.toLowerCase().includes(needle));
          }
          if (typeof tc.arguments.notes === 'string') {
            nextMem.notes = tc.arguments.notes;
          }
          room = this.store.saveRoom({ ...room, memory: nextMem });
          log.start(activeProviderId, 'memory', 'Room memory')('Updated');
          this.emit({ type: 'memory_updated', roomId: room.id, memory: nextMem });
          loopMessages.push({
            role: 'tool',
            toolCallId: tc.id,
            toolName: tc.name,
            content: 'Shared memory updated.',
          });
        } else {
          loopMessages.push({
            role: 'tool',
            toolCallId: tc.id,
            toolName: tc.name,
            content: `Unknown tool: ${tc.name}`,
          });
        }
      }

      signal.throwIfAborted();
      await settle();
      signal.throwIfAborted();
      if (assistantMsg.steps?.length || assistantMsg.plans?.length) room = this.updateMessageInRoom(room, assistantMsg);

      if (handoffTarget) {
        this.emit({
          type: 'escalation_triggered',
          roomId: room.id,
          from: activeProviderId,
          to: handoffTarget.target,
          reason: handoffTarget.reason,
        });
        return this.runLeadLoop(
          this.current(room.id), handoffTarget.target, problemStatement,
          ['Continue the task: ' + problemStatement, 'Handoff summary: ' + handoffTarget.summary, attachedContent].join('\n\n'),
          settings, signal, { reason: handoffTarget.reason, from: activeProviderId }, turn
        );
      }
      // Fast step-box check: if lead spent N steps without finding/producing a fix, summon teammates automatically!
      // A command the user declined isn't a sign that the lead is stuck.
      if (madeConcreteFixThisStep || consultedThisStep) {
        unproductiveSteps = 0;
        turn.progressAt = Date.now();
        turn.pausedMs = 0;
      } else if (!declinedThisStep) unproductiveSteps++;

      const newest = loopMessages.at(-1);
      if (turn.warnedAt !== undefined && turn.repeats - turn.warnedAt >= REREADS_AFTER_WARNING) turn.rereading = true;
      else if (turn.warnedAt === undefined && turn.repeats >= REREAD_WARNING && newest?.role === 'tool') {
        turn.warnedAt = turn.repeats;
        newest.content += '\n\n[' + rereadWarning(turn.repeats) + ']';
      }

      const left = maxSteps - turn.steps;
      if (left > 0 && left <= 3 && newest?.role === 'tool') {
        newest.content += '\n\n[' + (left === 1 ? 'No steps with tools are left. The next reply must be your answer.'
          : (left - 1) + (left === 2 ? ' step' : ' steps') + ' with tools left for this message, then your answer. Finish the most important part.') + ']';
      }

      if (
        hasTeammates &&
        !collaboratedThisTurn &&
        unproductiveSteps >= leadStepLimit
      ) {
        collaboratedThisTurn = true;
        const reason = `Lead spent ${unproductiveSteps} steps without resolving — fast-escalating to team`;
        return this.triggerFastCollaboration(
          room,
          assistantMsg,
          activeProviderId,
          problemStatement,
          reason,
          attemptedSteps,
          latestEvidence,
          settings,
          signal
        );
      }
    }

    return room;
  }

  // Review or apply one prepared change, then save it with the answer it belongs to.
  // folder: a task's own copy, where its changes go instead of the room's folder.
  private async settleChange(room: Room, change: DiffProposal, message: RoomMessage, author: ProviderId,
    settings: AppSettings, signal: AbortSignal, log: WorkLog, folder?: string): Promise<{ report: string; detail: string; proposal?: DiffProposal }> {
    const autonomy = this.current(room.id).workstream?.autonomy;
    let proposal = change;
    if (change.status === 'pending' && autonomy) {
      const latest = this.current(room.id);
      if (!latest.workspacePath || (folder ? latest.readOnlyWorkspace : latest.workspacePath !== room.workspacePath)) throw new Error('The project folder changed.');
      proposal = change.newContent === null && autonomy === 'low' && !folder
        ? { ...change, reviewNote: 'Deleting a file waits for your approval at Low autonomy.' }
        : this.workspace.applyProposal(folder ?? latest.workspacePath, change, folder ? false : latest.readOnlyWorkspace);
    } else if (change.status === 'pending') {
      const reviewer = this.pickBackupProvider(settings, [author], ['reviewer', 'debugger', 'architect']);
      proposal = await this.reviews.prepare(room, change, reviewer, settings, signal, log);
      signal.throwIfAborted();
    }

    let latest = this.current(room.id);
    const earlier = latest.diffProposals.find(p => p.id === proposal.id);
    if (earlier && earlier.status !== 'pending') {
      // The user answered the earlier version while this one was being prepared.
      if (earlier.status !== 'applied' || !latest.workspacePath) {
        return { detail: 'Already ' + earlier.status, report: 'Not saved. The user ' + earlier.status + ' your earlier change to ' +
          changeLabel(earlier) + '. Do not propose it again. Explain it in your answer if it is still needed.' };
      }
      const onDisk = currentPath(earlier), target = currentPath(proposal);
      if (onDisk === target && earlier.newContent === proposal.newContent) return { detail: 'Applied', report: 'The user has applied this change.', proposal: earlier };
      const moved = onDisk !== target && earlier.newContent !== null;
      proposal = { ...this.workspace.createChange(folder ?? latest.workspacePath, {
        filePath: moved ? onDisk : target, newPath: moved ? target : undefined,
        originalContent: earlier.newContent, newContent: proposal.newContent,
      }, proposal), review: proposal.review, reviewNote: 'The user applied the first part. This is the rest of the change.' };
    }

    const linked = latest.messages.some(m => m.diffProposalIds?.includes(proposal.id));
    if (!linked) message.diffProposalIds = [...(message.diffProposalIds || []), proposal.id];
    if (proposal.status === 'applied') {
      latest = { ...latest, memory: { ...latest.memory, updatedAt: Date.now(),
        filesChanged: filesAfter(latest.memory.filesChanged, proposal) } };
      this.emit({ type: 'memory_updated', roomId: room.id, memory: latest.memory });
    }
    this.store.saveRoom({ ...latest, diffProposals: [proposal, ...latest.diffProposals.filter(p => p.id !== proposal.id)] });
    this.updateMessageInRoom(room, message);
    this.emit({ type: earlier ? 'diff_updated' : 'diff_proposed', roomId: room.id, proposal });
    this.emit({ type: 'message_updated', roomId: room.id, message });

    const label = changeLabel(proposal);
    const review = proposal.review
      ? ` Auto-review by ${PROVIDER_META[proposal.review.reviewerProvider].shortLabel}: ${proposal.review.verdict} — ${proposal.review.comments}` : '';
    if (proposal.status === 'withdrawn') return { proposal, detail: 'Withdrawn', report: 'Your change to ' + label + ' was withdrawn, because it no longer changes the file.' };
    if (proposal.status === 'applied') return { proposal, detail: 'Applied', report: 'Applied to ' + label + '. The file on disk is updated.' + review };
    return { proposal, detail: 'Pending review', report: 'Change to ' + label + ' is ready for the user (status: pending). The file on disk is unchanged until they apply it, so commands and searches will not see it. read_file shows your version, and further edits build on it.' + review };
  }

  // Run a command for an agent, asking the user first unless the workstream's autonomy covers it.
  private async performCommand(room: Room, providerId: ProviderId, cmd: string, turn: Pick<Turn, 'declined' | 'pausedMs'>,
    log: WorkLog, signal: AbortSignal, folder?: string): Promise<CommandOutcome> {
    const ran = log.start(providerId, 'command', commandLabel(cmd));
    if (room.readOnlyWorkspace || !room.workspacePath) {
      ran('Needs a writable folder', 'skipped');
      return { outcome: 'skipped', report: 'Command unavailable. Attach a writable workspace first.', output: '', exitCode: null };
    }
    if (!cmd.trim()) {
      ran('Missing command', 'failed');
      return { outcome: 'skipped', report: 'Not run. The command was empty.', output: '', exitCode: null };
    }
    // Read the setting now, so turning it down takes effect during a run.
    const latest = this.current(room.id);
    const automatic = !latest.commandRules?.ask?.length
      && (latest.workstream ? runsWithoutAsking(latest.workstream.autonomy, cmd) : latest.autoCommands === true);
    let approved = automatic;
    // Don't ask again for a command the user already declined in this turn.
    if (!approved && !turn.declined.has(cmd)) {
      const askedAt = Date.now();
      ran.progress?.(awaitingApproval);
      this.emit({ type: 'status', roomId: room.id, text: awaitingApproval });
      approved = await this.approvals.ask({ roomId: room.id, providerId, command: cmd, cwd: room.workspacePath }, signal);
      turn.pausedMs += Date.now() - askedAt;
    }
    const shown = room.workstream ? { command: cmd.slice(0, 2000) } : {};
    if (!approved) {
      turn.declined.add(cmd);
      ran('Declined', 'skipped', shown);
      return { outcome: 'declined', output: '', exitCode: null,
        report: 'Not run. The user declined this command. Do not retry it or work around it. Continue without it, or explain why it is needed.' };
    }
    ran.progress?.(automatic ? 'Running without asking' : 'Running');
    const result = await this.runCommand(room, cmd, signal, 900_000, folder);
    const output = `${result.stdout}\n${result.stderr}`.trim();
    const passed = result.exitCode === 0 && !result.killed;
    ran(result.killed ? 'Stopped' : 'Exit ' + result.exitCode, result.killed ? 'stopped' : passed ? 'done' : 'failed',
      room.workstream ? { ...shown, output: output.slice(-1500) } : {});
    return { outcome: passed ? 'passed' : 'failed', output, exitCode: result.exitCode,
      report: `Exit code: ${result.exitCode}${result.killed ? ' (stopped before it finished)' : ''}\nOutput:\n${output.slice(-3500)}` };
  }

  private async runCommand(room: Room, command: string, signal: AbortSignal, timeoutMs: number, folder?: string) {
    signal.throwIfAborted();
    const latest = this.current(room.id);
    if (!latest.workspacePath || latest.readOnlyWorkspace || (!folder && latest.workspacePath !== room.workspacePath))
      throw new Error('A writable workspace is required.');
    const runId = crypto.randomUUID();
    this.emit({ type: 'status', roomId: room.id, text: 'Running ' + command });
    const result = await this.terminal.runCommand({
      command, cwd: folder ?? latest.workspacePath, runId, signal, timeoutMs,
      onChunk: (stream, text) => {
        if (!signal.aborted) this.emit({ type: 'terminal_chunk', roomId: room.id, runId, stream, text });
      },
    });
    signal.throwIfAborted();
    this.emit({ type: 'terminal_done', roomId: room.id, result });
    return result;
  }


  private async triggerFastCollaboration(
    initialRoom: Room,
    leadMsg: RoomMessage,
    leadProvider: ProviderId,
    problemStatement: string,
    triggerReason: string,
    attemptedSteps: string[],
    evidenceSnippet: string,
    settings: AppSettings,
    signal: AbortSignal
  ): Promise<Room> {
    let room = initialRoom;
    const teammates = this.getEnabledProviders(settings).filter((p) => p.id !== leadProvider);
    if (!teammates.length) throw new Error('Enable a second agent to collaborate.');

    const escalationPacket = buildEscalationPacket({
      problemStatement,
      triggerReason,
      leadProviderName: PROVIDER_META[leadProvider].shortLabel,
      memory: room.memory,
      attemptedSteps,
      evidenceSnippet,
      readOnlyWorkspace: room.readOnlyWorkspace,
    });

    // Strategy A: single specialist teammate consultation
    if (settings.escalationStrategy === 'teammate' || teammates.length === 1) {
      const helperId =
        this.pickBackupProvider(settings, [leadProvider], ['debugger', 'architect', 'researcher']) ||
        teammates[0].id;

      this.emit({
        type: 'escalation_triggered',
        roomId: room.id,
        from: leadProvider,
        to: helperId,
        reason: triggerReason,
      });

      const consult = await this.executeConsultation(
        room,
        leadProvider,
        helperId,
        escalationPacket,
        '',
        triggerReason,
        settings,
        signal,
        this.track(room.id, leadMsg, signal)
      );

      signal.throwIfAborted();
      leadMsg.consultations = [...(leadMsg.consultations || []), consult];
      leadMsg.isAutoEscalation = { reason: triggerReason, from: leadProvider };
      leadMsg.costUsd = Number(((leadMsg.costUsd || 0) + consult.costUsd).toFixed(6));
      leadMsg.content = leadMsg.content
        ? `${leadMsg.content}\n\n---\n**Collaborated with ${PROVIDER_META[helperId].shortLabel} (${triggerReason}):**\n\n${consult.answer}`
        : `**Escalated to ${PROVIDER_META[helperId].shortLabel} (${triggerReason}):**\n\n${consult.answer}`;

      room = this.updateMessageInRoom(room, leadMsg);
      this.emit({
        type: 'consultation_end',
        roomId: room.id,
        messageId: leadMsg.id,
        consultation: consult,
      });
      this.emit({ type: 'message_updated', roomId: room.id, message: leadMsg });
      return room;
    }

    // Strategy B: All-Hands War Room (parallel teammates + Judge synthesis!)
    this.emit({
      type: 'escalation_triggered',
      roomId: room.id,
      from: leadProvider,
      to: 'war_room',
      reason: triggerReason,
    });
    this.emit({
      type: 'status',
      roomId: room.id,
      text: `War Room Rescue: querying ${teammates.map((t) => PROVIDER_META[t.id].shortLabel).join(' + ')} in parallel...`,
    });
    leadMsg.isAutoEscalation = { reason: triggerReason, from: leadProvider };
    leadMsg.warRoom = { triggerReason, leadProvider, workspacePath: room.workspacePath, deadEndsIncluded: [...room.memory.deadEnds],
      request: escalationPacket, entries: teammates.map(pending) };
    return this.team.collect(room, leadMsg, settings, signal);
  }

  async escalateToWarRoom(roomId: string, messageId?: string, note?: string): Promise<Room> {
    const room = this.store.getRoom(roomId);
    if (!room) throw new Error('Room not found');
    const settings = this.settings();
    if (this.getEnabledProviders(settings).length < 2) throw new Error('Enable a second agent to collaborate.');
    return this.runRoom(room, room.leadProvider, async signal => {
      const targetMsg = messageId
        ? room.messages.find((m) => m.id === messageId)
        : [...room.messages].reverse().find((m) => m.role === 'assistant');

      const lastUser = [...room.messages].reverse().find((m) => m.role === 'user');
      const problem = note?.trim() || lastUser?.content || room.memory.goal || 'Resolve current blocker';
      const leadProvider = targetMsg?.providerId || room.leadProvider;

      const warRoomMsg: RoomMessage = {
        id: crypto.randomUUID(),
        role: 'assistant',
        providerId: leadProvider,
        model: settings.providers[leadProvider].model,
        mode: settings.providers[leadProvider].mode,
        content: '',
        timestamp: Date.now(),
        costUsd: 0,
      };
      const saved = this.store.saveRoom({ ...room, messages: [...room.messages, warRoomMsg] });
      this.emit({ type: 'message_added', roomId, message: warRoomMsg });

      const updated = await this.triggerFastCollaboration(
        saved,
        warRoomMsg,
        leadProvider,
        problem,
        'User triggered War Room Rescue',
        targetMsg ? [`Prior attempt by ${PROVIDER_META[leadProvider].shortLabel}: ${targetMsg.content.slice(0, 350)}`] : [],
        targetMsg?.content.slice(0, 2000) || '',
        { ...settings, escalationStrategy: 'war_room' },
        signal
      );
      return updated;
    });
  }

  // A command that works again is no longer a dead end.
  private dropDeadEnds(room: Room, command: string): Room {
    const deadEnds = room.memory.deadEnds.filter(d => !d.startsWith('Command "' + command + '" failed (exit '));
    if (deadEnds.length === room.memory.deadEnds.length) return room;
    const memory: MemoryState = { ...room.memory, deadEnds, updatedAt: Date.now() };
    const saved = this.store.saveRoom({ ...room, memory });
    this.emit({ type: 'memory_updated', roomId: room.id, memory });
    return saved;
  }

  private appendDeadEnd(room: Room, deadEnd: string): Room {
    const trimmed = deadEnd.trim();
    if (!trimmed || room.memory.deadEnds.includes(trimmed)) return room;
    const nextMem: MemoryState = {
      ...room.memory,
      deadEnds: [...room.memory.deadEnds.slice(-11), trimmed],
      updatedAt: Date.now(),
    };
    const saved = this.store.saveRoom({ ...room, memory: nextMem });
    this.emit({ type: 'memory_updated', roomId: room.id, memory: nextMem });
    return saved;
  }

  private async executeConsultation(
    room: Room,
    fromProvider: ProviderId,
    toProvider: ProviderId,
    question: string,
    codeOrContext: string,
    reason: string,
    settings: AppSettings,
    signal: AbortSignal,
    log: WorkLog
  ): Promise<ConsultationEvent> {
    this.emit({
      type: 'consultation_start',
      roomId: room.id,
      from: fromProvider,
      to: toProvider,
      reason,
    });
    this.emit({
      type: 'status',
      roomId: room.id,
      text: `${PROVIDER_META[fromProvider].shortLabel} is asking ${PROVIDER_META[toProvider].shortLabel} for help (${reason})...`,
    });

    const targetCfg = settings.providers[toProvider];
    const prompt = [
      `Teammate ${PROVIDER_META[fromProvider].shortLabel} asked for your help.`,
      `Reason: ${reason}`,
      room.memory.invariants.length
        ? `Pinned Invariants:\n${room.memory.invariants.map((i) => `- ${i}`).join('\n')}`
        : '',
      room.memory.deadEnds.length
        ? `Dead-Ends Already Tried (do not repeat):\n${room.memory.deadEnds.map((d) => `- ${d}`).join('\n')}`
        : '',
      `Question:\n${question}`,
      codeOrContext ? `Context / Code / Error:\n${codeOrContext}` : '',
      'Give a concise, concrete, actionable solution.',
    ]
      .filter(Boolean)
      .join('\n\n');

    const res = await this.router.inspect(room, toProvider, settings, signal, (cfg) => ({
      systemPrompt: this.buildSystemPrompt(room, cfg, settings, 'none'),
      messages: [{ role: 'user', content: prompt }],
    }), {}, log);

    signal.throwIfAborted();
    return {
      id: crypto.randomUUID(),
      fromProvider,
      toProvider: res.providerId || targetCfg.id,
      question,
      answer: res.response.text,
      reason,
      timestamp: Date.now(),
      costUsd: res.costUsd,
      tokens: {
        input: res.response.inputTokens,
        output: res.response.outputTokens,
      },
    };
  }
  private runCouncilMode(room: Room, prompt: string, attached: string, settings: AppSettings, signal: AbortSignal) {
    const entries = enabledProviders(settings).map(pending);
    const msg: RoomMessage = {
      id: crypto.randomUUID(), role: 'assistant', content: 'Council · ' + entries.length + ' agents',
      timestamp: Date.now(), council: { entries, workspacePath: room.workspacePath, request: [prompt, attached].filter(Boolean).join('\n\n') },
      costUsd: 0,
    };
    room = this.append(room.id, msg);
    this.emit({ type: 'status', roomId: room.id, text: 'Asking ' + entries.length + ' agents' });
    return this.team.collect(room, msg, settings, signal);
  }

  retryCouncilEntry(roomId: string, messageId: string, providerId: ProviderId) {
    const room = this.current(roomId);
    const msg = room.messages.find(m => m.id === messageId);
    if (!msg) throw new Error('Message not found');
    if (this.runs.active(roomId)) throw new Error('Wait for the active run to finish.');
    return this.runRoom(room, providerId, signal =>
      this.team.collect(room, msg, this.settings(), signal, providerId));
  }

  synthesizeCouncilMessage(roomId: string, messageId: string, judge?: ProviderId) {
    const room = this.current(roomId);
    const msg = room.messages.find(m => m.id === messageId);
    if (!msg) throw new Error('Message not found');
    return this.runRoom(room, judge || room.judgeProvider, signal =>
      this.team.synthesize(room, msg, this.settings(), signal, judge));
  }


  verifyApplied(roomId: string, proposalId: string) {
    const room = this.current(roomId);
    if (this.runs.active(roomId)) throw new Error('Wait for the active run to finish.');
    const proposal = room.diffProposals.find(p => p.id === proposalId);
    if (!proposal) throw new Error('Change not found.');
    return this.runRoom(room, room.leadProvider, async signal => {
      const result = await this.verification.check(room, [proposal], signal, true);
      return result.room;
    });
  }

  private startPipelineStage(room: Room, provider: ProviderConfig, signal: AbortSignal) {
    const message: RoomMessage = {
      id: crypto.randomUUID(), role: 'assistant', timestamp: Date.now(), content: '',
      providerId: provider.id, model: provider.model, mode: provider.mode, agentRole: provider.role,
    };
    this.append(room.id, message);
    return {message, log: this.track(room.id, message, signal)};
  }

  private async runPipelineMode(
    initialRoom: Room,
    cleanPrompt: string,
    attachedContent: string,
    settings: AppSettings,
    signal: AbortSignal
  ): Promise<Room> {
    let room = initialRoom;
    const [planner, builder, reviewer] = pipelineTeam(settings);

    this.emit({
      type: 'status',
      roomId: room.id,
      text: `Pipeline Stage 1/3: ${PROVIDER_META[planner.id].shortLabel} (${planner.role}) planning...`,
    });
    const plan = this.startPipelineStage(room, planner, signal);
    const planRes = await this.router.inspect(room, planner.id, settings, signal, (cfg) => ({
      images: this.store.attachments.imagesFor(room),
      systemPrompt: this.buildSystemPrompt(room, cfg, settings, 'none'),
      messages: [
        {
          role: 'user',
          content: `Stage 1 (Architecture & Research Plan) for:\n${cleanPrompt}\n\n${attachedContent}`,
        },
      ],
      // Each stage has its own message, so its agent's plan shows with that stage.
      onPlan: update => plan.log.plan(cfg.id, update),
    }), {messageId: plan.message.id, phase: 'answer'}, plan.log);

    const stage1Msg: RoomMessage = {
      ...plan.message,
      providerId: planRes.providerId,
      model: planRes.model,
      mode: planRes.mode,
      agentRole: planner.role,
      content: `**Pipeline Stage 1 — Plan (${planner.role})**\n\n${planRes.response.text}`,
      timestamp: Date.now(),
      tokens: { input: planRes.response.inputTokens, output: planRes.response.outputTokens },
      costUsd: planRes.costUsd,
    };
    signal.throwIfAborted();
    room = this.updateMessageInRoom(room, stage1Msg);
    this.emit({type:'message_updated', roomId:room.id, message:stage1Msg});
    const before = new Set(room.diffProposals.map(p => p.id));
    this.emit({
      type: 'status',
      roomId: room.id,
      text: `Pipeline Stage 2/3: ${PROVIDER_META[builder.id].shortLabel} (${builder.role}) implementing...`,
    });
    room = await this.runLeadLoop(
      room,
      builder.id,
      cleanPrompt,
      `Implement the Stage 1 plan for this task.\n${cleanPrompt}\n${attachedContent}`,
      settings,
      signal
    );

    signal.throwIfAborted();
    room = this.current(room.id);
    let proposals = room.diffProposals.filter(p => !before.has(p.id));
    let autoTestReport = 'Untested. Automatic verification is off.';
    if (settings.autoRunTestAfterBuild && this.store.getSettings().autoRunTestAfterBuild) {
      const check = await this.verification.check(room, proposals, signal);
      signal.throwIfAborted();
      room = check.room;
      proposals = room.diffProposals.filter(p => !before.has(p.id));
      autoTestReport = check.report;
    }
    const evidence = [cleanPrompt, attachedContent, stage1Msg.content, room.messages.at(-1)?.content,
      ...proposals.map(p => changeLabel(p) + ' (' + p.status + ')\n' + p.unifiedDiff), autoTestReport].join('\n\n');
    this.emit({ type: 'status', roomId: room.id, text: 'Stage 3 of 3 · Reviewing changes' });
    const review = this.startPipelineStage(room, reviewer, signal);
    const reviewRes = await this.router.inspect(room, reviewer.id, settings, signal, cfg => ({
      images: this.store.attachments.imagesFor(room),
      systemPrompt: this.buildSystemPrompt(room, cfg, settings, 'none'),
      messages: [{ role: 'user', content: 'Stage 3. Review the implementation against the original requirements. Distinguish pending, applied and tested changes.\n\n' + evidence }],
      onPlan: update => review.log.plan(cfg.id, update),
    }), {messageId: review.message.id, phase: 'answer'}, review.log);
    signal.throwIfAborted();
    const stage3Msg: RoomMessage = {
      ...review.message,
      providerId: reviewRes.providerId,
      model: reviewRes.model,
      mode: reviewRes.mode,
      agentRole: reviewer.role,
      content: `**Pipeline Stage 3 — Review (${reviewer.role})**\n\n${reviewRes.response.text}`,
      timestamp: Date.now(),
      tokens: { input: reviewRes.response.inputTokens, output: reviewRes.response.outputTokens },
      costUsd: reviewRes.costUsd,
    };
    const updated = this.updateMessageInRoom(room, stage3Msg);
    this.emit({type:'message_updated', roomId:room.id, message:stage3Msg});
    return updated;
  }

  async getSecondOpinion(
    roomId: string,
    messageId: string,
    targetProvider: ProviderId
  ): Promise<Room> {
    const room = this.store.getRoom(roomId);
    if (!room) throw new Error('Room not found');
    const targetMsg = room.messages.find((m) => m.id === messageId);
    if (!targetMsg) throw new Error('Message not found');

    const settings = this.settings();
    return this.runRoom(room, targetProvider, async signal => {
      const from = targetMsg.providerId || room.leadProvider;
      const consult = await this.executeConsultation(
        room,
        from,
        targetProvider,
        `Review, critique, or improve this previous response:\n\n${targetMsg.content}`,
        '',
        'User requested 2nd opinion',
        settings,
        signal,
        this.track(room.id, targetMsg, signal)
      );

      targetMsg.consultations = [...(targetMsg.consultations || []), consult];
      targetMsg.costUsd = Number(((targetMsg.costUsd || 0) + consult.costUsd).toFixed(6));
      const updated = this.updateMessageInRoom(room, targetMsg);
      this.emit({
        type: 'consultation_end',
        roomId,
        messageId,
        consultation: consult,
      });
      this.emit({ type: 'message_updated', roomId, message: targetMsg });
      return updated;
    });
  }

  async handOffTask(roomId: string, targetProvider: ProviderId, note?: string): Promise<Room> {
    let room = this.store.getRoom(roomId);
    if (!room) throw new Error('Room not found');
    const prevLead = room.leadProvider;
    room = this.store.saveRoom({ ...room, leadProvider: targetProvider });
    this.emit({ type: 'room_updated', room });

    const prompt =
      note?.trim() ||
      `Handing off from ${PROVIDER_META[prevLead].shortLabel} to ${PROVIDER_META[targetProvider].shortLabel}. Review the shared memory, invariants, and dead-ends above, and solve the current problem cleanly.`;

    return this.sendUserMessage(roomId, `@${targetProvider} ${prompt}`, {
      modeOverride: 'lead',
    });
  }

  async handleTerminalFailure(roomId: string, command: string, output: string): Promise<Room | null> {
    let room = this.store.getRoom(roomId);
    if (!room) return null;
    const settings = this.settings();
    const status = this.stuckDetector.recordOutcome(
      `${roomId}:manual:${command}`,
      false,
      output,
      settings.stuckFailureThreshold
    );
    if (!status.isStuck || !settings.autoEscalateTerminal || this.runs.active(roomId)) {
      return null;
    }

    const backupId = this.pickBackupProvider(
      settings,
      [room.leadProvider],
      ['debugger', 'architect']
    );
    if (!backupId) return null;

    room = this.appendDeadEnd(
      room,
      `Terminal "${command}" failed ${status.consecutiveFailures}x: ${output.split(/\r?\n/).slice(-2).join(' ').slice(0, 140)}`
    );

    const currentRoom = room;
    return this.runRoom(currentRoom, backupId, async signal => {
      let room = currentRoom;
      const escalationMsg: RoomMessage = {
        id: crypto.randomUUID(),
        role: 'assistant',
        providerId: backupId,
        model: settings.providers[backupId].model,
        mode: settings.providers[backupId].mode,
        content: '',
        timestamp: Date.now(),
        costUsd: 0,
      };
      room = this.store.saveRoom({ ...room, messages: [...room.messages, escalationMsg] });
      this.emit({ type: 'message_added', roomId, message: escalationMsg });

      const updatedRoom = await this.triggerFastCollaboration(
        room,
        escalationMsg,
        room.leadProvider,
        `Fix failing terminal command: \`${command}\``,
        `Terminal command "${command}" failed ${status.consecutiveFailures} consecutive times`,
        [`Ran \`${command}\` ${status.consecutiveFailures} times and failed`],
        output.slice(-3000),
        settings,
        signal
      );
      return updatedRoom;
    });
  }

  recordTerminalSuccess(roomId: string, command: string): void {
    this.stuckDetector.reset(`${roomId}:manual:${command}`);
  }
}
