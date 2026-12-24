import {
  AgentRole,
  AppSettings,
  CostSummary,
  MemoryState,
  Playbook,
  ProviderConfig,
  ProviderId,
  ReasoningEffort,
} from './types';

export const PROVIDER_IDS: ProviderId[] = ['claude', 'chatgpt', 'gemini', 'ollama', 'openrouter'];

export const REASONING_EFFORTS: { id: ReasoningEffort; label: string; shortLabel: string }[] = [
  { id: 'default', label: 'Default (Auto)', shortLabel: 'Auto' },
  { id: 'low', label: 'Low (Fast)', shortLabel: 'Low' },
  { id: 'medium', label: 'Medium', shortLabel: 'Med' },
  { id: 'high', label: 'High', shortLabel: 'High' },
  { id: 'xhigh', label: 'Extra High (xhigh)', shortLabel: 'XHigh' },
  { id: 'max', label: 'Max', shortLabel: 'Max' },
];

const EFFORT_STEPS: ReasoningEffort[] = ['low', 'medium', 'high', 'xhigh', 'max'];

// Auto and the effort levels an agent's model can really use, as the adapters send them. A level
// left out would be sent as a lower one or, for an agent without an effort setting, not at all.
// OpenAI's older models don't reason, and their API refuses a request that sets how much they should.
// Without a chosen model the app asks for gpt-4.1.
export const withoutEffort = (providerId: ProviderId, model: string) =>
  providerId === 'chatgpt' && /^(default|(openai\/)?(gpt-[34]|chatgpt-4).*)?$/i.test(model.trim());

export function effortLevels(providerId: ProviderId, cfg: Pick<ProviderConfig, 'mode' | 'model'>, agy = true): ReasoningEffort[] {
  const model = (cfg.model || '').trim().toLowerCase();
  const upTo = (level: ReasoningEffort) => EFFORT_STEPS.slice(0, EFFORT_STEPS.indexOf(level) + 1);
  const without = (level: ReasoningEffort) => EFFORT_STEPS.filter(step => step !== level);
  let levels = EFFORT_STEPS;
  if (providerId === 'ollama') {
    levels = []; // The Ollama adapter sends no effort setting.
  } else if (providerId === 'claude') {
    // Claude 4.6 has max but not xhigh. Claude Code takes every level itself.
    if (cfg.mode === 'api' && claudeVersion(claudeApiModel(model)) === 406) levels = without('xhigh');
  } else if (providerId === 'chatgpt' || providerId === 'openrouter') {
    // The API adapter sends max as xhigh. Codex takes every level.
    if (cfg.mode !== 'cli') levels = withoutEffort(providerId, model) ? [] : upTo('xhigh');
  } else if (cfg.mode === 'cli') {
    if (!agy) levels = []; // The app gives Gemini CLI no effort option.
    // Antigravity model names that end in an effort level are rewritten for the levels they lack.
    else if (/-(low|medium|high|xhigh|max)$/.test(model)) {
      if (/gemini-4-(neon|hydrogen)-/.test(model)) levels = upTo('xhigh');
      else if (/gemini-4-carbon-|claude-/.test(model)) levels = without('xhigh');
    }
  } else {
    // Current Gemini models take a thinking level, with an extra high one on some. Older ones take
    // a token budget, the same for xhigh and max.
    const name = geminiApiModel(model);
    const current = Number(/gemini-(\d+)/i.exec(name)?.[1] ?? 3) >= 3;
    levels = !current || /gemini-(4-(neon|hydrogen)|helium)/i.test(name) ? upTo('xhigh') : upTo('high');
  }
  return ['default', ...levels];
}

// The level an agent runs at for its saved choice: that level, or the next lower one it can use.
// The saved choice itself is kept, so it applies again if the agent or model changes back.
export function effectiveEffort(providerId: ProviderId, cfg: Pick<ProviderConfig, 'mode' | 'model' | 'reasoningEffort'>, agy = true): ReasoningEffort {
  const levels = effortLevels(providerId, cfg, agy);
  const saved = cfg.reasoningEffort || 'default';
  if (levels.includes(saved)) return saved;
  const step = EFFORT_STEPS.indexOf(saved);
  return step < 0 ? 'default' : EFFORT_STEPS.slice(0, step).reverse().find(level => levels.includes(level)) ?? 'default';
}

// Whether Gemini's CLI is Antigravity (agy). The app prefers agy when it can't tell.
export const usesAgy = (cli?: { path?: string }) => !cli?.path || /^agy(\.|$)/i.test(cli.path.split(/[\\/]/).pop() ?? '');

export interface ProviderMeta {
  id: ProviderId;
  label: string;
  shortLabel: string;
  accentHex: string;
  badgeClass: string;
  supportsCli: boolean;
  cliCommand?: string;
  cliInstallHint: string;
  defaultBaseUrl?: string;
  models: string[];
}

export const PROVIDER_META: Record<ProviderId, ProviderMeta> = {
  claude: {
    id: 'claude',
    label: 'Claude (Anthropic)',
    shortLabel: 'Claude',
    accentHex: '#f59e0b',
    badgeClass: 'text-amber-300 bg-amber-500/15 border-amber-500/30',
    supportsCli: true,
    cliCommand: 'claude',
    cliInstallHint: 'npm install -g @anthropic-ai/claude-code',
    models: [
      'default',
      'fable',
      'opus',
      'sonnet',
      'haiku',
      'claude-fable-5-2',
      'claude-opus-5-6',
      'claude-sonnet-5-6',
      'claude-opus-5-5',
      'claude-sonnet-5-5',
      'claude-haiku-5-5',
    ],
  },
  chatgpt: {
    id: 'chatgpt',
    label: 'ChatGPT (OpenAI)',
    shortLabel: 'ChatGPT',
    accentHex: '#10b981',
    badgeClass: 'text-emerald-300 bg-emerald-500/15 border-emerald-500/30',
    supportsCli: true,
    cliCommand: 'codex',
    cliInstallHint: 'npm install -g @openai/codex',
    defaultBaseUrl: 'https://api.openai.com/v1',
    models: [
      'gpt-6.3-astra',
      'default',
      'gpt-6',
      'gpt-5.3-codex',
      'gpt-5',
      'gpt-4.1',
      'o4-mini',
      'gpt-4o',
    ],
  },
  gemini: {
    id: 'gemini',
    label: 'Gemini (Google)',
    shortLabel: 'Gemini',
    accentHex: '#3b82f6',
    badgeClass: 'text-blue-300 bg-blue-500/15 border-blue-500/30',
    supportsCli: true,
    cliCommand: 'agy',
    cliInstallHint: 'irm https://antigravity.google/cli/install.ps1 | iex (then run: agy login)',
    models: [
      'gemini-4-neon-high',
      'gemini-4-neon-xhigh',
      'gemini-4-neon-medium',
      'gemini-4-neon-low',
      'gemini-4-carbon-high',
      'gemini-4-hydrogen-high',
      'gemini-4-hydrogen-xhigh',
      'default',
      'gemini-3.8-flash',
      'gemini-3.5-flash-lite',
    ],
  },
  ollama: {
    id: 'ollama',
    label: 'Ollama (Local)',
    shortLabel: 'Ollama',
    accentHex: '#a855f7',
    badgeClass: 'text-purple-300 bg-purple-500/15 border-purple-500/30',
    supportsCli: false,
    cliInstallHint: 'Install Ollama from https://ollama.com',
    defaultBaseUrl: 'http://127.0.0.1:11434',
    models: ['llama3.2', 'qwen2.5-coder', 'deepseek-r1'],
  },
  openrouter: {
    id: 'openrouter',
    label: 'OpenRouter',
    shortLabel: 'OpenRouter',
    accentHex: '#ec4899',
    badgeClass: 'text-pink-300 bg-pink-500/15 border-pink-500/30',
    supportsCli: false,
    cliInstallHint: 'Use your OpenRouter API key (openrouter.ai)',
    defaultBaseUrl: 'https://openrouter.ai/api/v1',
    models: [
      'anthropic/claude-sonnet-5.5',
      'openai/gpt-6.2-sol',
      'google/gemini-4-neon',
      'deepseek/deepseek-v4-pro',
    ],
  },
};

export const AGENT_ROLES: { id: AgentRole; label: string; description: string }[] = [
  { id: 'architect', label: 'Architect', description: 'System design, lock-free concurrency, trade-offs' },
  { id: 'builder', label: 'Builder', description: 'Writes clean production code & targeted diffs' },
  { id: 'debugger', label: 'Debugger', description: 'Root-cause analysis, stack traces, GPU/thread bugs' },
  { id: 'researcher', label: 'Researcher', description: 'Large codebase/spec analysis & symbol tracing' },
  { id: 'reviewer', label: 'Reviewer', description: 'Diff audits, race conditions, regressions' },
  { id: 'general', label: 'General', description: 'Balanced all-purpose engineering' },
];

// The Claude CLI accepts short names. The API needs a full model ID.
const CLAUDE_API_MODELS: Record<string, string> = {
  '': 'claude-sonnet-5-5',
  default: 'claude-sonnet-5-5',
  sonnet: 'claude-sonnet-5-5',
  opus: 'claude-opus-5-5',
  haiku: 'claude-haiku-5-5',
  fable: 'claude-fable-5-2',
};

export function claudeApiModel(model: string): string {
  return CLAUDE_API_MODELS[model.trim().toLowerCase()] ?? model.trim();
}

// Google retired 2.5 Pro and 2.5 Flash on 1 December 2026 and sends their requests to these models.
// Using the real name keeps the request format and the price right for the model that answers.
const GEMINI_API_MODELS: Record<string, string> = {
  '': 'gemini-3.8-flash',
  default: 'gemini-3.8-flash',
  'gemini-2.5-pro': 'gemini-3.8-flash',
  'gemini-2.5-flash': 'gemini-3.5-flash-lite',
};

export function geminiApiModel(model: string): string {
  return GEMINI_API_MODELS[model.trim().toLowerCase()] ?? model.trim();
}

// 5.5 becomes 505 and 4.1 becomes 401. Names without a version count as current.
export function claudeVersion(model: string): number {
  const [, major, minor] = /(?:^|[-/])(\d{1,2})(?:[-.](\d{1,2}))?(?!\d)/.exec(model) ?? [];
  return major ? Number(major) * 100 + Number(minor ?? 0) : Infinity;
}

// The most output a model can return in one reply, for models with a lower limit than current ones.
export function modelOutputLimit(providerId: ProviderId, model: string): number {
  const name = model.toLowerCase();
  if (providerId === 'claude' || name.includes('claude-')) {
    const version = claudeVersion(name);
    return version >= 406 ? 128_000 : version >= 405 ? 64_000 : version >= 400 ? 32_000 : 8192;
  }
  if (/gpt-4o-2024-05-13|gpt-4-turbo|gpt-3\.5/.test(name)) return 4096;
  if (name.includes('gpt-4o')) return 16_384;
  if (name.includes('gpt-4.1')) return 32_768;
  if (/gemini-(1|2\.0)/.test(name)) return 8192;
  if (providerId === 'gemini' || name.includes('gemini-')) return 65_536;
  return 128_000;
}

// Models this app used to suggest that can no longer be called, with the current one in the same family.
export const RETIRED_MODELS: Record<string, string> = {
  'claude-opus-4-20250514': 'claude-opus-5-5',
  'claude-sonnet-4-20250514': 'claude-sonnet-5-5',
  'claude-3-7-sonnet-latest': 'claude-sonnet-5-5',
  'claude-3-5-haiku-latest': 'claude-haiku-5-5',
  'anthropic/claude-sonnet-4': 'anthropic/claude-sonnet-5.5',
};

export interface ModelRate {
  input: number;
  output: number;
  // A higher rate for the whole request once its input passes this many tokens.
  long?: { over: number; input: number; output: number };
}

// All rates are USD per 1M tokens, from each provider's price list in December 2026.
// The first match wins, so list specific Claude versions before their family.
const CLAUDE_RATES: Array<ModelRate & { match: string }> = [
  { match: 'claude-fable-5-2', input: 8.0, output: 40.0 },
  { match: 'claude-mythos-5-2', input: 8.0, output: 40.0 },
  { match: 'claude-fable', input: 10.0, output: 50.0 },
  { match: 'claude-mythos', input: 10.0, output: 50.0 },
  { match: 'claude-opus-5-6', input: 4.0, output: 20.0 },
  { match: 'claude-opus-5-5', input: 4.0, output: 20.0 },
  { match: 'claude-opus-5', input: 5.0, output: 25.0 },
  { match: 'claude-opus-4-8', input: 5.0, output: 25.0 },
  { match: 'claude-opus-4-7', input: 5.0, output: 25.0 },
  { match: 'claude-opus-4-6', input: 5.0, output: 25.0 },
  { match: 'claude-opus-4-5', input: 5.0, output: 25.0 },
  { match: 'claude-sonnet-5', input: 2.0, output: 10.0 },
  { match: 'claude-haiku-5-5', input: 0.1, output: 0.5, long: { over: 100_000, input: 0.5, output: 2.5 } },
  { match: 'claude-haiku-4-5', input: 1.0, output: 5.0 },
  { match: 'claude-opus-4', input: 15.0, output: 75.0 },
  { match: 'claude-sonnet-4', input: 3.0, output: 15.0 },
  { match: 'claude-3-7-sonnet', input: 3.0, output: 15.0 },
  { match: 'claude-3-5-haiku', input: 0.8, output: 4.0 },
];

const rate = (input: number, output: number, longInput?: number, longOutput?: number, over = 272_000): ModelRate =>
  longInput && longOutput ? { input, output, long: { over, input: longInput, output: longOutput } } : { input, output };

// Other models need an exact name. A new model often costs more than the one whose name it extends.
const RATES = new Map<string, ModelRate>(Object.entries({
  'gpt-6.3-astra': rate(8, 40, 16, 60),
  'gpt-6.2-astra': rate(8, 40, 16, 60),
  'gpt-6-astra': rate(10, 50, 20, 75),
  'gpt-6.2-sol': rate(2, 10, 4, 15),
  'gpt-6.1-sol': rate(2, 10, 4, 15),
  'gpt-6-sol': rate(2, 10, 4, 15),
  'gpt-6.1-terra': rate(1, 5, 2, 7.5),
  'gpt-6-luna': rate(0.1, 0.5, 0.2, 0.75),
  'gpt-5.6-sol': rate(5, 30, 10, 45),
  'gpt-5.6-terra': rate(2, 12, 4, 18),
  'gpt-5.6-luna': rate(0.2, 1.2, 0.4, 1.8),
  'gpt-5.5': rate(5, 30, 10, 45),
  'gpt-5.5-pro': rate(30, 180, 60, 270),
  'gpt-5.4': rate(2.5, 15, 5, 22.5),
  'gpt-5.4-pro': rate(30, 180, 60, 270),
  'gpt-5.4-mini': rate(0.75, 4.5),
  'gpt-5.4-nano': rate(0.2, 1.25),
  'gpt-5.3-codex': rate(1.75, 14),
  'gpt-5.2': rate(1.75, 14),
  'gpt-5.2-pro': rate(21, 168),
  'gpt-5.1': rate(1.25, 10),
  'gpt-4.1': rate(2, 8),
  'gpt-4.1-mini': rate(0.4, 1.6),
  'gpt-4o': rate(2.5, 10),
  'gpt-4o-mini': rate(0.15, 0.6),
  'gemini-4-carbon': rate(4, 20),
  'gemini-4-neon': rate(3, 15),
  'gemini-4-hydrogen': rate(1.5, 7.5),
  'gemini-helium': rate(1.5, 7.5),
  // Half this price until 1 January 2027.
  'gemini-3.8-flash': rate(1.5, 7.5),
  'gemini-3.6-flash': rate(1.5, 7.5),
  'gemini-3.5-flash-lite': rate(0.3, 2.5),
  'gemini-3.1-flash-lite': rate(0.25, 1.5),
  'gemini-3.1-pro': rate(2, 12, 4, 18, 200_000),
  'gemini-3-flash': rate(0.5, 3),
  // Google retired these and answers with gemini-3.8-flash and gemini-3.5-flash-lite.
  'gemini-2.5-pro': rate(1.5, 7.5),
  'gemini-2.5-flash': rate(0.3, 2.5),
  'gemini-2.5-flash-lite': rate(0.1, 0.4),
}));

// A dated snapshot, a "latest" alias or an effort level costs the same as the model it names.
const VARIANT = /(-(latest|preview|low|medium|high|xhigh|\d{4}-\d{2}-\d{2}|\d{2}-\d{2}|\d{8}))+$/;

// For models without a listed price. High on purpose, so a budget cap stops a run early instead of late.
const UNLISTED: Record<ProviderId, ModelRate> = {
  claude: rate(10, 50),
  chatgpt: rate(10, 50),
  gemini: rate(4, 20),
  openrouter: rate(10, 50),
  ollama: rate(0, 0),
};

export function modelRate(providerId: ProviderId, model: string): ModelRate & { listed: boolean } {
  const alias = (providerId === 'gemini' ? geminiApiModel(model) : model).trim().toLowerCase();
  if (providerId === 'claude' || alias.includes('claude-')) {
    // OpenRouter writes Claude versions with a dot, as in anthropic/claude-opus-5.5.
    const name = providerId === 'claude' ? claudeApiModel(alias) : alias.replace(/\./g, '-');
    const found = CLAUDE_RATES.find(p => name.includes(p.match));
    return found ? { ...found, listed: true } : { ...UNLISTED.claude, listed: false };
  }
  const name = ['', 'default'].includes(alias) ? 'gpt-4.1'
    : alias.slice(alias.lastIndexOf('/') + 1).replace(/:[\w-]+$/, '');
  const found = RATES.get(name) ?? RATES.get(name.replace(VARIANT, ''));
  if (found) return { ...found, listed: true };
  return { ...(/^(gpt|o\d).*-pro\b/.test(name) ? rate(30, 180) : UNLISTED[providerId]), listed: false };
}

// Says what budget caps assume for an API model, for the settings page.
export function priceNote(providerId: ProviderId, model: string): string {
  if (providerId === 'openrouter') return 'Budget caps use OpenRouter’s current price and the charge it reports.';
  const { listed, input, output } = modelRate(providerId, model);
  const price = '$' + input + ' in, $' + output + ' out per 1M tokens';
  return listed ? 'About ' + price + '.' : 'No listed price. Budget caps assume ' + price + ', so they may stop a run early.';
}

export function estimateCostUsd(
  providerId: ProviderId,
  model: string,
  mode: 'api' | 'cli',
  inputTokens: number,
  outputTokens: number,
  known?: ModelRate
): number {
  if (mode === 'cli' || providerId === 'ollama') {
    return 0;
  }
  const price = known ?? modelRate(providerId, model);
  const { input, output } = price.long && inputTokens > price.long.over ? price.long : price;
  return Number(((inputTokens * input + outputTokens * output) / 1_000_000).toFixed(6));
}

export function createDefaultProviders(): Record<ProviderId, ProviderConfig> {
  return {
    claude: {
      id: 'claude',
      name: 'Claude',
      enabled: true,
      mode: 'cli',
      model: 'default',
      reasoningEffort: 'default',
      role: 'builder',
      fallbackPriority: 1,
    },
    chatgpt: {
      id: 'chatgpt',
      name: 'ChatGPT',
      enabled: true,
      mode: 'cli',
      model: 'default',
      reasoningEffort: 'default',
      baseUrl: 'https://api.openai.com/v1',
      role: 'debugger',
      fallbackPriority: 2,
    },
    gemini: {
      id: 'gemini',
      name: 'Gemini',
      enabled: true,
      mode: 'cli',
      model: 'default',
      reasoningEffort: 'default',
      role: 'researcher',
      fallbackPriority: 3,
    },
    ollama: {
      id: 'ollama',
      name: 'Ollama',
      enabled: false,
      mode: 'api',
      model: 'llama3.2',
      reasoningEffort: 'default',
      baseUrl: 'http://127.0.0.1:11434',
      role: 'general',
      fallbackPriority: 4,
    },
    openrouter: {
      id: 'openrouter',
      name: 'OpenRouter',
      enabled: false,
      mode: 'api',
      model: 'anthropic/claude-sonnet-5.5',
      reasoningEffort: 'high',
      baseUrl: 'https://openrouter.ai/api/v1',
      role: 'reviewer',
      fallbackPriority: 5,
    },
  };
}

export function createDefaultSettings(): AppSettings {
  return {
    providers: createDefaultProviders(),
    maxHandoffsPerTurn: 3,
    maxToolSteps: 30,
    stuckFailureThreshold: 2,
    maxLeadSecondsBeforeCollaborate: 180,
    maxLeadStepsBeforeCollaborate: 8,
    escalationStrategy: 'war_room',
    contextBudgetTokens: 16000,
    autoCompactContext: true,
    autoReviewEdits: true,
    autoApplyEdits: false,
    autoEscalateTerminal: true,
    autoRunTestAfterBuild: false,
    sessionBudgetUsd: 10.0,
    taskBudgetUsd: 2.0,
    limitsVersion: 2,
    defaultLead: 'claude',
    defaultJudge: 'gemini',
    cliUpdateChecks: true,
    appUpdateChecks: true,
    notifications: { enabled: true, desktop: true, sound: false,
      kinds: { approval: true, finished: true, failed: true, update: true } },
    editor: 'auto',
  };
}

export function createEmptyMemory(): MemoryState {
  return {
    goal: '',
    invariants: [],
    decisions: [],
    deadEnds: [],
    filesChanged: [],
    blockers: [],
    rollingBrief: '',
    notes: '',
    updatedAt: Date.now(),
  };
}

export function createEmptyCostSummary(sessionBudgetUsd = 10, taskBudgetUsd = 2): CostSummary {
  return {
    sessionBudgetUsd,
    taskBudgetUsd,
    totalCostUsd: 0,
    byProvider: {
      claude: { inputTokens: 0, outputTokens: 0, costUsd: 0, requests: 0 },
      chatgpt: { inputTokens: 0, outputTokens: 0, costUsd: 0, requests: 0 },
      gemini: { inputTokens: 0, outputTokens: 0, costUsd: 0, requests: 0 },
      ollama: { inputTokens: 0, outputTokens: 0, costUsd: 0, requests: 0 },
      openrouter: { inputTokens: 0, outputTokens: 0, costUsd: 0, requests: 0 },
    },
  };
}

export const BUILTIN_PLAYBOOKS: Playbook[] = [
  {
    id: 'fast-bug-war-room',
    name: 'Fast Bug Hunt & Escalate',
    description: 'Tight 45s / 2-step lead focus: if unresolved quickly, auto-summons War Room teammates.',
    mode: 'lead',
    promptTemplate:
      'Find the exact root cause quickly. Use search_in_files and targeted read_file line slices — do not read huge files blindly. If your first hypothesis fails, record the dead end and consult teammates immediately:\n\n',
  },
  {
    id: 'systems-perf-bottleneck',
    name: 'Systems / Thread Bottleneck',
    description: 'Diagnose command-thread / GPU / lock contention with strict architectural invariants.',
    mode: 'council',
    promptTemplate:
      'Analyze this threading / graphics-core bottleneck. Identify serialization points, memory barriers, ring-buffer / queue contention, and propose a scalable lock-free or multi-queue fix:\n\n',
  },
  {
    id: 'build-mvp',
    name: 'Build & Review Pipeline',
    description: 'Role pipeline: Researcher/Architect plans, Builder implements diffs, Reviewer audits.',
    mode: 'pipeline',
    promptTemplate:
      'Design and implement the following cleanly. Inspect relevant files first with targeted searches, propose minimal diffs, and list verification steps:\n\n',
  },
  {
    id: 'architecture-council',
    name: 'Architecture Council',
    description: 'Ask Claude, ChatGPT, and Gemini in parallel, compare answers, and synthesize.',
    mode: 'council',
    promptTemplate:
      'Compare architectures and trade-offs for this design problem. State clear invariants, failure modes, and a concrete implementation sequence:\n\n',
  },
];
