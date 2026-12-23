import { spawn } from 'node:child_process';
import path from 'node:path';
import {
  AgentAccount, AgentModels, codexAccount, codexUsage, parseAgyModels, parseAgyStatus, parseAgyUsage, parseClaudeAuth,
  parseClaudeUsage, parseCodexLogin, parseCodexModels,
} from '../../shared/agents';
import { PROVIDER_META } from '../../shared/pricing';
import type { AppSettings, ProviderConfig, ProviderId } from '../../shared/types';
import { commandLine, resolveProviderCliBinary } from '../providers/cliAdapters';
import type { ProgramResult } from './agentCliUpdates';

export interface RpcCall { method: string; params?: unknown }
export interface AccountDeps {
  resolve(id: ProviderId, customPath?: string): Promise<string | undefined>;
  run(program: string, args: string[], timeoutMs: number): Promise<ProgramResult>;
  // Starts `codex app-server`, makes the calls in order and returns each result or error.
  appServer(binary: string, calls: RpcCall[], timeoutMs: number): Promise<Array<{ result?: unknown; error?: string }>>;
  // Model IDs from the provider API or the local Ollama server.
  apiModels(id: ProviderId, config: ProviderConfig): Promise<string[]>;
  hasKey(id: ProviderId): boolean;
}

const ANSI = /\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07/g;
const isAgy = (binary: string) => /^agy(\.|$)/i.test(path.basename(binary));

function start(binary: string, args: string[]) {
  const line = commandLine(binary, args);
  return spawn(line.command, line.args, {
    windowsHide: true, windowsVerbatimArguments: line.verbatim, stdio: ['pipe', 'pipe', 'pipe'],
    env: { ...process.env, NO_COLOR: '1', CI: '1' },
  });
}
function stop(child: ReturnType<typeof spawn>) {
  if (child.exitCode !== null || !child.pid) return;
  if (process.platform === 'win32') spawn('taskkill', ['/pid', String(child.pid), '/T', '/F'], { windowsHide: true });
  else child.kill('SIGKILL');
}

function defaults(): Omit<AccountDeps, 'apiModels' | 'hasKey'> {
  return {
    resolve: (id, custom) => resolveProviderCliBinary(id, custom),
    run(program, args, timeoutMs) {
      return new Promise(resolve => {
        const child = start(program, args);
        let output = '';
        let timedOut = false;
        child.stdin?.end();
        const take = (chunk: Buffer) => { output = (output + chunk.toString('utf8')).slice(-200_000); };
        child.stdout?.on('data', take);
        child.stderr?.on('data', take);
        const timer = setTimeout(() => { timedOut = true; stop(child); }, timeoutMs);
        child.on('error', error => { clearTimeout(timer); resolve({ exitCode: -1, output: error.message, timedOut }); });
        child.on('close', code => { clearTimeout(timer); resolve({ exitCode: code, output: output.replace(ANSI, ''), timedOut }); });
      });
    },
    appServer(binary, calls, timeoutMs) {
      return new Promise((resolve, reject) => {
        const child = start(binary, ['app-server']);
        const results: Array<{ result?: unknown; error?: string }> = [];
        let buffer = '';
        let step = -1;
        const send = (message: object) => child.stdin?.write(JSON.stringify(message) + '\n');
        const finish = (error?: Error) => {
          clearTimeout(timer);
          stop(child);
          if (error) reject(error); else resolve(results);
        };
        const next = () => {
          step++;
          if (step === 0) send({ method: 'initialized' });
          if (step >= calls.length) return finish();
          send({ id: step + 2, method: calls[step].method, ...(calls[step].params !== undefined && { params: calls[step].params }) });
        };
        const timer = setTimeout(() => finish(new Error('Codex did not answer in time.')), timeoutMs);
        child.stdout?.on('data', (chunk: Buffer) => {
          buffer += chunk.toString('utf8');
          let end: number;
          while ((end = buffer.indexOf('\n')) >= 0) {
            const line = buffer.slice(0, end).trim();
            buffer = buffer.slice(end + 1);
            let message: { id?: number | string; method?: string; result?: unknown; error?: { message?: string } };
            try { message = JSON.parse(line); } catch { continue; }
            // Requests and notifications from Codex itself carry a method. Only answers to the app's calls matter here.
            if (message.method !== undefined) continue;
            if (message.id === 1) {
              if (message.error) return finish(new Error(message.error.message ?? 'Codex refused to start its app server.'));
              next();
            } else if (message.id === step + 2) {
              results.push(message.error ? { error: message.error.message ?? 'Failed' } : { result: message.result });
              next();
            }
          }
        });
        child.on('error', error => finish(error));
        child.on('close', () => { if (step < calls.length) finish(new Error('The Codex app server stopped early.')); });
        send({ id: 1, method: 'initialize', params: { clientInfo: { name: 'ai_agent_room', title: 'AI Agent Room', version: '1.0.0' }, capabilities: null } });
      });
    },
  };
}

// Asks each agent's own CLI who is signed in, what its limits are and which models it offers.
// The app never opens credential files. The CLIs answer for themselves.
export class AgentAccounts {
  private readonly deps: AccountDeps;

  constructor(private settings: () => AppSettings, deps: Pick<AccountDeps, 'apiModels' | 'hasKey'> & Partial<AccountDeps>) {
    this.deps = { ...defaults(), ...deps };
  }

  private readonly pending = new Map<string, Promise<unknown>>();

  private binary(id: ProviderId, config?: ProviderConfig) {
    const custom = (config ?? this.settings().providers[id])?.cliPath?.trim() || undefined;
    return this.deps.resolve(id, custom).catch(() => undefined);
  }

  // Asking twice at once shares one run of the agent's CLI.
  private once<T>(key: string, work: () => Promise<T>): Promise<T> {
    const running = this.pending.get(key) as Promise<T> | undefined;
    if (running) return running;
    const task = work().finally(() => this.pending.delete(key));
    this.pending.set(key, task);
    return task;
  }

  account(id: ProviderId, withUsage = true, config?: ProviderConfig): Promise<AgentAccount> {
    return this.once('account:' + id + ':' + withUsage + ':' + (config?.cliPath ?? ''), () => this.readAccount(id, withUsage, config));
  }

  models(id: ProviderId, config?: ProviderConfig): Promise<AgentModels> {
    const cfg = config ?? this.settings().providers[id];
    return this.once('models:' + id + ':' + cfg.mode + ':' + (cfg.cliPath ?? '') + ':' + (cfg.baseUrl ?? ''), () => this.readModels(id, cfg));
  }

  private async readAccount(id: ProviderId, withUsage: boolean, config?: ProviderConfig): Promise<AgentAccount> {
    const checkedAt = Date.now();
    const base = { providerId: id, checkedAt };
    if (!PROVIDER_META[id].supportsCli) {
      return { ...base, state: 'unknown', detail: id === 'ollama' ? 'Ollama runs on this computer without an account.' : 'OpenRouter is used through its API key.',
        usageNote: id === 'ollama' ? 'Ollama has no usage limits.' : 'OpenRouter bills each request. The app tracks spend under Costs.' };
    }
    const binary = await this.binary(id, config);
    if (!binary) return { ...base, state: 'missing', detail: PROVIDER_META[id].cliCommand + ' was not found on this computer.', usageNote: 'Install the CLI to see its account.' };
    try {
      if (id === 'claude') return { ...base, ...await this.claude(binary, withUsage) };
      if (id === 'chatgpt') return { ...base, ...await this.codex(binary, withUsage) };
      if (isAgy(binary)) return { ...base, ...await this.agy(binary, withUsage) };
      return { ...base, state: 'unknown', detail: 'Gemini CLI has no command that reports its sign-in.', usageNote: 'Gemini CLI does not report usage limits.' };
    } catch (error) {
      return { ...base, state: 'error', detail: error instanceof Error ? error.message : String(error) };
    }
  }

  private async claude(binary: string, withUsage: boolean) {
    const status = await this.deps.run(binary, ['auth', 'status', '--json'], 20_000);
    const account = parseClaudeAuth(status.output, status.exitCode);
    if (account.state !== 'signed-in') return { ...account, usageNote: 'Sign in to Claude Code to see its limits.' };
    // /usage is a local command for Claude account sign-ins. Other sign-ins could send it to the model, so they are not asked.
    if (account.method !== 'Claude account') return { ...account, usageNote: 'Claude Code reports plan limits only for Claude account sign-ins.' };
    if (!withUsage) return account;
    const report = await this.deps.run(binary, ['-p', '/usage', '--output-format', 'text', '--no-session-persistence'], 30_000);
    const windows = parseClaudeUsage(report.output);
    return { ...account, usage: { source: 'Claude Code /usage', checkedAt: Date.now(), windows,
      ...(!windows.length && { raw: report.output.trim().slice(0, 4000) || undefined,
        note: report.timedOut ? 'Claude Code took too long to answer.' : 'Claude Code reported no plan limits.' }) } };
  }

  private async codex(binary: string, withUsage: boolean) {
    try {
      const calls = [{ method: 'account/read', params: { refreshToken: false } }, ...(withUsage ? [{ method: 'account/rateLimits/read' }] : [])];
      const [read, limits] = await this.deps.appServer(binary, calls, 25_000);
      if (read.error) throw new Error(read.error);
      const account = codexAccount(read.result);
      if (!withUsage || account.state !== 'signed-in') return { ...account, ...(account.state !== 'signed-in' && { usageNote: 'Sign in to Codex to see its limits.' }) };
      if (account.method !== 'ChatGPT account') return { ...account, usageNote: 'Codex reports plan limits only for ChatGPT sign-ins.' };
      if (limits?.error) return { ...account, usageNote: 'Codex could not read its limits: ' + limits.error };
      return { ...account, usage: { source: 'Codex app server', checkedAt: Date.now(), windows: codexUsage(limits?.result) } };
    } catch (error) {
      // Older Codex versions have no app server. They can still say whether they are signed in.
      const status = await this.deps.run(binary, ['login', 'status'], 20_000);
      return { ...parseCodexLogin(status.output, status.exitCode),
        usageNote: 'This Codex version could not report limits (' + (error instanceof Error ? error.message : String(error)) + ').' };
    }
  }

  private async agy(binary: string, withUsage: boolean) {
    const status = await this.deps.run(binary, ['login', '--status'], 20_000);
    const account = parseAgyStatus(status.output, status.exitCode);
    if (account.state !== 'signed-in') return { ...account, usageNote: 'Sign in to Antigravity CLI to see its quota.' };
    if (!withUsage) return account;
    const json = await this.deps.run(binary, ['usage', '--json'], 30_000);
    const windows = json.exitCode === 0 ? parseAgyUsage(json.output) : [];
    if (windows.length) return { ...account, usage: { source: 'agy usage', checkedAt: Date.now(), windows } };
    const text = await this.deps.run(binary, ['usage'], 30_000);
    return { ...account, usage: { source: 'agy usage', checkedAt: Date.now(), windows: [], raw: text.output.trim().slice(0, 4000) || undefined,
      note: 'Shown as Antigravity CLI printed it.' } };
  }

  private async readModels(id: ProviderId, cfg: ProviderConfig): Promise<AgentModels> {
    const base = { providerId: id, checkedAt: Date.now() };
    const known = PROVIDER_META[id].models.filter(m => m !== 'default').map(model => ({ id: model }));
    if (cfg.mode === 'cli' && PROVIDER_META[id].supportsCli) {
      const binary = await this.binary(id, cfg);
      if (!binary) return { ...base, source: 'Not available', models: [], error: PROVIDER_META[id].cliCommand + ' was not found on this computer.' };
      if (id === 'chatgpt') {
        const result = await this.deps.run(binary, ['debug', 'models'], 30_000);
        try {
          return { ...base, source: 'codex debug models', models: parseCodexModels(result.output) };
        } catch {
          return { ...base, source: 'codex debug models', models: [], error: 'Codex did not list its models.' };
        }
      }
      if (isAgy(binary)) {
        const result = await this.deps.run(binary, ['models'], 30_000);
        const models = parseAgyModels(result.output);
        return { ...base, source: 'agy models', models, ...(!models.length && { error: 'Antigravity CLI did not list any models.' }) };
      }
      return { ...base, source: 'Names the app knows', models: known,
        note: (id === 'claude' ? 'Claude Code' : 'Gemini CLI') + ' has no command that lists its models, so these are not checked. It also accepts its own aliases.' };
    }
    if (id !== 'ollama' && !this.deps.hasKey(id)) {
      return { ...base, source: 'Names the app knows', models: known, note: 'Save an API key to list the models your account can use.' };
    }
    const ids = await this.deps.apiModels(id, cfg).catch(() => []);
    if (!ids.length) {
      return { ...base, source: id === 'ollama' ? 'Ollama server' : PROVIDER_META[id].shortLabel + ' API', models: [],
        error: id === 'ollama' ? 'The Ollama server did not answer, or has no models pulled.' : 'The provider returned no models. Check the API key.' };
    }
    return { ...base, source: id === 'ollama' ? 'Ollama server' : PROVIDER_META[id].shortLabel + ' API', models: ids.map(model => ({ id: model })) };
  }
}
