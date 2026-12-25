import type { CliUpdate } from './agentCli';
import type { AppUpdate } from './appUpdates';
export type ProviderId = 'claude' | 'chatgpt' | 'gemini' | 'ollama' | 'openrouter';

export type ConnectionMode = 'api' | 'cli';

export type CollaborationMode = 'lead' | 'council' | 'pipeline';

export type EscalationStrategy = 'teammate' | 'war_room';

// How much a workstream's agents may do before they ask.
export type Autonomy = 'low' | 'medium' | 'high' | 'full';

export type WorkstreamTemplate = 'general' | 'quality' | 'project' | 'research' | 'custom';

export type ReasoningEffort = 'default' | 'low' | 'medium' | 'high' | 'xhigh' | 'max';

export type AgentRole =
  | 'architect'
  | 'builder'
  | 'debugger'
  | 'researcher'
  | 'reviewer'
  | 'general';

export interface ProviderConfig {
  id: ProviderId;
  name: string;
  enabled: boolean;
  mode: ConnectionMode;
  model: string;
  reasoningEffort: ReasoningEffort;
  baseUrl?: string;
  role: AgentRole;
  customPrompt?: string;
  fallbackPriority: number;
  cliPath?: string;
}

export interface SecretStatus {
  hasApiKey: boolean;
  maskedKey: string;
}

export interface CliStatus {
  providerId: ProviderId;
  supported: boolean;
  available: boolean;
  path?: string;
  version?: string;
  installHint: string;
}

export interface ConsultationEvent {
  id: string;
  fromProvider: ProviderId;
  toProvider: ProviderId;
  question: string;
  answer: string;
  reason: string;
  timestamp: number;
  costUsd: number;
  tokens: {
    input: number;
    output: number;
  };
}

export type WorkKind = 'search' | 'read' | 'list' | 'edit' | 'review' | 'command' | 'memory' | 'handoff' | 'consult' | 'plan';

export interface WorkStep {
  id: string;
  providerId: ProviderId;
  kind: WorkKind;
  target: string;
  state: 'running' | 'done' | 'failed' | 'stopped' | 'skipped';
  startedAt: number;
  finishedAt?: number;
  detail?: string;
  proposalId?: string;
  // What a workstream's command was and the end of its output, because it may have run without asking.
  command?: string;
  output?: string;
  locations?: { filePath: string; line: number }[];
}

// Statuses come from the agent's own plan tool. Claude Code uses the first three, Gemini CLI all
// five. Codex says only whether a step is done, so its other steps are 'pending' with doneOnly set.
export type PlanStatus = 'pending' | 'in_progress' | 'completed' | 'cancelled' | 'blocked';

export interface PlanStep {
  id?: string;
  text: string;
  status: PlanStatus;
  // What the agent calls the step while working on it, e.g. "Running tests" (Claude Code only).
  activeText?: string;
}

// The latest plan one agent reported while writing a message. Each update replaces the last.
export interface AgentPlan {
  providerId: ProviderId;
  source: 'claude' | 'codex' | 'gemini';
  steps: PlanStep[];
  updatedAt: number;
  doneOnly?: boolean;
  // Steps left out because the plan was longer than the app keeps.
  more?: number;
}

export interface CouncilEntry {
  providerId: ProviderId;
  model: string;
  mode: ConnectionMode;
  content: string;
  status: 'pending' | 'done' | 'error' | 'stopped';
  progressNote?: string;
  diffProposalIds?: string[];
  error?: string;
  costUsd: number;
  tokens: {
    input: number;
    output: number;
  };
  durationMs: number;
}

export interface DiffReview {
  reviewerProvider: ProviderId;
  reviewerModel: string;
  verdict: 'approved' | 'changes_requested' | 'comment';
  comments: string;
  timestamp: number;
}

export interface DiffProposal {
  id: string;
  roomId: string;
  filePath: string;
  // Where the file moves to when the change renames it.
  newPath?: string;
  proposedBy: ProviderId;
  explanation: string;
  workspaceRoot?: string;
  sourceFolder?: string;
  originalContent: string | null;
  reviewNote?: string;
  verification?: { status: 'passed' | 'failed' | 'untested'; command?: string; timestamp: number; reason?: string };
  // null when the change deletes the file.
  newContent: string | null;
  unifiedDiff: string;
  // The agent withdrew the change by undoing it in the same answer.
  status: 'pending' | 'applied' | 'rejected' | 'reverted' | 'withdrawn';
  review?: DiffReview;
  createdAt: number;
  appliedAt?: number;
}

export interface MemoryState {
  goal: string;
  invariants: string[];
  decisions: string[];
  deadEnds: string[];
  filesChanged: string[];
  blockers: string[];
  rollingBrief: string;
  notes: string;
  updatedAt: number;
}

export interface ContextHealth {
  usedTokens: number;
  budgetTokens: number;
  ratio: number;
  status: 'fresh' | 'warm' | 'crowded';
  activeMessageCount: number;
  compactedMessageCount: number;
  hasBrief: boolean;
}

export interface RoomMessage {
  id: string;
  role: 'user' | 'assistant' | 'system';
  providerId?: ProviderId;
  model?: string;
  mode?: ConnectionMode;
  agentRole?: AgentRole;
  content: string;
  timestamp: number;
  attachedFiles?: string[];
  imageSet?: string;
  consultations?: ConsultationEvent[];
  council?: {
    request?: string;
    workspacePath?: string | null;
    entries: CouncilEntry[];
    synthesis?: {
      providerId: ProviderId;
      model: string;
      content: string;
      costUsd: number;
      blindKey?: Array<{ label: string; providerId: ProviderId }>;
      fallbackFrom?: {
        from: ProviderId;
        reason: string;
      };
    };
  };
  warRoom?: {
    workspacePath?: string | null;
    triggerReason: string;
    leadProvider: ProviderId;
    request?: string;
    deadEndsIncluded: string[];
    entries: CouncilEntry[];
    synthesis?: {
      providerId: ProviderId;
      model: string;
      content: string;
      costUsd: number;
    };
  };
  compactionMarker?: {
    compactedCount: number;
    briefPreview: string;
  };
  diffProposalIds?: string[];
  steps?: WorkStep[];
  plans?: AgentPlan[];
  // Messages the user sent to this agent while it worked. It read them before its next step.
  notes?: { id: string; text: string; at: number }[];
  // The run used all its steps, so there may be work left.
  stepLimit?: number;
  // It stopped early, at stepLimit, because the agent kept asking for what it had already read.
  rereading?: boolean;
  // A workstream's run stopped, at stepLimit, because no agent finished a turn in that many steps.
  circling?: boolean;
  // Which part of a workstream wrote this. Agents work on one task, the orchestrator plans them.
  workstream?: { by: 'orchestrator' } | { by: 'agent'; taskId: string; label: string };
  isFallback?: {
    from: ProviderId;
    reason: string;
  };
  isAutoEscalation?: {
    reason: string;
    from?: ProviderId;
  };
  tokens?: {
    input: number;
    output: number;
  };
  costUsd?: number;
  durationMs?: number;
}

export interface ProviderUsage {
  inputTokens: number;
  outputTokens: number;
  costUsd: number;
  requests: number;
}

export interface CostSummary {
  sessionBudgetUsd: number;
  taskBudgetUsd: number;
  totalCostUsd: number;
  byProvider: Record<ProviderId, ProviderUsage>;
}

export interface AppSettings {
  providers: Record<ProviderId, ProviderConfig>;
  maxHandoffsPerTurn: number;
  maxToolSteps: number;
  stuckFailureThreshold: number;
  maxLeadSecondsBeforeCollaborate: number;
  maxLeadStepsBeforeCollaborate: number;
  escalationStrategy: EscalationStrategy;
  contextBudgetTokens: number;
  autoCompactContext: boolean;
  autoReviewEdits: boolean;
  autoApplyEdits: boolean;
  autoEscalateTerminal: boolean;
  autoRunTestAfterBuild: boolean;
  sessionBudgetUsd: number;
  taskBudgetUsd: number;
  // Which set of default limits these settings were saved with.
  limitsVersion: number;
  defaultLead: ProviderId;
  defaultJudge: ProviderId;
  // Look for newer agent CLIs every few hours. Updating always needs your click.
  cliUpdateChecks: boolean;
  // Look for a newer AI Agent Room every few hours. Updating always needs your click.
  appUpdateChecks: boolean;
  notifications: NotificationSettings;
  // The editor that opens projects and files, or auto for the first one found.
  editor: string;
  // Models offered in model pickers for each agent. An agent not listed shows the models the app knows.
  pickerModels?: Partial<Record<ProviderId, string[]>>;
}

export interface AgentChoice {
  providerId: ProviderId;
  model: string;
  reasoningEffort: ReasoningEffort;
}

export interface WorkstreamTask {
  id: string;
  number: number;
  title: string;
  details: string;
  status: 'todo' | 'doing' | 'done' | 'blocked';
  // The agent working on it, or the last one that did.
  agent?: ProviderId;
  // What the agent reported, or why the task is blocked.
  result?: string;
  // How the task's work was checked and whether it went in, for workstreams that check work first.
  gate?: TaskGate;
  // When a run was stopped while an agent worked on the task. Cleared when it is given out again.
  stoppedAt?: number;
  costUsd: number;
  createdAt: number;
  startedAt?: number;
  finishedAt?: number;
}

// What the app knows about a folder's Git repository.
export interface GitInfo {
  repo: boolean;
  root?: string;
  // Missing when the folder is not on a branch.
  branch?: string;
  // Where origin points, usually GitHub.
  origin?: string;
  // Changes not yet committed.
  dirty?: boolean;
  // False in a new repository with no commits yet.
  commits?: boolean;
}

export interface TaskGate {
  // The check command's result in the task's own copy. 'none' when no check is set.
  check: 'passed' | 'failed' | 'none';
  // in: the work is in the project. out: it failed its check or clashed with other work, so it stayed out.
  // empty: the agent changed nothing.
  outcome: 'in' | 'out' | 'empty';
  detail: string;
  at: number;
}

// Where a workstream's work goes. current: the folder's branch as it is, which may be main.
// local: a new branch in this repository. github: a new branch that is also pushed to GitHub (origin).
export interface WorkstreamBranch {
  mode: 'current' | 'local' | 'github';
  name?: string;
  // The branch the folder was on when the new branch was made.
  base?: string;
  // Set once the branch exists, and once it is on GitHub.
  created?: boolean;
  pushed?: boolean;
}

export interface SideMessage {
  id: string;
  role: 'user' | 'assistant';
  content: string;
  timestamp: number;
  // A workstream's side chat passed this message to the orchestrator: read at its next step, or it started the work.
  passed?: 'read' | 'started';
}

export interface Workstream {
  template: WorkstreamTemplate;
  goal: string;
  // Plans the work, hands out tasks and checks the results.
  orchestrator: AgentChoice;
  // Does the tasks. With several agents, this is the first of them.
  agent: AgentChoice;
  // The agents the orchestrator may give tasks to. Older workstreams have only agent.
  agents?: AgentChoice[];
  // How many agents may work at the same time. Each one works in its own copy of a Git repository.
  parallel?: number;
  // A command that must pass in a task's own copy before its work goes in, such as npm test.
  check?: string;
  branch?: WorkstreamBranch;
  autonomy: Autonomy;
  // When a room was turned into this workstream. Its earlier conversation stays as background.
  since?: number;
  tasks: WorkstreamTask[];
  // Questions asked beside the main chat. The agents doing the work don't see them.
  side: SideMessage[];
}

export type WorkstreamSetup = Pick<Workstream, 'template' | 'goal' | 'orchestrator' | 'agent' | 'autonomy' | 'agents' | 'parallel' | 'check' | 'branch'> & {
  name: string;
  workspacePath: string;
};

export interface Room {
  id: string;
  name: string;
  workspacePath: string | null;
  readOnlyWorkspace: boolean;
  mode: CollaborationMode;
  leadProvider: ProviderId;
  judgeProvider: ProviderId;
  messages: RoomMessage[];
  revision?: number;
  compactedBeforeMessageId: string | null;
  memory: MemoryState;
  diffProposals: DiffProposal[];
  testCommand: string;
  // Agents in this room run commands without asking. Workstreams use their autonomy instead.
  autoCommands?: boolean;
  // Commands the user wants to see first, set in the newer app. This app asks for every command in such a room.
  commandRules?: { ask?: string[] };
  workstream?: Workstream;
  // Questions asked beside an ordinary room's chat. Workstreams keep theirs in the workstream.
  side?: SideMessage[];
  forkedFrom?: ForkSource;
  importedFrom?: ImportSource;
  createdAt: number;
  updatedAt: number;
}

// The agent session a room was imported from.
export interface ImportSource {
  source: 'claude' | 'codex';
  title: string;
  folder?: string;
  // How many messages were imported, and how many tool calls, tool results and agent instructions were left out.
  messageCount: number;
  skipped: number;
}

// The room and reply a fork was copied from.
export interface ForkSource {
  roomId: string;
  name: string;
  messageId: string;
  // How many messages were copied. The fork explains itself until it has more.
  messageCount: number;
}

export type NotificationKind = 'approval' | 'finished' | 'failed' | 'update';

export interface AppNotification {
  id: string;
  kind: NotificationKind;
  title: string;
  body: string;
  roomId?: string;
  providerId?: ProviderId;
  createdAt: number;
  read: boolean;
}

export interface NotificationSettings {
  enabled: boolean;
  // Desktop alerts while the window is in the background.
  desktop: boolean;
  // A sound with alerts that need you.
  sound: boolean;
  kinds: Record<NotificationKind, boolean>;
}

export type RoomPatch = Partial<Pick<Room, 'name' | 'mode' | 'leadProvider' | 'judgeProvider' | 'readOnlyWorkspace' | 'testCommand' | 'workspacePath' | 'autoCommands'>> & {
  memory?: Partial<MemoryState>;
  workstream?: Partial<Pick<Workstream, 'goal' | 'orchestrator' | 'agent' | 'autonomy' | 'agents' | 'parallel' | 'check'>>;
};

// What happened to each damaged room. Files that could not be recovered are kept in the folder.
export interface RoomRecovery {
  restored: number;
  setAside: number;
  failed: number;
  folder: string;
}

export interface Playbook {
  id: string;
  name: string;
  description: string;
  mode: CollaborationMode;
  promptTemplate: string;
  suggestedRoles?: Partial<Record<ProviderId, AgentRole>>;
}

export interface FileTreeNode {
  name: string;
  relativePath: string;
  type: 'file' | 'directory';
  size?: number;
  hasChildren?: boolean;
  children?: FileTreeNode[];
}

export interface SearchMatch {
  filePath: string;
  line: number;
  preview: string;
}

export interface SearchResult {
  matches: SearchMatch[];
  truncated: boolean;
  nextOffset?: number;
  nextCursor?: string;
}

export interface TerminalResult {
  runId: string;
  command: string;
  exitCode: number | null;
  stdout: string;
  stderr: string;
  durationMs: number;
  killed?: boolean;
}

export interface ProviderTestResult {
  ok: boolean;
  latencyMs: number;
  message: string;
  model?: string;
}

// A command an agent wants to run. It waits for the user's answer.
export interface CommandRequest {
  id: string;
  roomId: string;
  providerId: ProviderId;
  command: string;
  cwd: string;
  requestedAt: number;
}

export type StreamEvent =
  | { type: 'run_start'; runId: string; roomId: string; startedAt: number; leadProvider: ProviderId }
  | {
      type: 'status';
      roomId: string;
      text: string;
      step?: number;
      maxSteps?: number;
      elapsedMs?: number;
    }
  | { type: 'message_added'; roomId: string; message: RoomMessage }
  | { type: 'message_updated'; roomId: string; message: RoomMessage }
  | { type: 'consultation_start'; roomId: string; from: ProviderId; to: ProviderId; reason: string }
  | { type: 'consultation_end'; roomId: string; messageId: string; consultation: ConsultationEvent }
  | { type: 'council_entry'; roomId: string; messageId: string; entry: CouncilEntry }
  | { type: 'diff_proposed'; roomId: string; proposal: DiffProposal }
  | { type: 'diff_updated'; roomId: string; proposal: DiffProposal }
  | { type: 'workstream_updated'; roomId: string; workstream: Workstream }
  | { type: 'memory_updated'; roomId: string; memory: MemoryState }
  | { type: 'context_compacted'; roomId: string; health: ContextHealth; brief: string }
  | { type: 'fallback_triggered'; roomId: string; from: ProviderId; to: ProviderId; reason: string }
  | { type: 'escalation_triggered'; roomId: string; from?: ProviderId; to: ProviderId | 'war_room'; reason: string }
  | { type: 'cost_updated'; costs: CostSummary; taskCostUsd?: number }
  | { type: 'room_updated'; room: Room }
  | { type: 'terminal_chunk'; roomId: string; runId: string; stream: 'stdout' | 'stderr'; text: string }
  | { type: 'terminal_done'; roomId: string; result: TerminalResult }
  | { type: 'command_requested'; roomId: string; request: CommandRequest }
  | { type: 'command_resolved'; roomId: string; requestId: string }
  | { type: 'work_step'; roomId: string; messageId: string; step: WorkStep }
  | { type: 'plan_updated'; roomId: string; messageId: string; plan: AgentPlan }
  | { type: 'note_read'; roomId: string; messageId: string; noteIds: string[] }
  | { type: 'progress'; roomId: string; providerId: ProviderId; text: string; at?: number; messageId?: string; phase?: 'answer' | 'judge' }
  | { type: 'run_complete'; roomId: string; stopped?: boolean }
  | { type: 'run_error'; roomId: string; error: string }
  | { type: 'cli_updates'; updates: CliUpdate[] }
  | { type: 'app_update'; update: AppUpdate }
  | { type: 'notifications'; items: AppNotification[] }
  // A desktop alert was clicked.
  | { type: 'open_room'; roomId: string };
