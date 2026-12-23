import type { AgentChoice, AppSettings, ProviderId, Room, Workstream, WorkstreamBranch, WorkstreamTask, WorkstreamTemplate } from './types';
import { currentPath } from './changes';
import { effectiveEffort, PROVIDER_META, REASONING_EFFORTS } from './pricing';

export interface TemplateInfo {
  id: WorkstreamTemplate;
  title: string;
  desc: string;
  // Suggested text for the goal. Every template can be changed before it starts.
  goal: string;
  // How the orchestrator should plan this kind of work.
  approach: string;
}

export const workstreamTemplates: TemplateInfo[] = [
  { id: 'general', title: 'General work', desc: 'Build a feature, fix something or tidy up. Good for most work.', goal: '',
    approach: 'Plan only as many tasks as the goal needs. A small change may need one task and a check.' },
  { id: 'quality', title: 'Quality and risk check', desc: 'Looks through the project for bugs and risks, then fixes them.',
    goal: 'Find the most important bugs, security risks and missing tests in this project. Fix the ones you can confirm.',
    approach: 'First find problems and confirm each one in the code. Then fix them one at a time, most serious first, and add a test where the project has tests. List anything you could not confirm instead of changing it.' },
  { id: 'project', title: 'Big project', desc: 'Plans a large piece of work in stages and carries it through to the end.', goal: '',
    approach: 'Split the work into stages that each leave the project working. Do the foundations first. Check the build and tests after each stage, before starting the next one.' },
  { id: 'research', title: 'Research', desc: 'Answers a question about the project and keeps a record of what it learned.', goal: '',
    approach: 'Turn the question into things that can be checked. Give each one its own task and write down the evidence. Do not change the project’s code unless the goal asks for it. Finish with the answer, how sure you are, and what is still unknown.' },
  { id: 'custom', title: 'Custom', desc: 'Start from an empty goal and decide everything yourself.', goal: '',
    approach: 'Follow the goal as written.' },
];

export function templateInfo(id: WorkstreamTemplate) {
  return workstreamTemplates.find(t => t.id === id) ?? workstreamTemplates[0];
}

export const taskName = (task: Pick<WorkstreamTask, 'number'>) => 'TASK-' + task.number;

export const MAX_PARALLEL = 4;

// The agents allowed to take tasks, one per agent, with the first as the main one.
export function streamAgents(stream: Pick<Workstream, 'agent' | 'agents'>): AgentChoice[] {
  const list = stream.agents?.length ? stream.agents : [stream.agent];
  return list.filter((choice, i) => list.findIndex(c => c.providerId === choice.providerId) === i);
}

// How many agents work at once. More than one needs a separate copy for each, so only Git repositories get it.
export function streamParallel(stream: Pick<Workstream, 'agent' | 'agents' | 'parallel'>, git = true) {
  if (!git) return 1;
  // The same agent can work on several tasks at once, each in its own copy.
  return Math.max(1, Math.min(MAX_PARALLEL, Math.floor(stream.parallel ?? 1) || 1));
}

// Each task works in its own copy and goes in only after its check when several agents work at once or a check is set.
export const separateCopies = (stream: Pick<Workstream, 'agent' | 'agents' | 'parallel' | 'check'>, git: boolean) =>
  git && (streamParallel(stream, git) > 1 || !!stream.check?.trim());

export function suggestedBranch(name: string) {
  const slug = name.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 40);
  return 'workstream/' + (slug || 'work');
}

// Git's own rules for branch names, so a bad name is caught before anything is made.
export function branchProblem(name: string) {
  const value = name.trim();
  if (!value) return 'Name the branch.';
  if (value.length > 100) return 'Use a shorter branch name.';
  if (/[\s~^:?*\[\\]|\.\.|@\{|\/\/|^[-/.]|[/.]$|\.lock$|^@$/.test(value) || /[\x00-\x1f\x7f]/.test(value) || value.split('/').some(part => part.startsWith('.')))
    return 'Branch names can’t have spaces or ~ ^ : ? * [ \\, start with - or ., or end with / or .lock.';
  return '';
}

// Checks a new workstream's choices, in the window and again before it is saved.
export function setupProblem(setup: { agents?: AgentChoice[]; parallel?: number; branch?: WorkstreamBranch; check?: string }) {
  if (setup.agents && !setup.agents.length) return 'Allow at least one agent to take tasks.';
  if (setup.parallel !== undefined && (!Number.isInteger(setup.parallel) || setup.parallel < 1 || setup.parallel > MAX_PARALLEL))
    return 'Choose from 1 to ' + MAX_PARALLEL + ' agents at once.';
  if (setup.check && setup.check.length > 500) return 'Use a shorter check command.';
  if (setup.branch && setup.branch.mode !== 'current') return branchProblem(setup.branch.name ?? '');
  return '';
}

export const agentIds = (stream: Pick<Workstream, 'agent' | 'agents'>): ProviderId[] => streamAgents(stream).map(a => a.providerId);

export function modelName(choice: Pick<AgentChoice, 'providerId' | 'model'>) {
  const model = choice.model.trim();
  return PROVIDER_META[choice.providerId].shortLabel + (model && model !== 'default' ? ' · ' + model : '');
}

// The effort an agent choice runs at. With the settings, that is the level its model can use.
export function effortName(choice: Pick<AgentChoice, 'providerId' | 'model' | 'reasoningEffort'>, settings?: AppSettings, agy = true) {
  const level = settings ? effectiveEffort(choice.providerId,
    { mode: settings.providers[choice.providerId].mode, model: choice.model, reasoningEffort: choice.reasoningEffort }, agy) : choice.reasoningEffort;
  return level === 'default' ? '' : REASONING_EFFORTS.find(e => e.id === level)?.shortLabel ?? '';
}

// The app's settings with one agent switched to the model this workstream uses.
export function withChoice(settings: AppSettings, choice: AgentChoice): AppSettings {
  const base = settings.providers[choice.providerId];
  return { ...settings, providers: { ...settings.providers,
    [choice.providerId]: { ...base, model: choice.model, reasoningEffort: choice.reasoningEffort } } };
}

// A task only counts as in progress while the workstream is actually running.
export function taskState(task: WorkstreamTask, running: boolean) {
  return task.status === 'doing' && !running ? 'todo' : task.status;
}

export const openTasks = (room: Room) => room.workstream?.tasks.filter(t => t.status === 'todo' || t.status === 'doing') ?? [];

// Figures for the Insights view, worked out from the saved messages.
export function workstreamStats(room: Room, running: boolean) {
  const { tasks, orchestrator, agent } = room.workstream!;
  const counts = { todo: 0, doing: 0, blocked: 0, done: 0 };
  for (const task of tasks) counts[taskState(task, running)]++;
  const role = (by: 'orchestrator' | 'agent') => {
    const messages = room.messages.filter(m => m.workstream?.by === by);
    return { workMs: messages.reduce((sum, m) => sum + (m.durationMs ?? 0), 0), costUsd: messages.reduce((sum, m) => sum + (m.costUsd ?? 0), 0) };
  };
  const byRole = [{ title: 'Orchestrator', choice: orchestrator, ...role('orchestrator') }, { title: 'Agent', choice: agent, ...role('agent') }];
  return {
    total: tasks.length, counts, byRole,
    costUsd: byRole[0].costUsd + byRole[1].costUsd,
    workMs: byRole[0].workMs + byRole[1].workMs,
    files: new Set(room.diffProposals.filter(p => p.status === 'applied').map(currentPath)).size,
    byTask: tasks.filter(t => t.costUsd > 0).sort((a, b) => b.costUsd - a.costUsd).slice(0, 10),
  };
}
