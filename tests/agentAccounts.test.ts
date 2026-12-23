import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  agentAbilities, codexAccount, codexUsage, parseAgyModels, parseAgyStatus, parseAgyUsage, parseClaudeAuth, parseClaudeUsage,
  parseCodexLogin, parseCodexModels, pickerModels, toTime,
} from '../shared/agents';
import { createDefaultSettings, PROVIDER_META } from '../shared/pricing';
import type { AppSettings, ProviderId } from '../shared/types';
import { AccountDeps, AgentAccounts } from '../electron/services/agentAccounts';
import { buildCliArgs } from '../electron/providers/cliAdapters';
import { runOllamaApi } from '../electron/providers/apiAdapters';
import type { CompletionRequest } from '../electron/providers/types';

// Every account here is made up. No real CLI, account or credential is used.
const EMAIL = 'dev@example.test';
const temps: string[] = [];
const temp = () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'room-accounts-'));
  temps.push(dir);
  return dir;
};
afterEach(() => {
  vi.unstubAllGlobals();
  for (const dir of temps.splice(0)) fs.rmSync(dir, { recursive: true, force: true });
});

const CLAUDE_USAGE = [
  'You are currently using your subscription to power your Claude Code usage',
  '',
  'Current session: 12% used · resets 3:40pm (Asia/Karachi)',
  'Current week (all models): 41% used · resets Dec 28, 9am (Asia/Karachi)',
  'Current week (Sonnet only): 7.5% used · resets Dec 28, 9am (Asia/Karachi)',
  'Current week (Opus): 63% used',
].join('\n');

const CODEX_LIMITS = {
  ordinaryUsageAllowed: true, accountId: null, rateLimitResetCredits: null, rateLimitUpsell: null,
  rateLimits: { limitId: 'codex', limitName: null, normalModelSlug: null, credits: null, individualLimit: null, spendControlReached: null,
    planType: 'pro', rateLimitReachedType: null,
    primary: { usedPercent: 23, windowDurationMins: 300, resetsAt: 1_798_000_000 },
    secondary: { usedPercent: 61, windowDurationMins: 10080, resetsAt: 1_798_400_000 } },
  rateLimitsByLimitId: {
    codex: { limitId: 'codex', limitName: 'Codex', normalModelSlug: 'gpt-5.5', primary: { usedPercent: 23, windowDurationMins: 300, resetsAt: 1_798_000_000 },
      secondary: { usedPercent: 61, windowDurationMins: 10080, resetsAt: 1_798_400_000 } },
    codex_spark: { limitId: 'codex_spark', limitName: null, normalModelSlug: 'gpt-5.3-codex-spark', primary: { usedPercent: 4, windowDurationMins: 300, resetsAt: null },
      secondary: null },
  },
};

const CODEX_MODELS = JSON.stringify({ models: [
  { slug: 'gpt-5.5', display_name: 'GPT-5.5', description: 'Frontier model', default_reasoning_level: 'medium',
    supported_reasoning_levels: [{ effort: 'low', description: '' }, { effort: 'high', description: '' }], visibility: 'list', context_window: 400000 },
  { slug: 'codex-auto-review', display_name: 'Auto review', visibility: 'hide', supported_reasoning_levels: [] },
] });

describe('Account and usage parsers', () => {
  it('reads Claude Code sign-in status without guessing', () => {
    expect(parseClaudeAuth(JSON.stringify({ loggedIn: true, authMethod: 'claude.ai', apiProvider: 'firstParty', email: EMAIL, subscriptionType: 'max' }), 0))
      .toMatchObject({ state: 'signed-in', identity: EMAIL, method: 'Claude account', plan: 'Max' });
    expect(parseClaudeAuth('{"loggedIn":false}', 1)).toMatchObject({ state: 'signed-out', signIn: 'claude auth login' });
    expect(parseClaudeAuth('error: unknown option', 1)).toMatchObject({ state: 'error' });
    expect(parseClaudeAuth(JSON.stringify({ loggedIn: true, authMethod: 'api_key' }), 0)).toMatchObject({ state: 'signed-in', method: 'api key' });
  });

  it('reads Claude Code usage windows with their scope and reset time', () => {
    const windows = parseClaudeUsage(CLAUDE_USAGE);
    expect(windows).toHaveLength(4);
    expect(windows[0]).toMatchObject({ label: 'Current session (5 hours)', usedPercent: 12, resetText: '3:40pm (Asia/Karachi)' });
    expect(windows[0].scope).toBeUndefined();
    expect(windows.slice(1).map(w => [w.label, w.scope, w.usedPercent])).toEqual([
      ['Weekly', 'all models', 41], ['Weekly', 'Sonnet only', 7.5], ['Weekly', 'Opus', 63]]);
    expect(windows[3].resetText).toBeUndefined();
    expect(windows.every(w => w.remainingPercent === undefined)).toBe(true);
    expect(parseClaudeUsage('You are currently using your overages')).toEqual([]);
  });

  it('reads Codex accounts and every rate-limit bucket', () => {
    expect(codexAccount({ account: { type: 'chatgpt', email: EMAIL, planType: 'pro', workspaceName: null }, userId: 'u', requiresOpenaiAuth: true }))
      .toMatchObject({ state: 'signed-in', identity: EMAIL, method: 'ChatGPT account', plan: 'Pro' });
    expect(codexAccount({ account: null, requiresOpenaiAuth: true })).toMatchObject({ state: 'signed-out', signIn: 'codex login' });
    expect(codexAccount({ account: { type: 'apiKey' } })).toMatchObject({ state: 'signed-in', method: 'OpenAI API key' });
    const windows = codexUsage(CODEX_LIMITS);
    expect(windows.map(w => [w.label, w.scope, w.usedPercent])).toEqual([
      ['5-hour window', 'Codex', 23], ['Weekly', 'Codex', 61], ['5-hour window', 'gpt-5.3-codex-spark', 4]]);
    expect(windows[0].resetsAt).toBe(1_798_000_000_000);
    expect(windows[2].resetsAt).toBeUndefined();
    // Without the bucket list, the single view is used and has no scope.
    expect(codexUsage({ ...CODEX_LIMITS, rateLimitsByLimitId: null }).map(w => [w.label, w.scope])).toEqual([['5-hour window', undefined], ['Weekly', undefined]]);
    expect(codexUsage({})).toEqual([]);
    expect(parseCodexLogin('Logged in using ChatGPT\n', 0)).toMatchObject({ state: 'signed-in', method: 'ChatGPT' });
    expect(parseCodexLogin('Not logged in', 1)).toMatchObject({ state: 'signed-out' });
  });

  it('reads Codex and Antigravity model lists', () => {
    const models = parseCodexModels(CODEX_MODELS);
    expect(models[0]).toMatchObject({ id: 'gpt-5.5', name: 'GPT-5.5', efforts: ['low', 'high'], contextWindow: 400000, hiddenByAgent: false });
    expect(models[1]).toMatchObject({ id: 'codex-auto-review', hiddenByAgent: true });
    expect(parseAgyModels('Fetching available models...\ngemini-4-neon-high\tGemini 4 Neon (High)\nclaude-opus-5-5\tClaude Opus 5.5\n\n'))
      .toEqual([{ id: 'gemini-4-neon-high', name: 'Gemini 4 Neon (High)' }, { id: 'claude-opus-5-5', name: 'Claude Opus 5.5' }]);
  });

  it('reads Antigravity sign-in and the quota layouts it may print', () => {
    expect(parseAgyStatus('Signed in as ' + EMAIL + ' (Google OAuth).', 0)).toMatchObject({ state: 'signed-in', identity: EMAIL, method: 'Google OAuth' });
    expect(parseAgyStatus('Not signed in.', 1)).toMatchObject({ state: 'signed-out', signIn: 'agy login' });
    const nested = parseAgyUsage(JSON.stringify({ models: [
      { model: 'gemini-4-neon', display_name: 'Gemini 4 Neon', quota_info: { remaining_fraction: 0.25, reset_time: '2026-12-24T03:00:00Z' } },
      { display_name: 'Claude Opus 5.5', quota_info: { remaining_fraction: 1 } },
    ] }));
    expect(nested).toEqual([
      { label: 'Gemini 4 Neon', scope: undefined, usedPercent: undefined, remainingPercent: 25, resetsAt: Date.parse('2026-12-24T03:00:00Z'), resetText: '2026-12-24T03:00:00Z' },
      { label: 'Claude Opus 5.5', scope: undefined, usedPercent: undefined, remainingPercent: 100, resetsAt: undefined, resetText: undefined },
    ]);
    const windows = parseAgyUsage('Loading…\n' + JSON.stringify({ limits: [{ window_seconds: 18000, used_percentage: 30, reset_time: 1_798_000_000 }] }));
    expect(windows[0]).toMatchObject({ label: '5-hour', usedPercent: 30, resetsAt: 1_798_000_000_000 });
    expect(parseAgyUsage(JSON.stringify({ quota_buckets: { 'gemini-4-carbon': { remaining_fraction: 0.5 } } }))[0].label).toBe('gemini-4-carbon');
    expect(parseAgyUsage('{"plan":"free"}')).toEqual([]);
    expect(parseAgyUsage('not json')).toEqual([]);
  });

  it('reads times given in seconds, milliseconds or text', () => {
    expect(toTime(1_798_000_000)).toBe(1_798_000_000_000);
    expect(toTime(1_798_000_000_000)).toBe(1_798_000_000_000);
    expect(toTime('1798000000')).toBe(1_798_000_000_000);
    expect(toTime('soon')).toBeUndefined();
    expect(toTime(null)).toBeUndefined();
  });
});

describe('Model pickers', () => {
  it('keep the app’s model names until you choose', () => {
    const settings = createDefaultSettings();
    for (const id of ['claude', 'chatgpt', 'gemini', 'ollama', 'openrouter'] as const) expect(pickerModels(settings, id)).toEqual(PROVIDER_META[id].models);
    expect(pickerModels({ ...settings, pickerModels: { chatgpt: ['gpt-5.5'] } }, 'chatgpt')).toEqual(['gpt-5.5']);
    expect(pickerModels({ ...settings, pickerModels: { chatgpt: ['gpt-5.5'] } }, 'claude')).toEqual(PROVIDER_META.claude.models);
  });
});

describe('Abilities', () => {
  const req = (providerId: ProviderId, extra: Partial<CompletionRequest> = {}): CompletionRequest =>
    ({ providerId, mode: 'cli', model: 'some-model', systemPrompt: 'S', messages: [{ role: 'user', content: 'Hi' }], ...extra });
  const ability = (id: ProviderId, key: string, agy?: boolean) => agentAbilities(id, { agy }).find(a => a.id === key);

  it('match the arguments each CLI is really given', () => {
    // Reasoning effort
    expect(buildCliArgs(req('claude', { reasoningEffort: 'high' }))).toContain('--effort');
    expect(buildCliArgs(req('chatgpt', { reasoningEffort: 'high' })).join(' ')).toContain('model_reasoning_effort');
    expect(buildCliArgs(req('gemini', { reasoningEffort: 'high' }), 'agy')).toContain('--effort');
    expect(buildCliArgs(req('gemini', { reasoningEffort: 'high' }), 'gemini').join(' ')).not.toMatch(/effort/);
    expect(ability('gemini', 'effort', true)!.cli!.support).toBe('yes');
    expect(ability('gemini', 'effort', false)!.cli!.support).toBe('no');
    // Read-only rooms
    expect(buildCliArgs(req('claude', { readOnly: true }))).toEqual(expect.arrayContaining(['--tools', 'Read,Grep,Glob']));
    // Claude Code's to-do list is allowed only when the room shows it as a plan.
    expect(buildCliArgs(req('claude', { readOnly: true, onPlan: () => {} }))).toEqual(
      expect.arrayContaining(['--tools', 'Read,Grep,Glob,TodoWrite,TaskCreate,TaskUpdate,TaskList,TaskGet']));
    // Codex's plan tool is turned on for the same runs only.
    expect(buildCliArgs(req('chatgpt', { readOnly: true, onPlan: () => {} })).join(' ')).toContain('-c tools.update_plan.enabled=true');
    expect(buildCliArgs(req('chatgpt', { readOnly: true })).join(' ')).not.toContain('update_plan');
    expect(ability('claude', 'plan')!.cli!.how).toMatch(/TaskCreate.*TodoWrite/);
    expect(ability('chatgpt', 'plan')!.cli!.support).toBe('partly');
    expect(ability('gemini', 'plan', true)!.cli!.support).toBe('no');
    expect(ability('claude', 'plan')!.api!.support).toBe('no');
    expect(buildCliArgs(req('chatgpt', { readOnly: true }))).toEqual(expect.arrayContaining(['-s', 'read-only']));
    expect(buildCliArgs(req('gemini', { readOnly: true }), 'agy')).toEqual(expect.arrayContaining(['--mode', 'plan']));
    expect(buildCliArgs(req('gemini', { readOnly: true }), 'gemini')).toEqual(expect.arrayContaining(['--approval-mode', 'plan']));
    // Writable rooms
    expect(buildCliArgs(req('claude'))).toEqual(expect.arrayContaining(['--permission-mode', 'acceptEdits']));
    expect(buildCliArgs(req('chatgpt'))).toEqual(expect.arrayContaining(['-s', 'workspace-write']));
    expect(buildCliArgs(req('gemini'), 'agy').join(' ')).toContain('command(*)');
    expect(buildCliArgs(req('gemini'), 'gemini').join(' ')).not.toMatch(/approval-mode|sandbox/);
    // CLI agents still never write directly: every CLI call goes through the router read-only.
    for (const id of ['claude', 'chatgpt', 'gemini'] as const) expect(ability(id, 'writes')!.cli!.support).toBe('no');
    // Images
    const images = [{ path: path.join(os.tmpdir(), 'shot.png'), mime: 'image/png' as const }];
    expect(buildCliArgs(req('chatgpt', { images }))).toContain('--image');
    expect(ability('chatgpt', 'images')!.cli!.how).toContain('--image');
  });

  it('only list what an agent can do in each mode', () => {
    for (const id of ['ollama', 'openrouter'] as const) {
      expect(agentAbilities(id).every(a => !a.cli)).toBe(true);
      expect(agentAbilities(id).some(a => a.id === 'updates' || a.id === 'import')).toBe(false);
    }
    expect(ability('claude', 'import')!.cli!.support).toBe('yes');
    expect(ability('chatgpt', 'import')!.cli!.support).toBe('yes');
    expect(ability('gemini', 'import')!.cli!.support).toBe('no');
    expect(ability('claude', 'models')!.cli!.support).toBe('no');
    expect(ability('chatgpt', 'models')!.cli!.support).toBe('yes');
    expect(ability('gemini', 'account', true)!.cli!.support).toBe('partly');
    expect(ability('gemini', 'account', false)!.cli!.support).toBe('no');
    expect(ability('ollama', 'effort')!.api!.support).toBe('no');
  });

  it('match the Ollama adapter, which sends no effort setting', async () => {
    const sent: any[] = [];
    vi.stubGlobal('fetch', vi.fn(async (_url: string, init: RequestInit) => {
      sent.push(JSON.parse(String(init.body)));
      return new Response(JSON.stringify({ message: { content: 'OK' }, done: true }), { headers: { 'content-type': 'application/json' } });
    }));
    await runOllamaApi({ ...req('ollama'), mode: 'api', reasoningEffort: 'high', baseUrl: 'http://127.0.0.1:11434' }).catch(() => undefined);
    expect(sent).toHaveLength(1);
    expect(JSON.stringify(sent[0])).not.toMatch(/effort|"think"/);
  });
});

// A stand-in for each agent's CLI: answers by program and arguments.
function fakes(answers: Record<string, { exitCode?: number; output: string; timedOut?: boolean }>, extra: Partial<AccountDeps> = {}) {
  const runs: string[][] = [];
  const settings = createDefaultSettings();
  for (const id of ['claude', 'chatgpt', 'gemini'] as const) settings.providers[id].mode = 'cli';
  const deps: AccountDeps = {
    resolve: async id => ({ claude: '/bin/claude', chatgpt: '/bin/codex', gemini: '/bin/agy' } as Record<string, string>)[id],
    run: async (program, args) => {
      runs.push([path.basename(program), ...args]);
      const answer = answers[path.basename(program) + ' ' + args.join(' ')];
      if (!answer) throw new Error('Unexpected command: ' + program + ' ' + args.join(' '));
      return { exitCode: answer.exitCode ?? 0, output: answer.output, timedOut: answer.timedOut ?? false };
    },
    appServer: async () => { throw new Error('No app server here.'); },
    apiModels: async () => [],
    hasKey: () => false,
    ...extra,
  };
  return { runs, settings, accounts: new AgentAccounts(() => settings as AppSettings, deps) };
}
const CLAUDE_AUTH = 'claude auth status --json';
const CLAUDE_REPORT = 'claude -p /usage --output-format text --no-session-persistence';

describe('Agent accounts', () => {
  it('asks Claude Code for its sign-in and its own usage report', async () => {
    const { accounts, runs } = fakes({
      [CLAUDE_AUTH]: { output: JSON.stringify({ loggedIn: true, authMethod: 'claude.ai', email: EMAIL, subscriptionType: 'max' }) },
      [CLAUDE_REPORT]: { output: CLAUDE_USAGE },
    });
    const account = await accounts.account('claude');
    expect(account).toMatchObject({ providerId: 'claude', state: 'signed-in', identity: EMAIL, plan: 'Max' });
    expect(account.usage!.windows).toHaveLength(4);
    expect(account.usage!.source).toBe('Claude Code /usage');
    expect(runs).toEqual([['claude', 'auth', 'status', '--json'], ['claude', '-p', '/usage', '--output-format', 'text', '--no-session-persistence']]);
    // Without usage only the status is read.
    runs.length = 0;
    expect((await accounts.account('claude', false)).usage).toBeUndefined();
    expect(runs).toHaveLength(1);
  });

  it('does not ask for limits when Claude Code is signed out or uses an API key', async () => {
    for (const status of [{ loggedIn: false }, { loggedIn: true, authMethod: 'api_key' }]) {
      const { accounts, runs } = fakes({ [CLAUDE_AUTH]: { output: JSON.stringify(status), exitCode: status.loggedIn ? 0 : 1 } });
      const account = await accounts.account('claude');
      expect(account.usage).toBeUndefined();
      expect(account.usageNote).toBeTruthy();
      expect(runs).toHaveLength(1);
    }
  });

  it('keeps Claude Code’s own words when its report has no limits', async () => {
    const { accounts } = fakes({
      [CLAUDE_AUTH]: { output: JSON.stringify({ loggedIn: true, authMethod: 'claude.ai' }) },
      [CLAUDE_REPORT]: { output: '/usage isn’t available in this environment.' },
    });
    const usage = (await accounts.account('claude')).usage!;
    expect(usage.windows).toEqual([]);
    expect(usage.raw).toContain('isn’t available');
    expect(usage.note).toBe('Claude Code reported no plan limits.');
  });

  it('reads Codex accounts and limits through its app server', async () => {
    const calls: string[][] = [];
    const { accounts, runs } = fakes({}, {
      appServer: async (binary, list) => {
        calls.push([binary, ...list.map(c => c.method)]);
        return [{ result: { account: { type: 'chatgpt', email: EMAIL, planType: 'plus', workspaceName: null }, requiresOpenaiAuth: true } },
          { result: CODEX_LIMITS }];
      },
    });
    const account = await accounts.account('chatgpt');
    expect(account).toMatchObject({ state: 'signed-in', identity: EMAIL, plan: 'Plus' });
    expect(account.usage!.windows.map(w => w.usedPercent)).toEqual([23, 61, 4]);
    expect(calls).toEqual([['/bin/codex', 'account/read', 'account/rateLimits/read']]);
    expect(runs).toEqual([]);
  });

  it('falls back to codex login status when the app server is not there', async () => {
    const { accounts, runs } = fakes({ 'codex login status': { output: 'Logged in using ChatGPT' } });
    const account = await accounts.account('chatgpt');
    expect(account).toMatchObject({ state: 'signed-in', method: 'ChatGPT' });
    expect(account.usageNote).toContain('could not report limits');
    expect(runs).toEqual([['codex', 'login', 'status']]);
  });

  it('reports a Codex limit read that failed instead of showing nothing', async () => {
    const { accounts } = fakes({}, {
      appServer: async () => [{ result: { account: { type: 'chatgpt', email: null, planType: 'free', workspaceName: 'Team A' } } }, { error: 'backend unavailable' }],
    });
    const account = await accounts.account('chatgpt');
    expect(account).toMatchObject({ identity: 'Team A', usageNote: 'Codex could not read its limits: backend unavailable' });
  });

  it('reads Antigravity quota as JSON, or shows its own text', async () => {
    const json = fakes({
      'agy login --status': { output: 'Signed in as ' + EMAIL + ' (Google OAuth).' },
      'agy usage --json': { output: JSON.stringify({ models: [{ display_name: 'Gemini 4 Neon', quota_info: { remaining_fraction: 0.4 } }] }) },
    });
    const account = await json.accounts.account('gemini');
    expect(account).toMatchObject({ state: 'signed-in', identity: EMAIL });
    expect(account.usage!.windows).toEqual([expect.objectContaining({ label: 'Gemini 4 Neon', remainingPercent: 40 })]);
    const text = fakes({
      'agy login --status': { output: 'Signed in as ' + EMAIL + ' (Google OAuth).' },
      'agy usage --json': { exitCode: 2, output: 'unknown flag: --json' },
      'agy usage': { output: 'Gemini models: 60% remaining, resets in 2h' },
    });
    const usage = (await text.accounts.account('gemini')).usage!;
    expect(usage.windows).toEqual([]);
    expect(usage.raw).toBe('Gemini models: 60% remaining, resets in 2h');
    expect(text.runs.map(r => r.join(' '))).toEqual(['agy login --status', 'agy usage --json', 'agy usage']);
  });

  it('says what it cannot know instead of guessing', async () => {
    const plain = fakes({}, { resolve: async id => id === 'gemini' ? '/bin/gemini.cmd' : undefined });
    expect(await plain.accounts.account('gemini')).toMatchObject({ state: 'unknown', usageNote: 'Gemini CLI does not report usage limits.' });
    expect(await plain.accounts.account('claude')).toMatchObject({ state: 'missing' });
    expect(await plain.accounts.account('openrouter')).toMatchObject({ state: 'unknown' });
    expect(await plain.accounts.account('ollama')).toMatchObject({ usageNote: 'Ollama has no usage limits.' });
    expect(plain.runs).toEqual([]);
  });

  it('runs a CLI once when asked twice at the same time', async () => {
    let finish!: () => void;
    const held = new Promise<void>(resolve => { finish = resolve; });
    let count = 0;
    const { accounts } = fakes({}, {
      run: async () => { count++; await held; return { exitCode: 0, output: '{"loggedIn":false}', timedOut: false }; },
    });
    const both = Promise.all([accounts.account('claude'), accounts.account('claude')]);
    finish();
    const [first, second] = await both;
    expect(count).toBe(1);
    expect(first).toEqual(second);
    await accounts.account('claude');
    expect(count).toBe(2);
  });

  it('lists models from each agent, or says where the names come from', async () => {
    const { accounts, settings } = fakes({
      'codex debug models': { output: CODEX_MODELS },
      'agy models': { output: 'Fetching available models...\ngemini-4-neon-high\tGemini 4 Neon (High)\n' },
    }, { apiModels: async id => id === 'ollama' ? [] : ['remote-a', 'remote-b'], hasKey: id => id === 'openrouter' });
    expect((await accounts.models('chatgpt')).models.map(m => m.id)).toEqual(['gpt-5.5', 'codex-auto-review']);
    expect((await accounts.models('gemini')).models).toEqual([{ id: 'gemini-4-neon-high', name: 'Gemini 4 Neon (High)' }]);
    const claude = await accounts.models('claude');
    expect(claude.source).toBe('Names the app knows');
    expect(claude.note).toContain('no command that lists');
    expect(claude.models.map(m => m.id)).not.toContain('default');
    expect(await accounts.models('openrouter')).toMatchObject({ source: 'OpenRouter API', models: [{ id: 'remote-a' }, { id: 'remote-b' }] });
    expect((await accounts.models('ollama')).error).toContain('Ollama server');
    // In API mode without a key nothing is asked of the provider.
    settings.providers.chatgpt.mode = 'api';
    expect((await accounts.models('chatgpt')).note).toBe('Save an API key to list the models your account can use.');
    // The settings being edited win over the saved ones.
    expect((await accounts.models('chatgpt', { ...settings.providers.chatgpt, mode: 'cli' })).source).toBe('codex debug models');
  });
});

describe('Codex app server client', () => {
  // A fake app server speaking the same line-by-line JSON-RPC as `codex app-server`. It sends its own request and
  // notification too, which the app must ignore.
  const server = `
const fs = require('node:fs');
const log = process.argv[2];
let buffer = '';
const send = message => process.stdout.write(JSON.stringify(message) + '\\n');
process.stdin.on('data', chunk => {
  buffer += chunk;
  let end;
  while ((end = buffer.indexOf('\\n')) >= 0) {
    const message = JSON.parse(buffer.slice(0, end));
    buffer = buffer.slice(end + 1);
    fs.appendFileSync(log, JSON.stringify(message) + '\\n');
    if (message.method === 'initialize') send({ id: message.id, result: { userAgent: 'fake', codexHome: '/x', platformFamily: 'windows', platformOs: 'windows' } });
    if (message.method === 'account/read') {
      send({ method: 'account/rateLimits/updated', params: {} });
      send({ id: 2, method: 'item/tool/requestUserInput', params: {} });
      send({ id: message.id, result: { account: { type: 'chatgpt', email: '${EMAIL}', planType: 'team', workspaceName: null }, requiresOpenaiAuth: true } });
    }
    if (message.method === 'account/rateLimits/read') send({ id: message.id, result: ${JSON.stringify(CODEX_LIMITS)} });
  }
});
`;

  it('starts it, asks in order and reads each answer', async () => {
    const dir = temp();
    const log = path.join(dir, 'log.jsonl');
    fs.writeFileSync(path.join(dir, 'server.cjs'), server);
    const binary = path.join(dir, process.platform === 'win32' ? 'codex.cmd' : 'codex');
    fs.writeFileSync(binary, process.platform === 'win32'
      ? `@"${process.execPath}" "%~dp0server.cjs" "${log}"\r\n`
      : `#!/bin/sh\nexec "${process.execPath}" "$(dirname "$0")/server.cjs" "${log}"\n`, { mode: 0o755 });
    const settings = createDefaultSettings();
    settings.providers.chatgpt.mode = 'cli';
    const accounts = new AgentAccounts(() => settings, {
      resolve: async () => binary, apiModels: async () => [], hasKey: () => false,
      run: async () => { throw new Error('Only the app server should be used.'); },
    });
    const account = await accounts.account('chatgpt');
    expect(account).toMatchObject({ state: 'signed-in', identity: EMAIL, plan: 'Team' });
    expect(account.usage!.windows).toHaveLength(3);
    const sent = fs.readFileSync(log, 'utf8').trim().split('\n').map(line => JSON.parse(line));
    expect(sent.map(m => m.method)).toEqual(['initialize', 'initialized', 'account/read', 'account/rateLimits/read']);
    expect(sent[0].params.clientInfo.name).toBe('ai_agent_room');
    expect(sent[2].params).toEqual({ refreshToken: false });
  }, 20_000);
});
