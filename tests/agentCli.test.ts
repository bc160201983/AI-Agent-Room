import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { compareVersions, parseVersion, updateReady } from '../shared/agentCli';
import { createDefaultSettings } from '../shared/pricing';
import type { AppSettings, ProviderId, StreamEvent } from '../shared/types';
import { holdCli, runningClis, useCli, whenIdle } from '../electron/providers/cliGate';
import { AgentCliUpdater, findInstall, UpdaterDeps } from '../electron/services/agentCliUpdates';

// Nothing here runs a real installer or reaches the npm registry.
vi.mock('../electron/providers/cliAdapters', async original => ({
  ...await original<typeof import('../electron/providers/cliAdapters')>(),
  runCliProvider: vi.fn(async (req: { providerId: ProviderId }) => ({ text: 'ran ' + req.providerId, toolCalls: [], inputTokens: 1, outputTokens: 1, rawModel: '' })),
}));

const dirs: string[] = [];
afterEach(() => {
  vi.useRealTimers();
  for (const dir of dirs.splice(0)) fs.rmSync(dir, { recursive: true, force: true });
});
function folder() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'agent-cli-'));
  dirs.push(dir);
  return dir;
}
function write(file: string, text = '') {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, text);
  return file;
}
const pkg = (version: string) => JSON.stringify({ name: 'x', version });
const realFs = { exists: fs.existsSync, read: (f: string) => fs.readFileSync(f, 'utf8'), realpath: fs.realpathSync };
const later = () => { let done!: () => void; const promise = new Promise<void>(resolve => { done = resolve; }); return { promise, done }; };
const settle = () => new Promise(resolve => setTimeout(resolve, 0));

describe('Agent CLI versions', () => {
  it('reads versions from CLI output', () => {
    expect(parseVersion('codex-cli 0.177.1')).toBe('0.177.1');
    expect(parseVersion('2.1.296 (Claude Code)')).toBe('2.1.296');
    expect(parseVersion('agy version 1.6.1-beta.2\n')).toBe('1.6.1-beta.2');
    expect(parseVersion('no version here')).toBeUndefined();
  });

  it('orders versions, with pre-releases before their release', () => {
    expect(compareVersions('0.177.1', '0.179.0')).toBe(-1);
    expect(compareVersions('0.179.0', '0.179.0')).toBe(0);
    expect(compareVersions('2.10.0', '2.9.9')).toBe(1);
    expect(compareVersions('1.0.0-beta.2', '1.0.0')).toBe(-1);
    expect(compareVersions('1.0.0-beta.10', '1.0.0-beta.2')).toBe(1);
    expect(compareVersions('1.0', '1.0.0')).toBe(0);
  });

  it('offers an update only when a newer version is known', () => {
    const cli = { providerId: 'chatgpt' as const, name: 'Codex CLI', found: true, state: 'idle' as const };
    expect(updateReady({ ...cli, installed: '0.177.1', latest: '0.179.0' })).toBe(true);
    expect(updateReady({ ...cli, installed: '0.179.0', latest: '0.179.0' })).toBe(false);
    expect(updateReady({ ...cli, installed: '0.179.0' })).toBe(false);
    expect(updateReady({ ...cli, found: false, latest: '0.179.0' })).toBe(false);
  });
});

describe('How an agent CLI was installed', () => {
  it('finds a Windows npm install and its prefix', () => {
    const prefix = folder();
    const binary = write(path.join(prefix, 'codex.cmd'));
    write(path.join(prefix, 'node_modules', '@openai', 'codex', 'package.json'), pkg('0.177.1'));
    expect(findInstall('chatgpt', binary, { home: folder(), platform: 'win32', ...realFs }))
      .toEqual({ source: 'npm', pkg: '@openai/codex', prefix, installed: '0.177.1' });
  });

  it('finds an npm install on macOS and Linux under lib/node_modules', () => {
    const prefix = folder();
    const binary = write(path.join(prefix, 'bin', 'claude'));
    write(path.join(prefix, 'lib', 'node_modules', '@anthropic-ai', 'claude-code', 'package.json'), pkg('2.1.353'));
    expect(findInstall('claude', binary, { home: folder(), platform: 'linux', ...realFs }))
      .toMatchObject({ source: 'npm', prefix, installed: '2.1.353' });
  });

  it('finds a Bun global install', () => {
    const home = folder();
    const binary = write(path.join(home, '.bun', 'bin', 'gemini.exe'));
    write(path.join(home, '.bun', 'install', 'global', 'node_modules', '@google', 'gemini-cli', 'package.json'), pkg('0.73.0'));
    expect(findInstall('gemini', binary, { home, platform: 'win32', ...realFs })).toEqual({ source: 'bun', pkg: '@google/gemini-cli', installed: '0.73.0' });
  });

  it('finds Homebrew formulas and casks through the linked path', () => {
    const fake = { home: '/home/me', platform: 'darwin' as const, exists: () => false, read: () => '' };
    expect(findInstall('gemini', '/opt/homebrew/bin/gemini', { ...fake, realpath: () => '/opt/homebrew/Cellar/gemini-cli/0.73.0/bin/gemini' }))
      .toMatchObject({ source: 'homebrew', brew: { cask: false, name: 'gemini-cli' } });
    expect(findInstall('chatgpt', '/opt/homebrew/bin/codex', { ...fake, realpath: () => '/opt/homebrew/Caskroom/codex/0.179.0/codex' }))
      .toMatchObject({ source: 'homebrew', brew: { cask: true, name: 'codex' } });
  });

  it('lets native installs and Antigravity update themselves, and leaves unknown installs to the user', () => {
    const home = folder();
    const options = { home, platform: 'win32' as const, ...realFs };
    expect(findInstall('claude', write(path.join(home, '.local', 'bin', 'claude.exe')), options)).toEqual({ source: 'self', pkg: '@anthropic-ai/claude-code' });
    expect(findInstall('gemini', write(path.join(home, 'agy', 'bin', 'agy.exe')), options)).toEqual({ source: 'self', pkg: undefined });
    expect(findInstall('gemini', write(path.join(home, 'tools', 'gemini.exe')), options)).toEqual({ pkg: '@google/gemini-cli' });
  });
});

describe('Agent run gate', () => {
  it('holds new runs during an update and lets an update wait for running agents', async () => {
    const first = later();
    const order: string[] = [];
    const running = useCli('ollama', async () => { order.push('first starts'); await first.promise; order.push('first ends'); });
    expect(runningClis('ollama')).toBe(1);
    const release = holdCli('ollama');
    let idle = false;
    const waited = whenIdle('ollama').then(() => { idle = true; });
    let notified = false;
    const second = useCli('ollama', async () => { order.push('second runs'); }, undefined, () => { notified = true; });
    await settle();
    expect(idle).toBe(false);
    expect(notified).toBe(true);
    first.done();
    await running;
    await waited;
    expect(idle).toBe(true);
    expect(order).toEqual(['first starts', 'first ends']);
    expect(() => holdCli('ollama')).toThrow('already being updated');
    release();
    await second;
    expect(order).toEqual(['first starts', 'first ends', 'second runs']);
    expect(runningClis('ollama')).toBe(0);
  });

  it('stops waiting when the run is stopped', async () => {
    const release = holdCli('openrouter');
    const owner = new AbortController();
    const work = vi.fn(async () => 'never');
    const waiting = useCli('openrouter', work, owner.signal);
    owner.abort(new Error('Stopped'));
    await expect(waiting).rejects.toThrow('Stopped');
    expect(work).not.toHaveBeenCalled();
    release();
  });
});

interface World {
  installed: Record<string, string>;
  latest: Record<string, string>;
  ran: string[][];
  result?: { exitCode: number | null; output: string; timedOut: boolean };
  block?: Promise<void>;
}

function updater(world: World, binaries: Partial<Record<ProviderId, string>>, prefix: string, settings: Partial<AppSettings> = {}) {
  const events: StreamEvent[] = [];
  const available: string[] = [];
  const finished: string[] = [];
  const deps: Partial<UpdaterDeps> = {
    home: folder(),
    platform: 'win32',
    resolve: async id => binaries[id],
    findProgram: async name => name === 'npm' ? path.join(prefix, 'npm.cmd') : undefined,
    async run(program, args, options) {
      world.ran.push([path.basename(program), ...args]);
      if (args[0] === '--version') return { exitCode: 0, output: path.basename(program) + ' ' + (world.installed[path.basename(program)] ?? '0.0.0'), timedOut: false };
      await world.block;
      options.onOutput?.('changed 1 package\n');
      const result = world.result ?? { exitCode: 0, output: 'changed 1 package', timedOut: false };
      if (result.exitCode === 0) {
        if (args[0] === 'install') write(path.join(prefix, 'node_modules', '@openai', 'codex', 'package.json'), pkg(args[2].split('@').at(-1)!));
        else world.installed[path.basename(program)] = '1.7.0';
      }
      return result;
    },
    async latest(name) {
      if (!world.latest[name]) throw new Error('offline');
      return world.latest[name];
    },
    ...realFs,
  };
  const all = { ...createDefaultSettings(), ...settings };
  const instance = new AgentCliUpdater(() => all, e => events.push(e), {
    available: cli => available.push(cli.name + ' ' + cli.latest),
    finished: cli => finished.push(cli.name + ' ' + cli.state),
  }, deps);
  return { instance, events, available, finished };
}

function codexWorld() {
  const prefix = folder();
  const codex = write(path.join(prefix, 'codex.cmd'));
  write(path.join(prefix, 'node_modules', '@openai', 'codex', 'package.json'), pkg('0.177.1'));
  const agy = write(path.join(folder(), 'bin', 'agy.exe'));
  const world: World = { installed: { 'agy.exe': '1.6.1' }, latest: { '@openai/codex': '0.179.0', '@anthropic-ai/claude-code': '2.1.353' }, ran: [] };
  return { prefix, codex, agy, world };
}

describe('Agent CLI updates', () => {
  it('checks versions without installing anything and announces each new version once', async () => {
    const { prefix, codex, agy, world } = codexWorld();
    const { instance, events, available } = updater(world, { chatgpt: codex, gemini: agy }, prefix);
    const [claude, chatgpt, gemini] = await instance.check();
    expect(chatgpt).toMatchObject({ name: 'Codex CLI', found: true, installed: '0.177.1', latest: '0.179.0', source: 'npm', state: 'idle',
      command: 'npm install -g @openai/codex@0.179.0 --prefix ' + prefix });
    expect(updateReady(chatgpt)).toBe(true);
    expect(gemini).toMatchObject({ name: 'Antigravity CLI', installed: '1.6.1', source: 'self', command: 'agy update' });
    expect(gemini.latest).toBeUndefined();
    expect(gemini.checkNote).toContain('Update asks it to update itself');
    expect(claude).toMatchObject({ found: false, latest: '2.1.353', command: 'npm install -g @anthropic-ai/claude-code@2.1.353' });
    // Only version checks ran.
    expect(world.ran).toEqual([['agy.exe', '--version']]);
    expect(available).toEqual(['Codex CLI 0.179.0']);
    await instance.check();
    expect(available).toEqual(['Codex CLI 0.179.0']);
    expect(events.filter(e => e.type === 'cli_updates').length).toBeGreaterThanOrEqual(4);
  });

  it('updates Codex in its own npm prefix and reports the new version', async () => {
    const { prefix, codex, world } = codexWorld();
    const { instance, finished } = updater(world, { chatgpt: codex }, prefix);
    await instance.check();
    const done = await instance.update('chatgpt');
    expect(world.ran.at(-1)).toEqual(['npm.cmd', 'install', '-g', '@openai/codex@0.179.0', '--prefix', prefix]);
    expect(done).toMatchObject({ state: 'updated', installed: '0.179.0', result: 'Updated from 0.177.1 to 0.179.0.' });
    expect(done.log).toContain('$ npm install -g @openai/codex@0.179.0');
    expect(updateReady(done)).toBe(false);
    expect(finished).toEqual(['Codex CLI updated']);
  });

  it('waits for agents that use the CLI, and keeps new runs waiting until the update ends', async () => {
    const { prefix, codex, world } = codexWorld();
    const { instance } = updater(world, { chatgpt: codex }, prefix);
    await instance.check();
    const agent = later();
    const order: string[] = [];
    const running = useCli('chatgpt', async () => { await agent.promise; order.push('agent done'); });
    const updating = instance.update('chatgpt');
    await settle();
    expect(instance.list()[1]).toMatchObject({ state: 'waiting' });
    expect(instance.list()[1].waitingFor).toContain('ChatGPT is working');
    const installed = () => world.ran.some(args => args[1] === 'install');
    const next = useCli('chatgpt', async () => { order.push(installed() && instance.list()[1].state === 'updated' ? 'next run after update' : 'next run too early'); });
    expect(world.ran.some(args => args[1] === 'install')).toBe(false);
    agent.done();
    await running;
    expect((await updating).state).toBe('updated');
    await next;
    expect(order).toEqual(['agent done', 'next run after update']);
  });

  it('can be cancelled while it waits, before anything runs', async () => {
    const { prefix, codex, world } = codexWorld();
    const { instance, finished } = updater(world, { chatgpt: codex }, prefix);
    await instance.check();
    const agent = later();
    const running = useCli('chatgpt', () => agent.promise);
    const updating = instance.update('chatgpt');
    await settle();
    expect(instance.cancel('chatgpt')).toBe(true);
    expect(await updating).toMatchObject({ state: 'idle', result: 'The update was cancelled before it started.' });
    expect(world.ran.some(args => args[1] === 'install')).toBe(false);
    expect(finished).toEqual([]);
    agent.done();
    await running;
    expect(instance.cancel('chatgpt')).toBe(false);
  });

  it('explains a failed update and keeps its output', async () => {
    const { prefix, codex, world } = codexWorld();
    world.result = { exitCode: 1, output: 'npm error code EBUSY\nresource busy or locked', timedOut: false };
    const { instance, finished } = updater(world, { chatgpt: codex }, prefix);
    await instance.check();
    const done = await instance.update('chatgpt');
    expect(done.state).toBe('failed');
    expect(done.result).toContain('Close other windows');
    expect(done.installed).toBe('0.177.1');
    expect(finished).toEqual(['Codex CLI failed']);
  });

  it('asks Antigravity to update itself and notes an unchanged version', async () => {
    const { prefix, agy, world } = codexWorld();
    const { instance } = updater(world, { gemini: agy }, prefix);
    await instance.check();
    const done = await instance.update('gemini');
    expect(world.ran.at(-2)).toEqual(['agy.exe', 'update']);
    expect(done).toMatchObject({ state: 'updated', installed: '1.7.0', result: 'Updated from 1.6.1 to 1.7.0.' });
  });

  it('refuses what it cannot do', async () => {
    const { prefix, codex, world } = codexWorld();
    const { instance } = updater(world, { chatgpt: codex }, prefix);
    await expect(instance.update('chatgpt')).rejects.toThrow('Check for updates first');
    const block = later();
    world.block = block.promise;
    await instance.check();
    // Gemini is not installed and has no npm install the app offers.
    expect(instance.list()[2]).toMatchObject({ found: false, command: undefined });
    expect(instance.list()[2].manual).toContain('Install it with');
    await expect(instance.update('gemini')).rejects.toThrow('Install it with');
    const first = instance.update('chatgpt');
    await settle();
    await expect(instance.update('chatgpt')).rejects.toThrow('already being updated');
    const checking = instance.check();
    await expect(instance.update('claude')).rejects.toThrow('Wait for the check to finish');
    await checking;
    block.done();
    expect((await first).state).toBe('updated');
  });

  it('checks on its own only when the setting is on', async () => {
    vi.useFakeTimers();
    const { prefix, codex, world } = codexWorld();
    const off = updater(world, { chatgpt: codex }, prefix, { cliUpdateChecks: false });
    off.instance.start();
    await vi.advanceTimersByTimeAsync(25_000);
    expect(off.instance.list()[1].checkedAt).toBeUndefined();
    off.instance.stop();
    const on = updater(world, { chatgpt: codex }, prefix);
    on.instance.start();
    await vi.advanceTimersByTimeAsync(25_000);
    expect(on.instance.list()[1].latest).toBe('0.179.0');
    expect(world.ran.some(args => args[1] === 'install')).toBe(false);
    on.instance.stop();
  });
});

describe('CLI runs during an update', () => {
  it('waits for the update and says why', async () => {
    const { ProviderRegistry } = await import('../electron/providers/providerRegistry');
    const { SecretAndDataStore } = await import('../electron/services/secretStore');
    const store = new SecretAndDataStore(folder());
    const settings = store.getSettings();
    store.saveSettings({ ...settings, providers: { ...settings.providers, chatgpt: { ...settings.providers.chatgpt, mode: 'cli' } } });
    const registry = new ProviderRegistry(store);
    const release = holdCli('chatgpt');
    const notes: string[] = [];
    let answered = false;
    const reply = registry.complete('chatgpt', { systemPrompt: 's', messages: [], onProgress: text => notes.push(text) }).then(r => { answered = true; return r; });
    await settle();
    expect(answered).toBe(false);
    expect(notes).toEqual(['Waiting for the ChatGPT CLI update to finish…']);
    release();
    expect((await reply).text).toBe('ran chatgpt');
  });
});
