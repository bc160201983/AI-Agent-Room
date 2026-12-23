import { spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { CliSource, CliUpdate, EXACT_VERSION, compareVersions, parseVersion, updateReady } from '../../shared/agentCli';
import { PROVIDER_META } from '../../shared/pricing';
import type { AppSettings, ProviderId, StreamEvent } from '../../shared/types';
import { commandLine, resolveBinaryPath, resolveProviderCliBinary } from '../providers/cliAdapters';
import { holdCli, runningClis, whenIdle } from '../providers/cliGate';

export const AGENT_CLIS = ['claude', 'chatgpt', 'gemini'] as const;
type AgentCli = typeof AGENT_CLIS[number];
const PACKAGES: Record<AgentCli, string> = { claude: '@anthropic-ai/claude-code', chatgpt: '@openai/codex', gemini: '@google/gemini-cli' };
// Installing from the app is offered only where npm is the usual way to get the CLI.
const INSTALLABLE = new Set<ProviderId>(['claude', 'chatgpt']);
const UPDATE_TIMEOUT_MS = 10 * 60_000;
export const CHECK_EVERY_MS = 6 * 60 * 60_000;
const FIRST_CHECK_MS = 20_000;
const LOG_LIMIT = 6000;

export interface ProgramResult { exitCode: number | null; output: string; timedOut: boolean }
export interface UpdaterDeps {
  home: string;
  platform: NodeJS.Platform;
  resolve(id: ProviderId, customPath?: string): Promise<string | undefined>;
  findProgram(name: string): Promise<string | undefined>;
  run(program: string, args: string[], options: { timeoutMs: number; onOutput?: (text: string) => void }): Promise<ProgramResult>;
  // The newest version of an npm package.
  latest(pkg: string): Promise<string>;
  exists(file: string): boolean;
  read(file: string): string;
  realpath(file: string): string;
}

export interface Install {
  source?: CliSource;
  pkg?: string;
  // Where npm installed it, so the update replaces that copy.
  prefix?: string;
  installed?: string;
  brew?: { cask: boolean; name: string };
}

const isAgy = (binary: string) => /^agy(\.|$)/i.test(path.basename(binary));
export const cliName = (id: ProviderId, binary?: string) =>
  id === 'claude' ? 'Claude Code' : id === 'chatgpt' ? 'Codex CLI' : !binary || isAgy(binary) ? 'Antigravity CLI' : 'Gemini CLI';

function sameFolder(a: string, b: string, platform: NodeJS.Platform) {
  const [x, y] = [path.resolve(a), path.resolve(b)];
  return platform === 'win32' ? x.toLowerCase() === y.toLowerCase() : x === y;
}

// Works out how a CLI was installed from where its launcher is.
export function findInstall(id: ProviderId, binary: string, deps: Pick<UpdaterDeps, 'home' | 'platform' | 'exists' | 'read' | 'realpath'>): Install {
  const pkg = id === 'gemini' && isAgy(binary) ? undefined : PACKAGES[id as AgentCli];
  const version = (file: string) => {
    try {
      const value = JSON.parse(deps.read(file)).version;
      return typeof value === 'string' ? value : undefined;
    } catch {
      return undefined;
    }
  };
  if (pkg) {
    const folder = path.dirname(binary);
    const parts = pkg.split('/');
    const bun = path.join(deps.home, '.bun', 'install', 'global', 'node_modules', ...parts, 'package.json');
    if (sameFolder(folder, path.join(deps.home, '.bun', 'bin'), deps.platform) && deps.exists(bun)) return { source: 'bun', pkg, installed: version(bun) };
    // npm puts launchers in its prefix on Windows and in prefix/bin elsewhere, with the packages beside them.
    const prefix = deps.platform === 'win32' ? folder : path.dirname(folder);
    const npm = path.join(prefix, ...(deps.platform === 'win32' ? [] : ['lib']), 'node_modules', ...parts, 'package.json');
    if (deps.exists(npm)) return { source: 'npm', pkg, prefix, installed: version(npm) };
    let real = binary;
    try { real = deps.realpath(binary); } catch { /* A launcher that can't be followed is checked as it is. */ }
    const brew = real.replace(/\\/g, '/').match(/\/(Cellar|Caskroom)\/([^/]+)\//);
    if (brew) return { source: 'homebrew', pkg, brew: { cask: brew[1] === 'Caskroom', name: brew[2] } };
  }
  // Claude Code, Codex and Antigravity have their own update command, whatever installed them.
  if (id === 'claude' || id === 'chatgpt' || isAgy(binary)) return { source: 'self', pkg };
  return { pkg };
}

function shown(program: string, args: string[]) {
  const name = path.basename(program).replace(/\.(exe|cmd|bat|ps1)$/i, '');
  return [name, ...args].map(part => /[\s"]/.test(part) ? '"' + part.replace(/"/g, '\\"') + '"' : part).join(' ');
}

const ANSI = /\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07/g;

function defaultDeps(): UpdaterDeps {
  return {
    home: os.homedir(),
    platform: process.platform,
    resolve: (id, custom) => resolveProviderCliBinary(id, custom),
    findProgram: resolveBinaryPath,
    run(program, args, { timeoutMs, onOutput }) {
      return new Promise(resolve => {
        const line = commandLine(program, args);
        let output = '';
        let timedOut = false;
        const child = spawn(line.command, line.args, {
          windowsHide: true, windowsVerbatimArguments: line.verbatim, stdio: ['ignore', 'pipe', 'pipe'],
          env: { ...process.env, NO_COLOR: '1', npm_config_update_notifier: 'false', npm_config_fund: 'false' },
        });
        const take = (chunk: Buffer) => {
          const text = chunk.toString('utf8').replace(ANSI, '');
          output = (output + text).slice(-LOG_LIMIT * 2);
          onOutput?.(text);
        };
        child.stdout?.on('data', take);
        child.stderr?.on('data', take);
        const timer = setTimeout(() => {
          timedOut = true;
          if (child.pid && process.platform === 'win32') spawn('taskkill', ['/pid', String(child.pid), '/T', '/F'], { windowsHide: true });
          else child.kill('SIGKILL');
        }, timeoutMs);
        child.on('error', error => {
          clearTimeout(timer);
          resolve({ exitCode: -1, output: output + '\n' + error.message, timedOut });
        });
        child.on('close', code => {
          clearTimeout(timer);
          resolve({ exitCode: code, output, timedOut });
        });
      });
    },
    async latest(pkg) {
      const response = await fetch('https://registry.npmjs.org/' + pkg + '/latest', {
        headers: { accept: 'application/json' }, signal: AbortSignal.timeout(15_000),
      });
      if (!response.ok) throw new Error('The npm registry answered ' + response.status + '.');
      const version = (await response.json() as { version?: unknown }).version;
      if (typeof version !== 'string' || !EXACT_VERSION.test(version)) throw new Error('The npm registry gave no usable version.');
      return version;
    },
    exists: file => fs.existsSync(file),
    read: file => fs.readFileSync(file, 'utf8'),
    realpath: file => fs.realpathSync(file),
  };
}

interface Step { program: string; args: string[] }

export interface UpdaterEvents {
  // A newer version was found, once per version.
  available?: (cli: CliUpdate) => void;
  finished?: (cli: CliUpdate) => void;
}

// Checks agent CLIs for newer versions and updates one only when the user asks.
export class AgentCliUpdater {
  private readonly deps: UpdaterDeps;
  private readonly items = new Map<ProviderId, CliUpdate>();
  private readonly steps = new Map<ProviderId, Step>();
  private readonly announced = new Map<ProviderId, string>();
  private readonly waiting = new Map<ProviderId, AbortController>();
  private checking?: Promise<CliUpdate[]>;
  private timers: ReturnType<typeof setTimeout>[] = [];
  private repeat?: ReturnType<typeof setInterval>;
  private flush?: ReturnType<typeof setTimeout>;

  constructor(private settings: () => AppSettings, private emit: (event: StreamEvent) => void,
    private events: UpdaterEvents = {}, deps: Partial<UpdaterDeps> = {}) {
    this.deps = { ...defaultDeps(), ...deps };
    for (const id of AGENT_CLIS) this.items.set(id, { providerId: id, name: cliName(id), found: false, state: 'idle' });
  }

  list() {
    return AGENT_CLIS.map(id => ({ ...this.items.get(id)! }));
  }

  private set(id: ProviderId, fields: Partial<CliUpdate>, quiet = false) {
    this.items.set(id, { ...this.items.get(id)!, ...fields });
    if (!quiet) this.publish();
  }

  private publish() {
    if (this.flush) clearTimeout(this.flush);
    this.flush = undefined;
    this.emit({ type: 'cli_updates', updates: this.list() });
  }

  // Automatic checks only read version numbers. Nothing is installed without the user.
  start() {
    const automatic = () => { if (this.settings().cliUpdateChecks !== false) void this.check().catch(() => undefined); };
    this.timers.push(setTimeout(automatic, FIRST_CHECK_MS));
    this.repeat = setInterval(automatic, CHECK_EVERY_MS);
  }

  stop() {
    this.timers.forEach(clearTimeout);
    this.timers = [];
    if (this.repeat) clearInterval(this.repeat);
    this.repeat = undefined;
    for (const owner of this.waiting.values()) owner.abort(new Error('The app is closing.'));
  }

  check(): Promise<CliUpdate[]> {
    this.checking ??= (async () => {
      const ids = AGENT_CLIS.filter(id => !['updating', 'waiting'].includes(this.items.get(id)!.state));
      ids.forEach(id => this.set(id, { state: 'checking' }, true));
      this.publish();
      await Promise.all(ids.map(id => this.inspect(id).then(fields => this.set(id, { ...fields, state: 'idle' }, true))));
      this.publish();
      for (const id of ids) {
        const cli = this.items.get(id)!;
        if (updateReady(cli) && this.announced.get(id) !== cli.latest) {
          this.announced.set(id, cli.latest!);
          this.events.available?.(cli);
        }
      }
      return this.list();
    })().finally(() => { this.checking = undefined; });
    return this.checking;
  }

  private async inspect(id: ProviderId): Promise<Partial<CliUpdate>> {
    const custom = this.settings().providers[id]?.cliPath?.trim() || undefined;
    const binary = await this.deps.resolve(id, custom).catch(() => undefined);
    const fields: Partial<CliUpdate> = { checkedAt: Date.now(), result: undefined, log: undefined, waitingFor: undefined,
      checkNote: undefined, manual: undefined, command: undefined, latest: undefined, installed: undefined, source: undefined };
    this.steps.delete(id);
    if (!binary) {
      const pkg = PACKAGES[id as AgentCli];
      const npm = INSTALLABLE.has(id) ? await this.deps.findProgram('npm') : undefined;
      Object.assign(fields, { found: false, path: undefined, name: cliName(id) });
      if (!npm || !pkg) return { ...fields, manual: 'Install it with: ' + PROVIDER_META[id].cliInstallHint };
      try { fields.latest = await this.deps.latest(pkg); } catch { /* Installing the newest release still works. */ }
      const step = { program: npm, args: ['install', '-g', pkg + '@' + (fields.latest ?? 'latest')] };
      this.steps.set(id, step);
      return { ...fields, source: 'npm', command: shown(step.program, step.args) };
    }
    const install = findInstall(id, binary, this.deps);
    Object.assign(fields, { found: true, path: binary, name: cliName(id, binary), source: install.source });
    fields.installed = install.installed ?? parseVersion((await this.deps.run(binary, ['--version'], { timeoutMs: 10_000 }).catch(() => undefined))?.output);
    if (install.pkg) {
      try { fields.latest = await this.deps.latest(install.pkg); }
      catch { fields.checkNote = 'The npm registry could not be reached, so the newest version is unknown.'; }
    } else fields.checkNote = fields.name + ' doesn’t publish its newest version where the app can check. Update asks it to update itself.';
    const target = install.pkg + '@' + (fields.latest ?? 'latest');
    let step: Step | undefined;
    if (install.source === 'npm' || install.source === 'bun') {
      const program = await this.deps.findProgram(install.source);
      if (program) step = install.source === 'npm'
        ? { program, args: ['install', '-g', target, '--prefix', install.prefix!] }
        : { program, args: ['add', '-g', target] };
      else fields.manual = 'Update it with ' + install.source + ', which the app could not find.';
    } else if (install.source === 'homebrew') {
      const program = await this.deps.findProgram('brew');
      if (program) step = { program, args: ['upgrade', ...(install.brew!.cask ? ['--cask'] : []), install.brew!.name] };
      else fields.manual = 'Update it with Homebrew, which the app could not find.';
    } else if (install.source === 'self') step = { program: binary, args: ['update'] };
    else fields.manual = 'Update it the way you installed it: ' + PROVIDER_META[id].cliInstallHint;
    if (step) {
      this.steps.set(id, step);
      fields.command = shown(step.program, step.args);
    }
    return fields;
  }

  // Only ever called from the user's click.
  async update(id: ProviderId): Promise<CliUpdate> {
    const cli = this.items.get(id);
    if (!cli) throw new Error('Unknown agent CLI.');
    if (cli.state === 'checking' || this.checking) throw new Error('Wait for the check to finish.');
    if (cli.state === 'updating' || cli.state === 'waiting') throw new Error(cli.name + ' is already being updated.');
    const step = this.steps.get(id);
    if (!step) throw new Error(cli.manual ?? 'Check for updates first.');
    const release = holdCli(id);
    const owner = new AbortController();
    const label = PROVIDER_META[id].shortLabel;
    const before = cli.installed;
    let log = '';
    const write = (text: string) => {
      log = (log + text).slice(-LOG_LIMIT);
      this.set(id, { log }, true);
      this.flush ??= setTimeout(() => this.publish(), 250);
    };
    try {
      if (cli.found && runningClis(id)) {
        this.waiting.set(id, owner);
        this.set(id, { state: 'waiting', result: undefined, log: undefined,
          waitingFor: label + ' is working. The update starts when it finishes, and new work waits for the update.' });
        await whenIdle(id, owner.signal);
        this.waiting.delete(id);
      }
      write('$ ' + cli.command + '\n');
      this.set(id, { state: 'updating', waitingFor: undefined, result: undefined });
      const run = await this.deps.run(step.program, step.args, { timeoutMs: UPDATE_TIMEOUT_MS, onOutput: write });
      const after = await this.inspect(id);
      const ok = run.exitCode === 0 && !run.timedOut;
      const name = after.name ?? cli.name;
      let result: string;
      if (run.timedOut) result = 'The update took longer than 10 minutes and was stopped. Check ' + name + ' before you try again.';
      else if (!ok) result = failure(run.output, name, after.source === 'npm' ? cli.path : undefined);
      else if (!cli.found) result = after.found ? 'Installed ' + name + (after.installed ? ' ' + after.installed : '') + '.' : 'The install finished, but the app still can’t find ' + name + '. Restart the app so it sees the new PATH.';
      else if (before && after.installed && compareVersions(after.installed, before) > 0) result = 'Updated from ' + before + ' to ' + after.installed + '.';
      else result = 'The update finished, but ' + name + ' still reports ' + (after.installed ?? 'the same version') + '. It may already be the newest version for its release channel.';
      this.set(id, { ...after, state: ok ? 'updated' : 'failed', log, result });
    } catch (error) {
      const cancelled = owner.signal.aborted;
      this.set(id, { state: cancelled ? 'idle' : 'failed', waitingFor: undefined, log: log || undefined,
        result: cancelled ? 'The update was cancelled before it started.' : error instanceof Error ? error.message : String(error) });
    } finally {
      this.waiting.delete(id);
      release();
    }
    const done = this.items.get(id)!;
    if (done.state !== 'idle') this.events.finished?.(done);
    return { ...done };
  }

  // An update can be cancelled while it waits for agents, never once it is running.
  cancel(id: ProviderId) {
    const owner = this.waiting.get(id);
    owner?.abort(new Error('Cancelled'));
    return Boolean(owner);
  }
}

function failure(output: string, name: string, binary?: string) {
  if (/EBUSY|EPERM|resource busy|being used by another process/i.test(output)) {
    return 'Another program is using ' + name + '. Close other windows that run it, then try again.';
  }
  if (/EACCES|permission denied/i.test(output)) {
    return 'The update needs permission to write ' + (binary ? 'beside ' + binary : 'where ' + name + ' is installed') + '. Run the command yourself in a terminal that has that permission.';
  }
  return 'The update failed. Its output is below.';
}
