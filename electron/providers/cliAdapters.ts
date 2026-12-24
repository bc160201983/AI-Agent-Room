import { CliEvents, endedEarly } from './cliEvents';
export { parseAgyStreamJson } from './cliEvents';
import { execFile, spawn } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';
import { CliStatus, ProviderId } from '../../shared/types';
import { PROVIDER_META } from '../../shared/pricing';
import {
  CompletionRequest,
  CompletionResponse,
  fileTools,
  ParsedToolCall,
  ProviderError,
  ToolDefinition,
  UNREADABLE_CALL,
} from './types';
import { openedPictures, pictureFolders, pictureGone } from './pictures';
import { ownGroup, stopTree } from '../services/stopProcess';

const execFileAsync = promisify(execFile);

const TOOL_START = '<<<TOOL_CALL>>>';
const TOOL_END = '<<<END_TOOL_CALL>>>';

export function parseCliToolCalls(rawOutput: string): {
  cleanText: string;
  toolCalls: ParsedToolCall[];
} {
  const toolCalls: ParsedToolCall[] = [];
  // The end can be missing when a reply was cut off.
  const pattern = /<<<TOOL_CALL>>>([\s\S]*?)(?:<<<END_TOOL_CALL>>>|$)/g;

  const cleanText = rawOutput
    .replace(pattern, (match, inner: string) => {
      const call = readToolCall(inner);
      if (call) toolCalls.push(call);
      return call ? '' : match;
    })
    .replace(/\n{3,}/g, '\n\n')
    .trim();

  return { cleanText, toolCalls };
}

// A request that can't be read goes back to the agent as an error, so it can send it again.
function readToolCall(text: string): ParsedToolCall | undefined {
  // Models like to wrap JSON in a code block.
  const body = text.trim().replace(/^```(?:json)?\s*([\s\S]*?)`*$/, '$1').trim();
  // An agent that only explains the format isn't asking for anything.
  if (!body.startsWith('{')) return undefined;
  const id = crypto.randomUUID();
  try {
    const parsed = JSON.parse(body) as { name?: unknown; arguments?: unknown };
    if (typeof parsed.name === 'string' && parsed.name.trim()) {
      const { arguments: args } = parsed;
      return { id, name: parsed.name.trim(), arguments: args && typeof args === 'object' && !Array.isArray(args) ? args as Record<string, unknown> : {} };
    }
  } catch { /* Not JSON. The name can still be found. */ }
  return { id, name: body.match(/"name"\s*:\s*"([\w-]{1,64})"/)?.[1] ?? 'tool', arguments: {}, error: UNREADABLE_CALL };
}

export function buildCliPrompt(req: CompletionRequest): string {
  const parts: string[] = [];
  parts.push(`=== SYSTEM INSTRUCTIONS ===\n${req.systemPrompt}`);

  if (req.tools?.length) {
    parts.push(formatToolsForCli(req.tools));
  }

  const opened = openedPictures(req);
  const order = [...req.images ?? [], ...opened.values()];
  parts.push('=== CONVERSATION ===');
  for (const m of req.messages) {
    if (m.role === 'user') {
      parts.push(`[USER]\n${m.content}`);
    } else if (m.role === 'assistant') {
      parts.push(`[ASSISTANT]\n${m.content}`);
      if (m.toolCalls?.length) {
        for (const tc of m.toolCalls) {
          parts.push(`[ASSISTANT TOOL REQUEST ${tc.name}]\n${JSON.stringify(tc.arguments)}`);
        }
      }
    } else if (m.role === 'tool') {
      const image = opened.get(m);
      // Codex gets the pictures themselves, in this order. The others open the app's copy.
      const where = !m.image ? '' : !image ? pictureGone : req.providerId === 'chatgpt' ? `\n[It is attached image ${order.indexOf(image) + 1}.]`
        : `\n[Open this copy with your own native file reader to see it: ${image.path}]`;
      parts.push(`[TOOL RESULT: ${m.toolName || 'tool'}]\n${m.content}${where}`);
    }
  }

  if (req.images?.length && req.providerId !== 'chatgpt') {
    parts.push('The user attached these images in order. Inspect them with your native file reader. If an image is unavailable, explain that limitation.');
    parts.push(...req.images.map(img => img.path));
  }
  parts.push('Respond concisely and directly to the latest user or tool output above.');
  return parts.join('\n\n');
}

function formatToolsForCli(tools: ToolDefinition[]): string {
  const lines = [
    '=== COLLABORATION & WORKSPACE TOOLS ===',
    `When you need to call one of the tools listed below, emit a block on its own lines using this exact format:`,
    `${TOOL_START}`,
    `{"name": "tool_name", "arguments": {"arg1": "value"}}`,
    `${TOOL_END}`,
    'Use these room tools for file searches, reads and proposed changes so the user can follow them in chat. Use only these tools for this project, never your own connectors, apps or plugins: changes made through them skip the room and its review, and they may be offline.',
    'Group independent reads and searches in one response, one block per tool, then end your reply. The room runs them and gives you the results at your next turn. They never arrive while you keep working, so do not wait for them or look for another connection.',
    'Everything you read stays in this conversation, so never ask for it again unless a note in it says earlier steps were shortened. Never write files directly.',
    'Available tools:',
  ];
  for (const t of tools) {
    const paramNames = Object.entries(t.parameters.properties)
      .map(([k, v]) => `${k}: ${v.type}${t.parameters.required?.includes(k) ? '*' : ''}`)
      .join(', ');
    lines.push(`- ${t.name}(${paramNames}): ${t.description}`);
  }
  return lines.join('\n');
}

function pickBestWindowsBinary(candidates: string[]): string | undefined {
  const cleaned = candidates.map((s) => s.trim()).filter(Boolean);
  if (cleaned.length === 0) return undefined;
  const exe = cleaned.find((c) => c.toLowerCase().endsWith('.exe'));
  if (exe) return exe;
  const cmd = cleaned.find((c) => c.toLowerCase().endsWith('.cmd'));
  if (cmd) return cmd;
  return cleaned[0];
}

function quoteForCmdExe(arg: string): string {
  if (arg === '') return '""';
  if (!/[\s"&|<>^()]/.test(arg)) return arg;
  return `"${arg.replace(/"/g, '""')}"`;
}

// How to start a program, including Windows launchers that need cmd.exe or PowerShell.
export function commandLine(binaryPath: string, args: string[]) {
  const lower = binaryPath.toLowerCase();
  if (process.platform === 'win32') {
    if (lower.endsWith('.ps1')) {
      return { command: 'powershell.exe', args: ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', binaryPath, ...args], verbatim: false };
    }
    if (lower.endsWith('.cmd') || lower.endsWith('.bat')) {
      const fullLine = [quoteForCmdExe(binaryPath), ...args.map(quoteForCmdExe)].join(' ');
      return { command: process.env.ComSpec || 'cmd.exe', args: ['/d', '/s', '/c', `"${fullLine}"`], verbatim: true };
    }
  }
  return { command: binaryPath, args, verbatim: false };
}

export async function resolveBinaryPath(command: string): Promise<string | undefined> {
  try {
    if (process.platform === 'win32') {
      const { stdout } = await execFileAsync('where.exe', [command], {
        timeout: 4000,
        windowsHide: true,
      });
      return pickBestWindowsBinary(stdout.split(/\r?\n/));
    }
    const { stdout } = await execFileAsync('which', [command], { timeout: 4000 });
    return stdout.split(/\r?\n/)[0]?.trim() || undefined;
  } catch {
    return undefined;
  }
}

function spawnBinary(
  binaryPath: string,
  args: string[],
  options: {
    cwd?: string;
    stdinText?: string;
    signal?: AbortSignal;
    timeoutMs?: number;
    inactivityTimeoutMs?: number;
    lingerMs?: number;
    onProgress?: (note: string) => void;
    events?: CliEvents;
    answerFollowUp?: string;
  }
): Promise<{ stdout: string; stderr: string; exitCode: number | null; timedOut: boolean; finished: boolean }> {
  return new Promise((resolve, reject) => {
    const line = commandLine(binaryPath, args);
    const commandToRun = line.command;
    const finalArgs = line.args;
    const windowsVerbatimArguments = line.verbatim;

    const child = spawn(commandToRun, finalArgs, {
      cwd: options.cwd || process.cwd(),
      env: process.env,
      shell: false,
      windowsHide: true,
      windowsVerbatimArguments,
      detached: ownGroup,
    });

    let stdout = '';
    let stderr = '';
    let settled = false;
    let timedOut = false;
    let finished = false;

    const killTree = () => stopTree(child);

    if (options.signal) {
      if (options.signal.aborted) {
        killTree();
      } else {
        options.signal.addEventListener('abort', killTree, { once: true });
      }
    }

    const timer =
      options.timeoutMs && options.timeoutMs > 0
        ? setTimeout(() => {
            timedOut = true;
            killTree();
          }, options.timeoutMs)
        : undefined;

    let inactivityTimer: ReturnType<typeof setTimeout> | undefined;
    const resetInactivityTimer = () => {
      if (!options.inactivityTimeoutMs || options.inactivityTimeoutMs <= 0) return;
      if (inactivityTimer) clearTimeout(inactivityTimer);
      inactivityTimer = setTimeout(() => {
        timedOut = true;
        killTree();
      }, options.inactivityTimeoutMs);
    };
    resetInactivityTimer();

    // Some CLIs stay open after their answer. It is complete, so close them instead of waiting for the time limit.
    let lingerTimer: ReturnType<typeof setTimeout> | undefined;
    const closeAfterAnswer = () => {
      clearTimeout(lingerTimer);
      if (!options.lingerMs || !options.events?.turnComplete) return;
      lingerTimer = setTimeout(() => {
        finished = true;
        killTree();
      }, options.lingerMs);
    };

    let lastProgressAt = 0;
    let preview = '';
    child.stdout?.setEncoding('utf8').on('data', (chunk: string) => {
      resetInactivityTimer();
      if (options.events) {
        options.events.write(chunk);
        // Only Antigravity supports more than one prompt on the same stream.
        // Close stdin after the first result, optionally with one last prompt.
        if (options.answerFollowUp && options.events.turnComplete && child.stdin.writable) {
          const followUp = options.events.beginAnswerFollowUp();
          child.stdin.end(followUp ? options.answerFollowUp : undefined);
        }
        closeAfterAnswer();
        return;
      }
      stdout += chunk;
      if (!options.onProgress) return;
      preview += chunk.replace(/\x1b\[[0-9;]*m/g, '');
      preview = preview.slice(-8000);
      const now = Date.now();
      if (now - lastProgressAt >= 100 && preview.trim()) {
        lastProgressAt = now;
        options.onProgress(preview.split(TOOL_START, 1)[0]);
      }
    });
    child.stderr?.setEncoding('utf8').on('data', (text: string) => {
      resetInactivityTimer();
      stderr = (stderr + text).slice(-100_000);
    });

    child.on('error', (err) => {
      if (settled) return;
      settled = true;
      if (timer) clearTimeout(timer);
      if (inactivityTimer) clearTimeout(inactivityTimer);
      clearTimeout(lingerTimer);
      options.signal?.removeEventListener('abort', killTree);
      reject(err);
    });

    child.on('close', (code) => {
      if (settled) return;
      settled = true;
      if (timer) clearTimeout(timer);
      if (inactivityTimer) clearTimeout(inactivityTimer);
      clearTimeout(lingerTimer);
      options.signal?.removeEventListener('abort', killTree);
      resolve({ stdout, stderr, exitCode: code, timedOut, finished });
    });

    child.stdin?.on('error', () => { /* process exit supplies the provider error */ });
    if (options.stdinText !== undefined && child.stdin) {
      if (options.answerFollowUp && options.events) child.stdin.write(options.stdinText);
      else child.stdin.end(options.stdinText);
    }
  });
}

export async function resolveProviderCliBinary(
  providerId: ProviderId,
  customPath?: string
): Promise<string | undefined> {
  const custom = customPath?.trim();
  if (custom) return custom;
  if (providerId === 'gemini') {
    // Prefer official Antigravity CLI (agy) for personal Google accounts; check standard install dir even before PATH reload
    const fromPath = await resolveBinaryPath('agy');
    if (fromPath) return fromPath;
    const knownWinAgy = path.join(os.homedir(), 'AppData', 'Local', 'agy', 'bin', 'agy.exe');
    if (process.platform === 'win32' && fs.existsSync(knownWinAgy)) {
      return knownWinAgy;
    }
    const knownUnixAgy = path.join(os.homedir(), '.local', 'bin', 'agy');
    if (process.platform !== 'win32' && fs.existsSync(knownUnixAgy)) {
      return knownUnixAgy;
    }
    return resolveBinaryPath('gemini');
  }
  const cmd = PROVIDER_META[providerId].cliCommand;
  return cmd ? resolveBinaryPath(cmd) : undefined;
}

function isAgyBinary(binaryPath?: string): boolean {
  if (!binaryPath) return false;
  const base = path.basename(binaryPath).toLowerCase();
  return base === 'agy' || base.startsWith('agy.');
}

export async function detectInstalledClis(
  customPaths?: Partial<Record<ProviderId, string>>
): Promise<Record<ProviderId, CliStatus>> {
  const cliProviders: ProviderId[] = ['claude', 'chatgpt', 'gemini', 'ollama', 'openrouter'];
  const entries = await Promise.all(
    cliProviders.map(async (id): Promise<[ProviderId, CliStatus]> => {
      const meta = PROVIDER_META[id];
      if (!meta.supportsCli || !meta.cliCommand) {
        return [
          id,
          {
            providerId: id,
            supported: false,
            available: false,
            installHint: meta.cliInstallHint,
          },
        ];
      }

      const resolved = await resolveProviderCliBinary(id, customPaths?.[id]);
      if (!resolved) {
        return [
          id,
          {
            providerId: id,
            supported: true,
            available: false,
            installHint: meta.cliInstallHint,
          },
        ];
      }

      let version: string | undefined;
      try {
        const res = await spawnBinary(resolved, ['--version'], { timeoutMs: 5000 });
        const line = (res.stdout || res.stderr).trim().split(/\r?\n/)[0];
        if (line && res.exitCode === 0 && !res.timedOut) {
          version = isAgyBinary(resolved) ? `agy ${line}` : line;
        }
      } catch {
        version = undefined;
      }

      return [
        id,
        {
          providerId: id,
          supported: true,
          available: Boolean(version),
          path: resolved,
          version,
          installHint: meta.cliInstallHint,
        },
      ];
    })
  );

  return Object.fromEntries(entries) as Record<ProviderId, CliStatus>;
}

export const CLAUDE_PLAN_TOOLS = 'TodoWrite,TaskCreate,TaskUpdate,TaskList,TaskGet';

export function buildCliArgs(
  req: CompletionRequest,
  binaryPath?: string
): string[] {
  const args: string[] = [];
  const imageDirs = pictureFolders(req);
  const effort = req.reasoningEffort && req.reasoningEffort !== 'default' ? req.reasoningEffort : undefined;

  if (req.providerId === 'claude') {
    args.push('-p', '--output-format', req.onWork ? 'stream-json' : 'text', '--no-session-persistence');
    if (req.onWork) args.push('--verbose', '--include-partial-messages');
    for (const dir of imageDirs) args.push('--add-dir', dir);
    if (req.readOnly) {
      // Claude Code's to-do tools keep its own list and change no files. Allow them only when the
      // room shows that list as a plan. In a real run, version 2.1.356 offered the Task tools and
      // left out TodoWrite, which older versions use instead.
      args.push('--tools', req.onPlan ? 'Read,Grep,Glob,' + CLAUDE_PLAN_TOOLS : 'Read,Grep,Glob');
    } else {
      args.push('--permission-mode', 'acceptEdits');
    }
    if (req.model && req.model !== 'default') {
      args.push('--model', req.model);
    }
    if (effort) {
      args.push('--effort', effort);
    }
  } else if (req.providerId === 'chatgpt') {
    args.push('exec', '--skip-git-repo-check', '--color', 'never');
    if (req.onWork) args.push('--json');
    args.push('-c', 'approval_policy="never"');
    // Codex 0.177 sends its to-do list only when its own plan tool is on. The tool changes no
    // files. Turn it on, for this run only, when the room shows the list as a plan.
    if (req.onPlan) args.push('-c', 'tools.update_plan.enabled=true');
    args.push('-s', req.readOnly ? 'read-only' : 'workspace-write');
    if (req.cwd) {
      args.push('-C', req.cwd);
    }
    if (req.model && req.model !== 'default') {
      args.push('-m', req.model);
    }
    if (effort) {
      args.push('-c', `model_reasoning_effort="${effort}"`);
    }
    for (const image of [...req.images ?? [], ...openedPictures(req).values()]) args.push('--image', image.path);
    args.push('-');
  } else if (req.providerId === 'gemini') {
    for (const dir of imageDirs) args.push(isAgyBinary(binaryPath) ? '--add-dir' : '--include-directories', dir);
    if (isAgyBinary(binaryPath)) {
      // Use stream-json stdin/stdout so prompts of unlimited length (e.g. 50KB+ Council judging) are never truncated by Windows CLI arg limits
      args.push('--input-format', 'stream-json', '--output-format', 'stream-json');
      if (req.readOnly) {
        args.push('--mode', 'plan');
      }
      // Prevent headless agy from aborting on interactive shell command prompts; enforce strict read-only when locked
      const denyRules = req.readOnly
        ? ['command(*)', 'write_file(*)', 'edit_file(*)']
        : ['command(*)'];
      args.push('--settings', JSON.stringify({ permissions: { deny: denyRules } }));
      const rawModel = req.model && req.model !== 'default' ? req.model.trim() : '';
      const effortSuffixRe = /-(low|medium|high|xhigh|max)$/i;

      if (rawModel && effortSuffixRe.test(rawModel)) {
        // agy model IDs like gemini-4-neon-high bake effort into the slug and reject conflicting --effort flags
        let effectiveModel = rawModel;
        if (effort) {
          const targetSuffix =
            effort === 'max' && /gemini-4-(neon|hydrogen)-/i.test(rawModel)
              ? 'xhigh'
              : effort === 'xhigh' && /gemini-4-carbon-|claude-/i.test(rawModel)
                ? 'high'
                : effort;
          effectiveModel = rawModel.replace(effortSuffixRe, `-${targetSuffix}`);
        }
        args.push('--model', effectiveModel);
      } else {
        if (rawModel) {
          args.push('--model', rawModel);
        }
        if (effort) {
          args.push('--effort', effort);
        }
      }
      args.push('-p', '');
    } else {
      args.push('-p', '', '-o', req.onWork ? 'stream-json' : 'text');
      if (req.readOnly) {
        args.push('--approval-mode', 'plan');
      }
      if (req.model && req.model !== 'default') {
        args.push('-m', req.model);
      }
    }
  }
  return args;
}

export async function listAgyModels(customPath?: string): Promise<string[]> {
  const bin = await resolveProviderCliBinary('gemini', customPath);
  if (!bin || !isAgyBinary(bin)) return [];
  try {
    const res = await spawnBinary(bin, ['models'], { timeoutMs: 10_000 });
    return res.stdout
      .split(/\r?\n/)
      .map((line) => line.split(/\t|\s{2,}/)[0]?.trim() || '')
      .filter((id) => Boolean(id) && !id.startsWith('Fetching') && !id.includes(' '));
  } catch {
    return [];
  }
}

function agyPrompt(content: string) {
  return JSON.stringify({event:'user', message:{content}}) + '\n';
}

const answerFollowUp = agyPrompt([
  'Finish the original task now using only the evidence already available in this conversation.',
  'Skip unavailable files. Do not retry any reads, ask for permissions, call tools or issue commands.',
  'Give your final written answer directly. Explain any uncertainty and identify missing information without guessing.',
].join(' '));

// Limits for one CLI reply. An agent that keeps reporting work may take long, one that goes silent may not.
export const CLI_TIMES = { total: 30 * 60_000, silent: 4 * 60_000, linger: 10_000 };

const NO_CREDIT = /insufficient_quota|credit balance is too low/i;
const LIMIT = /\b429\b|rate.?limit|too many requests|\bquota\b|(?:hit|reached|exceeded) your [^.\n]{0,60}\blimit\b|\b(?:usage|session|weekly|daily|plan) limit\b/i;
const OUTAGE = new RegExp([
  'overloaded', 'internal server error', 'bad gateway', 'service unavailable', 'gateway timeout',
  'connection (?:error|reset|refused|closed|lost|timed out)', 'unable to connect', 'stream disconnected', 'network (?:error|is unreachable)',
  'fetch failed', '\\b(?:ENOTFOUND|ECONNRESET|ECONNREFUSED|ETIMEDOUT|EAI_AGAIN)\\b', '\\b(?:API Error|HTTP|status)(?: code)?[ :]+5\\d\\d\\b',
].join('|'), 'i');

// What kind of problem a CLI reported: a limit that resets, an outage, another error that may pass, or one that stays.
export function cliFailure(text: string) {
  const isRateLimit = LIMIT.test(text) && !NO_CREDIT.test(text);
  const isOutage = !isRateLimit && OUTAGE.test(text);
  return { isRateLimit, isOutage, retryable: isRateLimit || isOutage || NO_CREDIT.test(text) || text.includes(endedEarly) ||
    /timeout|timed out|temporar|returned no answer|without returning an answer/i.test(text) };
}

export async function runCliProvider(req: CompletionRequest): Promise<CompletionResponse> {
  const meta = PROVIDER_META[req.providerId];
  if (!meta.supportsCli || !meta.cliCommand) {
    throw new ProviderError(`${meta.label} does not support Local CLI mode.`, { retryable: false });
  }

  const binaryPath = await resolveProviderCliBinary(req.providerId, req.cliPath);
  if (!binaryPath) {
    throw new ProviderError(
      `${meta.cliCommand} CLI was not found on PATH. Install with: ${meta.cliInstallHint}`,
      { retryable: false }
    );
  }

  const usingAgy = req.providerId === 'gemini' && isAgyBinary(binaryPath);
  // Antigravity already inspects the project inside its own turn. Advertising
  // duplicate read tools made it request a listing and restart with no memory
  // of the native reads. Keep room tools for proposals and collaboration.
  const nativeReview = Boolean(usingAgy && req.readOnly && req.cwd && req.tools?.length &&
    req.tools.every(tool => fileTools.has(tool.name)));
  const prompt = buildCliPrompt(nativeReview ? {...req, tools:undefined} : req);
  const guidance = nativeReview
    ? 'Use your built-in read-only search and file readers within the open project. Inspect relevant sources once. Skip private files, generated output and external paths. Give your final written answer in this turn. Do not request a room tool or return tool-call markup.'
    : req.tools?.length ? 'Use the supplied room tools with project-relative paths for the open workspace.'
      : 'Answer directly using the available evidence.';
  const finalPrompt = usingAgy
    ? `${prompt}\n\n[${guidance} Attached text is already in the message. Do not run shell commands or request access to other folders. Skip unavailable files and finish with the evidence you have.]`
    : prompt;
  const args = buildCliArgs(req, binaryPath);
  const stdinPayload = usingAgy ? agyPrompt(finalPrompt) : prompt;

  const events = usingAgy || req.onWork ? new CliEvents({...req, nativeReview}) : undefined;
  const result = await spawnBinary(binaryPath, args, {
    events, cwd: req.cwd,
    stdinText: stdinPayload,
    answerFollowUp: usingAgy ? answerFollowUp : undefined,
    signal: req.signal,
    timeoutMs: CLI_TIMES.total,
    inactivityTimeoutMs: CLI_TIMES.silent,
    lingerMs: CLI_TIMES.linger,
    onProgress: req.onProgress,
  });

  const parsed = events?.end();
  if (req.signal?.aborted) {
    throw new ProviderError('Run aborted.', { retryable: false });
  }

  // A complete answer counts, even when its CLI had to be closed.
  const finished = result.finished || (result.timedOut && !!events?.turnComplete);
  if (result.timedOut && !finished) {
    throw new ProviderError(`${meta.shortLabel} CLI timed out.`, { retryable: true });
  }

  if ((result.exitCode !== 0 && !finished) || parsed?.error) {
    // The error the agent itself reported says more than warnings its CLI printed on the way.
    const reported = parsed?.error === endedEarly ? '' : parsed?.error;
    const errText = (reported || result.stderr.trim() || parsed?.error || `Exited with code ${result.exitCode}`).trim();
    const tail = errText.slice(-500);
    const hint = /not supported when using Codex/i.test(errText)
      ? ' Tip: Set ChatGPT model to "default" in Settings to use your Codex account\'s latest model.'
      : /no longer supported for Gemini Code Assist/i.test(errText)
        ? ' Tip: Install Antigravity CLI (`irm https://antigravity.google/cli/install.ps1 | iex` then `agy login`) for $0 Google account CLI access, or use Google AI Studio free-tier API key.'
        : '';
    const message = usingAgy && tail.startsWith('Gemini ') ? tail : `${meta.shortLabel} CLI failed: ${tail}${hint}`;
    throw new ProviderError(message, cliFailure(tail));
  }

  const rawText = parsed?.text ?? result.stdout.trim();
  if (!rawText) throw new ProviderError(meta.shortLabel + ' returned no output.', {retryable: true});
  if (/^jetski:\s*no output produced/i.test(rawText)) {
    throw new ProviderError(`Gemini CLI returned no output: ${rawText.slice(0, 300)}`, {
      retryable: true,
    });
  }
  const { cleanText, toolCalls } = parseCliToolCalls(rawText);
  if (events?.answerOnly && !cleanText) {
    throw new ProviderError(events.blocked
      ? 'Gemini returned no answer after a blocked file read. Attach the relevant files in a new message.'
      : 'Gemini requested more tools instead of returning an answer. Retry with a narrower question.', {retryable:true});
  }

  return {
    text: cleanText,
    toolCalls: events?.answerOnly || nativeReview ? [] : toolCalls,
    inputTokens: parsed?.inputTokens ?? Math.ceil(prompt.length / 4),
    outputTokens: parsed?.outputTokens ?? Math.ceil(rawText.length / 4),
    rawModel: `${parsed?.model || req.model || 'cli-default'} (CLI)`,
  };
}
