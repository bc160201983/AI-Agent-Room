import { PROVIDER_META } from './pricing';
import type { AppSettings, ProviderId } from './types';

// Account, usage and model information each agent reports about itself.
// Everything here is parsed from what the agent's own CLI or API returns. Nothing is assumed.

export interface UsageWindow {
  // What the limit covers, such as Current session or Weekly.
  label: string;
  // The models it applies to, when the agent says.
  scope?: string;
  usedPercent?: number;
  remainingPercent?: number;
  // Milliseconds since 1970, when the agent gives a time.
  resetsAt?: number;
  // The reset time exactly as the agent printed it.
  resetText?: string;
}

export interface AgentUsage {
  // Where the numbers came from, such as "claude /usage".
  source: string;
  checkedAt: number;
  windows: UsageWindow[];
  // The agent's own text, shown when it could not be read as limits.
  raw?: string;
  note?: string;
}

export interface AgentAccount {
  providerId: ProviderId;
  checkedAt: number;
  state: 'signed-in' | 'signed-out' | 'unknown' | 'missing' | 'error';
  identity?: string;
  method?: string;
  plan?: string;
  detail: string;
  // What to run in a terminal to sign in. The app never signs in for you.
  signIn?: string;
  usage?: AgentUsage;
  // Why usage limits are not shown.
  usageNote?: string;
}

export interface AgentModel {
  id: string;
  name?: string;
  description?: string;
  // The agent lists it but hides it from its own picker.
  hiddenByAgent?: boolean;
  efforts?: string[];
  contextWindow?: number;
}

export interface AgentModels {
  providerId: ProviderId;
  checkedAt: number;
  source: string;
  models: AgentModel[];
  note?: string;
  error?: string;
}

const sentence = (text: string) => text.trim().replace(/\s+/g, ' ');
const percent = (value: unknown) => typeof value === 'number' && Number.isFinite(value) ? Math.max(0, Math.min(100, value)) : undefined;
// Agents give times in seconds, milliseconds or as text.
export function toTime(value: unknown): number | undefined {
  if (typeof value === 'number' && Number.isFinite(value) && value > 0) return value < 1e12 ? value * 1000 : value;
  if (typeof value === 'string' && value.trim()) {
    if (/^\d+(\.\d+)?$/.test(value.trim())) return toTime(Number(value));
    const parsed = Date.parse(value);
    return Number.isNaN(parsed) ? undefined : parsed;
  }
  return undefined;
}
function plan(value: unknown) {
  if (typeof value !== 'string' || !value || value === 'unknown') return undefined;
  return value.replace(/_/g, ' ').replace(/\b\w/g, c => c.toUpperCase());
}
function windowName(minutes: number | null | undefined) {
  if (!minutes) return 'Limit';
  if (minutes === 10080) return 'Weekly';
  if (minutes % 1440 === 0) return minutes / 1440 + '-day';
  if (minutes % 60 === 0) return minutes / 60 + '-hour';
  return minutes + '-minute';
}

// ---------- Claude Code ----------

// `claude auth status --json`
export function parseClaudeAuth(output: string, exitCode: number | null): Omit<AgentAccount, 'providerId' | 'checkedAt'> {
  let data: Record<string, unknown>;
  try {
    data = JSON.parse(output.slice(output.indexOf('{')));
  } catch {
    return { state: exitCode === 0 ? 'unknown' : 'error', detail: 'Claude Code did not report its sign-in status.' + (output.trim() ? ' It said: ' + sentence(output).slice(0, 200) : '') };
  }
  if (!data.loggedIn) return { state: 'signed-out', detail: 'Claude Code is not signed in.', signIn: 'claude auth login' };
  const method = data.authMethod === 'claude.ai' ? 'Claude account' : typeof data.authMethod === 'string' ? data.authMethod.replace(/_/g, ' ') : undefined;
  const identity = typeof data.email === 'string' ? data.email : typeof data.orgName === 'string' ? data.orgName : undefined;
  return { state: 'signed-in', identity, method, plan: plan(data.subscriptionType),
    detail: 'Signed in' + (method ? ' with a ' + method : '') + '.' };
}

// Claude Code's own `/usage` text, for example "Current week (all models): 41% used · resets Dec 24, 3pm".
export function parseClaudeUsage(output: string): UsageWindow[] {
  const windows: UsageWindow[] = [];
  for (const line of output.split(/\r?\n/)) {
    const match = /^\s*(Current session|Current week(?:\s*\(([^)]*)\))?)\s*:\s*(\d+(?:\.\d+)?)%\s*used(?:\s*[·•|-]\s*resets\s+(.+?))?\s*$/i.exec(line);
    if (!match) continue;
    const session = /session/i.test(match[1]);
    windows.push({
      label: session ? 'Current session (5 hours)' : 'Weekly',
      scope: session ? undefined : match[2]?.replace(/\s+only$/i, ' only') || undefined,
      usedPercent: percent(Number(match[3])),
      resetText: match[4]?.trim() || undefined,
      resetsAt: match[4] ? toTime(match[4].replace(/\s*\([^)]*\)\s*$/, '')) : undefined,
    });
  }
  return windows;
}

// ---------- Codex ----------

// `codex login status`
export function parseCodexLogin(output: string, exitCode: number | null): Omit<AgentAccount, 'providerId' | 'checkedAt'> {
  const text = sentence(output);
  const using = /logged in using (?:an? )?(.+?)\.?$/i.exec(text);
  if (exitCode === 0 && /logged in/i.test(text) && !/not logged in/i.test(text)) {
    return { state: 'signed-in', method: using?.[1], detail: 'Signed in' + (using ? ' using ' + using[1] : '') + '.' };
  }
  if (/not logged in/i.test(text) || exitCode === 1) return { state: 'signed-out', detail: 'Codex is not signed in.', signIn: 'codex login' };
  return { state: 'unknown', detail: 'Codex did not report its sign-in status.' + (text ? ' It said: ' + text.slice(0, 200) : '') };
}

interface CodexWindow { usedPercent?: number; windowDurationMins?: number | null; resetsAt?: number | null }
interface CodexSnapshot { limitId?: string | null; limitName?: string | null; normalModelSlug?: string | null; primary?: CodexWindow | null; secondary?: CodexWindow | null; planType?: string | null }

// The app-server's `account/read` result.
export function codexAccount(result: unknown): Omit<AgentAccount, 'providerId' | 'checkedAt'> {
  const data = (result ?? {}) as { account?: { type?: string; email?: string | null; planType?: string; workspaceName?: string | null } | null; requiresOpenaiAuth?: boolean };
  const account = data.account;
  if (!account) {
    return data.requiresOpenaiAuth === false ? { state: 'unknown', detail: 'Codex is set up without an OpenAI account.' }
      : { state: 'signed-out', detail: 'Codex is not signed in.', signIn: 'codex login' };
  }
  if (account.type === 'chatgpt') {
    return { state: 'signed-in', identity: account.email ?? account.workspaceName ?? undefined, method: 'ChatGPT account', plan: plan(account.planType),
      detail: 'Signed in with a ChatGPT account' + (account.workspaceName ? ' in ' + account.workspaceName : '') + '.' };
  }
  if (account.type === 'apiKey') return { state: 'signed-in', method: 'OpenAI API key', detail: 'Codex uses an OpenAI API key, which is billed per request.' };
  return { state: 'signed-in', method: account.type, detail: 'Codex uses ' + account.type + ' credentials.' };
}

// The app-server's `account/rateLimits/read` result.
export function codexUsage(result: unknown): UsageWindow[] {
  const data = (result ?? {}) as { rateLimits?: CodexSnapshot | null; rateLimitsByLimitId?: Record<string, CodexSnapshot | undefined> | null };
  const buckets = Object.entries(data.rateLimitsByLimitId ?? {}).filter((entry): entry is [string, CodexSnapshot] => !!entry[1]);
  const several = buckets.length > 1;
  const snapshots: Array<[string | undefined, CodexSnapshot]> = buckets.length
    ? buckets.map(([key, snap]) => [several ? snap.limitName ?? snap.normalModelSlug ?? key : snap.limitName ?? undefined, snap])
    : data.rateLimits ? [[undefined, data.rateLimits]] : [];
  const windows: UsageWindow[] = [];
  for (const [scope, snap] of snapshots) {
    for (const window of [snap.primary, snap.secondary]) {
      if (!window || typeof window.usedPercent !== 'number') continue;
      const name = windowName(window.windowDurationMins);
      windows.push({ label: name === 'Weekly' || name === 'Limit' ? name : name + ' window', scope, usedPercent: percent(window.usedPercent), resetsAt: toTime(window.resetsAt) });
    }
  }
  return windows;
}

// `codex debug models`
export function parseCodexModels(output: string): AgentModel[] {
  const data = JSON.parse(output.slice(output.indexOf('{'))) as { models?: Array<Record<string, unknown>> };
  return (data.models ?? []).filter(m => typeof m.slug === 'string').map(m => ({
    id: m.slug as string,
    name: typeof m.display_name === 'string' ? m.display_name : undefined,
    description: typeof m.description === 'string' ? m.description : undefined,
    hiddenByAgent: m.visibility === 'hide',
    efforts: Array.isArray(m.supported_reasoning_levels)
      ? (m.supported_reasoning_levels as Array<{ effort?: string }>).map(level => level.effort).filter((e): e is string => !!e) : undefined,
    contextWindow: typeof m.context_window === 'number' ? m.context_window : undefined,
  }));
}

// ---------- Antigravity (agy) ----------

// `agy login --status` exits 0 when signed in.
export function parseAgyStatus(output: string, exitCode: number | null): Omit<AgentAccount, 'providerId' | 'checkedAt'> {
  const text = sentence(output);
  if (exitCode === 0) {
    const who = /signed in as\s+(\S+?)(?:\s+\(([^)]+)\))?\.?$/i.exec(text);
    return { state: 'signed-in', identity: who?.[1], method: who?.[2], detail: 'Signed in' + (who?.[2] ? ' with ' + who[2] : '') + '.' };
  }
  if (exitCode === 1) return { state: 'signed-out', detail: 'Antigravity CLI is not signed in.', signIn: 'agy login' };
  return { state: 'unknown', detail: 'Antigravity CLI did not report its sign-in status.' + (text ? ' It said: ' + text.slice(0, 200) : '') };
}

// `agy models` prints one model per line: its ID, a tab, and its name.
export function parseAgyModels(output: string): AgentModel[] {
  return output.split(/\r?\n/).map(line => line.trim()).filter(line => line && !/^fetching/i.test(line)).map(line => {
    const [id, ...rest] = line.split(/\t|\s{2,}/);
    return { id: id.trim(), name: rest.join(' ').trim() || undefined };
  }).filter(model => /^[\w.:/-]+$/.test(model.id));
}

const USED = ['used_percentage', 'usedPercentage', 'used_percent', 'usedPercent', 'percent_used'];
const LEFT_FRACTION = ['remaining_fraction', 'remainingFraction'];
const LEFT_PERCENT = ['remaining_percentage', 'remainingPercentage', 'remaining_percent'];
const RESET = ['reset_time', 'resetTime', 'quota_reset_time', 'quotaResetTime', 'resets_at', 'resetsAt'];
const NAME = ['display_name', 'displayName', 'model_display_name', 'label', 'name', 'model', 'model_family', 'bucket', 'title'];

// `agy usage --json`. Its layout is not documented, so this reads any part that states a percentage,
// and keeps the agent's own words for anything else.
export function parseAgyUsage(output: string): UsageWindow[] {
  let data: unknown;
  try {
    data = JSON.parse(output.slice(Math.max(0, output.search(/[[{]/))));
  } catch {
    return [];
  }
  const windows: UsageWindow[] = [];
  const pick = (node: Record<string, unknown>, keys: string[]) => keys.map(key => node[key]).find(value => value !== undefined && value !== null);
  // Keys that only group numbers, such as quota_info, say nothing about what the limit covers.
  const plainKey = (key: string | undefined) => key && !/^(quota|usage|limits?|info|data|items|buckets|models|quota_?(info|buckets|summary)|model_?usage)$/i.test(key)
    ? key.replace(/_+/g, ' ') : undefined;
  const visit = (node: unknown, key: string | undefined, depth: number, owner: string | undefined) => {
    if (depth > 8 || !node || typeof node !== 'object') return;
    if (Array.isArray(node)) return node.forEach(item => visit(item, key, depth + 1, owner));
    const item = node as Record<string, unknown>;
    const own = pick(item, NAME);
    const name = typeof own === 'string' ? own : owner;
    const used = pick(item, USED), fraction = pick(item, LEFT_FRACTION), left = pick(item, LEFT_PERCENT);
    if (typeof used === 'number' || typeof fraction === 'number' || typeof left === 'number') {
      const seconds = typeof item.window_seconds === 'number' ? item.window_seconds : undefined;
      windows.push({
        label: seconds ? windowName(seconds / 60) : name ?? plainKey(key) ?? 'Quota',
        scope: seconds ? name : undefined,
        usedPercent: typeof used === 'number' ? percent(used) : undefined,
        remainingPercent: typeof fraction === 'number' ? percent(fraction * 100) : typeof left === 'number' ? percent(left) : undefined,
        resetsAt: toTime(pick(item, RESET)),
        resetText: typeof pick(item, RESET) === 'string' ? String(pick(item, RESET)) : undefined,
      });
      return;
    }
    for (const [child, value] of Object.entries(item)) visit(value, /^\d+$/.test(child) ? key : child, depth + 1, name ?? plainKey(key));
  };
  visit(data, undefined, 0, undefined);
  return windows;
}

// ---------- Pickers ----------

// The models offered for an agent in model pickers. Until you choose, these are the names the app knows.
export function pickerModels(settings: AppSettings, id: ProviderId): string[] {
  return settings.pickerModels?.[id] ?? PROVIDER_META[id].models;
}

// ---------- What AI Agent Room can do with each agent ----------

export type Support = 'yes' | 'partly' | 'no';
export interface Ability {
  id: string;
  label: string;
  api?: { support: Support; how: string };
  cli?: { support: Support; how: string };
}

const yes = (how: string) => ({ support: 'yes' as const, how });
const no = (how: string) => ({ support: 'no' as const, how });
const partly = (how: string) => ({ support: 'partly' as const, how });

// Kept in step with the provider adapters by tests that build real requests and read them back.
export function agentAbilities(id: ProviderId, options: { agy?: boolean } = {}): Ability[] {
  const cli = PROVIDER_META[id].supportsCli;
  const agy = id === 'gemini' && options.agy !== false;
  const cliName = id === 'claude' ? 'Claude Code' : id === 'chatgpt' ? 'Codex' : agy ? 'Antigravity CLI' : 'Gemini CLI';
  const rows: Ability[] = [
    { id: 'model', label: 'Choose the model',
      api: yes('Sent with every request.'),
      cli: cli ? yes('Passed to ' + cliName + ' with its model option.') : undefined },
    { id: 'effort', label: 'Reasoning effort',
      api: id === 'ollama' ? no('The Ollama adapter does not send an effort setting.') : yes('Sent as the provider’s reasoning setting.'),
      cli: !cli ? undefined : id === 'gemini' && !agy ? no('Gemini CLI has no effort option the app uses.')
        : yes(agy ? 'Passed with --effort, or chosen through the model name.' : 'Passed to ' + cliName + '.') },
    { id: 'images', label: 'Image attachments',
      api: partly('Sent with your message. The model must accept images.'),
      cli: !cli ? undefined : id === 'chatgpt' ? yes('Attached with --image.') : yes('Shared as files ' + cliName + ' can open.') },
    { id: 'tools', label: 'Room tools: read files, propose changes, run commands',
      api: yes('Offered as tool calls. Commands follow the room’s approvals.'),
      cli: cli ? yes('Described in the prompt, alongside ' + cliName + '’s own tools.') : undefined },
    // The provider router starts every CLI read-only, so direct edits cannot skip the review queue.
    { id: 'writes', label: 'Edits files directly',
      api: no('Changes arrive as proposals you apply or reject.'),
      cli: cli ? no(cliName + ' always runs read-only. Its changes arrive as proposals you apply or reject.') : undefined },
    { id: 'readonly', label: 'Respects read-only rooms',
      api: yes('No changes are applied without you.'),
      cli: !cli ? undefined : id === 'claude' ? yes('Limited to Read, Grep and Glob, plus its to-do list when the room shows plans.')
        : id === 'chatgpt' ? yes('Runs in the read-only sandbox.')
        : agy ? yes('Runs in plan mode with writes denied.') : yes('Runs in plan approval mode.') },
    { id: 'plan', label: 'Live plan in the chat',
      api: no('API agents have no plan tool.'),
      cli: !cli ? undefined : id === 'claude' ? yes('From Claude Code’s task list (TaskCreate and TaskUpdate, or TodoWrite in older versions), with each step’s status.')
        : id === 'chatgpt' ? partly('From Codex’s to-do list, with its plan tool turned on for these runs. Codex reports only which steps are done.')
        : agy ? no('Antigravity CLI does not report a to-do list in its output.')
        : partly('From write_todos when Gemini CLI allows it. Its plan approval mode, which the app uses, denies it.') },
    { id: 'models', label: 'Lists its models',
      api: id === 'ollama' ? yes('Read from the local Ollama server.') : yes('Read from the provider with your API key.'),
      cli: !cli ? undefined : id === 'chatgpt' ? yes('From codex debug models.') : agy ? yes('From agy models.')
        : no(cliName + ' has no command that lists models.') },
    { id: 'account', label: 'Account and usage limits',
      api: no(id === 'ollama' ? 'Ollama runs locally without an account.' : 'API use is billed per request. See Costs.'),
      cli: !cli ? undefined : id === 'claude' ? yes('From claude auth status and Claude Code’s /usage.')
        : id === 'chatgpt' ? yes('From the Codex app server’s account and rate-limit reads.')
        : agy ? partly('From agy login --status and agy usage. The usage layout is read as best the app can.')
        : no('Gemini CLI has no status command the app can use.') },
    { id: 'updates', label: 'Updates from the app',
      cli: !cli ? undefined : agy ? yes('Runs agy update after you confirm.') : yes('Runs the matching npm, Bun, Homebrew or self-update command after you confirm.') },
    { id: 'import', label: 'Import past sessions',
      cli: !cli ? undefined : id === 'claude' ? yes('Reads Claude Code transcripts when you choose one.')
        : id === 'chatgpt' ? yes('Reads Codex session files when you choose one.')
        : no(cliName + ' sessions are not in a format the app reads.') },
  ];
  return rows.filter(row => row.api || row.cli);
}
